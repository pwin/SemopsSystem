//! `holos bounds` as a build sees it: the report in each format, a query's certain and
//! undecided answers, the queries it refuses, and its exit status.

use std::path::Path;
use std::process::{Command, Output};

const PREFIXES: &str = "@prefix : <https://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
";

/// A union domain: x is a Bookshop or a Publisher, which neither bound can decide; y is a
/// Bookshop, so it is not a Publisher.
const UNION: &str = ":locatedIn a owl:ObjectProperty ;
    rdfs:domain [ a owl:Class ; owl:unionOf ( :Bookshop :Publisher ) ] .
:Bookshop a owl:Class . :Publisher a owl:Class . :Bookshop owl:disjointWith :Publisher .
:x :locatedIn :town ; rdfs:label \"Inkwell\" . :y a :Bookshop ; :locatedIn :town .
";

/// OWL 2 RL: the bounds agree.
const RL: &str = ":worksFor a owl:ObjectProperty ; rdfs:domain :Employee .
:Employee a owl:Class ; rdfs:subClassOf :Person . :Person a owl:Class .
:ann :worksFor :acme .
";

const INCONSISTENT: &str = ":B a owl:Class . :C a owl:Class . :B owl:disjointWith :C .
:x a owl:NamedIndividual , :B , :C .
";

fn write(dir: &Path, name: &str, body: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, format!("{PREFIXES}{body}")).expect("write");
    path.to_string_lossy().into_owned()
}

fn holos(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_holos"))
        .args(args)
        .output()
        .expect("run holos")
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("an exit code")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn the_text_report_lists_what_is_undecided() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", UNION);
    let out = holos(&["bounds", "--data", &file]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with("OWL 2 bounds: consistent"), "{text}");
    assert!(
        text.contains("undecided: 2 class and 0 property assertions"),
        "{text}"
    );
    assert!(
        text.contains("<https://example.org/x> a <https://example.org/Publisher>"),
        "{text}"
    );
    // y is a Bookshop, and Bookshop is disjoint from Publisher.
    assert!(
        !text.contains("<https://example.org/y> a <https://example.org/Publisher>"),
        "{text}"
    );
}

#[test]
fn an_rl_ontology_has_nothing_undecided() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", RL);
    let out = holos(&["bounds", "--data", &file]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(stdout(&out).contains("undecided: none"), "{}", stdout(&out));
    // The certain assertions as RDF.
    let out = holos(&["bounds", "--data", &file, "--format", "ttl"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let ttl = stdout(&out);
    assert!(
        ttl.contains("<https://example.org/Employee> , <https://example.org/Person>"),
        "{ttl}"
    );
}

#[test]
fn a_query_has_certain_and_undecided_answers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", UNION);
    let query = "PREFIX : <https://example.org/>
        PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
        SELECT ?x ?c WHERE { ?x a ?c ; :locatedIn :town }";
    let out = holos(&[
        "bounds", "--data", &file, "--query", query, "--format", "json",
    ]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["consistency"], "consistent");
    assert_eq!(
        json["query"]["certain"],
        serde_json::json!([{ "x": "<https://example.org/y>", "c": "<https://example.org/Bookshop>" }])
    );
    assert_eq!(
        json["query"]["undecided"],
        serde_json::json!([
            { "x": "<https://example.org/x>", "c": "<https://example.org/Bookshop>" },
            { "x": "<https://example.org/x>", "c": "<https://example.org/Publisher>" },
        ])
    );
    // Labels are in both models, so a query can ask for them.
    let ask = "PREFIX : <https://example.org/>
        PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
        ASK { ?s a :Publisher ; rdfs:label \"Inkwell\" }";
    let out = holos(&["bounds", "--data", &file, "--query", ask]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(
        stdout(&out).contains("answer: undecided"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn a_query_that_is_not_monotone_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", RL);
    for (query, what) in [
        (
            "SELECT ?x WHERE { ?x a ?c OPTIONAL { ?x ?p ?o } }",
            "OPTIONAL",
        ),
        (
            "SELECT ?x WHERE { ?x a ?c FILTER NOT EXISTS { ?x ?p ?o } }",
            "EXISTS",
        ),
        ("SELECT (COUNT(*) AS ?n) WHERE { ?x a ?c }", "GROUP BY"),
        ("SELECT ?x WHERE { ?x a ?c } LIMIT 1", "LIMIT"),
        (
            "CONSTRUCT { ?x a ?c } WHERE { ?x a ?c }",
            "only SELECT and ASK",
        ),
    ] {
        let out = holos(&["bounds", "--data", &file, "--query", query]);
        assert_eq!(code(&out), 1, "{query}");
        assert!(stderr(&out).contains(what), "{query}: {}", stderr(&out));
    }
}

#[test]
fn fail_on_inconsistency_gates_on_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", INCONSISTENT);
    let out = holos(&["bounds", "--data", &file]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("INCONSISTENT"), "{}", stdout(&out));
    assert!(stdout(&out).contains("DisjointClasses"), "{}", stdout(&out));
    let out = holos(&["bounds", "--data", &file, "--fail-on-inconsistency"]);
    assert_eq!(code(&out), 1);
    // Exit 2 when it cannot run, so that 1 means one thing.
    let out = holos(&["bounds", "--data", "missing.ttl", "--fail-on-inconsistency"]);
    assert_eq!(code(&out), 2);
    let consistent = write(dir.path(), "rl.ttl", RL);
    let out = holos(&["bounds", "--data", &consistent, "--fail-on-inconsistency"]);
    assert_eq!(code(&out), 0);
}

#[test]
fn the_json_report_has_both_bounds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", UNION);
    let out = holos(&["bounds", "--data", &file, "--format", "json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["exact"], false);
    assert_eq!(json["upperComplete"], true);
    assert_eq!(
        json["lower"]["classes"],
        serde_json::json!([["https://example.org/y", "https://example.org/Bookshop"]])
    );
    assert_eq!(
        json["undecided"]["classes"].as_array().map(Vec::len),
        Some(2)
    );
    assert!(json["lower"]["contradiction"].is_null());
}
