//! REA-010 to REA-012 through a whole run: each violation `semops profile` reports is one
//! finding, and the same graph gives the same findings on every run (pwin/SemopsSystem#198).

use semops_checks::run::{self, Engine, Selection};
use semops_checks::{Checks, Registry};

/// #198's graph: `ex:knows`'s domain and range are both `owl:Thing`, which OWL 2 RL does not
/// allow as a superclass expression. Two violations, one focus node, one construct.
const GRAPH: &str = "@prefix ex: <https://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
ex:Person a owl:Class .
ex:knows a owl:ObjectProperty ;
    rdfs:domain owl:Thing ;
    rdfs:range owl:Thing .
";

fn rea_012() -> Vec<(String, Option<String>, String)> {
    let triples: Vec<oxrdf::Triple> = oxrdfio::RdfParser::from_format(oxrdfio::RdfFormat::Turtle)
        .for_slice(GRAPH.as_bytes())
        .map(|q| q.map(oxrdf::Triple::from))
        .collect::<Result<_, _>>()
        .expect("parses");
    let chosen = Selection::only(&["REA-012"], Registry::builtin()).expect("a check");
    run::check_selected(&triples, None, &Checks::builtin(), Engine::Both, &chosen)
        .expect("runs")
        .findings
        .into_iter()
        .map(|f| (f.focus_node, f.value, f.message))
        .collect()
}

#[test]
fn a_propertys_domain_and_range_outside_rl_are_two_findings() {
    let findings = rea_012();
    assert_eq!(findings.len(), 2, "{findings:#?}");
    for (focus, value, _) in &findings {
        assert_eq!(focus, "https://example.org/knows");
        assert_eq!(value.as_deref(), Some("superclass"));
    }
    assert!(
        findings[0].2.contains("[ObjectPropertyDomain("),
        "{findings:#?}"
    );
    assert!(
        findings[1].2.contains("[ObjectPropertyRange("),
        "{findings:#?}"
    );
}

#[test]
fn the_same_graph_gives_the_same_findings_on_every_run() {
    // The profile check's results are blank nodes with random labels, and the order they
    // came in used to decide the message kept.
    let first = rea_012();
    for _ in 0..8 {
        assert_eq!(rea_012(), first);
    }
}
