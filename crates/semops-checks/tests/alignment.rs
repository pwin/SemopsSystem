//! TARQL queries against their ontology set report what the suite's `tarql-prefix-alignment`
//! reports.
//!
//! `fixtures/tarql/expected/alignment.json` is the suite's own report, from
//! `sketch/prefix_alignment.py` at commit d9300e6, over the queries in `drift/`, `facts/` and
//! `alignment/` against `ontology.ttl`, run from `fixtures/tarql/`: its fields and its text,
//! with `/` in the paths. Between them the queries seed each kind of prefix misalignment, an
//! undeclared class and two undeclared properties.

use semops_checks::run::alignment::{self, Ontology};
use semops_checks::run::tarql::{self, Source};
use serde::Deserialize;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tarql")
}

/// A path as the suite's run from `fixtures/tarql/` names it.
fn relative(path: &str) -> String {
    let root = format!("{}/", fixtures().display()).replace('\\', "/");
    path.replace(&root, "")
}

fn queries() -> Vec<Source> {
    let folders: Vec<PathBuf> = ["drift", "facts", "alignment"]
        .iter()
        .map(|f| fixtures().join(f))
        .collect();
    let paths: Vec<&Path> = folders.iter().map(PathBuf::as_path).collect();
    tarql::read(&paths)
        .expect("queries")
        .into_iter()
        .map(|s| Source {
            path: relative(&s.path),
            text: s.text,
        })
        .collect()
}

#[derive(Debug, Deserialize, PartialEq)]
struct Misalignment {
    tarql_file: String,
    prefix: String,
    tarql_namespace: String,
    kind: String,
    detail: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Term {
    kind: String,
    term: String,
    detail: String,
}

#[derive(Deserialize)]
struct Expected {
    prefix_misalignments: Vec<Misalignment>,
    undeclared_terms: Vec<Term>,
    is_clean: bool,
    text: String,
}

#[test]
fn the_report_is_the_suites() {
    let ontology = Ontology::read(&[fixtures().join("ontology.ttl").as_path()]).expect("ontology");
    let report = alignment::check(&queries(), &ontology, &alignment::ignored(&[])).expect("report");
    let expected: Expected = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("expected/alignment.json")).expect("expected"),
    )
    .expect("json");
    let ours: Vec<Misalignment> = report
        .prefix_misalignments
        .iter()
        .map(|m| Misalignment {
            tarql_file: m.tarql_file.clone(),
            prefix: m.prefix.clone(),
            tarql_namespace: m.tarql_namespace.clone(),
            kind: m.kind.to_owned(),
            detail: relative(&m.detail),
        })
        .collect();
    assert_eq!(ours, expected.prefix_misalignments);
    let terms: Vec<Term> = report
        .undeclared_terms
        .iter()
        .map(|t| Term {
            kind: t.kind.to_owned(),
            term: t.term.clone(),
            detail: t.detail.clone(),
        })
        .collect();
    assert_eq!(terms, expected.undeclared_terms);
    assert_eq!(report.is_clean, expected.is_clean);
    assert_eq!(relative(&report.text()), expected.text);
}

#[test]
fn an_ignored_prefix_and_a_clean_set() {
    let ontology = Ontology::read(&[fixtures().join("ontology.ttl").as_path()]).expect("ontology");
    let more = ["tarql".to_owned(), "exd".to_owned()];
    let report =
        alignment::check(&queries(), &ontology, &alignment::ignored(&more)).expect("report");
    assert!(
        report
            .prefix_misalignments
            .iter()
            .all(|m| m.prefix != "tarql" && m.prefix != "exd")
    );
    // A query that uses the ontology's own prefixes and terms has nothing to report.
    let clean = Source {
        path: "clean.rq".to_owned(),
        text: "PREFIX ex: <https://example.org/roads/>\nCONSTRUCT { ?r a ex:Road ; ex:hasSurface ?s }\nWHERE {}\n"
            .to_owned(),
    };
    let report = alignment::check(&[clean], &ontology, &alignment::ignored(&[])).expect("report");
    assert!(report.is_clean, "{report:?}");
    assert_eq!(
        report.text(),
        "No prefix/namespace misalignments or undeclared classes/properties found."
    );
}

#[test]
fn an_ontology_folder_is_read_for_its_ontology_files() {
    let ontology = Ontology::read(&[fixtures().as_path()]).expect("ontology");
    assert_eq!(
        ontology
            .files
            .iter()
            .map(|f| relative(f))
            .collect::<Vec<_>>(),
        ["ontology.ttl"]
    );
    let error = Ontology::read(&[fixtures().join("drift").as_path()]).expect_err("none there");
    assert!(error.to_string().contains("no ontology files"), "{error}");
}
