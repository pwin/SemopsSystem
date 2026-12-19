//! `holos profile` as a build sees it: its verdicts, its exit status, and its JSON.
//!
//! SemopsSystem #113: what the SPARQL course needs to drop ROBOT's `validate-profile` —
//! the four verdicts, each violation with its axiom and rule, and a non-zero exit when a
//! file that must be in a profile is not. These run the real binary.

use std::path::Path;
use std::process::{Command, Output};

const PREFIXES: &str = "@prefix ex: <http://example.com/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
";

/// In OWL 2 DL; outside EL, QL and RL for its union domain alone.
const UNION_DOMAIN: &str = "ex:p a owl:ObjectProperty . ex:A a owl:Class . ex:B a owl:Class .
ex:p rdfs:domain [ a owl:Class ; owl:unionOf ( ex:A ex:B ) ] .
";

/// Outside OWL 2 DL: `ex:B` is used as a class and never declared.
const UNDECLARED: &str = "ex:A a owl:Class . ex:A rdfs:subClassOf ex:B .\n";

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
fn the_report_gives_four_verdicts_and_each_violations_axiom() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", UNION_DOMAIN);
    let out = holos(&["profile", "--data", &file]);
    assert_eq!(code(&out), 0, "a report alone exits 0");
    let text = stdout(&out);
    assert!(text.contains("OWL 2 DL: in profile"), "{text}");
    for p in ["EL", "QL", "RL"] {
        assert!(
            text.contains(&format!("OWL 2 {p}: not in profile: 1 violation")),
            "{text}"
        );
    }
    assert!(
        text.contains("[ObjectPropertyDomain(<http://example.com/p> ObjectUnionOf("),
        "{text}"
    );
}

#[test]
fn require_exits_1_when_a_profile_is_not_met_and_0_when_it_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", UNION_DOMAIN);
    assert_eq!(
        code(&holos(&["profile", "--data", &file, "--require", "DL"])),
        0
    );
    let out = holos(&[
        "profile",
        "--data",
        &file,
        "--require",
        "DL",
        "--require",
        "rl",
    ]);
    assert_eq!(code(&out), 1);
    assert!(String::from_utf8_lossy(&out.stderr).contains("not in the required profile: RL"));
}

#[test]
fn a_file_outside_dl_is_outside_every_profile() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", UNDECLARED);
    let out = holos(&["profile", "--data", &file, "--require", "EL"]);
    assert_eq!(code(&out), 1);
    let text = stdout(&out);
    assert!(
        text.contains("OWL 2 DL: not in profile: 1 violation"),
        "{text}"
    );
    assert!(
        text.contains("undeclared: <http://example.com/B> is used as a class"),
        "{text}"
    );
    assert!(
        text.contains("OWL 2 EL: not in profile: it is not in OWL 2 DL"),
        "{text}"
    );
}

#[test]
fn the_json_report_has_each_profile_and_the_counts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = write(dir.path(), "o.ttl", UNION_DOMAIN);
    let out = holos(&[
        "profile",
        "--data",
        &file,
        "--format",
        "json",
        "--require",
        "QL",
    ]);
    assert_eq!(code(&out), 1);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON");
    assert_eq!(json["profiles"]["DL"]["inProfile"], true);
    assert_eq!(json["profiles"]["QL"]["inProfile"], false);
    let violation = &json["profiles"]["QL"]["violations"][0];
    assert_eq!(violation["rule"], "superclass");
    assert!(violation["axiom"]
        .as_str()
        .unwrap()
        .starts_with("ObjectPropertyDomain("));
    assert_eq!(json["unparsed"], 0);
    assert_eq!(json["requirementsMet"], false);
    assert_eq!(json["required"], serde_json::json!(["QL"]));
}

#[test]
fn several_files_are_one_graph() {
    // The class declaration in one file, its use in the other: in OWL 2 DL together only.
    let dir = tempfile::tempdir().expect("tempdir");
    let a = write(
        dir.path(),
        "a.ttl",
        "ex:A a owl:Class . ex:B a owl:Class .\n",
    );
    let b = write(dir.path(), "b.ttl", "ex:A rdfs:subClassOf ex:B .\n");
    assert_eq!(
        code(&holos(&["profile", "--data", &b, "--require", "DL"])),
        1
    );
    assert_eq!(
        code(&holos(&[
            "profile",
            "--data",
            &a,
            "--data",
            &b,
            "--require",
            "DL"
        ])),
        0
    );
}

#[test]
fn an_unreadable_file_or_profile_name_is_exit_2_under_require() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bad = dir.path().join("bad.ttl");
    std::fs::write(&bad, "ex:a ex:b").expect("write");
    let bad = bad.to_string_lossy().into_owned();
    assert_eq!(
        code(&holos(&["profile", "--data", &bad, "--require", "DL"])),
        2
    );
    let good = write(dir.path(), "o.ttl", UNION_DOMAIN);
    assert_eq!(
        code(&holos(&["profile", "--data", &good, "--require", "XL"])),
        2
    );
}
