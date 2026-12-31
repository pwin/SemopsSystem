//! Runs the registry's checks natively: the portable queries on HOLOS, the shapes on the
//! SHACL engine, or both.
//!
//! The Python suite's `run_registry_suite_on_graph`. Each check has two formulations, a SHACL
//! shape and a portable SPARQL `CONSTRUCT` query, and [`Engine`] picks which run:
//!
//! - [`Engine::Sparql`], which the suite's walkthrough recommends for CI: every
//!   `sparql/**/*.rq` query but the subject-specific ones, on HOLOS's engine.
//! - [`Engine::Shacl`]: the shapes, compiled and run by the SHACL engine.
//! - [`Engine::Both`], the suite's default: both, so a check that fires from one formulation
//!   and not the other shows up as a finding with one source rather than two.
//!
//! Every shape has a portable twin, so [`Engine::Sparql`] and [`Engine::Both`] find the same
//! things and differ only in which formulation's message a finding keeps (the shape's, when
//! both report it). Not every query has a shape, so [`Engine::Shacl`] alone finds less: 54
//! findings against 64 on the suite's `domain.ttl`, as the suite's own run does. Two checks
//! are native code and run under every engine: the literal check (`DAT-001` over every
//! literal), which covers what neither formulation can see, and `VOC-001`, which has no
//! formulation at all (see [`vocabulary`]). The TARQL checks read query files rather than the
//! graph, and run when they are given ([`tarql`]). [`coverage`] says which of the registry's
//! checks run, and how. The findings are merged and ordered as the suite merges and orders them
//! (`checks/merge.py`), and `tests/parity.rs` holds each engine to the suite's own output.
//!
//! One difference is deliberate. The suite parses with rdflib, which rewrites some literals
//! as it parses (`"yesplz"^^xsd:boolean` becomes `"false"`), so a finding about such a
//! literal quotes the rewrite, or is lost. Here the graph is read as written, and the finding
//! quotes what the author wrote.

pub mod alignment;
pub mod conformance;
pub mod dl;
mod literal;
mod merge;
pub mod origins;
pub mod profile;
pub mod reasoning;
mod severity;
mod shacl;
pub mod tarql;
pub mod vocabulary;

pub use merge::Finding;
pub use origins::{Origins, attribute, load_with_origins};
pub use severity::{Change, IMPLICIT_STAGE, LEVELS, OFF, Policy, Severities};
pub use shacl::shapes_graph;

use holos_engine::{Engine as Holos, QueryOptions};
use holos_security::Session;
use oxrdf::{BlankNode, Graph, GraphName, Quad, Term, Triple};
use spareval::QueryResults;
use std::collections::HashMap;
use std::fmt;
use std::path::Path;

/// Why a run could not start. A query that fails during a run does not stop it: see
/// [`QueryOutcome`].
#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl Error {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// What `semops check --inference` adds to the graph before the checks run (#57).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Inference {
    /// The asserted triples only, as the Ontology Quality Suite's ordinary run reads them.
    #[default]
    None,
    /// With the RDFS closure beside them.
    Rdfs,
    /// With the OWL 2 RL closure, which includes RDFS's.
    OwlRl,
}

impl Inference {
    /// The name as `--inference` takes it: `none`, `rdfs` or `owl-rl`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "none" => Some(Self::None),
            "rdfs" => Some(Self::Rdfs),
            "owl-rl" => Some(Self::OwlRl),
            _ => None,
        }
    }
}

/// What `inference` entails from `triples` that they do not already say. The checks then
/// read the two together, so a query over the asserted graph (`REA-001`'s "post-closure"
/// disjointness, a domain's inferred type) sees what the closure adds.
///
/// # Errors
///
/// When the closure cannot be computed: more than the entailment budget of new triples, or a
/// graph the store will not take.
pub fn infer(triples: &[Triple], inference: Inference) -> Result<Vec<Triple>, Error> {
    let profile = match inference {
        Inference::None => return Ok(Vec::new()),
        Inference::Rdfs => holos_engine::entailment::Profile::Rdfs,
        Inference::OwlRl => holos_engine::entailment::Profile::OwlRl,
    };
    let mut store = holos_store::Store::new();
    for t in triples {
        let quad = Quad::new(
            t.subject.clone(),
            t.predicate.clone(),
            t.object.clone(),
            GraphName::DefaultGraph,
        );
        store
            .insert(quad.as_ref())
            .map_err(|e| Error(format!("loading the graph for its closure: {e}")))?;
    }
    let mut engine = Holos::with_store(store);
    let mut session = Session::unrestricted(engine.store())
        .map_err(|e| Error(format!("opening a session: {e}")))?;
    holos_engine::entailment::materialise_profile(
        &mut engine,
        &mut session,
        None,
        holos_engine::entailment::DEFAULT_BUDGET,
        profile,
    )
    .map_err(|e| Error(format!("the closure: {e}")))?;
    let view = engine.view(&session);
    let (_, bytes) = holos_engine::dump::write(&view, oxrdfio::RdfFormat::NTriples, Vec::new())
        .map_err(|e| Error(format!("reading the closure: {e}")))?;
    let asserted: std::collections::HashSet<&Triple> = triples.iter().collect();
    let mut entailed = Vec::new();
    for quad in oxrdfio::RdfParser::from_format(oxrdfio::RdfFormat::NTriples).for_slice(&bytes) {
        let t = Triple::from(quad.map_err(|e| Error(format!("reading the closure: {e}")))?);
        if !asserted.contains(&t) {
            entailed.push(t);
        }
    }
    Ok(entailed)
}

/// Which formulation of the checks runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    /// The portable SPARQL queries, on HOLOS.
    Sparql,
    /// The SHACL shapes, on the SHACL engine.
    Shacl,
    /// Both, merged: the suite's default.
    #[default]
    Both,
}

/// How one check query went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryOutcome {
    /// The check id the query reports, from its file name.
    pub id: String,
    pub path: String,
    /// The engine's message, if the query did not run.
    pub error: Option<String>,
    /// Triples the query constructed.
    pub triples: usize,
}

/// A finished run.
#[derive(Clone, Debug)]
pub struct Run {
    /// The findings, merged and ordered: by severity, then category, then check id, then
    /// focus node.
    pub findings: Vec<Finding>,
    /// One per query run, in the order they ran; empty under [`Engine::Shacl`].
    pub queries: Vec<QueryOutcome>,
}

impl Run {
    /// Adds another run's findings and queries to this one's: the TARQL checks' to the
    /// graph's (see [`tarql::check`]). The findings are merged and ordered again.
    pub fn extend(&mut self, other: Self) {
        self.findings = merge::unify(vec![std::mem::take(&mut self.findings), other.findings]);
        self.queries.extend(other.queries);
    }

    /// Whether every query ran. A query that errors finds nothing, which looks exactly like
    /// a clean graph, so a caller gating a build should check this too.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.queries.iter().all(|q| q.error.is_none())
    }
}

/// `triples` with every blank node replaced by a fresh one, consistently: what a parser does
/// per document, so two documents' `_:b0` stay two nodes once their triples share a graph.
pub(crate) fn relabel(triples: Vec<Triple>) -> Vec<Triple> {
    let mut fresh: HashMap<BlankNode, BlankNode> = HashMap::new();
    let mut node = |b: BlankNode| fresh.entry(b).or_default().clone();
    triples
        .into_iter()
        .map(|t| {
            let subject = match t.subject {
                oxrdf::NamedOrBlankNode::BlankNode(b) => node(b).into(),
                named => named,
            };
            let object = match t.object {
                Term::BlankNode(b) => node(b).into(),
                other => other,
            };
            Triple::new(subject, t.predicate, object)
        })
        .collect()
}

/// Reads RDF files into one graph, the format from each file's extension (`.gz` too). Each
/// file's blank nodes are its own.
///
/// # Errors
///
/// If a file cannot be read or parsed, or its format cannot be told from its name.
pub fn load(paths: &[&Path]) -> Result<Vec<Triple>, Error> {
    let mut triples = Vec::new();
    for path in paths {
        let (format, reader) = holos_engine::source::open(path)
            .map_err(|e| Error(format!("{}: {e}", path.display())))?;
        let base = format!("file:///{}", path.display()).replace('\\', "/");
        let mut parser = oxrdfio::RdfParser::from_format(format);
        if let Ok(with_base) = parser.clone().with_base_iri(&base) {
            parser = with_base;
        }
        let mut document = Vec::new();
        for quad in parser.for_reader(reader) {
            let quad = quad.map_err(|e| Error(format!("{}: {e}", path.display())))?;
            document.push(Triple::from(quad));
        }
        triples.extend(relabel(document));
    }
    Ok(triples)
}

/// Runs the checks over `triples` with [`Engine::Both`], against the embedded registry.
///
/// # Errors
///
/// If the graph cannot be put in a store, or the shapes do not compile. Queries that fail
/// are reported in [`Run::queries`], not as an error.
pub fn check(triples: &[Triple]) -> Result<Run, Error> {
    check_with(
        triples,
        crate::Registry::builtin(),
        &crate::queries(),
        Engine::Both,
    )
}

/// [`check`], with a given registry, query set and engine.
///
/// # Errors
///
/// As [`check`].
pub fn check_with(
    triples: &[Triple],
    registry: &crate::Registry,
    queries: &[crate::Query],
    engine: Engine,
) -> Result<Run, Error> {
    let shapes = crate::builtin_shapes();
    let arms = Arms {
        registry,
        queries,
        shapes: &shapes,
    };
    run_arms(triples, None, &arms, engine, &Selection::all())
}

/// Which checks a run makes: every one, or only those named.
///
/// A check left out is not run at all, not run and its findings dropped: the portable
/// queries are not evaluated, and a native check (the closure, the OWL 2 reasoning, the
/// profiles, the literal and vocabulary checks, the conformance checks) runs only when one
/// of its ids is chosen. So a caller that runs the checks in stages, as the Ontology Quality
/// Suite does, pays for each once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection(Option<std::collections::BTreeSet<String>>);

impl Selection {
    /// Every check.
    #[must_use]
    pub fn all() -> Self {
        Self(None)
    }

    /// Only the checks `ids` names.
    ///
    /// # Errors
    ///
    /// If an id is not a check in `registry`, so a typo is not a check quietly not run.
    pub fn only<S: AsRef<str>>(ids: &[S], registry: &crate::Registry) -> Result<Self, Error> {
        let mut chosen = std::collections::BTreeSet::new();
        for id in ids {
            let id = id.as_ref();
            if registry.get(id).is_none() {
                return Err(Error(format!("{id} is not a check in the registry")));
            }
            chosen.insert(id.to_owned());
        }
        Ok(Self(Some(chosen)))
    }

    /// Whether the check `id` runs.
    #[must_use]
    pub fn includes(&self, id: &str) -> bool {
        self.0.as_ref().is_none_or(|chosen| chosen.contains(id))
    }

    /// Whether any of `ids` runs.
    #[must_use]
    pub fn any(&self, ids: &[&str]) -> bool {
        ids.iter().any(|id| self.includes(id))
    }

    /// Whether this is every check.
    #[must_use]
    pub fn is_all(&self) -> bool {
        self.0.is_none()
    }
}

/// [`check_with`] or [`check_with_data`] (when `data` is given), running only the checks
/// `selection` chooses.
///
/// # Errors
///
/// As [`check`].
pub fn check_selected(
    triples: &[Triple],
    data: Option<&[Triple]>,
    checks: &crate::Checks,
    engine: Engine,
    selection: &Selection,
) -> Result<Run, Error> {
    let arms = Arms {
        registry: &checks.registry,
        queries: &checks.queries,
        shapes: &checks.shapes,
    };
    match data {
        None => run_arms(triples, None, &arms, engine, selection),
        Some(data) => {
            let both: Vec<Triple> = triples.iter().chain(data).cloned().collect();
            run_arms(&both, Some((triples, data)), &arms, engine, selection)
        }
    }
}

/// What the arms run: a registry, its queries and its shapes.
struct Arms<'a> {
    registry: &'a crate::Registry,
    queries: &'a [crate::Query],
    shapes: &'a [crate::ShapesFile],
}

/// [`check_with`] over an ontology and data given apart: every check over the two together,
/// as when they are one graph, and `CNF-001` to `CNF-005`, which compare the data with the
/// ontology's declarations and need to tell the two apart (see [`conformance`]).
///
/// # Errors
///
/// As [`check`].
pub fn check_with_data(
    ontology: &[Triple],
    data: &[Triple],
    registry: &crate::Registry,
    queries: &[crate::Query],
    engine: Engine,
) -> Result<Run, Error> {
    let both: Vec<Triple> = ontology.iter().chain(data).cloned().collect();
    let shapes = crate::builtin_shapes();
    let arms = Arms {
        registry,
        queries,
        shapes: &shapes,
    };
    run_arms(
        &both,
        Some((ontology, data)),
        &arms,
        engine,
        &Selection::all(),
    )
}

fn run_arms(
    triples: &[Triple],
    apart: Option<(&[Triple], &[Triple])>,
    arms: &Arms<'_>,
    engine: Engine,
    selection: &Selection,
) -> Result<Run, Error> {
    let (registry, queries) = (arms.registry, arms.queries);
    // A native check runs when it is chosen and the registry has it: a project's own registry
    // without REA-005 cannot report it, so the closure is not computed for it.
    let wanted = |id: &str| selection.includes(id) && registry.get(id).is_some();
    let any_wanted = |ids: &[&str]| ids.iter().any(|id| wanted(id));
    let shacl = if engine == Engine::Sparql {
        Vec::new()
    } else {
        shacl::check_with_shapes(triples, registry, arms.shapes)?
    };
    let (sparql, mut outcomes) = if engine == Engine::Shacl {
        (Vec::new(), Vec::new())
    } else if selection.is_all() {
        portable(triples, registry, queries)?
    } else {
        let chosen: Vec<crate::Query> = queries
            .iter()
            .filter(|q| selection.includes(&q.id))
            .cloned()
            .collect();
        portable(triples, registry, &chosen)?
    };
    let literals = if wanted("DAT-001") {
        merge::extract(&literal::check(triples), registry, literal::SOURCE)
    } else {
        Vec::new()
    };
    let vocabulary = if wanted("VOC-001") {
        merge::extract(&vocabulary::check(triples), registry, vocabulary::SOURCE)
    } else {
        Vec::new()
    };
    // A closure that cannot be computed leaves REA-005 and REA-006 unrun, which is reported
    // as a query that failed is: nothing found must not read as nothing wrong.
    let reasoning = if !any_wanted(&reasoning::IDS) {
        Vec::new()
    } else {
        match reasoning::check(triples) {
            Ok(results) => merge::extract(&results, registry, reasoning::SOURCE),
            Err(error) => {
                for id in reasoning::IDS {
                    outcomes.push(QueryOutcome {
                        id: id.to_owned(),
                        path: format!("native:{}", reasoning::SOURCE),
                        error: Some(error.clone()),
                        triples: 0,
                    });
                }
                Vec::new()
            }
        }
    };
    let profiles = if any_wanted(&profile::IDS) {
        merge::extract(&profile::check(triples), registry, profile::SOURCE)
    } else {
        Vec::new()
    };
    let dl = if any_wanted(&dl::IDS) {
        merge::extract(&dl::check(triples), registry, dl::SOURCE)
    } else {
        Vec::new()
    };
    let conformance = match apart {
        Some((o, d)) if any_wanted(&conformance::IDS) => conformance::check(o, d),
        _ => Vec::new(),
    };
    let mut findings = merge::unify(vec![
        shacl,
        sparql,
        literals,
        vocabulary,
        reasoning,
        profiles,
        dl,
        conformance,
    ]);
    // The shapes run as one graph, so a shape's findings for a check left out are dropped
    // here; and a native check that reports more than one id reports only those chosen.
    if !selection.is_all() {
        findings.retain(|f| {
            f.check_id
                .as_deref()
                .is_some_and(|id| selection.includes(id))
        });
        outcomes.retain(|o| selection.includes(&o.id));
    }
    Ok(Run {
        findings,
        queries: outcomes,
    })
}

/// The checks that are native code, with the source their findings carry. They run under
/// every [`Engine`].
pub const NATIVE: [(&str, &str); 10] = [
    ("DAT-001", literal::SOURCE),
    ("REA-005", reasoning::SOURCE),
    ("REA-006", reasoning::SOURCE),
    ("REA-010", profile::SOURCE),
    ("REA-011", profile::SOURCE),
    ("REA-012", profile::SOURCE),
    ("REA-020", dl::SOURCE),
    ("REA-021", dl::SOURCE),
    ("REA-022", dl::SOURCE),
    ("VOC-001", vocabulary::SOURCE),
];

/// What a run was given beside the graph, which decides whether the checks that need it
/// run: data apart from the ontology (`semops check --data`), and TARQL query files
/// (`semops check --queries`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Given {
    pub data: bool,
    pub queries: bool,
}

/// How one of the registry's checks runs here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coverage {
    pub id: String,
    /// A portable query, which runs under [`Engine::Sparql`] and [`Engine::Both`].
    pub sparql: bool,
    /// A shape, which runs under [`Engine::Shacl`] and [`Engine::Both`].
    pub shacl: bool,
    /// Native code, which runs under every engine: the source its findings carry.
    pub native: Option<&'static str>,
    /// Native code that needs the data given apart from the ontology (`semops check
    /// --data`, [`check_with_data`]), or TARQL queries, whose CONSTRUCT templates it reads as
    /// data ([`tarql::sketch`]), and runs under every engine when either is given.
    pub with_data: bool,
    /// Native code or a query over the BIND facts graph that needs TARQL query files
    /// (`semops check --queries`, [`tarql::check`]), and runs under every engine when they
    /// are given.
    pub with_queries: bool,
    /// Why nothing runs it, when nothing does.
    pub not_run: Option<&'static str>,
}

impl Coverage {
    /// Whether anything runs the check, under some engine.
    #[must_use]
    pub fn runs(&self) -> bool {
        self.sparql || self.shacl || self.native.is_some() || self.with_data || self.with_queries
    }

    /// Whether the check runs under `engine`, given what else the run was given: native code
    /// always, a query under [`Engine::Sparql`] and [`Engine::Both`], a shape under
    /// [`Engine::Shacl`] and [`Engine::Both`], and a check that needs the data or query files
    /// when they are given.
    #[must_use]
    pub fn runs_under(&self, engine: Engine, given: Given) -> bool {
        self.native.is_some()
            || (self.with_data && (given.data || given.queries))
            || (self.with_queries && given.queries)
            || (self.sparql && engine != Engine::Shacl)
            || (self.shacl && engine != Engine::Sparql)
    }

    /// Why the check does not run under `engine`, given what else the run was given, or
    /// `None` when it does.
    #[must_use]
    pub fn not_run_under(&self, engine: Engine, given: Given) -> Option<&'static str> {
        if self.runs_under(engine, given) {
            return None;
        }
        if self.with_data {
            return Some(
                "compares a data graph, or what TARQL queries build, with the ontology, and runs \
                 when one is given with --data or --queries",
            );
        }
        if self.with_queries {
            return Some("reads TARQL query files, and runs when they are given with --queries");
        }
        self.not_run.or(Some(match engine {
            Engine::Shacl => "has no SHACL formulation, and --engine shacl runs only the shapes",
            Engine::Sparql | Engine::Both => {
                "has no SPARQL formulation, and --engine sparql runs only the queries"
            }
        }))
    }

    /// `sparql`, `shacl`, `native`, `with --data/--queries` and `with --queries`, those that
    /// apply, joined with `+`; `not run` for none.
    #[must_use]
    pub fn summary(&self) -> String {
        let parts: Vec<&str> = [
            (self.sparql, "sparql"),
            (self.shacl, "shacl"),
            (self.native.is_some(), "native"),
            (self.with_data, "with --data/--queries"),
            (self.with_queries, "with --queries"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
        if parts.is_empty() {
            "not run".to_owned()
        } else {
            parts.join("+")
        }
    }
}

/// Which of the registry's checks run here, and how, in the registry's order.
///
/// The registry describes every check the suite and the extension know, and some run only
/// there: from the suite's Python stages, or with a reasoner. Listing them without saying so
/// reads as a promise that `semops check` runs them.
///
/// # Errors
///
/// If the embedded shapes do not parse, which the tests rule out.
pub fn coverage(registry: &crate::Registry) -> Result<Vec<Coverage>, Error> {
    coverage_of(registry, &crate::queries(), &crate::builtin_shapes())
}

/// [`coverage`] for a registry with its own queries and shapes ([`crate::Checks`]).
///
/// # Errors
///
/// If a shapes file does not parse.
pub fn coverage_of(
    registry: &crate::Registry,
    queries: &[crate::Query],
    shapes_files: &[crate::ShapesFile],
) -> Result<Vec<Coverage>, Error> {
    use std::collections::BTreeSet;

    let portable: BTreeSet<&str> = queries
        .iter()
        .filter(|q| !q.subject_specific)
        .map(|q| q.id.as_str())
        .collect();
    let facts_graph: BTreeSet<&str> = queries
        .iter()
        .filter(|q| q.subject_specific)
        .map(|q| q.id.as_str())
        .collect();

    // Every node shape, and every property shape one holds, resolved as a finding from it
    // would be.
    let graph = shacl::shapes_graph_of(shapes_files)?;
    let node_shape = oxrdf::NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#NodeShape");
    let property = oxrdf::NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#property");
    let shapes = graph
        .subjects_for_predicate_object(oxrdf::vocab::rdf::TYPE, node_shape)
        .chain(
            graph
                .triples_for_predicate(property)
                .filter_map(|t| match t.object {
                    oxrdf::TermRef::NamedNode(n) => Some(n.into()),
                    oxrdf::TermRef::BlankNode(b) => Some(b.into()),
                    _ => None,
                }),
        );
    let shaped: BTreeSet<String> = shapes
        .filter_map(|shape| registry.resolve_in_shapes(None, Some(shape), &graph))
        .map(str::to_owned)
        .collect();

    Ok(registry
        .checks()
        .iter()
        .map(|check| {
            let id = check.id.as_str();
            let mut coverage = Coverage {
                id: check.id.clone(),
                sparql: portable.contains(id),
                shacl: shaped.contains(id),
                native: NATIVE
                    .iter()
                    .find(|(n, _)| *n == id)
                    .map(|(_, source)| *source),
                with_data: conformance::IDS.contains(&id),
                with_queries: tarql::NATIVE.contains(&id) || facts_graph.contains(id),
                not_run: None,
            };
            if !coverage.runs() {
                coverage.not_run = Some(match check.category.as_str() {
                    "tarql" => {
                        "reads TARQL query files, and has no formulation here: neither native \
                         code nor a query over the BIND facts graph"
                    }
                    "reasoning" => {
                        // Every reasoning check in the registry runs: REA-005 and REA-006
                        // from the OWL 2 RL closure (see `reasoning`), REA-010 to REA-012
                        // from the profile report (see `profile`), REA-020 to REA-022
                        // from the bounds and EL classification (see `dl`). A reasoning
                        // check added to the registry later lands here until it has one.
                        "has no formulation here yet: semops has no reasoner for it"
                    }
                    _ => "has no formulation here: the suite or the extension runs it from code",
                });
            }
            coverage
        })
        .collect())
}

/// The registry's checks that a run under `engine`, given what else it was given, does not
/// run, each with why, in the registry's order.
///
/// A run says nothing about a check it did not run, so its findings read as all 61 checks'.
/// That is how a guide came to say every check ran when 48 did: `semops check` prints this on
/// standard error, and Python's `check()` returns it as `not_run`.
///
/// # Errors
///
/// As [`coverage`].
pub fn not_run(
    registry: &crate::Registry,
    engine: Engine,
    given: Given,
) -> Result<Vec<(String, &'static str)>, Error> {
    Ok(coverage(registry)?
        .into_iter()
        .filter_map(|c| c.not_run_under(engine, given).map(|why| (c.id, why)))
        .collect())
}

/// [`not_run`], and every check `selection` leaves out, which a run that chose its checks
/// did not run either.
///
/// # Errors
///
/// As [`coverage`].
pub fn not_run_selected(
    checks: &crate::Checks,
    engine: Engine,
    given: Given,
    selection: &Selection,
) -> Result<Vec<(String, &'static str)>, Error> {
    Ok(
        coverage_of(&checks.registry, &checks.queries, &checks.shapes)?
            .into_iter()
            .filter_map(|c| {
                if !selection.includes(&c.id) {
                    return Some((c.id, "is not among the checks asked for"));
                }
                c.not_run_under(engine, given).map(|why| (c.id, why))
            })
            .collect(),
    )
}

/// The portable arm: every query on HOLOS, its results as findings.
fn portable(
    triples: &[Triple],
    registry: &crate::Registry,
    queries: &[crate::Query],
) -> Result<(Vec<Finding>, Vec<QueryOutcome>), Error> {
    let selected: Vec<&crate::Query> = queries.iter().filter(|q| !q.subject_specific).collect();
    construct_all(triples, registry, &selected)
}

/// `queries` over `triples` on HOLOS, their results as findings from the `sparql` arm.
pub(crate) fn construct_all(
    triples: &[Triple],
    registry: &crate::Registry,
    queries: &[&crate::Query],
) -> Result<(Vec<Finding>, Vec<QueryOutcome>), Error> {
    let mut store = holos_store::Store::new();
    for triple in triples {
        store
            .insert(
                Quad::new(
                    triple.subject.clone(),
                    triple.predicate.clone(),
                    triple.object.clone(),
                    GraphName::DefaultGraph,
                )
                .as_ref(),
            )
            .map_err(|e| Error(format!("loading the graph: {e}")))?;
    }
    let engine = Holos::with_store(store);
    let session = Session::unrestricted(engine.store())
        .map_err(|e| Error(format!("opening a session: {e}")))?;
    let view = engine.view(&session);

    let mut results = Graph::new();
    let mut outcomes = Vec::new();
    // Which query made each result: a result the registry has no check for is told apart
    // from another query's by it (#187).
    let severity = oxrdf::NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#resultSeverity");
    let mut made_by: HashMap<oxrdf::NamedOrBlankNode, String> = HashMap::new();
    for query in queries {
        let mut outcome = QueryOutcome {
            id: query.id.to_owned(),
            path: query.path.to_owned(),
            error: None,
            triples: 0,
        };
        match construct(&view, &query.text) {
            // The blank nodes a template mints are relabelled per query, so two queries'
            // results can never share a node whatever labels the engine chose.
            Ok(triples) => {
                outcome.triples = triples.len();
                for triple in relabel(triples) {
                    if triple.predicate.as_ref() == severity {
                        made_by.insert(triple.subject.clone(), query.id.clone());
                    }
                    results.insert(&triple);
                }
            }
            Err(e) => outcome.error = Some(e),
        }
        outcomes.push(outcome);
    }
    let findings = merge::extract_named(&results, registry, "sparql", |result| {
        made_by.get(&result.into_owned()).cloned()
    });
    Ok((findings, outcomes))
}

fn construct(view: &holos_engine::DatasetView<'_>, query: &str) -> Result<Vec<Triple>, String> {
    let (results, _) =
        Holos::query_with(view, query, &QueryOptions::new()).map_err(|e| e.to_string())?;
    match results {
        QueryResults::Graph(triples) => triples.map(|t| t.map_err(|e| e.to_string())).collect(),
        _ => Err("not a CONSTRUCT query".to_owned()),
    }
}
