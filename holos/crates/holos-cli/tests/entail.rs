//! `holos entail` as a build sees it: its exit status, and its report.
//!
//! `entail --entail-profile owl-rl` found an inconsistency, printed it, and exited 0, so a
//! gate built on it passed an inconsistent ontology. These run the real binary.

use std::path::Path;
use std::process::{Command, Output};

const PREFIXES: &str = "@prefix ex: <http://example.com/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
";

/// `ex:p`'s domain puts `ex:x` in `ex:A`, which is disjoint with `ex:B`, its asserted type.
const INCONSISTENT: &str = "ex:A a owl:Class . ex:B a owl:Class . ex:A owl:disjointWith ex:B .
ex:p rdfs:domain ex:A .
ex:x a ex:B ; ex:p ex:y .
";

const CONSISTENT: &str = "ex:A a owl:Class . ex:B a owl:Class . ex:A owl:disjointWith ex:B .
ex:p rdfs:domain ex:A .
ex:x ex:p ex:y .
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

struct Files {
    _dir: tempfile::TempDir,
    inconsistent: String,
    consistent: String,
}

fn files() -> Files {
    let dir = tempfile::tempdir().expect("temp dir");
    Files {
        inconsistent: write(dir.path(), "bad.ttl", INCONSISTENT),
        consistent: write(dir.path(), "ok.ttl", CONSISTENT),
        _dir: dir,
    }
}

fn entail(data: &str, extra: &[&str]) -> Output {
    let mut args = vec!["entail", "--data", data];
    args.extend_from_slice(extra);
    holos(&args)
}

const OWL_RL: [&str; 2] = ["--entail-profile", "owl-rl"];

#[test]
fn an_inconsistency_exits_1_under_fail_on_inconsistency() {
    let f = files();
    let gate = [&OWL_RL[..], &["--fail-on-inconsistency"]].concat();

    let bad = entail(&f.inconsistent, &gate);
    assert_eq!(code(&bad), 1, "{}", stderr(&bad));
    assert!(
        stdout(&bad).contains("cax-dw"),
        "the clash is still reported"
    );

    let good = entail(&f.consistent, &gate);
    assert_eq!(code(&good), 0, "{}", stderr(&good));
    assert!(stdout(&good).contains("inconsistencies  0"));
}

#[test]
fn without_the_flag_an_inconsistency_exits_0_and_says_so() {
    let f = files();
    let output = entail(&f.inconsistent, &OWL_RL);
    assert_eq!(
        code(&output),
        0,
        "unchanged for a caller that only materialises"
    );
    assert!(
        stderr(&output).contains("--fail-on-inconsistency makes it 1"),
        "the exit status it did not give is named: {}",
        stderr(&output)
    );
    // Nothing to say about a consistent one.
    let quiet = entail(&f.consistent, &OWL_RL);
    assert!(!stderr(&quiet).contains("note:"), "{}", stderr(&quiet));
}

#[test]
fn the_json_report_carries_the_clashes() {
    let f = files();
    let output = entail(
        &f.inconsistent,
        &[&OWL_RL[..], &["--format", "json"]].concat(),
    );
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let report: serde_json::Value = serde_json::from_str(&stdout(&output))
        .unwrap_or_else(|e| panic!("stdout is JSON ({e}): {}", stdout(&output)));
    assert_eq!(report["profile"], "owl-rl");
    assert_eq!(report["graph"], "https://holos.dev/ns#entailed");
    assert_eq!(report["consistencyChecked"], true);
    assert_eq!(report["inconsistencyCount"], 1);
    let clashes = report["inconsistencies"].as_array().expect("an array");
    assert_eq!(clashes.len(), 1);
    assert_eq!(clashes[0]["rule"], "cax-dw");
    // The terms the rule matched, and the triples it rests on, with where they came from.
    assert_eq!(clashes[0]["terms"].as_array().map(Vec::len), Some(3));
    let premises = clashes[0]["premises"].as_array().expect("premises");
    assert_eq!(premises.len(), 3, "{premises:?}");
    assert!(premises.iter().all(|p| p["triple"].as_str().is_some()
        && ["asserted", "entailed", "implied"].contains(&p["status"].as_str().unwrap())));
    assert!(premises[2]["triple"]
        .as_str()
        .unwrap()
        .contains("disjointWith"));
    assert!(clashes[0]["message"]
        .as_str()
        .unwrap()
        .contains("example.com/x"));
    assert!(report["added"].as_u64().unwrap() > 0);
    assert!(report["quadsAfter"].as_u64() > report["quadsBefore"].as_u64());
}

#[test]
fn rdfs_says_the_consistency_was_not_checked() {
    let f = files();
    let text = entail(&f.inconsistent, &[]);
    assert_eq!(code(&text), 0);
    assert!(stdout(&text).contains("not checked"), "{}", stdout(&text));

    let json = entail(&f.inconsistent, &["--format", "json"]);
    let report: serde_json::Value = serde_json::from_str(&stdout(&json)).expect("JSON");
    assert_eq!(report["profile"], "rdfs");
    assert_eq!(report["consistencyChecked"], false);
    assert!(
        report["inconsistencyCount"].is_null(),
        "not 0, which would read as consistent"
    );
}

#[test]
fn a_gate_that_could_never_fail_is_refused() {
    let f = files();
    let output = entail(&f.inconsistent, &["--fail-on-inconsistency"]);
    assert_eq!(code(&output), 2, "RDFS finds no inconsistency to fail on");
    assert!(stderr(&output).contains("needs --entail-profile owl-rl"));
}

#[test]
fn under_the_gate_a_run_that_fails_exits_2_not_1() {
    let missing = "no-such-file.ttl";
    let gated = entail(
        missing,
        &[&OWL_RL[..], &["--fail-on-inconsistency"]].concat(),
    );
    assert_eq!(code(&gated), 2, "1 would read as an inconsistency");
    // Unchanged without it: every failure was 1.
    assert_eq!(code(&entail(missing, &OWL_RL)), 1);
}

#[test]
fn dump_refuses_the_json_report_format() {
    let f = files();
    let output = holos(&["dump", "--data", &f.consistent, "--format", "json"]);
    assert_ne!(code(&output), 0);
    assert!(
        stderr(&output).contains("`entail`'s report"),
        "{}",
        stderr(&output)
    );
}
