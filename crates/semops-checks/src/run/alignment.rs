//! TARQL queries against the ontology set they map into: the Ontology Quality Suite's
//! `tarql-prefix-alignment` (`sketch/prefix_alignment.py`), a report of its own rather than a
//! registry check, as the suite has it.
//!
//! Two kinds of drift that reading one file alone cannot show:
//!
//! - **Prefixes** ([`prefix_misalignments`]). Each `PREFIX` a query declares is compared with
//!   the prefixes the ontology files declare. A query that rebinds a prefix the ontology set
//!   uses to another namespace (`namespace_mismatch`) triplifies clean-looking data under the
//!   wrong vocabulary, with no error: a namespace left behind when a module moved, or a typo.
//!   A namespace the ontology set declares under another prefix (`prefix_name_mismatch`) is
//!   harmless to run but easy to misread. A namespace the ontology set never mentions
//!   (`undeclared_namespace`) is expected for an outside vocabulary, and otherwise asks
//!   whether the right ontology was given. `rdf`, `rdfs`, `owl`, `xsd` and `xml` are left out,
//!   and so is the empty prefix, which a published vocabulary often binds to its own namespace
//!   in its own file and no query could use in its place: where such a vocabulary declares a
//!   `vann:preferredNamespacePrefix`, that is the name compared (#184).
//! - **Terms** ([`undeclared_terms`]). The classes (by `rdf:type`) and properties the queries'
//!   CONSTRUCT templates build and the ontology set never declares, from the
//!   [`super::tarql::sketch`] and the conformance checks' declarations, as `CNF-001` and
//!   `CNF-002` find them. A variable in a class or predicate position (`?link a ?class`,
//!   `?s ?p ?o`) is the sketch's placeholder, not a term, and is not reported; nor is a term in
//!   `rdf`, `rdfs`, `owl`, `xsd` or `xml`, such as the `rdf:reifies` RDF 1.2's `s p o ~ r`
//!   writes (#184).
//! - **IRIs in WHERE clauses** ([`undeclared_iris`]), which the suite's tool does not read:
//!   each IRI a query's WHERE clause names, in a triple pattern, a property path, a `VALUES`
//!   table or an expression, that the ontology set does not declare, in a namespace it declares
//!   other terms in. That is `VOC-001`'s rule, applied to the query: declared means the subject
//!   of an `rdf:type`, and a namespace the ontology declares nothing in, an outside vocabulary
//!   such as `tarql:` or `xsd:`, is left alone. A function's name and a literal's datatype are
//!   not terms the query uses, and are not read. Nor are an IRI that is a namespace itself
//!   (`STR(scx:)`, to build IRIs in it), or one in `rdf`, `rdfs`, `owl`, `xsd` or `xml`, such
//!   as the datatype `STRDT(?n, xsd:nonNegativeInteger)` names (#184). A query that does not
//!   parse as SPARQL is listed, as not checked.
//!
//! Imports are not followed: every file to be considered is given, as in the suite.

use super::Error;
use super::tarql::{SKETCH, Source};
use oxrdf::vocab::rdf;
use oxrdf::{NamedOrBlankNode, Term, Triple};
use spargebra::algebra::{
    AggregateExpression, Expression, GraphPattern, OrderExpression, PropertyPathExpression,
};
use spargebra::term::{GroundTerm, NamedNodePattern, TermPattern, TriplePattern};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The prefixes left out of the comparison: the structural vocabularies every query declares.
pub const IGNORED_PREFIXES: [&str; 5] = ["rdf", "rdfs", "owl", "xsd", "xml"];

/// The namespaces [`IGNORED_PREFIXES`] name. Their terms are built in, so nothing declares
/// them and neither the terms report nor the WHERE-clause report reads them.
pub const STANDARD_NAMESPACES: [&str; 5] = [
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
    "http://www.w3.org/2000/01/rdf-schema#",
    "http://www.w3.org/2002/07/owl#",
    "http://www.w3.org/2001/XMLSchema#",
    "http://www.w3.org/XML/1998/namespace",
];

/// Whether `iri` is a term of one of the [`STANDARD_NAMESPACES`].
fn standard(iri: &str) -> bool {
    STANDARD_NAMESPACES.iter().any(|n| iri.starts_with(n))
}

const VANN: &str = "http://purl.org/vocab/vann/";

/// The prefix a vocabulary in the ontology set says it prefers for `namespace`
/// (`vann:preferredNamespacePrefix`, beside a `vann:preferredNamespaceUri` that is
/// `namespace`), if one does.
fn preferred_prefix(ontology: &Ontology, namespace: &str) -> Option<String> {
    let text = |t: &Term| match t {
        Term::NamedNode(n) => Some(n.as_str().to_owned()),
        Term::Literal(l) => Some(l.value().to_owned()),
        _ => None,
    };
    let uri = format!("{VANN}preferredNamespaceUri");
    let prefix = format!("{VANN}preferredNamespacePrefix");
    let owners: Vec<&NamedOrBlankNode> = ontology
        .triples
        .iter()
        .filter(|t| t.predicate.as_str() == uri && text(&t.object).as_deref() == Some(namespace))
        .map(|t| &t.subject)
        .collect();
    ontology
        .triples
        .iter()
        .find(|t| t.predicate.as_str() == prefix && owners.contains(&&t.subject))
        .and_then(|t| text(&t.object))
}

/// The extensions an ontology folder is read for, with `.gz` after any of them: the suite's
/// `*.ttl`, `*.owl`, `*.rdf`, `*.xml`, `*.n3` and `*.nt`.
pub const ONTOLOGY_EXTENSIONS: [&str; 6] = ["ttl", "owl", "rdf", "xml", "n3", "nt"];

/// Keys in the order first given, each with the value it was first given with.
#[derive(Clone, Debug, Default)]
struct Ordered(Vec<(String, Vec<(String, String)>)>);

impl Ordered {
    fn add(&mut self, key: &str, name: &str, file: &str) {
        let at = match self.0.iter().position(|(k, _)| k == key) {
            Some(at) => at,
            None => {
                self.0.push((key.to_owned(), Vec::new()));
                self.0.len() - 1
            }
        };
        let entries = &mut self.0[at].1;
        if !entries.iter().any(|(n, _)| n == name) {
            entries.push((name.to_owned(), file.to_owned()));
        }
    }

    fn get(&self, key: &str) -> Option<&[(String, String)]> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_slice())
    }
}

/// An ontology set: its triples, merged, and the prefixes each file declares, both ways.
#[derive(Clone, Debug, Default)]
pub struct Ontology {
    /// The files read, as given, with `/` separators.
    pub files: Vec<String>,
    pub triples: Vec<Triple>,
    /// Prefix to the namespaces it is bound to, each with the first file that binds it.
    by_prefix: Ordered,
    /// Namespace to the prefixes it is bound to, each with the first file.
    by_namespace: Ordered,
}

impl Ontology {
    /// Reads the files at `paths`: a file as given, a folder for its `*.ttl`, `*.owl`,
    /// `*.rdf`, `*.xml`, `*.n3` and `*.nt` files (gzipped or not), in name order. A file given
    /// twice is read once. `.xml` is read as RDF/XML.
    ///
    /// # Errors
    ///
    /// If a file cannot be read or parsed, its format cannot be told from its name, or a folder
    /// holds no ontology files.
    pub fn read(paths: &[&Path]) -> Result<Self, Error> {
        let mut files: Vec<PathBuf> = Vec::new();
        for path in paths {
            if path.is_dir() {
                let entries = std::fs::read_dir(path)
                    .map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
                let mut found: Vec<PathBuf> = entries
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && is_ontology_file(p))
                    .collect();
                if found.is_empty() {
                    return Err(Error::new(format!(
                        "{}: no ontology files (*.ttl, *.owl, *.rdf, *.xml, *.n3, *.nt) in it",
                        path.display()
                    )));
                }
                found.sort();
                files.extend(found);
            } else {
                files.push(path.to_path_buf());
            }
        }
        let mut ontology = Self::default();
        for file in files {
            let shown = file.display().to_string().replace('\\', "/");
            if ontology.files.contains(&shown) {
                continue;
            }
            let format = format_of(&file)
                .ok_or_else(|| Error::new(format!("{shown}: cannot tell its RDF format")))?;
            let open = || {
                holos_engine::source::reader(&file).map_err(|e| Error::new(format!("{shown}: {e}")))
            };
            let declared = holos_engine::prefixes::declared(format, open()?, None)
                .map_err(|e| Error::new(format!("{shown}: {e}")))?;
            for (prefix, namespace) in &declared {
                ontology.by_prefix.add(prefix, namespace, &shown);
                ontology.by_namespace.add(namespace, prefix, &shown);
            }
            for quad in oxrdfio::RdfParser::from_format(format).for_reader(open()?) {
                let quad = quad.map_err(|e| Error::new(format!("{shown}: {e}")))?;
                ontology.triples.push(Triple::from(quad));
            }
            ontology.files.push(shown);
        }
        Ok(ontology)
    }

    /// The ontology set from documents held in memory, as `(name, text)` pairs, for a caller
    /// with no files (WebAssembly). The format is told from the name as [`Ontology::read`]
    /// tells it, and a name it cannot tell from is read as Turtle. A name given twice is read
    /// once.
    ///
    /// # Errors
    ///
    /// If a document does not parse.
    pub fn from_texts(documents: &[(&str, &str)]) -> Result<Self, Error> {
        let mut ontology = Self::default();
        for (name, text) in documents {
            let shown = name.replace('\\', "/");
            if ontology.files.contains(&shown) {
                continue;
            }
            let format = format_of(Path::new(name)).unwrap_or(oxrdfio::RdfFormat::Turtle);
            let declared = holos_engine::prefixes::declared(format, text.as_bytes(), None)
                .map_err(|e| Error::new(format!("{shown}: {e}")))?;
            for (prefix, namespace) in &declared {
                ontology.by_prefix.add(prefix, namespace, &shown);
                ontology.by_namespace.add(namespace, prefix, &shown);
            }
            for quad in oxrdfio::RdfParser::from_format(format).for_slice(text.as_bytes()) {
                let quad = quad.map_err(|e| Error::new(format!("{shown}: {e}")))?;
                ontology.triples.push(Triple::from(quad));
            }
            ontology.files.push(shown);
        }
        Ok(ontology)
    }
}

/// A file's RDF format from its name: HOLOS's, and `.xml` as RDF/XML, as the suite reads it.
fn format_of(path: &Path) -> Option<oxrdfio::RdfFormat> {
    holos_engine::source::format_for_path(path).or_else(|| {
        let name = path.to_string_lossy().to_ascii_lowercase();
        (name.ends_with(".xml") || name.ends_with(".xml.gz")).then_some(oxrdfio::RdfFormat::RdfXml)
    })
}

fn is_ontology_file(path: &Path) -> bool {
    let name = path.to_string_lossy().to_ascii_lowercase();
    let name = name.strip_suffix(".gz").unwrap_or(&name);
    ONTOLOGY_EXTENSIONS
        .iter()
        .any(|x| name.ends_with(&format!(".{x}")))
}

/// One query prefix out of line with the ontology set.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Misalignment {
    /// The query file, as given.
    pub tarql_file: String,
    pub prefix: String,
    /// The namespace the query binds the prefix to.
    pub tarql_namespace: String,
    /// `namespace_mismatch`, `prefix_name_mismatch` or `undeclared_namespace`.
    pub kind: &'static str,
    pub detail: String,
}

/// A class or a property the templates build that the ontology set never declares.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct UndeclaredTerm {
    /// `class` or `property`.
    pub kind: &'static str,
    pub term: String,
    pub detail: String,
}

/// The suite's two comparisons, as its `check_tarql_ontology_alignment` gives them, and the
/// IRIs the WHERE clauses name.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Report {
    pub prefix_misalignments: Vec<Misalignment>,
    pub undeclared_terms: Vec<UndeclaredTerm>,
    pub undeclared_iris: Vec<UndeclaredIri>,
    /// The queries whose WHERE clauses could not be read. One makes the report not clean:
    /// nothing found in a query not read is not nothing wrong.
    pub unparsed_queries: Vec<Unparsed>,
    pub is_clean: bool,
}

impl Report {
    /// The report as the suite's `format_alignment_report` writes it, then the IRIs the WHERE
    /// clauses name and the queries not read.
    #[must_use]
    pub fn text(&self) -> String {
        if self.is_clean {
            return "No prefix/namespace misalignments or undeclared classes/properties found."
                .to_owned();
        }
        let mut lines = Vec::new();
        if !self.prefix_misalignments.is_empty() {
            lines.push(format!(
                "{} prefix/namespace misalignment(s):",
                self.prefix_misalignments.len()
            ));
            for m in &self.prefix_misalignments {
                lines.push(format!("  [{}] {}: {}", m.kind, m.tarql_file, m.detail));
            }
        }
        let of = |kind: &str| -> Vec<&UndeclaredTerm> {
            self.undeclared_terms
                .iter()
                .filter(|t| t.kind == kind)
                .collect()
        };
        let classes = of("class");
        if !classes.is_empty() {
            lines.push(format!(
                "{} class(es) used in TARQL but not declared in the ontology set:",
                classes.len()
            ));
            lines.extend(
                classes
                    .iter()
                    .map(|t| format!("  [undeclared_class] {}", t.term)),
            );
        }
        let properties = of("property");
        if !properties.is_empty() {
            lines.push(format!(
                "{} propert(y/ies) used in TARQL but not declared in the ontology set:",
                properties.len()
            ));
            lines.extend(
                properties
                    .iter()
                    .map(|t| format!("  [undeclared_property] {}", t.term)),
            );
        }
        if !self.undeclared_iris.is_empty() {
            lines.push(format!(
                "{} IRI(s) named in a WHERE clause but not declared in the ontology set:",
                self.undeclared_iris.len()
            ));
            lines.extend(
                self.undeclared_iris
                    .iter()
                    .map(|i| format!("  [undeclared_iri] {}: <{}>", i.tarql_file, i.iri)),
            );
        }
        if !self.unparsed_queries.is_empty() {
            lines.push(format!(
                "{} quer(y/ies) not read as SPARQL, so their WHERE clauses were not checked:",
                self.unparsed_queries.len()
            ));
            lines.extend(
                self.unparsed_queries
                    .iter()
                    .map(|u| format!("  [unparsed] {}: {}", u.tarql_file, u.error)),
            );
        }
        lines.join("\n")
    }
}

/// A query's PREFIX declarations, in the order it first declares each, with the last
/// namespace it gives it, as the suite's `extract_prefixes` reads the text.
fn query_prefixes(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (prefix, namespace) in super::tarql::prefix_lines(text) {
        match out.iter_mut().find(|(p, _)| *p == prefix) {
            Some(entry) => entry.1 = namespace,
            None => out.push((prefix, namespace)),
        }
    }
    out
}

/// Each query's prefixes against the ontology set's, file by file and declaration by
/// declaration; `ignore` (with [`IGNORED_PREFIXES`] or without) is left out.
#[must_use]
pub fn prefix_misalignments(
    queries: &[Source],
    ontology: &Ontology,
    ignore: &[String],
) -> Vec<Misalignment> {
    let mut out = Vec::new();
    for query in queries {
        for (prefix, namespace) in query_prefixes(&query.text) {
            if ignore.contains(&prefix) {
                continue;
            }
            let misaligned = |kind, detail| Misalignment {
                tarql_file: query.path.clone(),
                prefix: prefix.clone(),
                tarql_namespace: namespace.clone(),
                kind,
                detail,
            };
            // A file's empty prefix is that file's own, not a name the set gives a namespace:
            // a query's ':' is compared by its namespace alone.
            if let Some(bound) = ontology
                .by_prefix
                .get(&prefix)
                .filter(|_| !prefix.is_empty())
            {
                if !bound.iter().any(|(n, _)| *n == namespace) {
                    let known = bound
                        .iter()
                        .map(|(n, file)| format!("<{n}> (in {file})"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    out.push(misaligned(
                        "namespace_mismatch",
                        format!(
                            "'{prefix}:' is <{namespace}> here, but the ontology set binds \
                             '{prefix}:' to: {known}"
                        ),
                    ));
                }
                continue;
            }
            match ontology.by_namespace.get(&namespace) {
                Some(owners) if !owners.is_empty() => {
                    let named: Vec<_> = owners.iter().filter(|(p, _)| !p.is_empty()).collect();
                    if named.is_empty() {
                        // Bound only to files' empty prefixes: the vocabulary's own preferred
                        // prefix is the one to compare, if it says.
                        if let Some(preferred) = preferred_prefix(ontology, &namespace)
                            && preferred != prefix
                        {
                            out.push(misaligned(
                                "prefix_name_mismatch",
                                format!(
                                    "<{namespace}> is abbreviated '{prefix}:' here, but the \
                                     vocabulary prefers '{preferred}:' \
                                     (vann:preferredNamespacePrefix)"
                                ),
                            ));
                        }
                        continue;
                    }
                    let known = named
                        .iter()
                        .map(|(p, file)| format!("'{p}:' (in {file})"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    out.push(misaligned(
                        "prefix_name_mismatch",
                        format!(
                            "<{namespace}> is abbreviated '{prefix}:' here, but the ontology set \
                             uses: {known}"
                        ),
                    ));
                }
                _ => out.push(misaligned(
                    "undeclared_namespace",
                    format!(
                        "'{prefix}:' (<{namespace}>) does not appear, under any prefix, in the \
                         given ontology set"
                    ),
                )),
            }
        }
    }
    out
}

/// The classes and properties the queries' CONSTRUCT templates build that the ontology set
/// never declares, each in IRI order.
///
/// # Errors
///
/// If a template is not Turtle once its variables are entities ([`super::tarql::sketch`]).
pub fn undeclared_terms(
    queries: &[Source],
    ontology: &Ontology,
) -> Result<Vec<UndeclaredTerm>, Error> {
    let sketch = super::tarql::sketch(queries)?;
    let findings = super::conformance::check_as(&ontology.triples, &sketch, SKETCH);
    // A variable in a class or predicate position is the sketch's placeholder for it, which
    // names nothing that could be declared; a standard term is built in.
    let of = |id: &'static str| {
        findings.iter().filter(move |f| {
            f.check_id.as_deref() == Some(id)
                && !f.focus_node.starts_with(super::tarql::SCRATCH)
                && !standard(&f.focus_node)
        })
    };
    let classes = of("CNF-001").map(|f| UndeclaredTerm {
        kind: "class",
        term: f.focus_node.clone(),
        detail: format!(
            "{} is used with rdf:type in the TARQL query sketch but is never declared \
             owl:Class/rdfs:Class in the given ontology set.",
            f.focus_node
        ),
    });
    let properties = of("CNF-002").map(|f| UndeclaredTerm {
        kind: "property",
        term: f.focus_node.clone(),
        detail: format!(
            "{} is used in the TARQL query sketch but is never declared as a property in the \
             given ontology set.",
            f.focus_node
        ),
    });
    Ok(classes.chain(properties).collect())
}

/// Every comparison over `queries` and `ontology`, leaving `ignore` out of the prefixes'.
///
/// # Errors
///
/// As [`undeclared_terms`].
pub fn check(queries: &[Source], ontology: &Ontology, ignore: &[String]) -> Result<Report, Error> {
    let prefix_misalignments = prefix_misalignments(queries, ontology, ignore);
    let undeclared_terms = undeclared_terms(queries, ontology)?;
    let (undeclared_iris, unparsed_queries) = undeclared_iris(queries, ontology);
    Ok(Report {
        is_clean: prefix_misalignments.is_empty()
            && undeclared_terms.is_empty()
            && undeclared_iris.is_empty()
            && unparsed_queries.is_empty(),
        prefix_misalignments,
        undeclared_terms,
        undeclared_iris,
        unparsed_queries,
    })
}

/// [`IGNORED_PREFIXES`] with `more`, as the suite's `--ignore-prefix` adds to them.
#[must_use]
pub fn ignored(more: &[String]) -> Vec<String> {
    IGNORED_PREFIXES
        .iter()
        .map(|p| (*p).to_owned())
        .chain(more.iter().cloned())
        .collect()
}

/// An IRI a query's WHERE clause names that the ontology set does not declare.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct UndeclaredIri {
    /// The query file, as given.
    pub tarql_file: String,
    pub iri: String,
    pub detail: String,
}

/// A query that does not parse as SPARQL, so its WHERE clause was not read.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Unparsed {
    pub tarql_file: String,
    pub error: String,
}

fn push(out: &mut Vec<String>, iri: &str) {
    out.push(iri.to_owned());
}

fn triple_iris(triple: &TriplePattern, out: &mut Vec<String>) {
    term_iris(&triple.subject, out);
    if let NamedNodePattern::NamedNode(n) = &triple.predicate {
        push(out, n.as_str());
    }
    term_iris(&triple.object, out);
}

fn term_iris(term: &TermPattern, out: &mut Vec<String>) {
    match term {
        TermPattern::NamedNode(n) => push(out, n.as_str()),
        TermPattern::Triple(t) => triple_iris(t, out),
        _ => {}
    }
}

fn ground_iris(term: &GroundTerm, out: &mut Vec<String>) {
    match term {
        GroundTerm::NamedNode(n) => push(out, n.as_str()),
        GroundTerm::Triple(t) => {
            push(out, t.subject.as_str());
            push(out, t.predicate.as_str());
            ground_iris(&t.object, out);
        }
        GroundTerm::Literal(_) => {}
    }
}

fn path_iris(path: &PropertyPathExpression, out: &mut Vec<String>) {
    match path {
        PropertyPathExpression::NamedNode(n) => push(out, n.as_str()),
        PropertyPathExpression::Reverse(p)
        | PropertyPathExpression::ZeroOrMore(p)
        | PropertyPathExpression::OneOrMore(p)
        | PropertyPathExpression::ZeroOrOne(p) => path_iris(p, out),
        PropertyPathExpression::Sequence(a, b) | PropertyPathExpression::Alternative(a, b) => {
            path_iris(a, out);
            path_iris(b, out);
        }
        PropertyPathExpression::NegatedPropertySet(set) => {
            for n in set {
                push(out, n.as_str());
            }
        }
    }
}

/// The IRIs an expression names: its constants, not a function's name or a literal's datatype.
fn expression_iris(expression: &Expression, out: &mut Vec<String>) {
    match expression {
        Expression::NamedNode(n) => push(out, n.as_str()),
        Expression::Or(a, b)
        | Expression::And(a, b)
        | Expression::Equal(a, b)
        | Expression::SameTerm(a, b)
        | Expression::Greater(a, b)
        | Expression::GreaterOrEqual(a, b)
        | Expression::Less(a, b)
        | Expression::LessOrEqual(a, b)
        | Expression::Add(a, b)
        | Expression::Subtract(a, b)
        | Expression::Multiply(a, b)
        | Expression::Divide(a, b) => {
            expression_iris(a, out);
            expression_iris(b, out);
        }
        Expression::In(a, list) => {
            expression_iris(a, out);
            for e in list {
                expression_iris(e, out);
            }
        }
        Expression::UnaryPlus(a) | Expression::UnaryMinus(a) | Expression::Not(a) => {
            expression_iris(a, out);
        }
        Expression::Exists(pattern) => pattern_iris(pattern, out),
        Expression::If(a, b, c) => {
            expression_iris(a, out);
            expression_iris(b, out);
            expression_iris(c, out);
        }
        Expression::Coalesce(list) | Expression::FunctionCall(_, list) => {
            for e in list {
                expression_iris(e, out);
            }
        }
        Expression::Literal(_) | Expression::Variable(_) | Expression::Bound(_) => {}
    }
}

/// The IRIs a graph pattern names, in its triple patterns, paths, `VALUES` tables and
/// expressions. A graph's or a service's name is where to look, not a term, and is not read.
fn pattern_iris(pattern: &GraphPattern, out: &mut Vec<String>) {
    match pattern {
        GraphPattern::Bgp { patterns } => {
            for triple in patterns {
                triple_iris(triple, out);
            }
        }
        GraphPattern::Path {
            subject,
            path,
            object,
        } => {
            term_iris(subject, out);
            path_iris(path, out);
            term_iris(object, out);
        }
        GraphPattern::Join { left, right }
        | GraphPattern::Union { left, right }
        | GraphPattern::Minus { left, right } => {
            pattern_iris(left, out);
            pattern_iris(right, out);
        }
        GraphPattern::LeftJoin {
            left,
            right,
            expression,
        } => {
            pattern_iris(left, out);
            pattern_iris(right, out);
            if let Some(e) = expression {
                expression_iris(e, out);
            }
        }
        GraphPattern::Filter { expr, inner } => {
            expression_iris(expr, out);
            pattern_iris(inner, out);
        }
        GraphPattern::Extend {
            inner, expression, ..
        } => {
            pattern_iris(inner, out);
            expression_iris(expression, out);
        }
        GraphPattern::Values { bindings, .. } => {
            for term in bindings.iter().flatten().flatten() {
                ground_iris(term, out);
            }
        }
        GraphPattern::OrderBy { inner, expression } => {
            pattern_iris(inner, out);
            for order in expression {
                match order {
                    OrderExpression::Asc(e) | OrderExpression::Desc(e) => expression_iris(e, out),
                }
            }
        }
        GraphPattern::Group {
            inner, aggregates, ..
        } => {
            pattern_iris(inner, out);
            for (_, aggregate) in aggregates {
                if let AggregateExpression::FunctionCall { expr, .. } = aggregate {
                    expression_iris(expr, out);
                }
            }
        }
        GraphPattern::Graph { inner, .. }
        | GraphPattern::Service { inner, .. }
        | GraphPattern::Project { inner, .. }
        | GraphPattern::Distinct { inner }
        | GraphPattern::Reduced { inner }
        | GraphPattern::Slice { inner, .. } => pattern_iris(inner, out),
        // A lateral join, when spargebra is built with SEP-0006.
        #[allow(unreachable_patterns)]
        _ => {}
    }
}

/// The IRIs `query`'s WHERE clause names, each once, in IRI order; an error for a query that
/// does not parse.
///
/// # Errors
///
/// The parser's message.
pub fn where_iris(query: &Source) -> Result<BTreeSet<String>, String> {
    let base = format!("file:///{}", query.path.trim_start_matches('/'));
    let parser = spargebra::SparqlParser::new();
    let parser = parser.clone().with_base_iri(base).unwrap_or(parser);
    let parsed = parser.parse_query(&query.text).map_err(|e| e.to_string())?;
    let pattern = match &parsed {
        spargebra::Query::Select { pattern, .. }
        | spargebra::Query::Construct { pattern, .. }
        | spargebra::Query::Describe { pattern, .. }
        | spargebra::Query::Ask { pattern, .. } => pattern,
    };
    let mut iris = Vec::new();
    pattern_iris(pattern, &mut iris);
    Ok(iris.into_iter().collect())
}

/// Each IRI the queries' WHERE clauses name that the ontology set does not declare, in a
/// namespace it declares other terms in, as `VOC-001` reads an axiom; and the queries that do
/// not parse, whose WHERE clauses were not read.
#[must_use]
pub fn undeclared_iris(
    queries: &[Source],
    ontology: &Ontology,
) -> (Vec<UndeclaredIri>, Vec<Unparsed>) {
    let declared: BTreeSet<&str> = ontology
        .triples
        .iter()
        .filter(|t| t.predicate.as_ref() == rdf::TYPE && matches!(t.object, Term::NamedNode(_)))
        .filter_map(|t| match &t.subject {
            NamedOrBlankNode::NamedNode(n) => Some(n.as_str()),
            NamedOrBlankNode::BlankNode(_) => None,
        })
        .collect();
    let known: BTreeSet<&str> = declared
        .iter()
        .map(|iri| super::vocabulary::namespace(iri))
        .collect();
    let mut found = Vec::new();
    let mut unparsed = Vec::new();
    for query in queries {
        match where_iris(query) {
            Ok(iris) => {
                for iri in iris {
                    let namespace = super::vocabulary::namespace(&iri);
                    if declared.contains(iri.as_str())
                        || !known.contains(namespace)
                        || namespace == iri
                        || standard(&iri)
                    {
                        continue;
                    }
                    found.push(UndeclaredIri {
                        tarql_file: query.path.clone(),
                        detail: format!(
                            "<{iri}> is named in the WHERE clause, but the ontology set declares no \
                             term with that IRI, though it declares others in <{namespace}>: \
                             likely a typo, or a term from an ontology that was not given."
                        ),
                        iri,
                    });
                }
            }
            Err(error) => unparsed.push(Unparsed {
                tarql_file: query.path.clone(),
                error,
            }),
        }
    }
    (found, unparsed)
}
