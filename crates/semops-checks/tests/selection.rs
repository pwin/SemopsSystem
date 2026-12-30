//! A run that chooses its checks (`semops check --check`, Python's `check(checks=[...])`): only
//! those run, the rest are not run at all, and `not_run` says so (pwin/SemopsSystem#177).
//!
//! The Ontology Quality Suite runs the checks in stages: the registry's shapes and queries in
//! one, the closure and the OWL 2 reasoning in another. A selection lets each stage run its own
//! checks once, rather than running all of them and dropping half the findings.

use semops_checks::run::{self, Engine, Selection};
use semops_checks::{Checks, Registry};

/// A class disjoint with its own superclass, unlabelled, with an undeclared superclass in a
/// namespace the graph declares terms in: LOG-001, the label checks, VOC-001, and the
/// reasoning checks on the unsatisfiable class.
const GRAPH: &str = "@prefix ex: <http://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
ex:Employee a owl:Class .
ex:Contractor a owl:Class ; rdfs:subClassOf ex:Employee ; owl:disjointWith ex:Employee .
ex:Intern a owl:Class ; rdfs:subClassOf ex:Missing .
";

fn triples() -> Vec<oxrdf::Triple> {
    oxrdfio::RdfParser::from_format(oxrdfio::RdfFormat::Turtle)
        .for_slice(GRAPH.as_bytes())
        .map(|q| q.map(oxrdf::Triple::from))
        .collect::<Result<_, _>>()
        .expect("parses")
}

fn run_with(selection: &Selection) -> run::Run {
    run::check_selected(
        &triples(),
        None,
        &Checks::builtin(),
        Engine::Both,
        selection,
    )
    .expect("runs")
}

fn ids(run: &run::Run) -> std::collections::BTreeSet<String> {
    run.findings
        .iter()
        .filter_map(|f| f.check_id.clone())
        .collect()
}

#[test]
fn every_check_runs_unless_some_are_chosen() {
    let all = run_with(&Selection::all());
    let plain = run::check(&triples()).expect("runs");
    assert_eq!(all.findings.len(), plain.findings.len());
    let found = ids(&all);
    assert!(found.contains("LOG-001"), "{found:?}");
    assert!(found.contains("VOC-001"), "{found:?}");
    assert!(found.iter().any(|id| id.starts_with("REA-")), "{found:?}");
}

#[test]
fn only_the_chosen_checks_report() {
    let registry = Registry::builtin();
    let chosen = Selection::only(&["LOG-001", "VOC-001"], registry).expect("both are checks");
    let run = run_with(&chosen);
    assert_eq!(
        ids(&run),
        ["LOG-001", "VOC-001"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    );
    // The same findings as the full run's for those checks.
    let all = run_with(&Selection::all());
    let of = |run: &run::Run, id: &str| {
        let mut v: Vec<String> = run
            .findings
            .iter()
            .filter(|f| f.check_id.as_deref() == Some(id))
            .map(|f| format!("{} {:?}", f.focus_node, f.value))
            .collect();
        v.sort();
        v
    };
    assert_eq!(of(&run, "LOG-001"), of(&all, "LOG-001"));
    assert_eq!(of(&run, "VOC-001"), of(&all, "VOC-001"));
}

#[test]
fn a_native_check_left_out_does_not_run() {
    // Only queries: the closure and the OWL 2 reasoning are not computed, so they cannot fail
    // or report, and no outcome is recorded for them.
    let registry = Registry::builtin();
    let run = run_with(&Selection::only(&["LOG-001"], registry).expect("a check"));
    assert!(
        run.queries.iter().all(|o| o.id == "LOG-001"),
        "{:?}",
        run.queries
    );
    assert!(!ids(&run).iter().any(|id| id.starts_with("REA-")));
}

#[test]
fn an_unknown_id_is_refused() {
    let err = Selection::only(&["LOG-001", "LOG-999"], Registry::builtin())
        .expect_err("LOG-999 is no check");
    assert!(err.to_string().contains("LOG-999"), "{err}");
}

#[test]
fn not_run_lists_the_checks_left_out() {
    let registry = Registry::builtin();
    let chosen = Selection::only(&["LOG-001"], registry).expect("a check");
    let skipped = run::not_run_selected(
        &Checks::builtin(),
        Engine::Both,
        run::Given::default(),
        &chosen,
    )
    .expect("coverage");
    let left_out: Vec<&str> = skipped
        .iter()
        .filter(|(_, why)| *why == "is not among the checks asked for")
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(left_out.len(), registry.checks().len() - 1);
    assert!(!left_out.contains(&"LOG-001"));
    // With every check chosen, the list is the run's own.
    assert_eq!(
        run::not_run_selected(
            &Checks::builtin(),
            Engine::Both,
            run::Given::default(),
            &Selection::all()
        )
        .expect("coverage"),
        run::not_run(registry, Engine::Both, run::Given::default()).expect("coverage")
    );
}
