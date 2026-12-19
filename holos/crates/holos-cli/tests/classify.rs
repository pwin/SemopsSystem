//! `holos classify` as a build sees it: the hierarchy in each format, and its exit status.

use std::path::Path;
use std::process::{Command, Output};

const PREFIXES: &str = "@prefix : <https://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
";

/// Mother ⊑ Woman ⊓ ∃hasChild.Person, Parent ≡ Person ⊓ ∃hasChild.Person: Mother is a
/// Parent, which only the definition says.
const FAMILY: &str = ":hasChild a owl:ObjectProperty .
:Person a owl:Class . :Woman a owl:Class ; rdfs:subClassOf :Person .
:Parent a owl:Class ; owl:equivalentClass [ a owl:Class ; owl:intersectionOf ( :Person
    [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] ) ] .
:Mother a owl:Class ; rdfs:subClassOf :Woman ,
    [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] .
:ann a owl:NamedIndividual , :Mother .
";

const UNSATISFIABLE: &str = ":B a owl:Class . :C a owl:Class . :B owl:disjointWith :C .
:A a owl:Class ; rdfs:subClassOf :B , :C .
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

#[test]
fn the_text_report_gives_the_direct_superclasses_and_types() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", FAMILY);
    let out = holos(&["classify", "--data", &file]);
    assert_eq!(code(&out), 0);
    let text = stdout(&out);
    assert!(
        text.starts_with("OWL 2 EL classification: consistent, 4 classes, complete"),
        "{text}"
    );
    assert!(
        text.contains("<https://example.org/Mother> ⊑ <https://example.org/Parent>, <https://example.org/Woman>"),
        "{text}"
    );
    assert!(
        text.contains("<https://example.org/ann>: <https://example.org/Mother>"),
        "{text}"
    );
}

#[test]
fn tsv_has_one_direct_subsumption_a_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", FAMILY);
    let text = stdout(&holos(&["classify", "--data", &file, "--format", "tsv"]));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "https://example.org/Mother\thttps://example.org/Parent",
            "https://example.org/Mother\thttps://example.org/Woman",
            "https://example.org/Parent\thttps://example.org/Person",
            "https://example.org/Woman\thttps://example.org/Person",
        ]
    );
}

#[test]
fn ttl_is_the_inferred_hierarchy_as_rdf() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", FAMILY);
    let text = stdout(&holos(&["classify", "--data", &file, "--format", "ttl"]));
    assert!(
        text.contains("<https://example.org/Mother> rdfs:subClassOf <https://example.org/Parent>"),
        "{text}"
    );
    assert!(
        text.contains("<https://example.org/ann> a <https://example.org/Mother>"),
        "{text}"
    );
}

#[test]
fn json_has_the_whole_result() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", UNSATISFIABLE);
    let out = holos(&["classify", "--data", &file, "--format", "json"]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON");
    assert_eq!(json["consistent"], true);
    assert_eq!(json["complete"], true);
    assert_eq!(
        json["unsatisfiable"],
        serde_json::json!(["https://example.org/A"])
    );
}

#[test]
fn fail_on_unsatisfiable_exits_1_for_an_unsatisfiable_class_or_an_inconsistency() {
    let dir = tempfile::tempdir().expect("tempdir");
    let family = write(dir.path(), "family.ttl", FAMILY);
    let unsat = write(dir.path(), "unsat.ttl", UNSATISFIABLE);
    let inconsistent = write(dir.path(), "inconsistent.ttl", INCONSISTENT);
    assert_eq!(
        code(&holos(&[
            "classify",
            "--data",
            &family,
            "--fail-on-unsatisfiable"
        ])),
        0
    );
    assert_eq!(
        code(&holos(&[
            "classify",
            "--data",
            &unsat,
            "--fail-on-unsatisfiable"
        ])),
        1
    );
    let out = holos(&[
        "classify",
        "--data",
        &inconsistent,
        "--fail-on-unsatisfiable",
    ]);
    assert_eq!(code(&out), 1);
    assert!(stdout(&out).contains("INCONSISTENT"));
    // Without the flag, both are answers, not failures.
    assert_eq!(code(&holos(&["classify", "--data", &unsat])), 0);
}

#[test]
fn an_ontology_outside_el_is_reported_as_possibly_incomplete() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(
        dir.path(),
        "o.ttl",
        ":r a owl:ObjectProperty . :A a owl:Class . :B a owl:Class .
         :A rdfs:subClassOf [ a owl:Restriction ; owl:onProperty :r ; owl:allValuesFrom :B ] .",
    );
    let text = stdout(&holos(&["classify", "--data", &file]));
    assert!(text.contains("possibly incomplete"), "{text}");
    assert!(
        text.contains("1 axiom outside OWL 2 EL was left out"),
        "{text}"
    );
}
