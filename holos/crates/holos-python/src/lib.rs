//! Python bindings for HOLOS.
//!
//! The surface deliberately mirrors `pyoxigraph` where the two overlap — `Store`,
//! `store.query(...)`, iterating solutions — so that anyone already working in this
//! ecosystem does not have to learn a second vocabulary for the same ideas. What it adds is
//! the part no other binding has: [`Policy`] and [`Session`], so a Python caller can ask a
//! question *as a principal* and get back the answer that principal is entitled to.
//!
//! # Two things worth knowing
//!
//! **The GIL is released around every query and every load.** Both can run for a long time
//! and neither touches Python objects while running, so holding the GIL would block every
//! other thread in the process for no reason. `Storage` is `Send + Sync`, which is what
//! makes this sound rather than merely convenient.
//!
//! **Persistence is compiled in, not installed in.** A Python extra selects *dependencies*;
//! it cannot toggle compiled code. See `PACKAGING.md` for what is done instead, and
//! [`has_rocksdb`] for asking at runtime which kind of wheel you have.

#![forbid(unsafe_code)]
#![allow(clippy::needless_pass_by_value)] // pyo3 takes owned arguments

use holos_engine::Engine;
use holos_security::{
    Label, Modes, Policy as CorePolicy, Principal as CorePrincipal, PrincipalMatch, Rule, Scope,
    Semantics, Session as CoreSession,
};
use oxrdf::{GraphName, NamedNode, NamedOrBlankNode, Quad, Term};
use oxrdfio::RdfFormat;
use pyo3::exceptions::{PyIOError, PyKeyError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyInt, PyList};
use spareval::QueryResults;
use std::path::Path;
use std::sync::{Arc, RwLock};

mod graph;

// ---------------------------------------------------------------------------------
// errors
// ---------------------------------------------------------------------------------

// The *public* module name, not the extension's. It becomes each exception's `__module__`,
// so a traceback reads `holosdb.SyntaxError` rather than naming the private `_holosdb`
// that users are not expected to know exists. The classes below say the same thing through
// `#[pyclass(module = ...)]`.
pyo3::create_exception!(holosdb, HolosError, pyo3::exceptions::PyException);
pyo3::create_exception!(holosdb, SyntaxError, HolosError);
pyo3::create_exception!(holosdb, PolicyError, HolosError);
pyo3::create_exception!(holosdb, QueryRefusedError, HolosError);
pyo3::create_exception!(holosdb, QueryTimeoutError, HolosError);
pyo3::create_exception!(holosdb, CommitLimitError, HolosError);

/// The engine's own classification ([`holos_engine::EngineError::kind`]), as exception types a
/// caller can catch separately. A refusal and a timeout are the deployment's limits, not the
/// query's mistake, and a program -- an agent rewriting its own query, say -- needs to tell
/// them from a syntax error without reading the message. All are [`HolosError`], so code
/// that catches that is unaffected.
fn map_engine_error(e: &holos_engine::EngineError) -> PyErr {
    // A typed exception names the kind already, so it carries the detail without the kind's
    // prefix: a read the policy denies raised `PolicyError("query evaluation failed: access
    // denied by policy")` from 0.23.0, where 0.22.0 had said "access denied by policy". The
    // catch-all keeps the prefix, since there it is the only word on what kind of failure
    // this was.
    match e.kind().0 {
        "syntax" => SyntaxError::new_err(e.detail()),
        "refused" => QueryRefusedError::new_err(e.detail()),
        "timeout" => QueryTimeoutError::new_err(e.detail()),
        "policy" => PolicyError::new_err(e.detail()),
        "commit-limit" => CommitLimitError::new_err(e.detail()),
        _ => HolosError::new_err(e.to_string()),
    }
}

/// An error raised while the results are drained, mapped as one raised before them would be.
/// A timeout usually lands here, between two rows, and used to arrive as a bare `HolosError`.
fn map_evaluation_error(e: spareval::QueryEvaluationError) -> PyErr {
    map_engine_error(&holos_engine::EngineError::from(e))
}

fn map_store_error(e: &holos_store::StorageError) -> PyErr {
    match e {
        // A deliberate limit, not damage: catchable on its own, so a program can take the
        // bulk path instead (pwin/SemopsSystem#155).
        holos_store::StorageError::LimitExceeded(detail) => {
            CommitLimitError::new_err(detail.clone())
        }
        _ => HolosError::new_err(e.to_string()),
    }
}

// ---------------------------------------------------------------------------------
// terms — kept deliberately thin
// ---------------------------------------------------------------------------------

/// Converts an RDF term into the closest natural Python value.
///
/// Literals of the numeric and boolean XSD types become `int`, `float` and `bool`; anything
/// else becomes `str`. That is lossy, which is why `QuerySolution.node` and
/// `QuerySolution.term` exist alongside it, to hand back the term itself or its N-Triples form
/// when the distinction matters.
fn term_to_py(py: Python<'_>, term: &Term) -> PyResult<Py<PyAny>> {
    use oxrdf::vocab::xsd;
    Ok(match term {
        Term::NamedNode(n) => n.as_str().into_pyobject(py)?.into_any().unbind(),
        Term::BlankNode(b) => format!("_:{}", b.as_str())
            .into_pyobject(py)?
            .into_any()
            .unbind(),
        Term::Literal(l) => {
            let dt = l.datatype();
            if dt == xsd::BOOLEAN {
                (l.value() == "true")
                    .into_pyobject(py)?
                    .to_owned()
                    .into_any()
                    .unbind()
            } else if matches!(
                dt,
                xsd::INTEGER
                    | xsd::LONG
                    | xsd::INT
                    | xsd::SHORT
                    | xsd::BYTE
                    | xsd::UNSIGNED_LONG
                    | xsd::UNSIGNED_INT
                    | xsd::UNSIGNED_SHORT
                    | xsd::UNSIGNED_BYTE
                    | xsd::NON_NEGATIVE_INTEGER
                    | xsd::POSITIVE_INTEGER
                    | xsd::NON_POSITIVE_INTEGER
                    | xsd::NEGATIVE_INTEGER
            ) {
                integer_to_py(py, l)?
            } else if dt == xsd::DOUBLE || dt == xsd::FLOAT || dt == xsd::DECIMAL {
                match l.value().parse::<f64>() {
                    Ok(v) => v.into_pyobject(py)?.into_any().unbind(),
                    Err(_) => l.value().into_pyobject(py)?.into_any().unbind(),
                }
            } else {
                l.value().into_pyobject(py)?.into_any().unbind()
            }
        }
        other => other.to_string().into_pyobject(py)?.into_any().unbind(),
    })
}

/// Keep ill-typed literals as strings. Python's int alone would accept e.g. "1_000".
fn integer_to_py(py: Python<'_>, literal: &oxrdf::Literal) -> PyResult<Py<PyAny>> {
    use oxrdf::vocab::xsd;
    let text = literal.value();
    let dt = literal.datatype();
    let parsed = text.parse::<i64>();
    // Keep the existing i64 conversion for integer, long and int.
    let original = matches!(dt, xsd::INTEGER | xsd::LONG | xsd::INT);
    if original && parsed.is_ok()
        || text == text.trim() && holos_owl::literal::ill_typed(literal).is_none()
    {
        if let Ok(n) = parsed {
            return Ok(n.into_pyobject(py)?.into_any().unbind());
        }
        // unsignedLong can exceed i64, and the sign-restricted integer types
        // have no fixed width. The OWL range checks stop at i128.
        let valid_sign = match dt {
            xsd::POSITIVE_INTEGER | xsd::NON_NEGATIVE_INTEGER => !text.starts_with('-'),
            xsd::NEGATIVE_INTEGER | xsd::NON_POSITIVE_INTEGER => text.starts_with('-'),
            _ => true,
        };
        if valid_sign {
            match py.get_type::<PyInt>().call1((text,)) {
                Ok(n) => return Ok(n.unbind()),
                Err(e) if e.is_instance_of::<PyValueError>(py) => (), // Python's digit limit
                Err(e) => return Err(e),
            }
        }
    }
    Ok(text.into_pyobject(py)?.into_any().unbind())
}

fn parse_named_node(iri: &str) -> PyResult<NamedNode> {
    NamedNode::new(iri)
        .map_err(|e| PyValueError::new_err(format!("`{iri}` is not a valid IRI: {e}")))
}

// ---------------------------------------------------------------------------------
// Principal
// ---------------------------------------------------------------------------------

/// Who is asking.
///
/// ```python
/// alice = Principal("urn:user:alice", roles=["hr"], clearance=3)
/// ```
#[pyclass(module = "holosdb", name = "Principal", frozen, from_py_object)]
#[derive(Clone)]
pub struct PyPrincipal {
    inner: CorePrincipal,
}

#[pymethods]
impl PyPrincipal {
    #[new]
    #[pyo3(signature = (id=None, *, roles=None, clearance=None))]
    fn new(id: Option<&str>, roles: Option<Vec<String>>, clearance: Option<u16>) -> PyResult<Self> {
        let mut principal = match id {
            None => CorePrincipal::anonymous(),
            Some(id) => CorePrincipal::new(parse_named_node(id)?),
        };
        for role in roles.unwrap_or_default() {
            principal = principal.with_role(role);
        }
        if let Some(level) = clearance {
            principal = principal.with_clearance(Label::level(level));
        }
        Ok(Self { inner: principal })
    }

    /// An unauthenticated principal: no roles, no clearance.
    #[staticmethod]
    fn anonymous() -> Self {
        Self {
            inner: CorePrincipal::anonymous(),
        }
    }

    fn __repr__(&self) -> String {
        format!("Principal({:?})", self.inner.id.as_str())
    }
}

// ---------------------------------------------------------------------------------
// Policy
// ---------------------------------------------------------------------------------

/// What anyone is allowed to see.
///
/// Rules are added with a fluent API that mirrors the command line's flags:
///
/// ```python
/// policy = (Policy.deny_all()
///           .allow_graph("http://example.com/public")
///           .deny_predicate("http://example.com/salary", except_role="hr")
///           .label_graph("http://example.com/reviews", 3))
/// ```
///
/// More specific scopes win. At equal specificity **deny beats allow**, which is why
/// `except_role` exists: "deny salary to everyone except HR" is otherwise inexpressible,
/// because an allow rule for HR would never win against the deny.
#[pyclass(module = "holosdb", name = "Policy", from_py_object)]
#[derive(Clone)]
pub struct PyPolicy {
    inner: CorePolicy,
}

#[pymethods]
impl PyPolicy {
    /// Permit everything. The default, and the right starting point for a private store.
    #[new]
    fn new() -> Self {
        Self {
            inner: CorePolicy::permit_all(),
        }
    }

    /// Refuse everything not explicitly granted.
    #[staticmethod]
    fn deny_all() -> Self {
        Self {
            inner: CorePolicy::default(),
        }
    }

    /// Grant read on one named graph.
    fn allow_graph(&self, iri: &str) -> PyResult<Self> {
        Ok(Self {
            inner: self.inner.clone().with_rule(Rule::allow(
                Modes::READ,
                Scope::Graph(parse_named_node(iri)?),
                PrincipalMatch::Everyone,
            )),
        })
    }

    /// Refuse read on one predicate, optionally exempting a role.
    #[pyo3(signature = (iri, *, except_role=None))]
    fn deny_predicate(&self, iri: &str, except_role: Option<&str>) -> PyResult<Self> {
        let who = match except_role {
            None => PrincipalMatch::Everyone,
            Some(role) => PrincipalMatch::Not(Box::new(PrincipalMatch::Role(role.to_owned()))),
        };
        Ok(Self {
            inner: self.inner.clone().with_rule(Rule::deny(
                Modes::READ,
                Scope::Predicate(parse_named_node(iri)?),
                who,
            )),
        })
    }

    /// Grant read on one predicate.
    fn allow_predicate(&self, iri: &str) -> PyResult<Self> {
        Ok(Self {
            inner: self.inner.clone().with_rule(Rule::allow(
                Modes::READ,
                Scope::Predicate(parse_named_node(iri)?),
                PrincipalMatch::Everyone,
            )),
        })
    }

    /// Classify a graph at a level. A principal reads it only if its clearance dominates.
    fn label_graph(&self, iri: &str, level: u16) -> PyResult<Self> {
        Ok(Self {
            inner: self
                .inner
                .clone()
                .with_graph_label(parse_named_node(iri)?, Label::level(level)),
        })
    }

    /// Raise on refusal instead of filtering silently.
    ///
    /// Filtering is the default because the filtered answer is the *correct* answer for
    /// that principal. Switch to failing when a partial answer would be misread as a
    /// complete one — a compliance report, a reconciliation total.
    fn fail_closed(&self) -> Self {
        Self {
            inner: self.inner.clone().with_semantics(Semantics::Fail),
        }
    }

    fn __repr__(&self) -> String {
        "Policy(...)".to_owned()
    }
}

// ---------------------------------------------------------------------------------
// query results
// ---------------------------------------------------------------------------------

/// One row of a SELECT result.
#[pyclass(module = "holosdb", name = "QuerySolution")]
pub struct PyQuerySolution {
    names: Arc<Vec<String>>,
    values: Vec<Option<Term>>,
}

#[pymethods]
impl PyQuerySolution {
    /// Look a binding up by variable name (no leading `?`) or by position.
    fn __getitem__(&self, py: Python<'_>, key: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        match self.binding(key)? {
            None => Ok(py.None()),
            Some(term) => term_to_py(py, term),
        }
    }

    /// One binding, by variable name or position, as the term it is: an `IRI`, `BlankNode`,
    /// `Literal` or `TripleTerm`, as the graph methods hand them back, or `None` where the
    /// variable is unbound.
    ///
    /// Nothing is converted, as `row[name]` converts: a literal keeps its lexical form
    /// (`"1.0E0"`, not `1.0`), its datatype and its language, a blank node is a `BlankNode`,
    /// and `str()` of any of them is its value, as rdflib's terms give.
    fn node(&self, py: Python<'_>, key: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        match self.binding(key)? {
            None => Ok(py.None()),
            Some(term) => graph::to_object(py, term),
        }
    }

    fn __len__(&self) -> usize {
        self.values.len()
    }

    /// The variable names, in projection order.
    #[getter]
    fn variables(&self) -> Vec<String> {
        self.names.as_ref().clone()
    }

    /// The raw N-Triples form of one binding, when the Python conversion would lose
    /// something that matters — a language tag, an unusual datatype, a blank node label.
    fn term(&self, name: &str) -> PyResult<Option<String>> {
        let index = self
            .names
            .iter()
            .position(|n| n == name)
            .ok_or_else(|| PyKeyError::new_err(format!("no variable named {name:?}")))?;
        Ok(self.values[index].as_ref().map(ToString::to_string))
    }

    /// As a plain dict.
    fn to_dict(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let dict = PyDict::new(py);
        for (name, value) in self.names.iter().zip(&self.values) {
            match value {
                None => dict.set_item(name, py.None())?,
                Some(term) => dict.set_item(name, term_to_py(py, term)?)?,
            }
        }
        Ok(dict.into_any().unbind())
    }

    fn __repr__(&self) -> String {
        let pairs: Vec<String> = self
            .names
            .iter()
            .zip(&self.values)
            .map(|(n, v)| match v {
                None => format!("{n}=None"),
                Some(t) => format!("{n}={t}"),
            })
            .collect();
        format!("QuerySolution({})", pairs.join(", "))
    }
}

impl PyQuerySolution {
    /// The binding a variable name (no leading `?`) or a position picks: `None` where the
    /// variable is unbound, an error where there is no such variable.
    fn binding(&self, key: &Bound<'_, PyAny>) -> PyResult<Option<&Term>> {
        let index = if let Ok(name) = key.extract::<String>() {
            self.names
                .iter()
                .position(|n| *n == name)
                .ok_or_else(|| PyKeyError::new_err(format!("no variable named {name:?}")))?
        } else {
            key.extract::<usize>()?
        };
        Ok(self.values.get(index).and_then(Option::as_ref))
    }
}

// ---------------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------------

/// An RDF 1.2 quad store.
///
/// ```python
/// from holosdb import Store
///
/// store = Store()                       # in memory
/// store = Store("./var/db")             # persistent, needs a RocksDB build
/// store.load("data.trig")
/// for row in store.query("SELECT * WHERE { ?s ?p ?o }"):
///     print(row["s"])
/// ```
///
/// Only one process may hold a persistent store directory at a time — RocksDB takes an
/// exclusive lock on it.
#[pyclass(module = "holosdb", name = "Store")]
pub struct PyStore {
    // An RwLock rather than a Mutex because the store is genuinely many-readers /
    // single-writer, and queries — the common case — only need a read.
    //
    // The Option is what makes `close()` mean something. Dropping the last Python
    // reference is not enough on its own: a persistent store holds an exclusive RocksDB
    // lock on its directory for as long as the engine exists, and on Windows that also
    // prevents the directory being deleted. Callers need a way to say "done with this
    // now" that does not depend on when the garbage collector gets round to it.
    engine: Arc<RwLock<Option<Engine>>>,
    path: Option<String>,
    // The statistics `reorder=True` plans with, and the write generation they describe. A
    // write moves the generation and the next reordered query rebuilds them -- or loads them,
    // since `Statistics::cached` keeps a snapshot with a persistent store.
    statistics: std::sync::Mutex<Option<(u64, Arc<holos_stats::Statistics>)>>,
}

/// The error a caller gets for touching a store after closing it.
fn closed() -> PyErr {
    HolosError::new_err("this Store has been closed")
}

fn poisoned() -> PyErr {
    HolosError::new_err("the store lock is poisoned")
}

impl PyStore {
    fn with_engine<R>(&self, f: impl FnOnce(&Engine) -> PyResult<R>) -> PyResult<R> {
        let guard = self.engine.read().map_err(|_| poisoned())?;
        f(guard.as_ref().ok_or_else(closed)?)
    }

    /// What `principal` under `policy` may read, in RDFC-1.0 canonical N-Quads.
    fn canonical_text(
        &self,
        py: Python<'_>,
        hash: holos_engine::canonical::Hash,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<String> {
        let core_policy = policy.map_or_else(CorePolicy::permit_all, |p| p.inner);
        let core_principal = principal.map_or_else(CorePrincipal::anonymous, |p| p.inner);
        py.detach(move || {
            let outer = self.engine.read().map_err(|_| poisoned())?;
            let guard = outer.as_ref().ok_or_else(closed)?;
            let session = CoreSession::open(guard.store(), core_principal, core_policy)
                .map_err(|e| PolicyError::new_err(e.to_string()))?;
            let view = guard.view(&session);
            holos_engine::dump::canonical(&view, hash).map_err(|e| map_engine_error(&e))
        })
    }

    fn with_engine_mut<R>(&self, f: impl FnOnce(&mut Engine) -> PyResult<R>) -> PyResult<R> {
        let mut guard = self.engine.write().map_err(|_| poisoned())?;
        f(guard.as_mut().ok_or_else(closed)?)
    }

    /// The triples a graph method's pattern matches, decoded, each once.
    #[allow(
        clippy::too_many_arguments,
        reason = "the pattern, the scope, and who asks"
    )]
    fn matching(
        &self,
        py: Python<'_>,
        subject: Option<&Bound<'_, PyAny>>,
        predicate: Option<&Bound<'_, PyAny>>,
        object: Option<&Bound<'_, PyAny>>,
        graph: Option<&Bound<'_, PyAny>>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<Vec<[Term; 3]>> {
        let pattern = [
            subject.map(graph::resource).transpose()?,
            predicate.map(graph::resource).transpose()?,
            object.map(graph::object).transpose()?,
        ];
        let scopes = graph::scopes(graph)?;
        let core_policy = policy.map_or_else(CorePolicy::permit_all, |p| p.inner);
        let core_principal = principal.map_or_else(CorePrincipal::anonymous, |p| p.inner);
        py.detach(|| graph::scan(self, pattern, &scopes, core_principal, core_policy))
    }

    /// The distinct terms in one position of the matching triples, in the order first met.
    #[allow(
        clippy::too_many_arguments,
        reason = "the pattern, the scope, and who asks"
    )]
    fn distinct<'py>(
        &self,
        py: Python<'py>,
        position: usize,
        subject: Option<&Bound<'py, PyAny>>,
        predicate: Option<&Bound<'py, PyAny>>,
        object: Option<&Bound<'py, PyAny>>,
        graph: Option<&Bound<'py, PyAny>>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<Bound<'py, PyList>> {
        let found = self.matching(py, subject, predicate, object, graph, principal, policy)?;
        let mut seen = std::collections::HashSet::new();
        let list = PyList::empty(py);
        for triple in found {
            let term = &triple[position];
            if seen.insert(term.clone()) {
                list.append(graph::to_object(py, term)?)?;
            }
        }
        Ok(list)
    }

    /// Statistics for the current state of the store, built or loaded at most once per write.
    fn statistics(&self) -> PyResult<Arc<holos_stats::Statistics>> {
        let generation = self.with_engine(|e| Ok(e.store().generation()))?;
        if let Some((cached, stats)) = self.statistics.lock().map_err(|_| poisoned())?.as_ref() {
            if *cached == generation {
                return Ok(Arc::clone(stats));
            }
        }
        // Mutable, because a persistent store keeps the snapshot it builds for next time.
        let (generation, stats) = self.with_engine_mut(|engine| {
            let stats = holos_stats::Statistics::cached(
                engine.store_mut(),
                holos_store::GraphFilter::Default,
            )
            .map_err(|e| HolosError::new_err(e.to_string()))?;
            Ok((engine.store().generation(), Arc::new(stats)))
        })?;
        *self.statistics.lock().map_err(|_| poisoned())? = Some((generation, Arc::clone(&stats)));
        Ok(stats)
    }
}

/// The options a query from Python runs with: the command line's, plus what was asked for.
///
/// The spill budget and the admission budget are the CLI's defaults, set whether or not
/// `reorder` is: admission needs statistics to estimate anything, so without them it never
/// refuses, and with them a `DISTINCT` over most of a large store is refused in a
/// millisecond -- or spilled -- rather than discovered by the operating system.
fn query_options(
    base_iri: Option<&str>,
    timeout: Option<f64>,
    statistics: Option<Arc<holos_stats::Statistics>>,
    default_graphs: &[oxrdf::GraphName],
) -> PyResult<holos_engine::QueryOptions> {
    let mut options = holos_engine::QueryOptions::new()
        .spilling(holos_engine::spill::SPILL_BYTES)
        .with_blocking_budget(holos_engine::admit::DEFAULT_BLOCKING_ROWS);
    if let Some(base) = base_iri {
        options = options.with_base_iri(base);
    }
    for graph in default_graphs {
        options = options.with_default_graph(graph.clone());
    }
    if let Some(seconds) = timeout {
        if !(seconds.is_finite() && seconds > 0.0) {
            return Err(PyValueError::new_err(format!(
                "timeout must be a positive number of seconds, not {seconds}"
            )));
        }
        options = options.with_timeout(std::time::Duration::from_secs_f64(seconds));
    }
    if let Some(statistics) = statistics {
        options = options.reordering(statistics);
    }
    Ok(options)
}

/// `default_graph` from Python: a list of graphs, each `DEFAULT_GRAPH` or an IRI (an `IRI` or
/// a `str`), which together are the query's default graph.
fn default_graphs(graphs: Option<Vec<Bound<'_, PyAny>>>) -> PyResult<Vec<oxrdf::GraphName>> {
    graphs
        .unwrap_or_default()
        .iter()
        .map(|g| match graph::scope(Some(g))? {
            graph::Scope::Default => Ok(oxrdf::GraphName::DefaultGraph),
            graph::Scope::Named(oxrdf::Term::NamedNode(n)) => Ok(oxrdf::GraphName::NamedNode(n)),
            _ => Err(PyValueError::new_err(
                "a default graph is DEFAULT_GRAPH or an IRI",
            )),
        })
        .collect()
}

/// Results drained into owned values, `limit` rows or triples at most. Stopping early stops
/// the evaluation too, since the evaluator produces rows only as they are asked for.
fn collect(results: QueryResults<'_>, limit: Option<usize>) -> PyResult<Collected> {
    let cap = limit.unwrap_or(usize::MAX);
    match results {
        QueryResults::Boolean(value) => Ok(Collected::Boolean(value)),
        QueryResults::Graph(triples) => {
            let mut out = Vec::new();
            for triple in triples.take(cap) {
                out.push(triple.map_err(map_evaluation_error)?.to_string());
            }
            Ok(Collected::Graph(out))
        }
        QueryResults::Solutions(solutions) => {
            let names: Arc<Vec<String>> = Arc::new(
                solutions
                    .variables()
                    .iter()
                    .map(|v| v.as_str().to_owned())
                    .collect(),
            );
            let mut rows = Vec::new();
            for solution in solutions.take(cap) {
                let solution = solution.map_err(map_evaluation_error)?;
                rows.push(
                    names
                        .iter()
                        .map(|n| solution.get(n.as_str()).cloned())
                        .collect::<Vec<_>>(),
                );
            }
            Ok(Collected::Solutions(names, rows))
        }
    }
}

/// Every row read and discarded, for an explanation: its statistics are counted as rows go
/// through the operators, so a plan written before the results are drained shows zeroes.
fn drain(results: QueryResults<'_>) -> PyResult<()> {
    match results {
        QueryResults::Boolean(_) => {}
        QueryResults::Graph(triples) => {
            for triple in triples {
                triple.map_err(map_evaluation_error)?;
            }
        }
        QueryResults::Solutions(solutions) => {
            for solution in solutions {
                solution.map_err(map_evaluation_error)?;
            }
        }
    }
    Ok(())
}

#[pymethods]
impl PyStore {
    #[new]
    #[pyo3(signature = (path=None))]
    fn new(path: Option<String>) -> PyResult<Self> {
        let engine = match &path {
            None => Engine::new(),
            Some(p) => open_persistent(p)?,
        };
        Ok(Self {
            engine: Arc::new(RwLock::new(Some(engine))),
            path,
            statistics: std::sync::Mutex::new(None),
        })
    }

    /// Quads in the store.
    fn __len__(&self) -> PyResult<usize> {
        self.with_engine(|e| Ok(e.store().len()))
    }

    /// Distinct terms in the dictionary.
    ///
    /// Reliably smaller than you expect, because every integer, float, dateTime and short
    /// string is inlined into its 64-bit id and never reaches the dictionary at all.
    #[getter]
    fn dictionary_size(&self) -> PyResult<usize> {
        self.with_engine(|e| Ok(e.store().dictionary_len()))
    }

    /// The named graph IRIs.
    fn named_graphs(&self) -> PyResult<Vec<String>> {
        self.with_engine(|engine| {
            let store = engine.store();
            let ids = store.named_graphs().map_err(|e| map_store_error(&e))?;
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                if let Ok(Some(term)) = store.decode_term(id) {
                    out.push(term.to_string());
                }
            }
            Ok(out)
        })
    }

    /// Whether this wheel was built with persistence.
    #[getter]
    fn is_persistent(&self) -> bool {
        self.path.is_some()
    }

    /// Load an RDF file, decompressing it if the name ends in `.gz`.
    ///
    /// The format comes from the extension unless `format` is given. `.nt.gz` and `.nq.gz`
    /// are how large RDF is distributed, and both are read as a stream.
    ///
    /// `bulk=True` buffers writes and skips the write-ahead log — about 2.4x faster, at the
    /// cost of an interrupted load having to be discarded rather than resumed.
    #[pyo3(signature = (path, *, format=None, graph=None, bulk=false))]
    fn load(
        &self,
        py: Python<'_>,
        path: &str,
        format: Option<&str>,
        graph: Option<&str>,
        bulk: bool,
    ) -> PyResult<usize> {
        let rdf_format = match format {
            Some(name) => format_by_name(name)?,
            None => format_for_path(path)?,
        };
        let graph_name = match graph {
            None => None,
            Some(iri) => Some(parse_named_node(iri)?),
        };
        // Decompressing when the name says to, and streamed either way — a 60 GB dump
        // costs no more memory than a small one.
        let reader = holos_engine::source::reader(Path::new(path))
            .map_err(|e| PyIOError::new_err(format!("opening {path}: {e}")))?;

        // Parsing and inserting touch no Python objects, and a large file takes minutes.
        py.detach(move || {
            let mut outer = self.engine.write().map_err(|_| poisoned())?;
            let guard = outer.as_mut().ok_or_else(closed)?;
            if bulk {
                guard
                    .store_mut()
                    .begin_bulk_load()
                    .map_err(|e| map_store_error(&e))?;
            }
            let result = match graph_name {
                None => guard.bulk_load(reader, rdf_format, None),
                Some(name) => guard.bulk_load_into_graph(reader, rdf_format, None, &name.into()),
            };
            if bulk {
                guard
                    .store_mut()
                    .end_bulk_load()
                    .map_err(|e| map_store_error(&e))?;
            }
            result.map_err(|e| map_engine_error(&e))
        })
    }

    /// Load RDF held in memory, a `str` or `bytes`, as `load` loads a file, and return how
    /// many quads it added.
    ///
    /// `format` names the syntax, Turtle unless given; `base` resolves relative IRIs; and
    /// `graph`, an IRI, loads into that named graph rather than the default one. Blank nodes
    /// are renamed on the way in, as `load` renames them, so two texts' `_:b` stay two nodes.
    #[pyo3(signature = (data, *, format="turtle", base=None, graph=None))]
    fn load_text(
        &self,
        py: Python<'_>,
        data: &Bound<'_, PyAny>,
        format: &str,
        base: Option<&str>,
        graph: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<usize> {
        let bytes: Vec<u8> = match data.extract::<String>() {
            Ok(text) => text.into_bytes(),
            Err(_) => data
                .extract::<Vec<u8>>()
                .map_err(|_| PyValueError::new_err("load_text() takes a str or bytes"))?,
        };
        let rdf_format = format_by_name(format)?;
        let graph_name = match graph {
            None => None,
            Some(g) => match graph::resource(g)? {
                Term::NamedNode(n) => Some(oxrdf::GraphName::NamedNode(n)),
                _ => return Err(PyValueError::new_err("a graph to load into is an IRI")),
            },
        };
        let base = base.map(ToOwned::to_owned);
        py.detach(move || {
            let mut outer = self.engine.write().map_err(|_| poisoned())?;
            let guard = outer.as_mut().ok_or_else(closed)?;
            let reader = std::io::Cursor::new(bytes);
            let result = match &graph_name {
                None => guard.bulk_load(reader, rdf_format, base.as_deref()),
                Some(name) => guard.bulk_load_into_graph(reader, rdf_format, base.as_deref(), name),
            };
            result.map_err(|e| map_engine_error(&e))
        })
    }

    /// Write everything the store holds -- the default graph and every named graph -- to a
    /// file, and return how many quads went into it.
    ///
    /// The format is `format`, or the one the file name implies; a `.gz` suffix compresses.
    /// `backup.nq.gz` is the one to use for a backup: N-Quads keeps every graph name, and
    /// `Store().load("backup.nq.gz")` reads it back. A graph-only format such as Turtle
    /// refuses a store with named graphs rather than flattening them into the default graph.
    ///
    /// The file appears complete or not at all: the dump is written beside it and renamed
    /// into place when finished, so an earlier backup at the same path survives a failure.
    /// With `principal` and `policy` it writes what that principal may read, as `query` does.
    /// `prefixes`, `{prefix: namespace}`, are declared in a format that has prefixes (Turtle,
    /// TriG) and used to write names short. `pretty=True` lays Turtle and TriG out for people
    /// to read, as `serialize` does.
    #[pyo3(signature = (path, *, format=None, prefixes=None, principal=None, policy=None, pretty=false))]
    #[expect(
        clippy::too_many_arguments,
        reason = "keyword arguments, as Python sees them"
    )]
    fn dump(
        &self,
        py: Python<'_>,
        path: &str,
        format: Option<&str>,
        prefixes: Option<&Bound<'_, PyDict>>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
        pretty: bool,
    ) -> PyResult<u64> {
        let rdf_format = match format {
            Some(name) => format_by_name(name)?,
            None => format_for_path(path)?,
        };
        let prefixes = graph::prefix_pairs(prefixes)?;
        let core_policy = policy.map_or_else(CorePolicy::permit_all, |p| p.inner);
        let core_principal = principal.map_or_else(CorePrincipal::anonymous, |p| p.inner);
        // Serialising touches no Python objects, and a large store takes a while.
        py.detach(move || {
            let outer = self.engine.read().map_err(|_| poisoned())?;
            let guard = outer.as_ref().ok_or_else(closed)?;
            let session = CoreSession::open(guard.store(), core_principal, core_policy)
                .map_err(|e| PolicyError::new_err(e.to_string()))?;
            let view = guard.view(&session);
            holos_engine::dump::to_file_with(
                &view,
                Path::new(path),
                Some(rdf_format),
                &prefixes,
                pretty,
            )
            .map_err(|e| match e {
                holos_engine::EngineError::Io(io) => {
                    PyIOError::new_err(format!("writing {path}: {io}"))
                }
                other => map_engine_error(&other),
            })
        })
    }

    /// Add one quad, and return whether it was new.
    ///
    /// The subject is an IRI (an `IRI` or a `str`) or a `BlankNode`, the predicate an IRI,
    /// and the graph, when given, an IRI or `DEFAULT_GRAPH`. The object is any term object
    /// (`IRI`, `BlankNode`, `Literal`, `TripleTerm`), or a Python value: an `int`, `float` or
    /// `bool` becomes a typed literal, a `str` a plain literal unless written `<...>`.
    #[pyo3(signature = (subject, predicate, object, graph=None))]
    fn add(
        &self,
        subject: &Bound<'_, PyAny>,
        predicate: &Bound<'_, PyAny>,
        object: &Bound<'_, PyAny>,
        graph: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        let subject = match graph::resource(subject)? {
            Term::NamedNode(n) => NamedOrBlankNode::NamedNode(n),
            Term::BlankNode(b) => NamedOrBlankNode::BlankNode(b),
            _ => return Err(PyValueError::new_err("a subject is an IRI or a blank node")),
        };
        let Term::NamedNode(predicate) = graph::resource(predicate)? else {
            return Err(PyValueError::new_err("a predicate is an IRI"));
        };
        let graph_name = match graph::scope(graph)? {
            graph::Scope::Every | graph::Scope::Default => GraphName::DefaultGraph,
            graph::Scope::Named(Term::NamedNode(n)) => GraphName::NamedNode(n),
            graph::Scope::Named(Term::BlankNode(b)) => GraphName::BlankNode(b),
            graph::Scope::Named(_) => {
                return Err(PyValueError::new_err(
                    "a graph name is an IRI or a blank node",
                ))
            }
        };
        let quad = Quad {
            subject,
            predicate,
            object: graph::object(object)?,
            graph_name,
        };
        self.with_engine_mut(|engine| {
            engine
                .store_mut()
                .insert(quad.as_ref())
                .map_err(|e| map_store_error(&e))
        })
    }

    /// Remove one quad, and return whether it was there.
    ///
    /// Takes the terms as `add` takes them, so a quad `triples` returned, blank node and all,
    /// can be removed: something a SPARQL update cannot do, since it cannot name a blank node.
    #[pyo3(signature = (subject, predicate, object, graph=None))]
    fn remove(
        &self,
        subject: &Bound<'_, PyAny>,
        predicate: &Bound<'_, PyAny>,
        object: &Bound<'_, PyAny>,
        graph: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        let subject = match graph::resource(subject)? {
            Term::NamedNode(n) => NamedOrBlankNode::NamedNode(n),
            Term::BlankNode(b) => NamedOrBlankNode::BlankNode(b),
            _ => return Err(PyValueError::new_err("a subject is an IRI or a blank node")),
        };
        let Term::NamedNode(predicate) = graph::resource(predicate)? else {
            return Err(PyValueError::new_err("a predicate is an IRI"));
        };
        let graph_name = match graph::scope(graph)? {
            graph::Scope::Every | graph::Scope::Default => GraphName::DefaultGraph,
            graph::Scope::Named(Term::NamedNode(n)) => GraphName::NamedNode(n),
            graph::Scope::Named(Term::BlankNode(b)) => GraphName::BlankNode(b),
            graph::Scope::Named(_) => {
                return Err(PyValueError::new_err(
                    "a graph name is an IRI or a blank node",
                ))
            }
        };
        let quad = Quad {
            subject,
            predicate,
            object: graph::object(object)?,
            graph_name,
        };
        self.with_engine_mut(|engine| {
            engine
                .store_mut()
                .remove(quad.as_ref())
                .map_err(|e| map_store_error(&e))
        })
    }

    /// The triples matching a pattern, as `(subject, predicate, object)` tuples of term
    /// objects: `IRI`, `BlankNode`, `Literal`, `TripleTerm`.
    ///
    /// Leave a position `None` to match anything. Subjects and predicates are IRIs (an `IRI`
    /// or a `str`) or `BlankNode`s; an object is any term object, or a Python value as `add`
    /// takes one, so a plain `str` there is a literal: pass an `IRI` to match an IRI.
    ///
    /// `graph` is `None` for every graph, each triple once however many graphs hold it;
    /// `DEFAULT_GRAPH` for the default graph; an IRI for one named graph; or a list of those,
    /// read together, as `query(default_graph=[...])` reads them:
    /// `[DEFAULT_GRAPH, IRI("https://holos.dev/ns#entailed")]` is what was asserted and what
    /// `entail()` concluded, and nothing from other graphs. With `principal`
    /// and `policy`, only what that principal may read, as `query` gives it.
    #[pyo3(signature = (subject=None, predicate=None, object=None, *, graph=None, principal=None, policy=None))]
    #[allow(
        clippy::too_many_arguments,
        reason = "the pattern, the scope, and who asks"
    )]
    fn triples<'py>(
        &self,
        py: Python<'py>,
        subject: Option<&Bound<'py, PyAny>>,
        predicate: Option<&Bound<'py, PyAny>>,
        object: Option<&Bound<'py, PyAny>>,
        graph: Option<&Bound<'py, PyAny>>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<Bound<'py, PyList>> {
        let found = self.matching(py, subject, predicate, object, graph, principal, policy)?;
        let list = PyList::empty(py);
        for triple in &found {
            list.append(graph::triple_tuple(py, triple)?)?;
        }
        Ok(list)
    }

    /// The distinct subjects of the triples with this predicate and object, as `triples`
    /// matches them.
    #[pyo3(signature = (predicate=None, object=None, *, graph=None, principal=None, policy=None))]
    fn subjects<'py>(
        &self,
        py: Python<'py>,
        predicate: Option<&Bound<'py, PyAny>>,
        object: Option<&Bound<'py, PyAny>>,
        graph: Option<&Bound<'py, PyAny>>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<Bound<'py, PyList>> {
        self.distinct(py, 0, None, predicate, object, graph, principal, policy)
    }

    /// The distinct predicates between this subject and object.
    #[pyo3(signature = (subject=None, object=None, *, graph=None, principal=None, policy=None))]
    fn predicates<'py>(
        &self,
        py: Python<'py>,
        subject: Option<&Bound<'py, PyAny>>,
        object: Option<&Bound<'py, PyAny>>,
        graph: Option<&Bound<'py, PyAny>>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<Bound<'py, PyList>> {
        self.distinct(py, 1, subject, None, object, graph, principal, policy)
    }

    /// The distinct objects of this subject and predicate.
    #[pyo3(signature = (subject=None, predicate=None, *, graph=None, principal=None, policy=None))]
    fn objects<'py>(
        &self,
        py: Python<'py>,
        subject: Option<&Bound<'py, PyAny>>,
        predicate: Option<&Bound<'py, PyAny>>,
        graph: Option<&Bound<'py, PyAny>>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<Bound<'py, PyList>> {
        self.distinct(py, 2, subject, predicate, None, graph, principal, policy)
    }

    /// The one missing term: give two of `subject`, `predicate` and `object`, and get the
    /// third from a matching triple, or `default` when there is none. When several match,
    /// which one is not defined.
    #[pyo3(signature = (subject=None, predicate=None, object=None, *, default=None, graph=None, principal=None, policy=None))]
    #[allow(
        clippy::too_many_arguments,
        reason = "the pattern, the scope, and who asks"
    )]
    fn value<'py>(
        &self,
        py: Python<'py>,
        subject: Option<&Bound<'py, PyAny>>,
        predicate: Option<&Bound<'py, PyAny>>,
        object: Option<&Bound<'py, PyAny>>,
        default: Option<Py<PyAny>>,
        graph: Option<&Bound<'py, PyAny>>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<Py<PyAny>> {
        let missing: Vec<usize> = [subject.is_none(), predicate.is_none(), object.is_none()]
            .iter()
            .enumerate()
            .filter_map(|(i, none)| none.then_some(i))
            .collect();
        let [position] = missing[..] else {
            return Err(PyValueError::new_err(
                "value() needs exactly two of subject, predicate and object",
            ));
        };
        let found = self.matching(py, subject, predicate, object, graph, principal, policy)?;
        match found.first() {
            Some(triple) => graph::to_object(py, &triple[position]),
            None => Ok(default.unwrap_or_else(|| py.None())),
        }
    }

    /// The members of the RDF list at `head`, in order, following `rdf:first` and `rdf:rest`
    /// to `rdf:nil`. A broken list ends where it breaks, and a cycle is followed once.
    #[pyo3(signature = (head, *, graph=None, principal=None, policy=None))]
    fn items<'py>(
        &self,
        py: Python<'py>,
        head: &Bound<'py, PyAny>,
        graph: Option<&Bound<'py, PyAny>>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<Bound<'py, PyList>> {
        let (first, rest, nil) = graph::list_terms();
        let scopes = graph::scopes(graph)?;
        let core_policy = policy.map_or_else(CorePolicy::permit_all, |p| p.inner);
        let core_principal = principal.map_or_else(CorePrincipal::anonymous, |p| p.inner);
        let mut node = graph::resource(head)?;
        let members = py.detach(|| -> PyResult<Vec<Term>> {
            let mut members = Vec::new();
            let mut seen = std::collections::HashSet::new();
            while node != nil && seen.insert(node.clone()) {
                let one = |p: &Term| {
                    graph::scan(
                        self,
                        [Some(node.clone()), Some(p.clone()), None],
                        &scopes,
                        core_principal.clone(),
                        core_policy.clone(),
                    )
                };
                if let Some(t) = one(&first)?.first() {
                    members.push(t[2].clone());
                }
                let Some(next) = one(&rest)?.first().map(|t| t[2].clone()) else {
                    break;
                };
                node = next;
            }
            Ok(members)
        })?;
        let list = PyList::empty(py);
        for member in &members {
            list.append(graph::to_object(py, member)?)?;
        }
        Ok(list)
    }

    /// The store as RDF text, as `dump` writes it to a file: Turtle by default (or `format`),
    /// declaring `prefixes`, `{prefix: namespace}`, and writing names in them short. A
    /// graph-only format refuses a store with named graphs.
    ///
    /// `canonical=True` writes RDFC-1.0 canonical N-Quads instead (W3C RDF Dataset
    /// Canonicalization): blank nodes relabelled `_:c14n0`, `_:c14n1`, ... by the algorithm,
    /// one statement per line, sorted, the same text for the same dataset however it was
    /// loaded. It needs `format="nquads"`, and refuses a store with an RDF 1.2 triple term,
    /// which RDFC-1.0 does not define. `canonical_hash()` gives the text's hash.
    ///
    /// `pretty=True` lays Turtle and TriG out for people to read: a blank node used once is
    /// written in place as `[ ... ]`, and a well-formed list as `( ... )`. The graph read back
    /// is the same. Other formats ignore it.
    #[pyo3(signature = (*, format="turtle", prefixes=None, principal=None, policy=None, canonical=false, pretty=false))]
    #[expect(
        clippy::too_many_arguments,
        reason = "keyword arguments, as Python sees them"
    )]
    fn serialize(
        &self,
        py: Python<'_>,
        format: &str,
        prefixes: Option<&Bound<'_, PyDict>>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
        canonical: bool,
        pretty: bool,
    ) -> PyResult<String> {
        let rdf_format = format_by_name(format)?;
        if canonical {
            if rdf_format != oxrdfio::RdfFormat::NQuads {
                return Err(PyValueError::new_err(
                    "canonical=True writes RDFC-1.0 canonical N-Quads: give format=\"nquads\"",
                ));
            }
            return self.canonical_text(
                py,
                holos_engine::canonical::Hash::Sha256,
                principal,
                policy,
            );
        }
        let prefixes = graph::prefix_pairs(prefixes)?;
        let core_policy = policy.map_or_else(CorePolicy::permit_all, |p| p.inner);
        let core_principal = principal.map_or_else(CorePrincipal::anonymous, |p| p.inner);
        py.detach(move || {
            let outer = self.engine.read().map_err(|_| poisoned())?;
            let guard = outer.as_ref().ok_or_else(closed)?;
            let session = CoreSession::open(guard.store(), core_principal, core_policy)
                .map_err(|e| PolicyError::new_err(e.to_string()))?;
            let view = guard.view(&session);
            let (_, bytes) =
                holos_engine::dump::write_with(&view, rdf_format, &prefixes, pretty, Vec::new())
                    .map_err(|e| map_engine_error(&e))?;
            String::from_utf8(bytes).map_err(|e| HolosError::new_err(e.to_string()))
        })
    }

    /// The hash of the store's RDFC-1.0 canonical N-Quads, in lowercase hexadecimal: a hash of
    /// the dataset, the same however it was loaded and its blank nodes labelled, as a lock on
    /// a closure needs. `algorithm` is `"sha256"` (the default) or `"sha384"`, which is also
    /// what the canonicalisation hashes with. A store with an RDF 1.2 triple term is refused.
    #[pyo3(signature = (algorithm="sha256", *, principal=None, policy=None))]
    fn canonical_hash(
        &self,
        py: Python<'_>,
        algorithm: &str,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<String> {
        let hash = holos_engine::canonical::Hash::parse(algorithm).ok_or_else(|| {
            PyValueError::new_err(format!(
                "unknown algorithm {algorithm:?}: expected \"sha256\" or \"sha384\""
            ))
        })?;
        let text = self.canonical_text(py, hash, principal, policy)?;
        Ok(holos_engine::canonical::digest(&text, hash))
    }

    /// Run a SPARQL 1.2 query.
    ///
    /// Returns a list of [`QuerySolution`] for SELECT, a `bool` for ASK, and a list of
    /// N-Triples strings for CONSTRUCT and DESCRIBE.
    ///
    /// With `principal` and/or `policy`, the answer is the one that principal is entitled
    /// to — enforced at the index scan, so it holds for every query shape including
    /// `COUNT` and `FILTER NOT EXISTS`.
    ///
    /// `timeout` is in seconds; a query that runs past it raises `QueryTimeoutError`.
    /// `reorder=True` plans with statistics over the store, built or loaded once per write,
    /// which on a large store is the difference between seconds and minutes for a badly
    /// ordered pattern; it also lets a `DISTINCT`, `ORDER BY` or `GROUP BY` estimated over
    /// ten million rows be refused at once with `QueryRefusedError`. `limit` returns at most
    /// that many rows or triples and stops the evaluation there: ask for one more than you
    /// will show to learn whether there were more.
    ///
    /// `default_graph`, a list of graphs (`DEFAULT_GRAPH` or an IRI), is the query's default
    /// graph, as the CLI's `--default-graph` is: `[DEFAULT_GRAPH, IRI(ENTAILED)]` sees what
    /// `entail()` concluded alongside what was asserted, which `ADD <...> TO DEFAULT` would
    /// otherwise have to mix together for good. A query's own `FROM` still wins.
    ///
    /// There is no memory ceiling here, unlike `holos-server`: enforcing one needs a counting
    /// allocator, which this library does not install in someone else's process.
    #[pyo3(signature = (query, *, principal=None, policy=None, base_iri=None, timeout=None, reorder=false, limit=None, default_graph=None))]
    #[allow(clippy::too_many_arguments)]
    fn query(
        &self,
        py: Python<'_>,
        query: &str,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
        base_iri: Option<&str>,
        timeout: Option<f64>,
        reorder: bool,
        limit: Option<usize>,
        default_graph: Option<Vec<Bound<'_, PyAny>>>,
    ) -> PyResult<Py<PyAny>> {
        let default_graphs = default_graphs(default_graph)?;
        let core_policy = policy.map_or_else(CorePolicy::permit_all, |p| p.inner);
        let core_principal = principal.map_or_else(CorePrincipal::anonymous, |p| p.inner);

        // Evaluate without the GIL, then build Python objects with it. Solutions borrow the
        // view, so they are drained into owned terms inside the detached section.
        let collected = py.detach(|| -> PyResult<Collected> {
            let statistics = if reorder {
                Some(self.statistics()?)
            } else {
                None
            };
            let options = query_options(base_iri, timeout, statistics, &default_graphs)?;
            let outer = self.engine.read().map_err(|_| poisoned())?;
            let guard = outer.as_ref().ok_or_else(closed)?;
            let session = CoreSession::open(guard.store(), core_principal, core_policy)
                .map_err(|e| PolicyError::new_err(e.to_string()))?;
            let view = guard.view(&session);
            let (results, _) =
                Engine::query_with(&view, query, &options).map_err(|e| map_engine_error(&e))?;
            collect(results, limit)
        })?;

        collected_to_python(py, collected)
    }

    /// The plan a query runs with, as a dict, with each operator's row count and time.
    ///
    /// The query is run to the end and its results discarded, because the counts are taken as
    /// rows pass through the operators. The plan is the evaluator's: a query the store answers
    /// by a faster route — the index join, or `SELECT DISTINCT ?p` from the predicate counts —
    /// is shown as the evaluator would run it, which is the plan to read when it is slow.
    /// The same arguments as `query`, without `limit`.
    #[pyo3(signature = (query, *, principal=None, policy=None, base_iri=None, timeout=None, reorder=false, default_graph=None))]
    #[allow(clippy::too_many_arguments)]
    fn explain(
        &self,
        py: Python<'_>,
        query: &str,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
        base_iri: Option<&str>,
        timeout: Option<f64>,
        reorder: bool,
        default_graph: Option<Vec<Bound<'_, PyAny>>>,
    ) -> PyResult<Py<PyAny>> {
        let default_graphs = default_graphs(default_graph)?;
        let core_policy = policy.map_or_else(CorePolicy::permit_all, |p| p.inner);
        let core_principal = principal.map_or_else(CorePrincipal::anonymous, |p| p.inner);
        let json = py.detach(|| -> PyResult<String> {
            let statistics = if reorder {
                Some(self.statistics()?)
            } else {
                None
            };
            let options =
                query_options(base_iri, timeout, statistics, &default_graphs)?.explaining();
            let outer = self.engine.read().map_err(|_| poisoned())?;
            let guard = outer.as_ref().ok_or_else(closed)?;
            let session = CoreSession::open(guard.store(), core_principal, core_policy)
                .map_err(|e| PolicyError::new_err(e.to_string()))?;
            let view = guard.view(&session);
            let (results, explanation) =
                Engine::query_with(&view, query, &options).map_err(|e| map_engine_error(&e))?;
            drain(results)?;
            let explanation = explanation
                .ok_or_else(|| HolosError::new_err("the engine returned no plan for this query"))?;
            let mut out = Vec::new();
            explanation
                .write_in_json(&mut out)
                .map_err(|e| HolosError::new_err(e.to_string()))?;
            String::from_utf8(out).map_err(|e| HolosError::new_err(e.to_string()))
        })?;
        Ok(py.import("json")?.call_method1("loads", (json,))?.unbind())
    }

    /// Every predicate in the store and how many quads use it, most used first.
    ///
    /// The store's own counts, kept exactly on every write, so this costs nothing however
    /// large the store is. They cover **every graph** and **ignore policy**: they are the
    /// store owner's view. For what a given principal can see, ask
    /// `SELECT DISTINCT ?p WHERE { ?s ?p ?o }` with that principal, which the store also
    /// answers from these counts, confirming each predicate visible before naming it.
    fn predicate_counts(&self) -> PyResult<Vec<(String, u64)>> {
        self.with_engine(|engine| {
            let store = engine.store();
            let mut out = Vec::new();
            for (id, count) in store.predicate_histogram() {
                if let Some(Term::NamedNode(predicate)) =
                    store.decode_term(id).map_err(|e| map_store_error(&e))?
                {
                    out.push((predicate.as_str().to_owned(), count));
                }
            }
            Ok(out)
        })
    }

    /// Applies a SPARQL 1.1 update.
    ///
    /// Returns what changed:
    /// `{"inserted": n, "deleted": n, "graphsCreated": n, "graphsDropped": n}`.
    ///
    /// **All-or-nothing.** If any operation fails the store is left exactly as it was, so
    /// a refused write cannot leave half an update behind. Policy applies to every quad
    /// written, and the WHERE clause is filtered by read policy on the same path as a
    /// SELECT — a principal cannot delete what it cannot see.
    #[pyo3(signature = (update, *, principal=None, policy=None, base_iri=None))]
    fn update(
        &self,
        py: Python<'_>,
        update: &str,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
        base_iri: Option<&str>,
    ) -> PyResult<Py<PyAny>> {
        let core_policy = policy.map_or_else(CorePolicy::permit_all, |p| p.inner);
        let core_principal = principal.map_or_else(CorePrincipal::anonymous, |p| p.inner);
        let update = update.to_owned();
        let base = base_iri.map(ToOwned::to_owned);

        let outcome = py.detach(move || -> PyResult<holos_engine::update::UpdateOutcome> {
            let mut outer = self.engine.write().map_err(|_| poisoned())?;
            let engine = outer.as_mut().ok_or_else(closed)?;
            let mut session = CoreSession::open(engine.store(), core_principal, core_policy)
                .map_err(|e| PolicyError::new_err(e.to_string()))?;
            holos_engine::update::update(engine, &mut session, &update, base.as_deref()).map_err(
                |e| match e {
                    holos_engine::EngineError::AccessDenied => PolicyError::new_err(e.to_string()),
                    other => map_engine_error(&other),
                },
            )
        })?;

        let dict = PyDict::new(py);
        dict.set_item("inserted", outcome.inserted)?;
        dict.set_item("deleted", outcome.deleted)?;
        dict.set_item("graphsCreated", outcome.graphs_created)?;
        dict.set_item("graphsDropped", outcome.graphs_dropped)?;
        Ok(dict.into_any().unbind())
    }

    /// Removes a named graph however large it is, in batches of `batch` quads, and returns
    /// how many quads it removed.
    ///
    /// `update("DROP GRAPH <g>")` removes a graph in one commit, all or nothing. On a
    /// persistent store one commit holds the removal of about 700,000 quads, and a larger
    /// graph raises `CommitLimitError`. This deletes in batches, each its own commit, so the
    /// graph's size does not matter. It is not all or nothing: a failure part-way leaves the
    /// quads not yet removed, and calling it again removes them. Policy applies as to
    /// `update`.
    #[pyo3(signature = (graph, *, batch=200_000, principal=None, policy=None))]
    fn drop_graph(
        &self,
        py: Python<'_>,
        graph: &Bound<'_, PyAny>,
        batch: usize,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<u64> {
        let Term::NamedNode(graph) = graph::resource(graph)? else {
            return Err(PyValueError::new_err("a graph to drop is an IRI"));
        };
        let core_policy = policy.map_or_else(CorePolicy::permit_all, |p| p.inner);
        let core_principal = principal.map_or_else(CorePrincipal::anonymous, |p| p.inner);
        py.detach(move || {
            let mut outer = self.engine.write().map_err(|_| poisoned())?;
            let engine = outer.as_mut().ok_or_else(closed)?;
            let mut session = CoreSession::open(engine.store(), core_principal, core_policy)
                .map_err(|e| PolicyError::new_err(e.to_string()))?;
            holos_engine::update::drop_graph_in_batches(engine, &mut session, &graph, batch)
                .map_err(|e| match e {
                    holos_engine::EngineError::AccessDenied => PolicyError::new_err(e.to_string()),
                    other => map_engine_error(&other),
                })
        })
    }

    /// Materialises entailments into a graph of their own, as `holos entail` does.
    ///
    /// `profile` is `"rdfs"` (the default) or `"owl-rl"`: the OWL 2 RL/RDF rules on top of
    /// RDFS. The conclusions go into `graph`, `https://holos.dev/ns#entailed` unless named,
    /// so they can be told apart from what was asserted and removed again with
    /// `store.update("DROP GRAPH <…>")`. A query sees them by naming the graph.
    ///
    /// Returns `added` (new quads), `rounds`, `graph`, `profile`, `inconsistencyCount` and
    /// `inconsistencies`: under `"owl-rl"`, one dict per contradiction the rules found, with
    /// `rule` (`cax-dw`, `eq-diff1`, ...), `message`, and `terms`, the term objects the rule
    /// matched (the individual and the two classes, the two individuals), the first thousand
    /// of them. The closure is written even when there are some.
    ///
    /// Running it twice adds nothing the second time. A closure larger than `budget` new
    /// triples (ten million by default) raises `HolosError` and writes nothing. Policy
    /// applies to every quad written, so a principal that may not write `graph` gets
    /// `PolicyError`.
    #[pyo3(signature = (*, profile="rdfs", graph=None, budget=None, principal=None, policy=None))]
    fn entail(
        &self,
        py: Python<'_>,
        profile: &str,
        graph: Option<&str>,
        budget: Option<usize>,
        principal: Option<PyPrincipal>,
        policy: Option<PyPolicy>,
    ) -> PyResult<Py<PyAny>> {
        use holos_engine::entailment::{self, Profile};
        let regime = match profile {
            "rdfs" => Profile::Rdfs,
            "owl-rl" => Profile::OwlRl,
            other => {
                return Err(PyValueError::new_err(format!(
                    "unknown profile {other:?}; expected \"rdfs\" or \"owl-rl\""
                )))
            }
        };
        let iri = graph.unwrap_or(entailment::DEFAULT_GRAPH_IRI).to_owned();
        let graph_node = oxrdf::NamedNode::new(&iri)
            .map_err(|e| PyValueError::new_err(format!("graph {iri:?} is not an IRI: {e}")))?;
        let budget = budget.unwrap_or(entailment::DEFAULT_BUDGET);
        let core_policy = policy.map_or_else(CorePolicy::permit_all, |p| p.inner);
        let core_principal = principal.map_or_else(CorePrincipal::anonymous, |p| p.inner);

        let report = py.detach(move || -> PyResult<entailment::Report> {
            let mut outer = self.engine.write().map_err(|_| poisoned())?;
            let engine = outer.as_mut().ok_or_else(closed)?;
            // The graph name has to be a term id, and interning it is the only way to get one;
            // encoding a quad interns its terms without inserting it.
            let graph_id = engine
                .store_mut()
                .encode_quad(
                    oxrdf::Quad::new(
                        graph_node.clone(),
                        oxrdf::NamedNode::new_unchecked(
                            "https://holos.dev/ns#entailmentGraphMarker",
                        ),
                        graph_node,
                        oxrdf::GraphName::DefaultGraph,
                    )
                    .as_ref(),
                )
                .map_err(|e| HolosError::new_err(e.to_string()))?
                .object;
            let mut session = CoreSession::open(engine.store(), core_principal, core_policy)
                .map_err(|e| PolicyError::new_err(e.to_string()))?;
            let report = entailment::materialise_profile(
                engine,
                &mut session,
                Some(graph_id),
                budget,
                regime,
            )
            .map_err(|e| match e {
                holos_engine::EngineError::AccessDenied => PolicyError::new_err(e.to_string()),
                other => map_engine_error(&other),
            })?;
            engine
                .store_mut()
                .flush()
                .map_err(|e| HolosError::new_err(e.to_string()))?;
            Ok(report)
        })?;

        let dict = PyDict::new(py);
        dict.set_item("added", report.added)?;
        dict.set_item("rounds", report.rounds)?;
        dict.set_item("graph", iri)?;
        dict.set_item("profile", profile)?;
        dict.set_item("inconsistencyCount", report.clash_count)?;
        let clashes = PyList::empty(py);
        for clash in &report.clashes {
            let item = PyDict::new(py);
            item.set_item("rule", clash.rule)?;
            item.set_item("message", &clash.message)?;
            // The terms the rule matched, as term objects: what a caller needs to point at the
            // individual and classes involved without parsing the message.
            let terms = PyList::empty(py);
            for term in &clash.terms {
                terms.append(graph::to_object(py, term)?)?;
            }
            item.set_item("terms", terms)?;
            // The triples the rule matched, each with its terms as objects, whether it was
            // asserted (and in which graphs), entailed, or implied by the schema.
            let premises = PyList::empty(py);
            for p in &clash.premises {
                let premise = PyDict::new(py);
                let subject: oxrdf::Term = p.triple.subject.clone().into();
                let predicate: oxrdf::Term = p.triple.predicate.clone().into();
                premise.set_item("subject", graph::to_object(py, &subject)?)?;
                premise.set_item("predicate", graph::to_object(py, &predicate)?)?;
                premise.set_item("object", graph::to_object(py, &p.triple.object)?)?;
                premise.set_item("status", p.status_name())?;
                premise.set_item("graphs", p.graph_names())?;
                premises.append(premise)?;
            }
            item.set_item("premises", premises)?;
            clashes.append(item)?;
        }
        dict.set_item("inconsistencies", clashes)?;
        Ok(dict.into_any().unbind())
    }

    /// Validate against SHACL shapes loaded from a file.
    ///
    /// The shapes are read alongside the data but not kept: nothing of them is in the store
    /// afterwards, so validating twice gives the same answer twice.
    ///
    /// Returns `conforms`, `violations` (how many results, of every severity), `engine`, and
    /// `results`: one dict per result with `focus`, `path`, `value`, `severity`
    /// (`Violation`, `Warning` or `Info`), `component`, `shape` and `message`, each `None`
    /// where the report gives none. IRIs come as themselves, blank nodes as `_:label`, and a
    /// value literal in N-Triples form so that its datatype survives.
    ///
    /// `engine="adapted"` covers considerably more of SHACL; `engine="native"` reads the
    /// live store and is the only one that can revalidate a delta. `adapted` is the default
    /// here and for `holos validate` alike.
    #[pyo3(signature = (shapes, *, engine="adapted"))]
    fn validate(&self, py: Python<'_>, shapes: &str, engine: &str) -> PyResult<Py<PyAny>> {
        let (conforms, count, rows, leftovers) =
            py.detach(|| validate_against(&self.engine, shapes, engine))?;
        for (graph, quads) in leftovers {
            PyErr::warn(
                py,
                &py.get_type::<pyo3::exceptions::PyUserWarning>(),
                &std::ffi::CString::new(format!(
                    "<{graph}> holds {quads} quads that an earlier Store.validate left in this \
                     store; they are not read, and store.update(\"DROP GRAPH <{graph}>\") \
                     removes them"
                ))
                .unwrap_or_default(),
                1,
            )?;
        }
        let dict = PyDict::new(py);
        dict.set_item("conforms", conforms)?;
        dict.set_item("violations", count)?;
        dict.set_item("engine", engine)?;
        let results = PyList::empty(py);
        for row in rows {
            let result = PyDict::new(py);
            result.set_item("focus", row.focus)?;
            result.set_item("path", row.path)?;
            result.set_item("value", row.value)?;
            result.set_item("severity", row.severity)?;
            result.set_item("component", row.component)?;
            result.set_item("shape", row.shape)?;
            result.set_item("message", row.message)?;
            results.append(result)?;
        }
        dict.set_item("results", results)?;
        Ok(dict.into_any().unbind())
    }

    /// Release the store, and with it the exclusive lock on its directory.
    ///
    /// Dropping the last Python reference is not enough on its own — the engine lives
    /// until the garbage collector says otherwise, and until then no other process (and on
    /// Windows, no attempt to delete the directory) can touch it. Closing twice is fine.
    ///
    /// Prefer the context manager, which cannot be forgotten:
    ///
    /// ```python
    /// with Store("./var/db") as store:
    ///     store.query(...)
    /// ```
    fn close(&self) -> PyResult<()> {
        let mut guard = self.engine.write().map_err(|_| poisoned())?;
        if let Some(mut engine) = guard.take() {
            // Flush before dropping: a clean close means the next open replays no
            // write-ahead log.
            engine
                .store_mut()
                .flush()
                .map_err(|e| map_store_error(&e))?;
        }
        Ok(())
    }

    /// Whether [`close`] has been called.
    #[getter]
    fn is_closed(&self) -> PyResult<bool> {
        Ok(self.engine.read().map_err(|_| poisoned())?.is_none())
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    #[pyo3(signature = (*_args))]
    fn __exit__(&self, _args: &Bound<'_, pyo3::types::PyTuple>) -> PyResult<bool> {
        self.close()?;
        // False: never swallow an exception raised inside the block.
        Ok(false)
    }

    fn __repr__(&self) -> PyResult<String> {
        if self.engine.read().map_err(|_| poisoned())?.is_none() {
            return Ok("Store(closed)".to_owned());
        }
        let n = self.with_engine(|e| Ok(e.store().len()))?;
        Ok(match &self.path {
            None => format!("Store(in memory, {n} quads)"),
            Some(p) => format!("Store({p:?}, {n} quads)"),
        })
    }
}

enum Collected {
    Boolean(bool),
    Graph(Vec<String>),
    Solutions(Arc<Vec<String>>, Vec<Vec<Option<Term>>>),
}

/// What `Store.query()` returns: a `bool`, a list of N-Triples lines, or a list of
/// `QuerySolution`s.
fn collected_to_python(py: Python<'_>, collected: Collected) -> PyResult<Py<PyAny>> {
    match collected {
        Collected::Boolean(v) => Ok(v.into_pyobject(py)?.to_owned().into_any().unbind()),
        Collected::Graph(triples) => Ok(PyList::new(py, triples)?.into_any().unbind()),
        Collected::Solutions(names, rows) => {
            let list = PyList::empty(py);
            for values in rows {
                list.append(Py::new(
                    py,
                    PyQuerySolution {
                        names: Arc::clone(&names),
                        values,
                    },
                )?)?;
            }
            Ok(list.into_any().unbind())
        }
    }
}

/// The OWL 2 profile report for RDF files, read as one graph: which of OWL 2 DL, EL, QL and
/// RL it is in, and for each it is not in, which axiom breaks which rule -- what ROBOT's
/// `validate-profile` reports, and what `holos profile` prints.
///
/// `paths` is a path or a list of paths; the format comes from each file's extension
/// (`.ttl`, `.nt`, `.trig`, `.nq`, `.rdf`/`.owl`, `.jsonld`, each also `.gz`). `owl:imports`
/// is not followed: give every file of an imports closure.
///
/// Returns a dict: `profiles` maps `"DL"`, `"EL"`, `"QL"` and `"RL"` to `{"inProfile",
/// "violations"}`, each violation a dict of `rule`, `message` and, where there is one, the
/// `axiom` in the functional-style syntax (or the `triples` it concerns). EL's, QL's and RL's
/// lists hold their own rules' violations; their verdicts also need OWL 2 DL. Then
/// `expressivity` (such as `"ALCHIQ(D)"`), `notes` (RDF read the way the OWL API reads it,
/// which changes no verdict), and the counts `triples`, `axioms`, `logicalAxioms` and
/// `unparsed`.
#[pyfunction]
#[pyo3(signature = (paths, base = None))]
fn owl_profile(
    py: Python<'_>,
    paths: &Bound<'_, PyAny>,
    base: Option<&str>,
) -> PyResult<Py<PyAny>> {
    let triples = files_triples(py, paths, base, "owl_profile")?;
    owl_report(py, triples)
}

/// The triples of RDF files, read as one graph, for the OWL functions.
fn files_triples(
    py: Python<'_>,
    paths: &Bound<'_, PyAny>,
    base: Option<&str>,
    function: &str,
) -> PyResult<Vec<oxrdf::Triple>> {
    let paths: Vec<std::path::PathBuf> = match paths.extract::<std::path::PathBuf>() {
        Ok(one) => vec![one],
        Err(_) => paths.extract().map_err(|_| {
            PyValueError::new_err(format!("{function}() takes a path or a list of paths"))
        })?,
    };
    let base = base.map(str::to_owned);
    py.detach(move || -> PyResult<Vec<oxrdf::Triple>> {
        let mut triples = Vec::new();
        for path in &paths {
            let shown = path.display().to_string();
            let format = format_for_path(&shown)?;
            let reader = holos_engine::source::reader(path)
                .map_err(|e| PyIOError::new_err(format!("{shown}: {e}")))?;
            read_triples(
                oxrdfio::RdfParser::from_format(format),
                base.as_deref(),
                reader,
                &shown,
                &mut triples,
            )?;
        }
        Ok(triples)
    })
}

/// The OWL 2 EL classification of RDF files, read as one graph, as `holos classify` gives
/// it: consequence-based, as ELK classifies.
///
/// Returns a dict: `consistent`; `complete`, whether every subsumption that follows was
/// found (it is when the ontology is in OWL 2 EL), with `incomplete` saying why not and
/// `ignoredAxioms` the axioms left out; `classesComplete`, whether the answers about the
/// classes are complete, which reasons about individuals alone (their data values, keys)
/// leave as they are; `superclasses`, each class's direct named
/// superclasses; `equivalents`, the sets of equivalent classes; `unsatisfiable`; and
/// `types`, each named individual's direct types. When the ontology is inconsistent, the
/// last four are empty.
#[pyfunction]
#[pyo3(signature = (paths, base = None))]
fn owl_classify(
    py: Python<'_>,
    paths: &Bound<'_, PyAny>,
    base: Option<&str>,
) -> PyResult<Py<PyAny>> {
    let triples = files_triples(py, paths, base, "owl_classify")?;
    classification(py, triples)
}

/// [`owl_classify`] for RDF text held in memory.
#[pyfunction]
#[pyo3(signature = (text, format = "turtle", base = None))]
fn owl_classify_text(
    py: Python<'_>,
    text: &str,
    format: &str,
    base: Option<&str>,
) -> PyResult<Py<PyAny>> {
    let format = format_by_name(format)?;
    let mut triples = Vec::new();
    read_triples(
        oxrdfio::RdfParser::from_format(format),
        base,
        text.as_bytes(),
        "the text",
        &mut triples,
    )?;
    classification(py, triples)
}

fn classification(py: Python<'_>, triples: Vec<oxrdf::Triple>) -> PyResult<Py<PyAny>> {
    let (ontology, c) = py.detach(move || {
        let ontology = holos_owl::read(triples);
        let c = holos_owl::classify(&ontology);
        (ontology, c)
    });
    let names =
        |v: &[NamedNode]| -> Vec<String> { v.iter().map(|n| n.as_str().to_owned()).collect() };
    let map = |pairs: &[(NamedNode, Vec<NamedNode>)]| -> PyResult<Bound<'_, PyDict>> {
        let d = PyDict::new(py);
        for (k, v) in pairs {
            d.set_item(k.as_str(), names(v))?;
        }
        Ok(d)
    };
    let dict = PyDict::new(py);
    dict.set_item("consistent", c.consistent)?;
    dict.set_item("complete", c.is_complete())?;
    dict.set_item("incomplete", &c.incomplete)?;
    dict.set_item("classesComplete", c.classes_complete())?;
    let ignored: Vec<String> = c
        .ignored
        .iter()
        .map(|&i| ontology.axioms[i].to_string())
        .collect();
    dict.set_item("ignoredAxioms", ignored)?;
    dict.set_item("superclasses", map(&c.superclasses)?)?;
    let equivalents: Vec<Vec<String>> = c.equivalents.iter().map(|s| names(s)).collect();
    dict.set_item("equivalents", equivalents)?;
    dict.set_item("unsatisfiable", names(&c.unsatisfiable))?;
    dict.set_item("types", map(&c.types)?)?;
    Ok(dict.into_any().unbind())
}

/// [`owl_profile`] for RDF text held in memory. `format` is `"turtle"` (the default),
/// `"ntriples"`, `"trig"`, `"nquads"`, `"rdfxml"`, `"n3"` or `"jsonld"`.
#[pyfunction]
#[pyo3(signature = (text, format = "turtle", base = None))]
fn owl_profile_text(
    py: Python<'_>,
    text: &str,
    format: &str,
    base: Option<&str>,
) -> PyResult<Py<PyAny>> {
    let format = format_by_name(format)?;
    let mut triples = Vec::new();
    read_triples(
        oxrdfio::RdfParser::from_format(format),
        base,
        text.as_bytes(),
        "the text",
        &mut triples,
    )?;
    owl_report(py, triples)
}

fn read_triples(
    mut parser: oxrdfio::RdfParser,
    base: Option<&str>,
    reader: impl std::io::Read,
    source: &str,
    out: &mut Vec<oxrdf::Triple>,
) -> PyResult<()> {
    if let Some(base) = base {
        parser = parser
            .with_base_iri(base)
            .map_err(|e| PyValueError::new_err(format!("base {base:?} is not an IRI: {e}")))?;
    }
    for quad in parser.for_reader(reader) {
        let quad = quad.map_err(|e| SyntaxError::new_err(format!("{source}: {e}")))?;
        out.push(oxrdf::Triple::new(
            quad.subject,
            quad.predicate,
            quad.object,
        ));
    }
    Ok(())
}

fn owl_report(py: Python<'_>, triples: Vec<oxrdf::Triple>) -> PyResult<Py<PyAny>> {
    let (ontology, report) = py.detach(move || {
        let ontology = holos_owl::read(triples);
        let report = holos_owl::check(&ontology);
        (ontology, report)
    });
    let violation = |v: &holos_owl::Violation| -> PyResult<Bound<'_, PyDict>> {
        let item = PyDict::new(py);
        item.set_item("rule", v.rule)?;
        item.set_item("message", &v.message)?;
        if let Some(ix) = v.axiom {
            item.set_item("axiom", ontology.axioms[ix].to_string())?;
        }
        if !v.triples.is_empty() {
            let triples: Vec<String> = v
                .triples
                .iter()
                .map(|&i| format!("{} .", ontology.triples[i]))
                .collect();
            item.set_item("triples", triples)?;
        }
        Ok(item)
    };
    let profiles = PyDict::new(py);
    for p in holos_owl::Profile::ALL {
        let r = report.get(p);
        let entry = PyDict::new(py);
        entry.set_item("inProfile", r.in_profile)?;
        let list = PyList::empty(py);
        for v in &r.violations {
            list.append(violation(v)?)?;
        }
        entry.set_item("violations", list)?;
        profiles.set_item(p.short(), entry)?;
    }
    let notes = PyList::empty(py);
    for n in &report.notes {
        notes.append(violation(n)?)?;
    }
    let dict = PyDict::new(py);
    dict.set_item("profiles", profiles)?;
    dict.set_item("expressivity", &report.expressivity)?;
    dict.set_item("notes", notes)?;
    dict.set_item("triples", ontology.triples.len())?;
    dict.set_item("axioms", ontology.axioms.len())?;
    dict.set_item(
        "logicalAxioms",
        ontology
            .axioms
            .iter()
            .filter(|a| a.axiom.is_logical())
            .count(),
    )?;
    dict.set_item("unparsed", ontology.unparsed.len())?;
    Ok(dict.into_any().unbind())
}

/// Lower and upper bounds on what RDF files, read as one graph of OWL 2 axioms, entail about
/// their individuals, as `holos bounds` gives them: the lower bound from the axioms that are
/// Horn rules, which certainly follows, and the upper bound from every axiom strengthened into
/// rules, outside which nothing follows if the ontology is consistent. What only the upper
/// bound has is undecided; only an OWL 2 DL reasoner can settle it.
///
/// With `query`, a monotone SPARQL `SELECT` or `ASK` (no `OPTIONAL`, `MINUS`, `EXISTS`,
/// aggregates, `LIMIT`, `GRAPH` or `SERVICE`; refused with `QueryRefusedError` otherwise), the
/// query is answered over both bounds.
///
/// Returns a dict: `consistency`, `"consistent"` (the upper bound built a model),
/// `"inconsistent"` (the lower bound derived a contradiction) or `"unknown"`; `exact`,
/// whether nothing is undecided; `upperComplete`; `lower` and `upper`, each with `classes`
/// (individual, class) and `properties` (subject, property, object) pairs and triples,
/// `same` (sets of names of one individual) and `contradiction`; `undecided`, the
/// `classes` and `properties` only the upper bound has; `notes`, what was not modelled.
/// With a query, `query` is `{"certain", "undecided"}`: lists of `QuerySolution`s for a
/// `SELECT`, and for an `ASK`, `certain` is whether it is true and `possible` whether it may
/// be. An inconsistent ontology entails every answer, so its query is not answered and
/// `query` is absent.
#[pyfunction]
#[pyo3(signature = (paths, query = None, base = None))]
fn owl_bounds(
    py: Python<'_>,
    paths: &Bound<'_, PyAny>,
    query: Option<&str>,
    base: Option<&str>,
) -> PyResult<Py<PyAny>> {
    let triples = files_triples(py, paths, base, "owl_bounds")?;
    bounds_report(py, triples, query, base)
}

/// [`owl_bounds`] for RDF text held in memory.
#[pyfunction]
#[pyo3(signature = (text, format = "turtle", query = None, base = None))]
fn owl_bounds_text(
    py: Python<'_>,
    text: &str,
    format: &str,
    query: Option<&str>,
    base: Option<&str>,
) -> PyResult<Py<PyAny>> {
    let format = format_by_name(format)?;
    let mut triples = Vec::new();
    read_triples(
        oxrdfio::RdfParser::from_format(format),
        base,
        text.as_bytes(),
        "the text",
        &mut triples,
    )?;
    bounds_report(py, triples, query, base)
}

fn bounds_report(
    py: Python<'_>,
    triples: Vec<oxrdf::Triple>,
    query: Option<&str>,
    base: Option<&str>,
) -> PyResult<Py<PyAny>> {
    use holos_engine::owl_bounds::{answer, Answers, BoundsQueryError};
    use holos_owl::model::Individual;
    use holos_owl::Consistency;
    let query = query.map(str::to_owned);
    let base = base.map(str::to_owned);
    let (b, answers) = py.detach(move || {
        let ontology = holos_owl::read(triples);
        let b = holos_owl::bounds(&ontology);
        let answers = match &query {
            Some(q) if b.consistency != Consistency::Inconsistent => {
                Some(answer(&ontology, &b, q, base.as_deref()))
            }
            _ => None,
        };
        (b, answers)
    });
    let answers = answers.transpose().map_err(|e| match e {
        BoundsQueryError::Syntax(e) => SyntaxError::new_err(e.to_string()),
        BoundsQueryError::NotMonotone(m) => QueryRefusedError::new_err(m),
        BoundsQueryError::Engine(e) => HolosError::new_err(e.to_string()),
    })?;
    let name = |i: &Individual| match i {
        Individual::Named(n) => n.as_str().to_owned(),
        Individual::Anonymous(b) => format!("_:{}", b.as_str()),
    };
    let classes = |v: &[(Individual, NamedNode)]| -> Vec<(String, String)> {
        v.iter()
            .map(|(i, c)| (name(i), c.as_str().to_owned()))
            .collect()
    };
    let properties = |v: &[(Individual, NamedNode, Individual)]| -> Vec<(String, String, String)> {
        v.iter()
            .map(|(s, p, o)| (name(s), p.as_str().to_owned(), name(o)))
            .collect()
    };
    let model = |m: &holos_owl::bounds::Model| -> PyResult<Bound<'_, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("classes", classes(&m.classes))?;
        d.set_item("properties", properties(&m.properties))?;
        let same: Vec<Vec<String>> = m
            .same
            .iter()
            .map(|s| s.iter().map(name).collect())
            .collect();
        d.set_item("same", same)?;
        d.set_item("contradiction", &m.clash)?;
        d.set_item("facts", m.facts)?;
        Ok(d)
    };
    let dict = PyDict::new(py);
    dict.set_item(
        "consistency",
        match b.consistency {
            Consistency::Consistent => "consistent",
            Consistency::Inconsistent => "inconsistent",
            Consistency::Unknown => "unknown",
        },
    )?;
    dict.set_item("exact", b.exact())?;
    dict.set_item("upperComplete", b.upper_complete)?;
    dict.set_item("lower", model(&b.lower)?)?;
    dict.set_item("upper", model(&b.upper)?)?;
    let undecided = PyDict::new(py);
    undecided.set_item("classes", classes(&b.class_gap()))?;
    undecided.set_item("properties", properties(&b.property_gap()))?;
    dict.set_item("undecided", undecided)?;
    dict.set_item("notes", &b.notes)?;
    match answers {
        Some(Answers::Solutions {
            variables,
            certain,
            possible,
        }) => {
            let names: Arc<Vec<String>> =
                Arc::new(variables.iter().map(|v| v.as_str().to_owned()).collect());
            let q = PyDict::new(py);
            q.set_item(
                "certain",
                collected_to_python(py, Collected::Solutions(Arc::clone(&names), certain))?,
            )?;
            q.set_item(
                "undecided",
                collected_to_python(py, Collected::Solutions(names, possible))?,
            )?;
            dict.set_item("query", q)?;
        }
        Some(Answers::Boolean { certain, possible }) => {
            let q = PyDict::new(py);
            q.set_item("certain", certain)?;
            q.set_item("possible", possible)?;
            dict.set_item("query", q)?;
        }
        None => {}
    }
    Ok(dict.into_any().unbind())
}

/// The algebra of a SPARQL query or update, written in SSE, the S-expression notation Jena
/// introduced: `SELECT ?s WHERE { ?s ?p ?o }` gives `(project (?s) (bgp (triple ?s ?p ?o)))`.
///
/// It shows what a query means once its syntax is gone: what is joined, where a `FILTER`
/// applies, what an `OPTIONAL` is a left join of. `Store.explain()` says how the engine ran
/// it instead. The text is read with the parser every query goes through, so
/// the algebra is the one the engine plans from; `text` is read as a query or, if it is not
/// one, as an update. `base` resolves relative IRIs.
///
/// Raises `SyntaxError` for text that is neither: the query parser's message when the text uses
/// a query form (`SELECT`, `CONSTRUCT`, `DESCRIBE`, `ASK`), the update parser's otherwise.
#[pyfunction]
#[pyo3(signature = (text, *, base=None))]
fn sparql_algebra(py: Python<'_>, text: &str, base: Option<&str>) -> PyResult<String> {
    py.detach(|| holos_engine::algebra::sparql_algebra(text, base))
        .map_err(|e| map_engine_error(&e))
}

/// A SPARQL query result document from another engine -- a remote endpoint's answer -- as the
/// values `Store.query()` returns: a `SELECT`'s rows as `QuerySolution`s, whose terms keep
/// their kind, and an `ASK`'s answer as a `bool`.
///
/// `format` is `"json"` (the default), `"xml"` or `"tsv"`, or a media type such as
/// `"application/sparql-results+json"`. `data` is a `str` or `bytes`. CSV is refused: it
/// drops datatypes and languages and cannot tell an IRI from a literal, so it cannot be read
/// back as RDF terms; ask the endpoint for one of the others.
#[pyfunction]
#[pyo3(signature = (data, format = "json"))]
fn parse_results(py: Python<'_>, data: &Bound<'_, PyAny>, format: &str) -> PyResult<Py<PyAny>> {
    use sparesults::{QueryResultsFormat, QueryResultsParser, SliceQueryResultsParserOutput};
    let bytes: Vec<u8> = match data.extract::<String>() {
        Ok(text) => text.into_bytes(),
        Err(_) => data
            .extract::<Vec<u8>>()
            .map_err(|_| PyValueError::new_err("parse_results() takes a str or bytes"))?,
    };
    let results_format = match format.to_ascii_lowercase().as_str() {
        "json" | "srj" => QueryResultsFormat::Json,
        "xml" | "srx" => QueryResultsFormat::Xml,
        "csv" | "text/csv" => {
            return Err(PyValueError::new_err(
                "CSV results drop datatypes and languages and cannot tell an IRI from a \
                 literal, so they cannot be read back as terms; ask for json, xml or tsv",
            ));
        }
        "tsv" => QueryResultsFormat::Tsv,
        other => QueryResultsFormat::from_media_type(other).ok_or_else(|| {
            PyValueError::new_err(format!(
                "unknown results format {format:?}; expected json, xml, csv, tsv or a media type"
            ))
        })?,
    };
    let collected = py
        .detach(|| -> Result<Collected, String> {
            match QueryResultsParser::from_format(results_format)
                .for_slice(&bytes)
                .map_err(|e| e.to_string())?
            {
                SliceQueryResultsParserOutput::Boolean(value) => Ok(Collected::Boolean(value)),
                SliceQueryResultsParserOutput::Solutions(solutions) => {
                    let names: Arc<Vec<String>> = Arc::new(
                        solutions
                            .variables()
                            .iter()
                            .map(|v| v.as_str().to_owned())
                            .collect(),
                    );
                    let mut rows = Vec::new();
                    for solution in solutions {
                        let solution = solution.map_err(|e| e.to_string())?;
                        rows.push(
                            names
                                .iter()
                                .map(|n| solution.get(n.as_str()).cloned())
                                .collect(),
                        );
                    }
                    Ok(Collected::Solutions(names, rows))
                }
            }
        })
        .map_err(PyValueError::new_err)?;
    collected_to_python(py, collected)
}

// ---------------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------------

#[cfg(feature = "rocksdb")]
fn open_persistent(path: &str) -> PyResult<Engine> {
    let storage = holos_store::RocksStorage::open(Path::new(path))
        .map_err(|e| PyIOError::new_err(format!("opening the store at {path}: {e}")))?;
    Ok(Engine::with_store(holos_store::Store::with_storage(
        storage,
    )))
}

#[cfg(not(feature = "rocksdb"))]
fn open_persistent(_path: &str) -> PyResult<Engine> {
    Err(pyo3::exceptions::PyNotImplementedError::new_err(
        "this wheel was built without persistence; install the default holos wheel, or \
         construct Store() with no path for an in-memory store",
    ))
}

fn py_to_term(value: &Bound<'_, PyAny>) -> PyResult<Term> {
    use oxrdf::Literal;
    if let Ok(b) = value.extract::<bool>() {
        return Ok(Literal::from(b).into());
    }
    if let Ok(i) = value.extract::<i64>() {
        return Ok(Literal::from(i).into());
    }
    if let Ok(f) = value.extract::<f64>() {
        return Ok(Literal::from(f).into());
    }
    let s: String = value
        .extract()
        .map_err(|_| PyValueError::new_err("object must be a str, int, float or bool"))?;
    // A `str` is a plain literal, even one that reads as an IRI; `<...>` or `IRI(...)` makes
    // it an IRI. That is what `add` has always done, and guessing would store `"http://..."`
    // literals as IRIs. But a lookup with one finds nothing and says nothing, so a str that
    // is plainly an IRI gets a warning that names the fix.
    if let Some(inner) = s.strip_prefix('<').and_then(|r| r.strip_suffix('>')) {
        return Ok(parse_named_node(inner)?.into());
    }
    if looks_like_iri(&s) {
        let message = format!(
            "the object {s:?} is a plain literal, as every str object is; pass IRI({s:?}) \
             or \"<{s}>\" for the IRI, or Literal({s:?}) to keep the literal and silence this"
        );
        let message = std::ffi::CString::new(message)
            .unwrap_or_else(|_| c"an object str that reads as an IRI is a plain literal".into());
        PyErr::warn(
            value.py(),
            &value.py().get_type::<pyo3::exceptions::PyUserWarning>(),
            &message,
            2,
        )?;
    }
    Ok(Literal::new_simple_literal(s).into())
}

/// Whether a string is plainly an absolute IRI: a common scheme and no whitespace. Narrow on
/// purpose, since a warning on ordinary text would teach people to ignore it.
fn looks_like_iri(s: &str) -> bool {
    ["http://", "https://", "urn:"]
        .iter()
        .any(|scheme| s.len() > scheme.len() && s.starts_with(scheme))
        && !s.chars().any(char::is_whitespace)
}

fn format_by_name(name: &str) -> PyResult<RdfFormat> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "turtle" | "ttl" => RdfFormat::Turtle,
        "ntriples" | "nt" | "n-triples" => RdfFormat::NTriples,
        "trig" => RdfFormat::TriG,
        "nquads" | "nq" | "n-quads" => RdfFormat::NQuads,
        "rdfxml" | "rdf" | "xml" => RdfFormat::RdfXml,
        "n3" => RdfFormat::N3,
        "jsonld" | "json-ld" => RdfFormat::JsonLd {
            profile: oxrdfio::JsonLdProfileSet::empty(),
        },
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown RDF format {other:?}; expected turtle, ntriples, trig, nquads, \
                 rdfxml, n3 or jsonld"
            )))
        }
    })
}

/// The RDF format a file name implies, seeing through a `.gz` suffix.
fn format_for_path(path: &str) -> PyResult<RdfFormat> {
    holos_engine::source::format_for_path(Path::new(path)).ok_or_else(|| {
        PyValueError::new_err(format!(
            "cannot infer an RDF format from {path}; expected .ttl .nt .trig .nq .rdf .n3 \
             .jsonld, optionally with .gz, or pass format=..."
        ))
    })
}

/// One validation result, as text a caller can show or act on.
#[derive(Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct ResultRow {
    focus: Option<String>,
    path: Option<String>,
    component: Option<String>,
    severity: Option<String>,
    value: Option<String>,
    shape: Option<String>,
    message: Option<String>,
}

/// An IRI as itself, a blank node as `_:label`, a literal in its N-Triples form so that its
/// datatype or language survives.
fn term_text(term: &Term) -> String {
    match term {
        Term::NamedNode(n) => n.as_str().to_owned(),
        Term::BlankNode(b) => format!("_:{}", b.as_str()),
        other => other.to_string(),
    }
}

/// The results of a SHACL validation report, read the same way from either engine's report:
/// every `sh:result` and the properties the specification gives one. A path that is not a
/// single predicate comes back as the blank node that heads it.
fn results_from_report(triples: impl IntoIterator<Item = oxrdf::Triple>) -> Vec<ResultRow> {
    use std::collections::HashMap;
    const SH: &str = "http://www.w3.org/ns/shacl#";
    let result_predicate = format!("{SH}result");
    let mut by_subject: HashMap<NamedOrBlankNode, Vec<(String, Term)>> = HashMap::new();
    let mut results: Vec<NamedOrBlankNode> = Vec::new();
    for triple in triples {
        let predicate = triple.predicate.as_str().to_owned();
        if predicate == result_predicate {
            match &triple.object {
                Term::NamedNode(n) => results.push(n.clone().into()),
                Term::BlankNode(b) => results.push(b.clone().into()),
                _ => {}
            }
        }
        by_subject
            .entry(triple.subject)
            .or_default()
            .push((predicate, triple.object));
    }
    let mut rows: Vec<ResultRow> = results
        .iter()
        .map(|result| {
            let properties = by_subject
                .get(result)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let get = |local: &str| {
                let iri = format!("{SH}{local}");
                properties.iter().find(|(p, _)| *p == iri).map(|(_, o)| o)
            };
            ResultRow {
                focus: get("focusNode").map(term_text),
                path: get("resultPath").map(term_text),
                value: get("value").map(term_text),
                severity: get("resultSeverity").map(|t| {
                    let text = term_text(t);
                    text.strip_prefix(SH)
                        .map_or_else(|| text.clone(), str::to_owned)
                }),
                component: get("sourceConstraintComponent").map(term_text),
                shape: get("sourceShape").map(term_text),
                message: get("resultMessage").map(|t| match t {
                    Term::Literal(l) => l.value().to_owned(),
                    other => term_text(other),
                }),
            }
        })
        .collect();
    rows.sort();
    rows
}

/// Whether the data conforms, how many results, each result, and the shapes graphs an earlier
/// version left in the store (see `Engine::leftover_shapes_graphs`).
type Validated = (bool, usize, Vec<ResultRow>, Vec<(String, usize)>);

fn validate_against(
    engine: &Arc<RwLock<Option<Engine>>>,
    shapes_path: &str,
    which: &str,
) -> PyResult<Validated> {
    use holos_shacl::{CompiledShapes, Options as ShaclOptions};
    use holos_store::GraphFilter;

    if !matches!(which, "adapted" | "vendored" | "native") {
        return Err(PyValueError::new_err(format!(
            "unknown engine {which:?}; expected \"native\" or \"adapted\""
        )));
    }
    let format = format_for_path(shapes_path)?;
    let file = std::fs::File::open(shapes_path)
        .map_err(|e| PyIOError::new_err(format!("opening {shapes_path}: {e}")))?;

    let mut outer = engine.write().map_err(|_| poisoned())?;
    let guard = outer.as_mut().ok_or_else(closed)?;
    let leftovers = guard
        .leftover_shapes_graphs()
        .map_err(|e| map_engine_error(&e))?;

    // The shapes are read from the store, with the data's dictionary, but they are not the
    // store's: they go into a graph that is rolled back when validation ends. They used to
    // go into `urn:holos:python:shapes` and stay, so every call added another copy of every
    // blank-node shape and the counts climbed with the data unchanged.
    let (outcome, _) = guard
        .with_transient_graph(
            std::io::BufReader::new(file),
            format,
            None,
            |store, shapes_graph| -> PyResult<(bool, usize, Vec<ResultRow>)> {
                let options = ShaclOptions {
                    data_graph: GraphFilter::Default,
                    shapes_graph,
                };
                if which == "native" {
                    let shapes = CompiledShapes::compile(store, options)
                        .map_err(|e| HolosError::new_err(e.to_string()))?;
                    let report = shapes
                        .validate(store)
                        .map_err(|e| HolosError::new_err(e.to_string()))?;
                    // Read now: a result can name a shape's blank node, which exists only
                    // until the transient graph is rolled back.
                    let quads = shapes
                        .report_to_quads(store, &report)
                        .map_err(|e| HolosError::new_err(e.to_string()))?;
                    let rows = results_from_report(quads.into_iter().map(oxrdf::Triple::from));
                    Ok((report.conforms, report.results.len(), rows))
                } else {
                    // "vendored" was the earlier spelling of "adapted"; still accepted.
                    let mut run = holos_shacl::engine::EngineRun::prepare(store, options)
                        .map_err(|e| HolosError::new_err(e.to_string()))?;
                    let report = run
                        .validate()
                        .map_err(|e| HolosError::new_err(e.to_string()))?;
                    let graph = run.report_to_oxrdf(&report);
                    let rows = results_from_report(graph.iter().map(oxrdf::TripleRef::into_owned));
                    Ok((run.conforms(&report), report.results.len(), rows))
                }
            },
        )
        .map_err(|e| map_engine_error(&e))?;
    let (conforms, count, rows) = outcome?;
    Ok((conforms, count, rows, leftovers))
}

// ---------------------------------------------------------------------------------
// module
// ---------------------------------------------------------------------------------

/// Whether this build carries persistence.
///
/// A Python extra selects dependencies and cannot toggle compiled code, so this reports
/// what the wheel actually contains rather than what was requested at install time.
#[pyfunction]
fn has_rocksdb() -> bool {
    cfg!(feature = "rocksdb")
}

/// The geometry function IRIs this build registers.
///
/// Mostly `geof:`, plus `holos:transform`, which this engine added when GeoSPARQL 1.0 had no
/// transform function. GeoSPARQL 1.1 has since named it `geof:transform`, also listed.
#[pyfunction]
fn geosparql_functions() -> Vec<String> {
    let mut out: Vec<String> = spargeo_names();
    out.extend(
        holos_engine::geo_ext::function_iris()
            .into_iter()
            .chain(holos_engine::geo_ext::aggregate_iris())
            .map(|n| n.as_str().to_owned()),
    );
    out.sort();
    // Fourteen of `geo_ext`'s entries *replace* one of `spargeo`'s rather than adding to
    // them -- the four set operations, `geof:distance`, `geof:getSRID`, five Egenhofer
    // relations, `geof:isSimple` and the two dimensions -- so concatenating listed each of
    // those twice. The evaluator itself keeps one registration
    // per IRI, so a list that showed duplicates was describing something that does not
    // exist.
    out.dedup();
    out
}

fn spargeo_names() -> Vec<String> {
    spargeo::GEOSPARQL_EXTENSION_FUNCTIONS
        .iter()
        .map(|(iri, _)| iri.as_str().to_owned())
        .collect()
}

/// The module. Public, so that the `semops-system` wheel's one extension can carry it as a
/// submodule.
#[pymodule]
pub fn _holosdb(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    module.add("HolosError", module.py().get_type::<HolosError>())?;
    module.add("SyntaxError", module.py().get_type::<SyntaxError>())?;
    module.add("PolicyError", module.py().get_type::<PolicyError>())?;
    module.add(
        "QueryRefusedError",
        module.py().get_type::<QueryRefusedError>(),
    )?;
    module.add(
        "QueryTimeoutError",
        module.py().get_type::<QueryTimeoutError>(),
    )?;
    module.add(
        "CommitLimitError",
        module.py().get_type::<CommitLimitError>(),
    )?;
    module.add_class::<PyStore>()?;
    module.add_class::<PyPrincipal>()?;
    module.add_class::<PyPolicy>()?;
    module.add_class::<PyQuerySolution>()?;
    module.add_class::<graph::PyIri>()?;
    module.add_class::<graph::PyBlankNode>()?;
    module.add_class::<graph::PyLiteral>()?;
    module.add_class::<graph::PyTripleTerm>()?;
    module.add_class::<graph::PyDefaultGraph>()?;
    module.add(
        "DEFAULT_GRAPH",
        Py::new(module.py(), graph::PyDefaultGraph)?,
    )?;
    module.add_function(wrap_pyfunction!(graph::prefixes, module)?)?;
    module.add_function(wrap_pyfunction!(graph::prefixes_text, module)?)?;
    module.add_function(wrap_pyfunction!(graph::parse, module)?)?;
    module.add_function(wrap_pyfunction!(graph::parse_text, module)?)?;
    module.add_function(wrap_pyfunction!(sparql_algebra, module)?)?;
    module.add_function(wrap_pyfunction!(parse_results, module)?)?;
    module.add_function(wrap_pyfunction!(owl_profile, module)?)?;
    module.add_function(wrap_pyfunction!(owl_profile_text, module)?)?;
    module.add_function(wrap_pyfunction!(owl_classify, module)?)?;
    module.add_function(wrap_pyfunction!(owl_classify_text, module)?)?;
    module.add_function(wrap_pyfunction!(owl_bounds, module)?)?;
    module.add_function(wrap_pyfunction!(owl_bounds_text, module)?)?;
    module.add_function(wrap_pyfunction!(has_rocksdb, module)?)?;
    module.add_function(wrap_pyfunction!(geosparql_functions, module)?)?;
    Ok(())
}
