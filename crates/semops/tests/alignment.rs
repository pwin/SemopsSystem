//! `semops prefix-alignment`, as the suite's `tarql-prefix-alignment` runs: the same report,
//! and an exit status that fails only when asked to.

use std::path::PathBuf;
use std::process::Command;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../semops-checks/tests/fixtures/tarql")
}

/// Runs `semops` from the fixtures folder, so paths read as the suite's run gave them.
fn semops(args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_semops"))
        .args(args)
        .current_dir(fixtures())
        .output()
        .expect("semops runs");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).expect("utf8"),
        String::from_utf8(output.stderr).expect("utf8"),
    )
}

#[test]
fn the_report_is_the_suite_tools() {
    let (code, stdout, _) = semops(&[
        "prefix-alignment",
        "--queries",
        "drift",
        "facts",
        "alignment",
        "--ontology",
        "ontology.ttl",
    ]);
    assert_eq!(code, 0, "a report, not a gate, without --fail-on-mismatch");
    let expected: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("expected/alignment.json")).expect("expected"),
    )
    .expect("json");
    // The suite's report, then the IRIs the WHERE clauses name, which its tool does not read.
    assert_eq!(
        stdout.trim_end(),
        format!(
            "{}\n1 IRI(s) named in a WHERE clause but not declared in the ontology set:\n  \
             [undeclared_iri] alignment/holders_to_rdf.rq: <https://example.org/catalogue/Lender>",
            expected["text"].as_str().expect("text")
        )
    );
}

#[test]
fn it_fails_only_when_asked_and_reads_json_too() {
    let (code, stdout, stderr) = semops(&[
        "prefix-alignment",
        "--queries",
        "alignment",
        "--ontology",
        "ontology.ttl",
        "--fail-on-mismatch",
        "--format",
        "json",
        "--verbose",
    ]);
    assert_eq!(code, 1);
    assert!(stderr.contains("alignment/holders_to_rdf.rq"), "{stderr}");
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(report["is_clean"], false);
    assert_eq!(
        report["prefix_misalignments"][0]["kind"],
        "prefix_name_mismatch"
    );
    assert_eq!(
        report["undeclared_terms"][0]["term"],
        "https://example.org/catalogue/branch"
    );
    assert_eq!(
        report["undeclared_iris"][0]["iri"],
        "https://example.org/catalogue/Lender"
    );
    assert_eq!(report["unparsed_queries"], serde_json::json!([]));
    // Leaving the prefix out leaves the undeclared property, so it still fails.
    let (code, stdout, _) = semops(&[
        "prefix-alignment",
        "--queries",
        "alignment",
        "--ontology",
        ".",
        "--ignore-prefix",
        "catalogue",
        "--fail-on-mismatch",
    ]);
    assert_eq!(code, 1);
    assert!(!stdout.contains("prefix_name_mismatch"), "{stdout}");
    assert!(stdout.contains("[undeclared_property] https://example.org/catalogue/branch"));
}

#[test]
fn a_file_that_cannot_be_read_is_exit_2() {
    let (code, _, stderr) = semops(&[
        "prefix-alignment",
        "--queries",
        "drift",
        "--ontology",
        "missing.ttl",
    ]);
    assert_eq!(code, 2);
    assert!(stderr.contains("missing.ttl"), "{stderr}");
}
