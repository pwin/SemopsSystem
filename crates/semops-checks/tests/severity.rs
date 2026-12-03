//! Severities set per check: `semops check --severity VOC-001=Violation`, Python's
//! `check(severity=...)` and WASM's `check(..., severity)` all go through
//! [`run::Severities`] and [`run::Run::set_severities`].
//!
//! VOC-001 is a Warning by default. In a modular ontology it caught a module using a term
//! that its pinned dependency's version does not declare, and a gate on Violations let it
//! through: failing on every Warning to catch it would fail on everything else too.

use semops_checks::Registry;
use semops_checks::run::{self, Severities};

/// `ex:Missing` is in a namespace the graph declares terms in, and nothing declares it:
/// VOC-001. `ex:A` also has no label, which other checks report.
const GRAPH: &str = "@prefix ex: <http://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
ex:A a owl:Class ; rdfs:subClassOf ex:Missing .
";

fn run_checks() -> run::Run {
    let triples: Vec<oxrdf::Triple> = oxrdfio::RdfParser::from_format(oxrdfio::RdfFormat::Turtle)
        .for_slice(GRAPH.as_bytes())
        .map(|q| q.map(oxrdf::Triple::from))
        .collect::<Result<_, _>>()
        .expect("parses");
    run::check(&triples).expect("runs")
}

fn severities_of<'a>(run: &'a run::Run, id: &str) -> Vec<&'a str> {
    run.findings
        .iter()
        .filter(|f| f.check_id.as_deref() == Some(id))
        .map(|f| f.severity.as_str())
        .collect()
}

#[test]
fn a_set_severity_applies_to_that_check_only_and_reorders() {
    let mut run = run_checks();
    assert_eq!(
        severities_of(&run, "VOC-001"),
        ["Warning"],
        "the default: {:?}",
        run.findings
    );
    let others: Vec<_> = run
        .findings
        .iter()
        .filter(|f| f.check_id.as_deref() != Some("VOC-001"))
        .cloned()
        .collect();
    assert!(!others.is_empty(), "other checks report too");

    let severities = Severities::parse(Registry::builtin(), &["VOC-001=Violation"]).expect("valid");
    run.set_severities(&severities);

    assert_eq!(severities_of(&run, "VOC-001"), ["Violation"]);
    let after: Vec<_> = run
        .findings
        .iter()
        .filter(|f| f.check_id.as_deref() != Some("VOC-001"))
        .cloned()
        .collect();
    assert_eq!(
        after, others,
        "every other finding as it was, in the same order"
    );
    // Ordered by severity first, as the run orders them.
    let rank = |s: &str| {
        ["Violation", "Warning", "Info"]
            .iter()
            .position(|l| *l == s)
    };
    let ranks: Vec<_> = run.findings.iter().map(|f| rank(&f.severity)).collect();
    let mut sorted = ranks.clone();
    sorted.sort();
    assert_eq!(ranks, sorted);
}

#[test]
fn levels_are_read_in_any_case_and_written_as_the_registry_writes_them() {
    let mut run = run_checks();
    let severities = Severities::new(Registry::builtin(), [("VOC-001", "info")]).expect("valid");
    run.set_severities(&severities);
    assert_eq!(severities_of(&run, "VOC-001"), ["Info"]);
}

#[test]
fn none_set_leaves_the_run_alone() {
    let before = run_checks();
    let mut after = before.clone();
    after.set_severities(&Severities::default());
    assert_eq!(after.findings, before.findings);
}

/// An ontology with one undeclared superclass, and Warnings but no Violation: `semops`'s
/// `tests/check.rs` gates on the same graph, passing under `--fail-on Violation` until
/// `--severity VOC-001=Violation` makes it fail.
const NO_VIOLATION: &str = "@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix skos: <http://www.w3.org/2004/02/skos/core#> .
<https://example.org/o> a owl:Ontology ; owl:versionInfo \"1\" ;
  owl:versionIRI <https://example.org/o/1> ; rdfs:label \"O\"@en ;
  rdfs:comment \"An ontology.\"@en .
<https://example.org/A> a owl:Class ; rdfs:label \"A\"@en ;
  skos:definition \"An A.\"@en ; rdfs:comment \"An A.\"@en ;
  rdfs:subClassOf <https://example.org/Missing> .
";

#[test]
fn the_cli_fixture_has_no_violation_and_a_voc_001_warning() {
    let triples: Vec<oxrdf::Triple> = oxrdfio::RdfParser::from_format(oxrdfio::RdfFormat::Turtle)
        .for_slice(NO_VIOLATION.as_bytes())
        .map(|q| q.map(oxrdf::Triple::from))
        .collect::<Result<_, _>>()
        .expect("parses");
    let run = run::check(&triples).expect("runs");
    let violations: Vec<_> = run
        .findings
        .iter()
        .filter(|f| f.severity == "Violation")
        .collect();
    assert!(violations.is_empty(), "{violations:#?}");
    assert_eq!(severities_of(&run, "VOC-001"), ["Warning"]);
}

#[test]
fn a_misspelt_check_or_level_is_an_error_not_a_setting_that_matches_nothing() {
    let registry = Registry::builtin();
    let unknown = Severities::new(registry, [("VOC-01", "Violation")]).unwrap_err();
    assert!(
        unknown.to_string().contains("unknown check `VOC-01`"),
        "{unknown}"
    );
    let level = Severities::new(registry, [("VOC-001", "Error")]).unwrap_err();
    assert!(
        level.to_string().contains("unknown severity `Error`"),
        "{level}"
    );
    let pair = Severities::parse(registry, &["VOC-001"]).unwrap_err();
    assert!(pair.to_string().contains("ID=LEVEL"), "{pair}");
    assert!(
        Severities::parse(registry, &[" VOC-001 = Warning "]).is_ok(),
        "spaces trimmed"
    );
}
