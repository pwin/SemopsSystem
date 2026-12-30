//! A project's own registry, queries and shapes in place of the embedded ones
//! ([`semops_checks::Checks::from_paths`]), as the Ontology Quality Suite's `--registry`,
//! `--sparql-dir` and `--shapes` give them (pwin/SemopsSystem#177).

use semops_checks::Checks;
use semops_checks::run::{self, Engine, Given, Selection};
use std::path::{Path, PathBuf};

const NS: &str = "https://semantechs.co.uk/ontology-quality/";

/// A house registry with one check, HOU-001: a class with no rdfs:comment.
fn house_registry() -> String {
    format!(
        r#"{{"namespace": "{NS}", "checks": [{{
            "id": "HOU-001", "category": "quality", "metric": "documentation",
            "default_severity": "Warning", "title": "Class without a comment",
            "description": "Every class says what it is for.",
            "remediation": "Add an rdfs:comment.",
            "cucumber_feature": "", "cucumber_scenario": ""}}]}}"#
    )
}

const HOUSE_QUERY: &str = "PREFIX oq: <https://semantechs.co.uk/ontology-quality/>
PREFIX owl: <http://www.w3.org/2002/07/owl#>
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
PREFIX sh: <http://www.w3.org/ns/shacl#>
CONSTRUCT {
  _:r a sh:ValidationResult ;
    sh:resultSeverity sh:Warning ;
    sh:focusNode ?c ;
    sh:resultPath rdfs:comment ;
    sh:sourceConstraintComponent oq:HOU-001 ;
    sh:resultMessage \"no comment\" .
}
WHERE { ?c a owl:Class . FILTER(isIRI(?c)) FILTER NOT EXISTS { ?c rdfs:comment ?x } }
";

const HOUSE_SHAPE: &str = "@prefix oq: <https://semantechs.co.uk/ontology-quality/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix sh: <http://www.w3.org/ns/shacl#> .
oq:HOU-001 a sh:NodeShape ;
    sh:targetClass owl:Class ;
    sh:property [ sh:path rdfs:comment ; sh:minCount 1 ; sh:severity sh:Warning ] .
";

/// Two classes, one with a comment; and a literal that is not an integer, which the embedded
/// DAT-001 would report.
const GRAPH: &str = "@prefix ex: <http://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
ex:Commented a owl:Class ; rdfs:comment \"Has one.\" .
ex:Bare a owl:Class .
ex:x ex:count \"many\"^^xsd:integer .
";

/// A fresh directory holding the house registry, a `sparql/` and a `shapes/`.
fn house(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("semops-house-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sparql/quality")).expect("dir");
    std::fs::create_dir_all(dir.join("shapes")).expect("dir");
    std::fs::write(dir.join("registry.json"), house_registry()).expect("write");
    std::fs::write(dir.join("sparql/quality/HOU-001.rq"), HOUSE_QUERY).expect("write");
    std::fs::write(dir.join("shapes/house.ttl"), HOUSE_SHAPE).expect("write");
    dir
}

fn triples() -> Vec<oxrdf::Triple> {
    oxrdfio::RdfParser::from_format(oxrdfio::RdfFormat::Turtle)
        .for_slice(GRAPH.as_bytes())
        .map(|q| q.map(oxrdf::Triple::from))
        .collect::<Result<_, _>>()
        .expect("parses")
}

fn findings(checks: &Checks, engine: Engine) -> Vec<(String, String)> {
    let run =
        run::check_selected(&triples(), None, checks, engine, &Selection::all()).expect("runs");
    let mut out: Vec<(String, String)> = run
        .findings
        .iter()
        .map(|f| {
            (
                f.check_id.clone().unwrap_or_else(|| "?".into()),
                f.focus_node.clone(),
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn a_house_query_runs_under_its_own_registry() {
    let dir = house("query");
    let sparql = dir.join("sparql");
    let checks = Checks::from_paths(Some(&dir.join("registry.json")), None, &[sparql.as_path()])
        .expect("reads");
    assert_eq!(checks.queries.len(), 1);
    assert_eq!(
        findings(&checks, Engine::Sparql),
        [("HOU-001".to_owned(), "http://example.org/Bare".to_owned())]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_house_shape_runs_under_its_own_registry() {
    let dir = house("shape");
    let checks = Checks::from_paths(
        Some(&dir.join("registry.json")),
        Some(&dir.join("shapes")),
        &[],
    )
    .expect("reads");
    assert_eq!(checks.shapes.len(), 1);
    assert_eq!(
        findings(&checks, Engine::Shacl),
        [("HOU-001".to_owned(), "http://example.org/Bare".to_owned())]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_embedded_native_checks_stay_out_of_a_registry_without_them() {
    // The graph has an ill-typed integer, which the embedded DAT-001 reports, but the house
    // registry has no DAT-001: nothing reports it, and no finding comes back without a check.
    let dir = house("native");
    let sparql = dir.join("sparql");
    let checks = Checks::from_paths(
        Some(&dir.join("registry.json")),
        Some(&dir.join("shapes")),
        &[sparql.as_path()],
    )
    .expect("reads");
    // The query and the shape report the same path, so under both they merge into one.
    let found = findings(&checks, Engine::Both);
    assert_eq!(
        found,
        [("HOU-001".to_owned(), "http://example.org/Bare".to_owned())]
    );
    // The embedded checks do report it.
    let builtin = findings(&Checks::builtin(), Engine::Both);
    assert!(builtin.iter().any(|(id, _)| id == "DAT-001"), "{builtin:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_house_check_runs_and_not_run_says_so() {
    let dir = house("coverage");
    let sparql = dir.join("sparql");
    let checks = Checks::from_paths(Some(&dir.join("registry.json")), None, &[sparql.as_path()])
        .expect("reads");
    let skipped =
        run::not_run_selected(&checks, Engine::Sparql, Given::default(), &Selection::all())
            .expect("coverage");
    assert!(skipped.is_empty(), "{skipped:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_missing_directory_or_a_bad_registry_is_an_error() {
    assert!(Checks::from_paths(None, Some(Path::new("no/such/shapes")), &[]).is_err());
    let dir = house("bad");
    std::fs::write(dir.join("registry.json"), "{\"checks\": 1}").expect("write");
    let err = Checks::from_paths(Some(&dir.join("registry.json")), None, &[])
        .expect_err("not a registry");
    assert!(err.contains("registry.json"), "{err}");
    let _ = std::fs::remove_dir_all(dir);
}
