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
//!   whether the right ontology was given. `rdf`, `rdfs`, `owl`, `xsd` and `xml` are left out.
//! - **Terms** ([`undeclared_terms`]). The classes (by `rdf:type`) and properties the queries'
//!   CONSTRUCT templates build and the ontology set never declares, from the
//!   [`super::tarql::sketch`] and the conformance checks' declarations, as `CNF-001` and
//!   `CNF-002` find them.
//!
//! Imports are not followed: every file to be considered is given, as in the suite.

use super::Error;
use super::tarql::{SKETCH, Source};
use oxrdf::Triple;
use std::path::{Path, PathBuf};

/// The prefixes left out of the comparison: the structural vocabularies every query declares.
pub const IGNORED_PREFIXES: [&str; 5] = ["rdf", "rdfs", "owl", "xsd", "xml"];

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

/// Both comparisons, as the suite's `check_tarql_ontology_alignment` gives them.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Report {
    pub prefix_misalignments: Vec<Misalignment>,
    pub undeclared_terms: Vec<UndeclaredTerm>,
    pub is_clean: bool,
}

impl Report {
    /// The report as the suite's `format_alignment_report` writes it.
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
            if let Some(bound) = ontology.by_prefix.get(&prefix) {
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
                    let known = owners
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
    let of = |id: &'static str| {
        findings
            .iter()
            .filter(move |f| f.check_id.as_deref() == Some(id))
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

/// Both comparisons over `queries` and `ontology`, leaving out `ignore`.
///
/// # Errors
///
/// As [`undeclared_terms`].
pub fn check(queries: &[Source], ontology: &Ontology, ignore: &[String]) -> Result<Report, Error> {
    let prefix_misalignments = prefix_misalignments(queries, ontology, ignore);
    let undeclared_terms = undeclared_terms(queries, ontology)?;
    Ok(Report {
        is_clean: prefix_misalignments.is_empty() && undeclared_terms.is_empty(),
        prefix_misalignments,
        undeclared_terms,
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
