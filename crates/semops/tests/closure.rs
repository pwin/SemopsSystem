//! `semops closure`, on the modularisation workbook's collection (semops-closure's fixture).

use std::path::{Path, PathBuf};
use std::process::Command;

const ONT: &str = "https://example.org/ontologies/";

fn collection() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../semops-closure/tests/fixtures/collection")
}

fn semops(args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_semops"))
        .args(args)
        .current_dir(collection())
        .output()
        .expect("runs");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn check_passes_writes_and_locks_a_closure_that_verify_accepts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out = dir.path().join("hr");
    let lock = dir.path().join("hr.lock.json");
    let entry = format!("{ONT}hr/2026.1");
    let (code, stdout, stderr) = semops(&[
        "closure",
        "check",
        "--catalog",
        "catalog-v001.xml",
        "--policy",
        "import-policy.toml",
        "--entry",
        &entry,
        "--out",
        out.to_str().unwrap(),
        "--lock",
        lock.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.contains("PASS:"), "{stdout}");
    assert!(stdout.contains("closure: 74 triples"), "{stdout}");
    assert!(out.join("closure.trig").exists() && out.join("closure.ttl").exists());
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&lock).expect("lock")).expect("json");
    assert_eq!(written["lockfileVersion"], 3);
    assert_eq!(
        written["closure"]["canonical"].as_str().map(str::len),
        Some(64)
    );

    // A lock outside the collection still verifies against its catalogue.
    let (code, stdout, _) = semops(&[
        "closure",
        "verify",
        "--lock",
        lock.to_str().unwrap(),
        "--catalog",
        "catalog-v001.xml",
    ]);
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.contains("PASS:"), "{stdout}");
}

#[test]
fn a_rule_that_fails_exits_1_and_an_unresolved_import_2() {
    let entry = format!("{ONT}hr/2026.1");
    let (code, stdout, _) = semops(&[
        "closure",
        "check",
        "--catalog",
        "build/sandbox/cycle/catalog-v001.xml",
        "--policy",
        "import-policy.json",
        "--entry",
        &entry,
    ]);
    assert_eq!(code, 1, "{stdout}");
    assert!(stdout.contains("ERROR   CYCLE"), "{stdout}");
    assert!(stdout.contains("FAIL:"), "{stdout}");

    let (code, stdout, _) = semops(&[
        "closure",
        "check",
        "--catalog",
        "build/sandbox/unresolved/catalog-v001.xml",
        "--policy",
        "import-policy.json",
        "--entry",
        &entry,
        "--format",
        "json",
    ]);
    assert_eq!(code, 2, "{stdout}");
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(report["resolved"], false);
    assert_eq!(report["findings"][0]["rule"], "UNRESOLVED");
    assert_eq!(report["findings"][0]["module"], entry.as_str());
}

#[test]
fn verify_takes_the_workbook_tools_version_2_locks() {
    let (code, stdout, _) = semops(&[
        "closure",
        "verify",
        "--lock",
        "locks/hr-2026.2.lock.json",
        "--catalog",
        "catalog-v001.xml",
    ]);
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.contains("NOTE      lockfileVersion 2"), "{stdout}");
}

#[test]
fn catalog_writes_the_catalogue_from_the_release_headers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out = dir.path().join("catalog-v001.xml");
    let (code, stdout, _) = semops(&[
        "closure",
        "catalog",
        "--root",
        ".",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.contains("12 catalogue entries"), "{stdout}");
    assert!(stdout.contains("catalogue valid"), "{stdout}");
}

#[test]
fn a_policy_that_does_not_parse_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let policy = dir.path().join("policy.toml");
    std::fs::write(&policy, "policyVersion = 2\n[layers]\ncore = 1\n[series.\"x\"]\nlayer = \"kernel\"\nnamespace = \"x#\"\n")
        .expect("write");
    let (code, _, stderr) = semops(&[
        "closure",
        "check",
        "--catalog",
        "catalog-v001.xml",
        "--policy",
        policy.to_str().unwrap(),
        "--entry",
        "x",
    ]);
    assert_eq!(code, 2);
    assert!(stderr.contains("kernel"), "{stderr}");
}

/// Decision 0017, step 4: with the catalogue, a finding over the closure points at its
/// module's own file, where CI should annotate it, rather than at the merged closure.
#[test]
fn sarif_points_at_the_module_file_with_a_catalogue() {
    // The closure has no findings of its own (#159 took away a REA-022 it never deserved), so
    // one person in the data gives some: CNF-005 for each class it leaves unused, core's
    // Person among them, which core's module declares.
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path().join("data.ttl");
    std::fs::write(
        &data,
        "<https://example.org/data/alice> a <https://example.org/ontologies/people#Manager> .\n",
    )
    .expect("write");
    let data = data.to_str().expect("path").to_owned();
    let locate = |extra: &[&str]| -> (String, u64) {
        let mut args = vec![
            "check",
            "build/hr-2026.1/closure.trig",
            "--data",
            &data,
            "--format",
            "sarif",
            "--fail-on",
            "never",
        ];
        args.extend_from_slice(extra);
        let (_, stdout, stderr) = semops(&args);
        let sarif: serde_json::Value = serde_json::from_str(&stdout).expect(&stderr);
        let result = sarif["runs"][0]["results"]
            .as_array()
            .expect("results")
            .iter()
            .find(|r| {
                r["ruleId"] == "CNF-005"
                    && r["message"]["text"]
                        .as_str()
                        .is_some_and(|t| t.contains("core#Person "))
            })
            .expect("CNF-005 on core:Person");
        let location = &result["locations"][0]["physicalLocation"];
        (
            location["artifactLocation"]["uri"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            location["region"]["startLine"].as_u64().unwrap_or_default(),
        )
    };
    assert_eq!(
        locate(&["--catalog", "catalog-v001.xml"]),
        ("core/core-2026.1.ttl".to_owned(), 20)
    );
    assert_eq!(locate(&[]).0, "build/hr-2026.1/closure.trig");
}
