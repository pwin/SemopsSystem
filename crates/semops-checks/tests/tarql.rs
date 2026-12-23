//! The TARQL checks, `TQL-001` to `TQL-005`, report what the Python suite reports.
//!
//! `fixtures/tarql/expected/<set>.json` is the suite's own output over each fixture folder,
//! from `sketch/bind_analysis.py` at commit d9300e6 (the commit the embedded files come
//! from): the rows of `bind_report_to_rows`, then the `sparql/tarql/` queries' rows over the
//! facts graph, and that graph's triples. `drift/` and `facts/` are the suite's
//! `examples/tarql_drift` and `examples/tarql_facts`, which seed each check once;
//! `strip-comments-cases.json` is the comment masker's fixture, which the suite and the VS
//! Code extension also carry. `expected/sketch-<set>.json` is the suite's sketch stage over each
//! folder with `ontology.ttl`: its CNF rows, and the sketch graph's triples.

use semops_checks::run::tarql::{self, Source};
use semops_checks::{Registry, queries};
use serde::Deserialize;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tarql")
}

/// A fixture folder's queries, each named by its file name alone, as the suite's run that
/// made the expected output named them.
fn sources(set: &str) -> Vec<Source> {
    let dir = fixtures().join(set);
    tarql::read(&[dir.as_path()])
        .expect("fixtures")
        .into_iter()
        .map(|s| Source {
            path: s.path.rsplit('/').next().unwrap_or(&s.path).to_owned(),
            text: s.text,
        })
        .collect()
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Row {
    check_id: String,
    category: String,
    title: String,
    severity: String,
    focus_node: String,
    path: Option<String>,
    value: Option<String>,
    message: String,
    remediation: String,
    sources: Vec<String>,
    source_file: Option<String>,
    line: Option<u64>,
}

#[derive(Deserialize)]
struct Expected {
    rows: Vec<Row>,
    facts: Vec<String>,
}

fn expected(set: &str) -> Expected {
    let path = fixtures().join(format!("expected/{set}.json"));
    serde_json::from_str(&std::fs::read_to_string(path).expect("expected")).expect("json")
}

fn rows(set: &str) -> Vec<Row> {
    let run = tarql::check(&sources(set), &[], Registry::builtin(), &queries()).expect("run");
    assert!(run.complete(), "{:?}", run.queries);
    assert_eq!(
        run.queries
            .iter()
            .map(|q| q.id.as_str())
            .collect::<Vec<_>>(),
        ["TQL-004", "TQL-005"]
    );
    run.findings
        .into_iter()
        .filter(|f| {
            f.check_id
                .as_deref()
                .is_some_and(|id| id.starts_with("TQL"))
        })
        .map(|f| Row {
            check_id: f.check_id.expect("claimed"),
            category: f.category.expect("category"),
            title: f.title.expect("title"),
            severity: f.severity,
            focus_node: f.focus_node,
            path: f.path,
            value: f.value,
            message: f.message,
            remediation: f.remediation.expect("remediation"),
            sources: f.sources,
            source_file: f.source_file,
            line: f.line,
        })
        .collect()
}

/// A fixture folder's findings, after checking they are the suite's rows. The suite's stage
/// lists the native rows first and the queries' after, and its report orders them later; a run
/// here orders its findings, by severity first, so the two are compared in one order. One
/// difference is deliberate: the suite leaves `source_file` empty for TQL-002 and TQL-003,
/// whose query file is known, and here it names it, so SARIF can point at the query rather
/// than at the ontology.
fn compare(set: &str) -> Vec<Row> {
    let ours = rows(set);
    let key = |r: &Row| (r.check_id.clone(), r.focus_node.clone());
    let mut as_the_suite_gives_it: Vec<Row> = ours
        .iter()
        .cloned()
        .map(|mut r| {
            if matches!(r.check_id.as_str(), "TQL-002" | "TQL-003") {
                assert_eq!(r.source_file.as_deref(), r.path.as_deref());
                r.source_file = None;
            }
            r
        })
        .collect();
    as_the_suite_gives_it.sort_by_key(key);
    let mut theirs = expected(set).rows;
    theirs.sort_by_key(key);
    assert_eq!(as_the_suite_gives_it, theirs, "{set}");
    let rank = |s: &str| {
        ["Violation", "Warning", "Info"]
            .iter()
            .position(|x| *x == s)
    };
    assert!(
        ours.windows(2)
            .all(|w| rank(&w[0].severity) <= rank(&w[1].severity))
    );
    ours
}

#[test]
fn the_drift_fixture_reports_what_the_suite_reports() {
    let ours = compare("drift");
    let ids: Vec<&str> = ours.iter().map(|r| r.check_id.as_str()).collect();
    assert_eq!(ids, ["TQL-002", "TQL-001", "TQL-003"]);
    // Both templates are in the message, so the judgement can be made without the files.
    assert!(ours[1].message.contains("REPLACE"));
}

#[test]
fn the_facts_fixture_reports_what_the_suite_reports() {
    let ours = compare("facts");
    let tql004 = ours
        .iter()
        .find(|r| r.check_id == "TQL-004")
        .expect("TQL-004");
    // The line is the fixture's, found rather than written here.
    let text =
        std::fs::read_to_string(fixtures().join("facts/catalogue_to_rdf.rq")).expect("fixture");
    let line = text
        .lines()
        .position(|l| l.contains("AS ?holder_IRI)"))
        .expect("the seeded BIND")
        + 1;
    assert_eq!(tql004.line, Some(line as u64));
    assert_eq!(tql004.source_file.as_deref(), Some("catalogue_to_rdf.rq"));
}

#[test]
fn the_facts_graph_is_the_suites() {
    for set in ["drift", "facts"] {
        let report = tarql::analyse(&sources(set));
        let mut ours: Vec<String> = tarql::facts(&report)
            .iter()
            .map(ToString::to_string)
            .collect();
        ours.sort();
        assert_eq!(ours, expected(set).facts, "{set}");
    }
}

#[test]
fn a_constructed_variable_from_the_same_template_is_not_drift() {
    let report = tarql::analyse(&sources("drift"));
    assert_eq!(report.drift.len(), 1);
    assert_eq!(report.drift[0].target, "road_IRI");
    assert!(report.consistent.contains(&("surface_IRI".to_owned(), 2)));
}

fn one(text: &str) -> Vec<semops_checks::run::Finding> {
    let source = Source {
        path: "q.rq".to_owned(),
        text: text.to_owned(),
    };
    tarql::check(&[source], &[], Registry::builtin(), &queries())
        .expect("run")
        .findings
}

#[test]
fn an_undecidable_expression_is_not_reported() {
    let findings = one(
        "prefix ex: <https://example.org/>\nCONSTRUCT { ?a_IRI a ex:Thing ; ex:p ?b_IRI }\nWHERE { BIND(?src AS ?a_IRI) BIND(MYIRI(?src) AS ?b_IRI) }\n",
    );
    assert!(
        findings
            .iter()
            .all(|f| f.check_id.as_deref() != Some("TQL-004"))
    );
    let facts = tarql::facts(&tarql::analyse(&[Source {
        path: "q.rq".to_owned(),
        text: "CONSTRUCT { ?a_IRI a ?t } WHERE { BIND(?src AS ?a_IRI) }".to_owned(),
    }]));
    assert!(
        !facts
            .iter()
            .any(|t| t.predicate.as_str().ends_with("producesKind"))
    );
}

#[test]
fn a_bare_string_literal_is_not_an_iri_and_a_passthrough_is_left_alone() {
    let literal = one(
        "prefix ex: <https://example.org/>\nCONSTRUCT { ?a_IRI a ex:Thing }\nWHERE { BIND(\"exd:_Constant_\" AS ?a_IRI) }\n",
    );
    assert_eq!(
        literal
            .iter()
            .filter(|f| f.check_id.as_deref() == Some("TQL-004"))
            .count(),
        1
    );
    let passthrough = one(
        "prefix ex: <https://example.org/>\nCONSTRUCT { ?b_IRI a ex:Thing }\nWHERE { BIND(?a_IRI AS ?b_IRI) }\n",
    );
    assert!(
        passthrough
            .iter()
            .all(|f| f.check_id.as_deref() != Some("TQL-004"))
    );
}

#[test]
fn a_query_with_no_binds_is_still_a_node() {
    let facts = tarql::facts(&tarql::analyse(&[Source {
        path: "empty.rq".to_owned(),
        text: "prefix ex: <https://example.org/>\nCONSTRUCT { ?a a ex:Thing } WHERE { ?a a ex:Thing }\n"
            .to_owned(),
    }]));
    let typed = |class: &str| {
        facts
            .iter()
            .filter(|t| t.object.to_string() == format!("<{}{class}>", tarql::TQ))
            .count()
    };
    assert_eq!((typed("Query"), typed("Bind")), (1, 0));
}

#[derive(Deserialize)]
struct Cases {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    input: String,
    expected: String,
    why: String,
}

#[test]
fn the_comment_masker_matches_the_shared_fixture() {
    let path = fixtures().join("strip-comments-cases.json");
    let cases: Cases =
        serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json");
    assert!(
        cases.cases.len() >= 16,
        "cases have been removed rather than added"
    );
    for case in &cases.cases {
        let masked = tarql::strip_comments(&case.input);
        assert_eq!(masked, case.expected, "{}: {}", case.name, case.why);
        assert_eq!(
            masked.chars().count(),
            case.input.chars().count(),
            "{}",
            case.name
        );
    }
}

#[test]
fn a_folder_is_read_for_its_query_files() {
    let read = tarql::read(&[fixtures().join("drift").as_path()]).expect("read");
    let names: Vec<&str> = read
        .iter()
        .map(|s| s.path.rsplit('/').next().unwrap_or(&s.path))
        .collect();
    assert_eq!(names, ["lanes_to_rdf.rq", "roads_to_rdf.rq"]);
    assert!(read.iter().all(|s| !s.path.contains('\\')));
    // A file given twice is read once.
    let file = fixtures().join("drift/roads_to_rdf.rq");
    assert_eq!(
        tarql::read(&[file.as_path(), file.as_path()])
            .expect("read")
            .len(),
        1
    );
    let error = tarql::read(&[fixtures().join("expected").as_path()]).expect_err("no queries");
    assert!(error.to_string().contains("no query files"), "{error}");
    assert!(tarql::is_query_file(Path::new("a/B.RQ")) && !tarql::is_query_file(Path::new("o.ttl")));
}

#[derive(Deserialize)]
struct Sketch {
    rows: Vec<CnfRow>,
    sketch: Vec<String>,
}

#[derive(Debug, Deserialize, PartialEq, PartialOrd)]
struct CnfRow {
    check_id: String,
    severity: String,
    focus_node: String,
    path: Option<String>,
    value: Option<String>,
    message: String,
    remediation: String,
    sources: Vec<String>,
}

fn sketch_expected(set: &str) -> Sketch {
    let path = fixtures().join(format!("expected/sketch-{set}.json"));
    serde_json::from_str(&std::fs::read_to_string(path).expect("expected")).expect("json")
}

#[test]
fn the_sketch_is_the_suites() {
    for set in ["drift", "facts"] {
        let mut ours: Vec<String> = tarql::sketch(&sources(set))
            .expect("sketch")
            .iter()
            .map(ToString::to_string)
            .collect();
        ours.sort();
        assert_eq!(ours, sketch_expected(set).sketch, "{set}");
    }
}

#[test]
fn the_sketch_is_checked_against_the_ontology_as_the_suite_checks_it() {
    let ontology_path = fixtures().join("ontology.ttl");
    let ontology = semops_checks::run::load(&[ontology_path.as_path()]).expect("ontology");
    for set in ["drift", "facts"] {
        let run =
            tarql::check(&sources(set), &ontology, Registry::builtin(), &queries()).expect("run");
        assert!(run.complete(), "{:?}", run.queries);
        let mut ours: Vec<CnfRow> = run
            .findings
            .into_iter()
            .filter(|f| {
                f.check_id
                    .as_deref()
                    .is_some_and(|id| id.starts_with("CNF"))
            })
            .map(|f| CnfRow {
                check_id: f.check_id.expect("claimed"),
                severity: f.severity,
                focus_node: f.focus_node,
                path: f.path,
                value: f.value,
                message: f.message,
                remediation: f.remediation.expect("remediation"),
                sources: f.sources,
            })
            .collect();
        let mut theirs = sketch_expected(set).rows;
        let key = |r: &CnfRow| (r.check_id.clone(), r.focus_node.clone());
        ours.sort_by_key(key);
        theirs.sort_by_key(key);
        assert_eq!(ours, theirs, "{set}");
    }
}

#[test]
fn a_template_that_is_not_turtle_leaves_the_sketch_checks_unrun() {
    let run = one("CONSTRUCT { $a a <https://example.org/T> } WHERE { BIND(1 AS $a) }");
    assert!(run.iter().all(|f| {
        f.check_id
            .as_deref()
            .is_some_and(|id| id.starts_with("TQL"))
    }));
    let source = Source {
        path: "q.rq".to_owned(),
        text: "CONSTRUCT { $a a <https://example.org/T> } WHERE { BIND(1 AS $a) }".to_owned(),
    };
    let run = tarql::check(&[source], &[], Registry::builtin(), &queries()).expect("run");
    let unrun: Vec<&str> = run
        .queries
        .iter()
        .filter(|q| q.error.is_some())
        .map(|q| q.id.as_str())
        .collect();
    assert_eq!(
        unrun,
        ["CNF-001", "CNF-002", "CNF-003", "CNF-004", "CNF-005"]
    );
    assert!(!run.complete());
}

#[test]
fn a_template_is_ended_as_turtle_ends_a_statement() {
    let sketch = |template: &str| {
        let source = Source {
            path: "q.rq".to_owned(),
            text: format!(
                "PREFIX ex: <https://example.org/>
CONSTRUCT {{ {template} }} WHERE {{}}"
            ),
        };
        tarql::sketch(&[source]).expect("sketch").len()
    };
    // No final `.`, a dangling `;`, and a comment after the last triple.
    assert_eq!(sketch("?a ex:p ?b"), 1);
    assert_eq!(sketch("?a ex:p ?b ; ex:q ?c ;"), 2);
    assert_eq!(sketch("?a ex:p ?b # a comment, then nothing"), 1);
}
