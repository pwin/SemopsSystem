//! `CNF-001` to `CNF-005` report what the Python suite reports.
//!
//! `fixtures/expected/conformance.<set>.json` is the suite's own output, from
//! `dataquality.data_quality.check_conformance` and `conformance_to_rows` (source label
//! `data`), at commit ec5b8d4, over each fixture pair: `conformance/`, which seeds every case
//! once (a union domain, gist's `domainIncludes`, a tagged literal for `xsd:string`, an
//! untyped subject, a built-in type, an anonymous class), and the two pairs `tests/parity.rs`
//! also uses. Compared as multisets; a blank node's label is the engine's private name for
//! it, so it is masked, in the focus and in the message.

use semops_checks::run::{self, Finding};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
struct Row {
    check_id: String,
    severity: String,
    focus_node: String,
    focus_is_blank: bool,
    path: Option<String>,
    value: Option<String>,
    message: String,
    sources: Vec<String>,
}

type Comparable = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    Vec<String>,
);

fn comparable(row: Row) -> Comparable {
    let (focus, message) = if row.focus_is_blank {
        ("_".to_owned(), row.message.replace(&row.focus_node, "_"))
    } else {
        (row.focus_node, row.message)
    };
    (
        row.check_id,
        row.severity,
        focus,
        row.path,
        row.value,
        message,
        row.sources,
    )
}

fn ours(f: &Finding) -> Row {
    Row {
        check_id: f.check_id.clone().unwrap_or_default(),
        severity: f.severity.clone(),
        focus_node: f.focus_node.clone(),
        focus_is_blank: f.focus_is_blank,
        path: f.path.clone(),
        value: f.value.clone(),
        message: f.message.clone(),
        sources: f.sources.clone(),
    }
}

fn load(files: &[&str]) -> Vec<oxrdf::Triple> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let paths: Vec<_> = files.iter().map(|f| root.join(f)).collect();
    let refs: Vec<&Path> = paths.iter().map(|p| p.as_path()).collect();
    run::load(&refs).expect("fixtures load")
}

fn parity(set: &str, ontology: &[&str], data: &[&str]) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/expected/conformance.{set}.json"));
    let rows: Vec<Row> =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("expected rows"))
            .expect("JSON");
    let mut theirs: Vec<Comparable> = rows.into_iter().map(comparable).collect();
    let mut ours: Vec<Comparable> = run::conformance::check(&load(ontology), &load(data))
        .iter()
        .map(|f| comparable(ours(f)))
        .collect();
    theirs.sort();
    ours.sort();
    let only_ours: Vec<_> = ours.iter().filter(|r| !theirs.contains(r)).collect();
    let only_theirs: Vec<_> = theirs.iter().filter(|r| !ours.contains(r)).collect();
    assert!(
        only_ours.is_empty() && only_theirs.is_empty() && ours.len() == theirs.len(),
        "{set}: {} rows here, {} in the suite\nonly here: {only_ours:#?}\nonly in the suite: {only_theirs:#?}",
        ours.len(),
        theirs.len()
    );
}

#[test]
fn every_case_seeded_once_matches_the_suite() {
    parity(
        "conformance",
        &["conformance/ontology.ttl"],
        &["conformance/data.ttl"],
    );
}

#[test]
fn gist_patterns_matches_the_suite() {
    parity(
        "gist_patterns",
        &["gist_patterns/ontology.ttl"],
        &["gist_patterns/data.ttl"],
    );
}

#[test]
fn the_stress_set_matches_the_suite() {
    parity(
        "stress",
        &["checks_stress_test/stress-ontology.ttl"],
        &["checks_stress_test/stress-data.ttl"],
    );
}

/// Through `check_with_data`: the registry's checks over both together, and the CNF findings
/// merged in, with the data source.
#[test]
fn check_with_data_adds_the_conformance_findings() {
    let ontology = load(&["conformance/ontology.ttl"]);
    let data = load(&["conformance/data.ttl"]);
    let registry = semops_checks::Registry::builtin();
    let queries = semops_checks::queries();
    let with =
        run::check_with_data(&ontology, &data, registry, &queries, run::Engine::Both).expect("run");
    let both: Vec<oxrdf::Triple> = ontology.iter().chain(&data).cloned().collect();
    let without = run::check_with(&both, registry, &queries, run::Engine::Both).expect("run");
    let cnf = |r: &run::Run| {
        r.findings
            .iter()
            .filter(|f| {
                f.check_id
                    .as_deref()
                    .is_some_and(|id| id.starts_with("CNF-"))
            })
            .count()
    };
    assert_eq!(cnf(&without), 0, "nothing runs CNF on one graph");
    assert_eq!(cnf(&with), 10);
    assert_eq!(with.findings.len(), without.findings.len() + 10);
    assert!(
        with.findings
            .iter()
            .filter(|f| f.check_id.as_deref() == Some("CNF-003"))
            .all(|f| f.sources == ["data"])
    );
}
