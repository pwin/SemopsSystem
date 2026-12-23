//! A checked closure written out twice, members loaded in dependency order so the output is
//! reproducible:
//!
//! - `closure.trig`: each member in a named graph called by its version IRI, as published,
//!   headers and all. This is what `semops check --data`, `entail` and #53 read.
//! - `closure.ttl`: one merged graph with one header, the closure's own. It names the
//!   closure, gives it a version IRI and lists the versions it was built from with
//!   `prov:wasDerivedFrom`. The members' headers, and their `owl:imports` with them, are
//!   dropped (everything they point to is inside); each member's version IRI stays, as a
//!   named individual with its labels. A merged file that kept every header would declare
//!   several ontologies, and the OWL API (so ROBOT and Protégé) takes one of them as the
//!   file's identity.
//!
//! Both use the prefixes the members share, and full IRIs for the rest.

use crate::check::Report;
use crate::paths::display;
use crate::{Error, OWL, PROV, RDFS};
use holos_engine::Engine;
use holos_security::Session;
use oxrdf::{GraphName, NamedNode};
use oxrdfio::RdfFormat;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A materialised closure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closure {
    /// The closure's version IRI, as its header gives it.
    pub iri: String,
    /// The named-graph dataset, `closure.trig`.
    pub trig: PathBuf,
    /// The merged graph, `closure.ttl`.
    pub ttl: PathBuf,
    /// How many triples `closure.ttl` holds.
    pub triples: u64,
    /// The prefixes both files declare, by name.
    pub prefixes: Vec<(String, String)>,
    /// The RDFC-1.0 canonical N-Quads SHA-256 of `closure.ttl`'s graph, which is the same
    /// however its blank nodes are labelled.
    pub canonical: String,
}

/// How to name the closure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Naming {
    /// The closure's series IRI.
    pub iri: String,
    /// Appended to `iri`, after a `/`, to give its version IRI. Without it the version IRI
    /// is `iri`.
    pub version: Option<String>,
    /// Its `rdfs:label`, in English.
    pub label: String,
}

impl Naming {
    /// The defaults for `entry`: `{entry}/closure`, no version, labelled
    /// `Import closure of {entry}`.
    #[must_use]
    pub fn for_entry(entry: &str) -> Self {
        Self {
            iri: format!("{entry}/closure"),
            version: None,
            label: format!("Import closure of {entry}"),
        }
    }
}

fn engine_error(what: &str) -> impl Fn(holos_engine::EngineError) -> Error + '_ {
    move |e| Error(format!("{what}: {e}"))
}

/// Loads `path` into `engine`, into the named graph `graph` or else the default graph.
fn load(engine: &mut Engine, path: &Path, graph: Option<&str>) -> Result<(), Error> {
    let shown = display(path);
    let (format, reader) =
        holos_engine::source::open(path).map_err(|e| Error(format!("{shown}: {e}")))?;
    match graph {
        None => engine.bulk_load(reader, format, None),
        Some(iri) => {
            let name = NamedNode::new(iri).map_err(|e| Error(format!("<{iri}>: {e}")))?;
            engine.bulk_load_into_graph(reader, format, None, &GraphName::NamedNode(name))
        }
    }
    .map(|_| ())
    .map_err(engine_error(&shown))
}

fn update(engine: &mut Engine, sparql: &str) -> Result<(), Error> {
    let mut session = Session::unrestricted(engine.store())
        .map_err(|e| Error(format!("opening a session: {e}")))?;
    holos_engine::update::update(engine, &mut session, sparql, None)
        .map(|_| ())
        .map_err(engine_error("rewriting the closure's header"))
}

fn dump(
    engine: &Engine,
    path: &Path,
    format: RdfFormat,
    prefixes: &[(String, String)],
) -> Result<u64, Error> {
    let session = Session::unrestricted(engine.store())
        .map_err(|e| Error(format!("opening a session: {e}")))?;
    let view = engine.view(&session);
    holos_engine::dump::to_file_prefixed(&view, path, Some(format), prefixes)
        .map_err(engine_error(&format!("writing {}", display(path))))
}

/// The RDFC-1.0 canonical N-Quads SHA-256 of everything `engine` holds.
pub(crate) fn canonical_hash(engine: &Engine) -> Result<String, Error> {
    let session = Session::unrestricted(engine.store())
        .map_err(|e| Error(format!("opening a session: {e}")))?;
    let view = engine.view(&session);
    let nquads = holos_engine::dump::canonical(&view, holos_engine::canonical::Hash::Sha256)
        .map_err(engine_error("canonicalising the closure"))?;
    Ok(holos_engine::canonical::digest(
        &nquads,
        holos_engine::canonical::Hash::Sha256,
    ))
}

/// The RDFC-1.0 canonical N-Quads SHA-256 of the RDF in `path`.
///
/// # Errors
///
/// A file that will not open or parse, or holds an RDF 1.2 triple term.
pub fn canonical_hash_of(path: &Path) -> Result<String, Error> {
    let mut engine = Engine::new();
    load(&mut engine, path, None)?;
    canonical_hash(&engine)
}

/// The prefixes a merged file can use: those the members declare, where every member that
/// declares a name binds it to the same namespace and no namespace goes by two names. The
/// empty prefix, which each module binds to its own namespace, is never shared, so a merged
/// file never invents or renames a prefix. Sorted by name.
///
/// # Errors
///
/// A member that will not open or parse.
pub fn shared_prefixes<'a>(
    files: impl IntoIterator<Item = &'a Path>,
) -> Result<Vec<(String, String)>, Error> {
    let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut spaces: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in files {
        let shown = display(file);
        let (format, reader) =
            holos_engine::source::open(file).map_err(|e| Error(format!("{shown}: {e}")))?;
        let declared = holos_engine::prefixes::declared(format, reader, None)
            .map_err(|e| Error(format!("{shown}: {e}")))?;
        for (name, ns) in declared {
            if name.is_empty() {
                continue;
            }
            let bound = names.entry(name.clone()).or_default();
            if !bound.contains(&ns) {
                bound.push(ns.clone());
            }
            let called = spaces.entry(ns).or_default();
            if !called.contains(&name) {
                called.push(name);
            }
        }
    }
    Ok(names
        .into_iter()
        .filter_map(|(name, ns)| match ns.as_slice() {
            [one] if spaces[one].len() == 1 => Some((name, one.clone())),
            _ => None,
        })
        .collect())
}

/// A SPARQL string literal's body.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// Writes the closure `report` describes into `out_dir`, as `closure.trig` and
/// `closure.ttl`.
///
/// # Errors
///
/// A closure that failed the check, a member that will not load, or an output that cannot
/// be written.
pub fn materialise(report: &Report, out_dir: &Path, naming: &Naming) -> Result<Closure, Error> {
    let (Some(order), true) = (&report.load_order, report.valid) else {
        return Err(Error(
            "refusing to materialise a closure that failed the check".to_owned(),
        ));
    };
    std::fs::create_dir_all(out_dir)
        .map_err(|e| Error(format!("creating {}: {e}", display(out_dir))))?;
    let files: Vec<&Path> = order
        .iter()
        .map(|iri| {
            report
                .paths
                .get(iri)
                .map(PathBuf::as_path)
                .ok_or_else(|| Error(format!("{iri} is in the load order but has no file")))
        })
        .collect::<Result<_, _>>()?;
    let mut prefixes = shared_prefixes(files.iter().copied())?;

    let mut named = Engine::new();
    for (iri, file) in order.iter().zip(&files) {
        load(&mut named, file, Some(iri))?;
    }
    let trig = out_dir.join("closure.trig");
    dump(&named, &trig, RdfFormat::TriG, &prefixes)?;

    let mut merged = Engine::new();
    for file in &files {
        load(&mut merged, file, None)?;
    }
    update(
        &mut merged,
        &format!(
            "INSERT {{ ?v a <{OWL}NamedIndividual> . ?v ?p ?label }}
             WHERE {{ ?o a <{OWL}Ontology> ; <{OWL}versionIRI> ?v .
                      OPTIONAL {{ ?o ?p ?label .
                        FILTER(?p IN (<{RDFS}label>, <http://www.w3.org/2004/02/skos/core#prefLabel>)) }} }}"
        ),
    )?;
    update(
        &mut merged,
        &format!("DELETE WHERE {{ ?o a <{OWL}Ontology> ; ?p ?v }}"),
    )?;
    let members: Vec<String> = order.iter().map(|i| format!("<{i}>")).collect();
    let version_iri = match &naming.version {
        Some(v) => format!("{}/{v}", naming.iri),
        None => naming.iri.clone(),
    };
    update(
        &mut merged,
        &format!(
            "PREFIX owl: <{OWL}>
             PREFIX rdfs: <{RDFS}>
             PREFIX prov: <{PROV}>
             INSERT DATA {{
               prov:wasDerivedFrom a owl:AnnotationProperty .
               <{}> a owl:Ontology ;
                   owl:versionIRI <{version_iri}> ;
                   rdfs:label \"{}\"@en ;
                   prov:wasDerivedFrom {} .
             }}",
            naming.iri,
            escape(&naming.label),
            members.join(" , ")
        ),
    )?;
    if !prefixes
        .iter()
        .any(|(name, ns)| name == "prov" || ns == PROV)
    {
        prefixes.push(("prov".to_owned(), PROV.to_owned()));
        prefixes.sort();
    }
    let ttl = out_dir.join("closure.ttl");
    let triples = dump(&merged, &ttl, RdfFormat::Turtle, &prefixes)?;
    let canonical = canonical_hash(&merged)?;
    Ok(Closure {
        iri: version_iri,
        trig,
        ttl,
        triples,
        prefixes,
        canonical,
    })
}
