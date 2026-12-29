//! The graph API: RDF terms as Python objects, and the store read triple by triple.
//!
//! `Store.query` answers SPARQL, and hands terms back as the nearest Python value: an IRI
//! and a literal both arrive as `str`, which is fine for a report and not for code that has
//! to tell `<http://x>` from `"http://x"`. Code written against an in-memory graph library
//! walks patterns instead (`objects(s, p)`, `value(s, p)`), and needs terms that keep their
//! kind, datatype and language. These are those terms, and the scans `Store`'s graph methods
//! run.
//!
//! An `IRI` compares and hashes equal to the plain string of its IRI, so it can stand in for
//! one in a set, a dict key or an `==`, as rdflib's `URIRef` can. A literal is equal only to
//! a literal with the same lexical form, datatype, language and direction: term equality,
//! which is what an RDF graph means by it, not value equality.

use crate::{closed, poisoned, PolicyError, PyStore};
use holos_core::TermId;
use holos_security::{Modes, Policy as CorePolicy, Principal as CorePrincipal, Session};
use holos_store::GraphFilter;
use oxrdf::vocab::{rdf, xsd};
use oxrdf::{Literal, NamedNode, Term};
use pyo3::basic::CompareOp;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString, PyTuple};
use std::collections::HashSet;

fn boolean(py: Python<'_>, value: bool) -> PyResult<Py<PyAny>> {
    Ok(value.into_pyobject(py)?.to_owned().into_any().unbind())
}

/// `==` and `!=` from an equality; everything else is not implemented, so Python tries the
/// other side and then falls back to identity.
fn compare(py: Python<'_>, equal: Option<bool>, op: CompareOp) -> PyResult<Py<PyAny>> {
    match (equal, op) {
        (Some(e), CompareOp::Eq) => boolean(py, e),
        (Some(e), CompareOp::Ne) => boolean(py, !e),
        _ => Ok(py.NotImplemented()),
    }
}

/// An IRI.
#[pyclass(module = "holosdb", name = "IRI", frozen)]
pub struct PyIri {
    pub(crate) value: String,
}

#[pymethods]
impl PyIri {
    #[new]
    fn new(value: &str) -> PyResult<Self> {
        NamedNode::new(value)
            .map_err(|e| PyValueError::new_err(format!("`{value}` is not a valid IRI: {e}")))?;
        Ok(Self {
            value: value.to_owned(),
        })
    }

    /// The IRI itself.
    #[getter]
    fn value(&self) -> &str {
        &self.value
    }

    /// As N-Triples writes it: `<http://...>`.
    fn n3(&self) -> String {
        format!("<{}>", self.value)
    }

    fn __str__(&self) -> &str {
        &self.value
    }

    fn __repr__(&self) -> String {
        format!("IRI({:?})", self.value)
    }

    /// The hash of the plain string, so an `IRI` and its string find each other in a dict.
    fn __hash__(&self, py: Python<'_>) -> PyResult<isize> {
        PyString::new(py, &self.value).hash()
    }

    fn __richcmp__(
        &self,
        py: Python<'_>,
        other: &Bound<'_, PyAny>,
        op: CompareOp,
    ) -> PyResult<Py<PyAny>> {
        let equal = if let Ok(iri) = other.cast::<Self>() {
            Some(iri.get().value == self.value)
        } else if let Ok(s) = other.extract::<String>() {
            Some(s == self.value)
        } else {
            None
        };
        compare(py, equal, op)
    }
}

/// A blank node, by the label the store gives it.
#[pyclass(module = "holosdb", name = "BlankNode", frozen)]
pub struct PyBlankNode {
    pub(crate) label: String,
}

#[pymethods]
impl PyBlankNode {
    #[new]
    fn new(label: &str) -> PyResult<Self> {
        oxrdf::BlankNode::new(label).map_err(|e| {
            PyValueError::new_err(format!("`{label}` is not a valid blank node label: {e}"))
        })?;
        Ok(Self {
            label: label.to_owned(),
        })
    }

    /// The label, without `_:`.
    #[getter]
    fn label(&self) -> &str {
        &self.label
    }

    /// As N-Triples writes it: `_:label`.
    fn n3(&self) -> String {
        format!("_:{}", self.label)
    }

    fn __str__(&self) -> &str {
        &self.label
    }

    fn __repr__(&self) -> String {
        format!("BlankNode({:?})", self.label)
    }

    fn __hash__(&self, py: Python<'_>) -> PyResult<isize> {
        PyString::new(py, &self.n3()).hash()
    }

    fn __richcmp__(
        &self,
        py: Python<'_>,
        other: &Bound<'_, PyAny>,
        op: CompareOp,
    ) -> PyResult<Py<PyAny>> {
        let equal = other
            .cast::<Self>()
            .ok()
            .map(|b| b.get().label == self.label);
        compare(py, equal, op)
    }
}

/// A literal: a lexical form with a datatype, and a language (and direction) when tagged.
#[pyclass(module = "holosdb", name = "Literal", frozen)]
pub struct PyLiteral {
    pub(crate) inner: Literal,
}

#[pymethods]
impl PyLiteral {
    /// `Literal("Bob")` is an `xsd:string`, `Literal("Bob", language="en")` a tagged string,
    /// `Literal("1901-02-03", datatype=XSD + "date")` a typed one, and `Literal(30)`,
    /// `Literal(2.5)` and `Literal(True)` take their datatype from the Python value.
    #[new]
    #[pyo3(signature = (value, datatype=None, language=None, direction=None))]
    fn new(
        value: &Bound<'_, PyAny>,
        datatype: Option<&Bound<'_, PyAny>>,
        language: Option<&str>,
        direction: Option<&str>,
    ) -> PyResult<Self> {
        let inner = if let Some(language) = language {
            if datatype.is_some() {
                return Err(PyValueError::new_err(
                    "a literal has a language or a datatype, not both",
                ));
            }
            let lexical: String = value.str()?.extract()?;
            match direction {
                None => Literal::new_language_tagged_literal(lexical, language)
                    .map_err(|e| PyValueError::new_err(format!("language `{language}`: {e}")))?,
                Some(d) => {
                    let direction = match d {
                        "ltr" => oxrdf::BaseDirection::Ltr,
                        "rtl" => oxrdf::BaseDirection::Rtl,
                        other => {
                            return Err(PyValueError::new_err(format!(
                                "direction must be \"ltr\" or \"rtl\", not {other:?}"
                            )))
                        }
                    };
                    Literal::new_directional_language_tagged_literal(lexical, language, direction)
                        .map_err(|e| PyValueError::new_err(format!("language `{language}`: {e}")))?
                }
            }
        } else if let Some(datatype) = datatype {
            let iri = iri_text(datatype)?;
            let datatype = NamedNode::new(&iri)
                .map_err(|e| PyValueError::new_err(format!("datatype `{iri}`: {e}")))?;
            Literal::new_typed_literal(value.str()?.extract::<String>()?, datatype)
        } else if let Ok(b) = value.extract::<bool>() {
            Literal::from(b)
        } else if value.is_instance_of::<pyo3::types::PyInt>() {
            Literal::from(value.extract::<i64>()?)
        } else if let Ok(f) = value.extract::<f64>() {
            Literal::from(f)
        } else {
            Literal::new_simple_literal(value.extract::<String>()?)
        };
        Ok(Self { inner })
    }

    /// The lexical form.
    #[getter]
    fn value(&self) -> &str {
        self.inner.value()
    }

    /// The datatype, as an `IRI`: `xsd:string` untagged, `rdf:langString` tagged.
    #[getter]
    fn datatype(&self) -> PyIri {
        PyIri {
            value: self.inner.datatype().as_str().to_owned(),
        }
    }

    /// The language tag, or `None`.
    #[getter]
    fn language(&self) -> Option<&str> {
        self.inner.language()
    }

    /// `"ltr"` or `"rtl"` for an RDF 1.2 directional string, or `None`.
    #[getter]
    fn direction(&self) -> Option<&str> {
        self.inner.direction().map(|d| match d {
            oxrdf::BaseDirection::Ltr => "ltr",
            oxrdf::BaseDirection::Rtl => "rtl",
        })
    }

    /// The nearest Python value: `bool`, `int` and `float` for the boolean and numeric XSD
    /// types whose lexical form is valid, the lexical form otherwise.
    fn to_python(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        crate::term_to_py(py, &Term::Literal(self.inner.clone()))
    }

    /// As N-Triples writes it.
    fn n3(&self) -> String {
        self.inner.to_string()
    }

    fn __str__(&self) -> &str {
        self.inner.value()
    }

    fn __repr__(&self) -> String {
        match (self.inner.language(), self.inner.datatype()) {
            (Some(language), _) => {
                format!("Literal({:?}, language={language:?})", self.inner.value())
            }
            (None, dt) if dt == xsd::STRING => format!("Literal({:?})", self.inner.value()),
            (None, dt) => format!(
                "Literal({:?}, datatype={:?})",
                self.inner.value(),
                dt.as_str()
            ),
        }
    }

    fn __hash__(&self, py: Python<'_>) -> PyResult<isize> {
        PyString::new(py, &self.inner.to_string()).hash()
    }

    fn __richcmp__(
        &self,
        py: Python<'_>,
        other: &Bound<'_, PyAny>,
        op: CompareOp,
    ) -> PyResult<Py<PyAny>> {
        let equal = other
            .cast::<Self>()
            .ok()
            .map(|l| l.get().inner == self.inner);
        compare(py, equal, op)
    }
}

/// An RDF 1.2 triple term: a statement used as a value, `<<( s p o )>>`.
#[pyclass(module = "holosdb", name = "TripleTerm", frozen)]
pub struct PyTripleTerm {
    pub(crate) inner: oxrdf::Triple,
}

#[pymethods]
impl PyTripleTerm {
    #[getter]
    fn subject(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_object(py, &Term::from(self.inner.subject.clone()))
    }

    #[getter]
    fn predicate(&self) -> PyIri {
        PyIri {
            value: self.inner.predicate.as_str().to_owned(),
        }
    }

    #[getter]
    fn object(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_object(py, &self.inner.object)
    }

    fn n3(&self) -> String {
        Term::Triple(Box::new(self.inner.clone())).to_string()
    }

    fn __str__(&self) -> String {
        self.n3()
    }

    fn __repr__(&self) -> String {
        format!("TripleTerm({:?})", self.n3())
    }

    fn __hash__(&self, py: Python<'_>) -> PyResult<isize> {
        PyString::new(py, &self.n3()).hash()
    }

    fn __richcmp__(
        &self,
        py: Python<'_>,
        other: &Bound<'_, PyAny>,
        op: CompareOp,
    ) -> PyResult<Py<PyAny>> {
        let equal = other
            .cast::<Self>()
            .ok()
            .map(|t| t.get().inner == self.inner);
        compare(py, equal, op)
    }
}

/// The default graph, for a graph method's `graph` argument: `None` there means every graph.
///
/// Every instance is the same graph, so every instance is equal to `DEFAULT_GRAPH`: `parse`
/// hands back its own, and `graph == DEFAULT_GRAPH` holds for it.
#[pyclass(module = "holosdb", name = "DefaultGraph", frozen)]
pub struct PyDefaultGraph;

#[pymethods]
impl PyDefaultGraph {
    fn __repr__(&self) -> &'static str {
        "DEFAULT_GRAPH"
    }

    fn __hash__(&self, py: Python<'_>) -> PyResult<isize> {
        PyString::new(py, "DEFAULT_GRAPH").hash()
    }

    fn __richcmp__(
        &self,
        py: Python<'_>,
        other: &Bound<'_, PyAny>,
        op: CompareOp,
    ) -> PyResult<Py<PyAny>> {
        compare(py, Some(other.cast::<Self>().is_ok()), op)
    }
}

/// A term as the graph methods hand it back.
pub(crate) fn to_object(py: Python<'_>, term: &Term) -> PyResult<Py<PyAny>> {
    Ok(match term {
        Term::NamedNode(n) => Py::new(
            py,
            PyIri {
                value: n.as_str().to_owned(),
            },
        )?
        .into_any(),
        Term::BlankNode(b) => Py::new(
            py,
            PyBlankNode {
                label: b.as_str().to_owned(),
            },
        )?
        .into_any(),
        Term::Literal(l) => Py::new(py, PyLiteral { inner: l.clone() })?.into_any(),
        Term::Triple(t) => Py::new(
            py,
            PyTripleTerm {
                inner: (**t).clone(),
            },
        )?
        .into_any(),
    })
}

/// The IRI an `IRI` or a `str` names.
fn iri_text(value: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(iri) = value.cast::<PyIri>() {
        return Ok(iri.get().value.clone());
    }
    value
        .extract::<String>()
        .map_err(|_| PyValueError::new_err("expected an IRI or a str"))
}

/// A term from Python, in a position that holds a resource: a subject, a predicate, or a
/// graph name. A `str` is an IRI there.
pub(crate) fn resource(value: &Bound<'_, PyAny>) -> PyResult<Term> {
    if let Ok(b) = value.cast::<PyBlankNode>() {
        return Ok(oxrdf::BlankNode::new_unchecked(b.get().label.clone()).into());
    }
    let iri = iri_text(value).map_err(|_| {
        PyValueError::new_err("a subject, predicate or graph is an IRI, a str or a BlankNode")
    })?;
    Ok(NamedNode::new(&iri)
        .map_err(|e| PyValueError::new_err(format!("`{iri}` is not a valid IRI: {e}")))?
        .into())
}

/// A term from Python in object position: any term object, or what `Store.add` accepts, a
/// `str` being a plain literal unless written `<...>`.
pub(crate) fn object(value: &Bound<'_, PyAny>) -> PyResult<Term> {
    if let Ok(iri) = value.cast::<PyIri>() {
        return Ok(NamedNode::new_unchecked(iri.get().value.clone()).into());
    }
    if let Ok(b) = value.cast::<PyBlankNode>() {
        return Ok(oxrdf::BlankNode::new_unchecked(b.get().label.clone()).into());
    }
    if let Ok(l) = value.cast::<PyLiteral>() {
        return Ok(l.get().inner.clone().into());
    }
    if let Ok(t) = value.cast::<PyTripleTerm>() {
        return Ok(Term::Triple(Box::new(t.get().inner.clone())));
    }
    crate::py_to_term(value)
}

/// Which graphs a graph method reads: `None` every graph, `DEFAULT_GRAPH` the default graph,
/// an IRI (an `IRI` or a `str`) that named graph.
pub(crate) enum Scope {
    Every,
    Default,
    Named(Term),
}

pub(crate) fn scope(graph: Option<&Bound<'_, PyAny>>) -> PyResult<Scope> {
    match graph {
        None => Ok(Scope::Every),
        Some(g) if g.cast::<PyDefaultGraph>().is_ok() => Ok(Scope::Default),
        Some(g) => Ok(Scope::Named(resource(g)?)),
    }
}

/// Which graphs a read takes: one, as [`scope`] gives it, or a list or tuple of them, read as
/// their union, as `query(default_graph=[...])` reads them. `[DEFAULT_GRAPH,
/// IRI("https://holos.dev/ns#entailed")]` is the asserted and the inferred together. A `str`
/// is one IRI, not a sequence of letters.
pub(crate) fn scopes(graph: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<Scope>> {
    match graph {
        Some(g) if g.cast::<PyList>().is_ok() || g.cast::<PyTuple>().is_ok() => {
            g.try_iter()?.map(|item| scope(Some(&item?))).collect()
        }
        _ => Ok(vec![scope(graph)?]),
    }
}

/// The triples matching a pattern in any of `scopes` that `principal` under `policy` may read,
/// each once, however many of the graphs hold it.
///
/// A term the store has never seen matches nothing, which is the answer, not an error.
pub(crate) fn scan(
    store: &PyStore,
    pattern: [Option<Term>; 3],
    scopes: &[Scope],
    principal: CorePrincipal,
    policy: CorePolicy,
) -> PyResult<Vec<[Term; 3]>> {
    let outer = store.engine.read().map_err(|_| poisoned())?;
    let engine = outer.as_ref().ok_or_else(closed)?;
    let s = engine.store();
    let mut session =
        Session::open(s, principal, policy).map_err(|e| PolicyError::new_err(e.to_string()))?;

    let lookup = |term: &Term| -> PyResult<Option<TermId>> {
        s.lookup_term(term.as_ref())
            .map_err(|e| crate::HolosError::new_err(e.to_string()))
    };
    let mut ids: [Option<TermId>; 3] = [None; 3];
    for (slot, term) in ids.iter_mut().zip(&pattern) {
        if let Some(term) = term {
            match lookup(term)? {
                Some(id) => *slot = Some(id),
                None => return Ok(Vec::new()),
            }
        }
    }
    let mut filters = Vec::new();
    for scope in scopes {
        filters.push(match scope {
            Scope::Every => GraphFilter::Any,
            Scope::Default => GraphFilter::Default,
            Scope::Named(g) => match lookup(g)? {
                Some(id) => GraphFilter::Named(id),
                // A graph the store has never seen holds nothing.
                None => continue,
            },
        });
    }
    let policy = session
        .policy(s)
        .map_err(|e| PolicyError::new_err(e.to_string()))?;
    let mut seen: HashSet<(TermId, TermId, TermId)> = HashSet::new();
    let mut out = Vec::new();
    let decode = |id: TermId| -> PyResult<Term> {
        s.decode_term(id)
            .map_err(|e| crate::HolosError::new_err(e.to_string()))?
            .ok_or_else(|| crate::HolosError::new_err(format!("the store cannot decode {id:?}")))
    };
    for quad in filters
        .into_iter()
        .flat_map(|filter| s.quads_for_pattern(ids[0], ids[1], ids[2], filter))
    {
        let quad = quad.map_err(|e| crate::HolosError::new_err(e.to_string()))?;
        if !policy.permits_quad(quad, Modes::READ) {
            continue;
        }
        // The same statement in two graphs is one triple here.
        if !seen.insert((quad.subject, quad.predicate, quad.object)) {
            continue;
        }
        out.push([
            decode(quad.subject)?,
            decode(quad.predicate)?,
            decode(quad.object)?,
        ]);
    }
    Ok(out)
}

/// The prefixes a document declares, as `{prefix: namespace}`.
///
/// Read from the document itself, so the prefixes are the ones its author wrote. A store
/// keeps none of them, and a graph merged from several documents can only guess. The format
/// is `format`, or the one the file name implies; a `.gz` suffix is read through. `base`
/// resolves relative IRIs, which the document is read through to find every prefix. A format
/// with no prefixes gives an empty dict.
#[pyfunction]
#[pyo3(signature = (path, *, format=None, base=None))]
pub fn prefixes<'py>(
    py: Python<'py>,
    path: &str,
    format: Option<&str>,
    base: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let (implied, reader) = holos_engine::source::open(std::path::Path::new(path))
        .map_err(|e| pyo3::exceptions::PyIOError::new_err(format!("{path}: {e}")))?;
    let format = match format {
        Some(name) => crate::format_by_name(name)?,
        None => implied,
    };
    let declared = py
        .detach(|| declared(format, reader, base))
        .map_err(|e| PyValueError::new_err(format!("{path}: {e}")))?;
    to_dict(py, declared)
}

/// The prefixes a document held in memory, a `str` or `bytes`, declares, as `prefixes` reads
/// them from a file. `format` is Turtle unless given.
#[pyfunction]
#[pyo3(signature = (data, *, format="turtle", base=None))]
pub fn prefixes_text<'py>(
    py: Python<'py>,
    data: &Bound<'py, PyAny>,
    format: &str,
    base: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let bytes: Vec<u8> = match data.extract::<String>() {
        Ok(text) => text.into_bytes(),
        Err(_) => data
            .extract::<Vec<u8>>()
            .map_err(|_| PyValueError::new_err("prefixes_text() takes a str or bytes"))?,
    };
    let format = crate::format_by_name(format)?;
    let declared = py
        .detach(|| declared(format, bytes.as_slice(), base))
        .map_err(PyValueError::new_err)?;
    to_dict(py, declared)
}

/// A document read whole, without a store: `{"quads": [...], "prefixes": {...},
/// "errors": [...]}`.
///
/// `quads` is every quad that parsed, **in the order the document writes them**, each a
/// `(subject, predicate, object, graph)` tuple of term objects; `graph` is `DEFAULT_GRAPH` or
/// the graph's name. A store keeps no order, so this is where to read a document as its author
/// laid it out. `prefixes` is `{prefix: namespace}`, in the order the document declares them,
/// and only those. `errors` holds one `{"message", "line", "column", "end_line",
/// "end_column"}` per syntax error, with zero-based lines and columns, as editors count them.
///
/// It keeps going past a syntax error where the format allows: N-Triples and N-Quads at the
/// next line, Turtle and TriG at the next statement. RDF/XML stops at its first mistake and
/// JSON-LD at a mistake in the JSON, keeping what came before. `Store.load` refuses a
/// malformed document instead. A document's blank node labels are its own, kept stable.
///
/// The format is `format`, or the one the file name implies; a `.gz` suffix is read through.
/// The wasm packages' `parse(text, format, base)` reads the same way.
#[pyfunction]
#[pyo3(signature = (path, *, format=None, base=None))]
pub fn parse<'py>(
    py: Python<'py>,
    path: &str,
    format: Option<&str>,
    base: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    use std::io::Read;
    let (implied, mut reader) = holos_engine::source::open(std::path::Path::new(path))
        .map_err(|e| pyo3::exceptions::PyIOError::new_err(format!("{path}: {e}")))?;
    let format = match format {
        Some(name) => crate::format_by_name(name)?,
        None => implied,
    };
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|e| pyo3::exceptions::PyIOError::new_err(format!("{path}: {e}")))?;
    let parsed = py
        .detach(|| holos_engine::document::parse_tolerantly(&bytes, format, base))
        .map_err(|e| PyValueError::new_err(format!("{path}: {e}")))?;
    document(py, &parsed)
}

/// A document held in memory, a `str` or `bytes`, read as `parse` reads a file. `format` is
/// Turtle unless given.
#[pyfunction]
#[pyo3(signature = (data, *, format="turtle", base=None))]
pub fn parse_text<'py>(
    py: Python<'py>,
    data: &Bound<'py, PyAny>,
    format: &str,
    base: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let bytes: Vec<u8> = match data.extract::<String>() {
        Ok(text) => text.into_bytes(),
        Err(_) => data
            .extract::<Vec<u8>>()
            .map_err(|_| PyValueError::new_err("parse_text() takes a str or bytes"))?,
    };
    let format = crate::format_by_name(format)?;
    let parsed = py
        .detach(|| holos_engine::document::parse_tolerantly(&bytes, format, base))
        .map_err(PyValueError::new_err)?;
    document(py, &parsed)
}

/// `parse`'s result as Python values.
fn document<'py>(
    py: Python<'py>,
    parsed: &holos_engine::document::Parsed,
) -> PyResult<Bound<'py, PyDict>> {
    let quads = PyList::empty(py);
    for quad in &parsed.quads {
        let graph = match &quad.graph_name {
            oxrdf::GraphName::DefaultGraph => Py::new(py, PyDefaultGraph)?.into_any(),
            oxrdf::GraphName::NamedNode(n) => to_object(py, &Term::NamedNode(n.clone()))?,
            oxrdf::GraphName::BlankNode(b) => to_object(py, &Term::BlankNode(b.clone()))?,
        };
        quads.append(PyTuple::new(
            py,
            [
                to_object(py, &Term::from(quad.subject.clone()))?,
                to_object(py, &Term::NamedNode(quad.predicate.clone()))?,
                to_object(py, &quad.object)?,
                graph,
            ],
        )?)?;
    }
    let errors = PyList::empty(py);
    for issue in &parsed.issues {
        let error = PyDict::new(py);
        error.set_item("message", &issue.message)?;
        error.set_item("line", issue.start.0)?;
        error.set_item("column", issue.start.1)?;
        error.set_item("end_line", issue.end.0)?;
        error.set_item("end_column", issue.end.1)?;
        errors.append(error)?;
    }
    let out = PyDict::new(py);
    out.set_item("quads", quads)?;
    out.set_item("prefixes", to_dict(py, parsed.prefixes.clone())?)?;
    out.set_item("errors", errors)?;
    Ok(out)
}

/// The prefixes a document declares, in the order it first declares them: see
/// `holos_engine::prefixes`, which the wasm bindings share.
fn declared(
    format: oxrdfio::RdfFormat,
    reader: impl std::io::Read,
    base: Option<&str>,
) -> Result<Vec<(String, String)>, String> {
    holos_engine::prefixes::declared(format, reader, base)
}

fn to_dict(py: Python<'_>, declared: Vec<(String, String)>) -> PyResult<Bound<'_, PyDict>> {
    let dict = PyDict::new(py);
    for (prefix, namespace) in declared {
        dict.set_item(prefix, namespace)?;
    }
    Ok(dict)
}

/// `{prefix: namespace}` from Python, sorted by prefix. The Turtle and TriG writers keep
/// their prefixes in a `BTreeMap` and write them by name whatever order they are given, so
/// sorting here only says so: the output is the same for any order of the dict.
pub(crate) fn prefix_pairs(
    prefixes: Option<&Bound<'_, PyDict>>,
) -> PyResult<Vec<(String, String)>> {
    let mut pairs = Vec::new();
    if let Some(dict) = prefixes {
        for (k, v) in dict.iter() {
            pairs.push((k.extract::<String>()?, iri_text(&v)?));
        }
    }
    pairs.sort();
    Ok(pairs)
}

/// A triple as a Python tuple of term objects.
pub(crate) fn triple_tuple<'py>(py: Python<'py>, t: &[Term; 3]) -> PyResult<Bound<'py, PyTuple>> {
    PyTuple::new(
        py,
        [
            to_object(py, &t[0])?,
            to_object(py, &t[1])?,
            to_object(py, &t[2])?,
        ],
    )
}

/// `rdf:first`, `rdf:rest` and `rdf:nil`, for walking a list.
pub(crate) fn list_terms() -> (Term, Term, Term) {
    (
        rdf::FIRST.into_owned().into(),
        rdf::REST.into_owned().into(),
        rdf::NIL.into_owned().into(),
    )
}
