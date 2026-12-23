//! `semops check` as a CI gate sees it: exit status, and the three report formats.

use std::path::PathBuf;
use std::process::Command;

fn fixture(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../semops-checks/tests/fixtures")
        .join(path)
}

fn semops(args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_semops"))
        .args(args)
        .output()
        .expect("semops runs");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).expect("utf8"),
        String::from_utf8(output.stderr).expect("utf8"),
    )
}

#[test]
fn findings_at_the_threshold_fail_the_run() {
    let domain = fixture("ontology/domain.ttl");
    let domain = domain.to_str().expect("path");
    let (code, stdout, _) = semops(&["check", domain]);
    assert_eq!(code, 1, "domain.ttl has violations");
    assert!(stdout.contains("70 findings:"), "{stdout}");
    let (code, _, _) = semops(&["check", domain, "--fail-on", "never"]);
    assert_eq!(code, 0);
}

#[test]
fn a_clean_graph_passes() {
    let dir = std::env::temp_dir().join(format!("semops-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let clean = dir.join("clean.ttl");
    std::fs::write(
        &clean,
        "@prefix owl: <http://www.w3.org/2002/07/owl#> .\n\
         @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .\n\
         @prefix skos: <http://www.w3.org/2004/02/skos/core#> .\n\
         <https://example.org/o> a owl:Ontology ; owl:versionInfo \"1\" ;\n\
           owl:versionIRI <https://example.org/o/1> ; rdfs:label \"O\"@en ;\n\
           rdfs:comment \"An ontology.\"@en .\n",
    )
    .expect("write");
    let (code, stdout, stderr) = semops(&[
        "check",
        clean.to_str().expect("path"),
        "--fail-on",
        "Violation",
    ]);
    assert_eq!(code, 0, "{stdout}{stderr}");
}

/// Warnings, VOC-001's among them, and no Violation: the graph `semops-checks`'s
/// `tests/severity.rs` holds to that.
const NO_VIOLATION: &str = "@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix skos: <http://www.w3.org/2004/02/skos/core#> .
<https://example.org/o> a owl:Ontology ; owl:versionInfo \"1\" ;
  owl:versionIRI <https://example.org/o/1> ; rdfs:label \"O\"@en ;
  rdfs:comment \"An ontology.\"@en .
<https://example.org/A> a owl:Class ; rdfs:label \"A\"@en ;
  skos:definition \"An A.\"@en ; rdfs:comment \"An A.\"@en ;
  rdfs:subClassOf <https://example.org/Missing> .
";

#[test]
fn a_severity_set_per_check_moves_the_gate() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("module.ttl");
    std::fs::write(&path, NO_VIOLATION).expect("write");
    let file = path.to_str().expect("path");

    let (code, stdout, stderr) = semops(&["check", file]);
    assert_eq!(
        code, 0,
        "a Warning passes a gate on Violations: {stdout}{stderr}"
    );

    let (code, stdout, _) = semops(&["check", file, "--severity", "VOC-001=Violation"]);
    assert_eq!(code, 1, "{stdout}");
    assert!(stdout.contains("Violation VOC-001"), "{stdout}");

    // Every format carries it, JSON included.
    let (_, json, _) = semops(&[
        "check",
        file,
        "--format",
        "json",
        "--severity",
        "VOC-001=violation",
    ]);
    let findings: Vec<serde_json::Value> = serde_json::from_str(&json).expect("a JSON array");
    let voc: Vec<_> = findings
        .iter()
        .filter(|f| f["check_id"] == "VOC-001")
        .collect();
    assert!(!voc.is_empty());
    assert!(voc.iter().all(|f| f["severity"] == "Violation"));
    assert_eq!(
        findings[0]["check_id"], "VOC-001",
        "ordered first, as a Violation"
    );
}

#[test]
fn an_unknown_check_in_severity_is_an_error() {
    let domain = fixture("ontology/domain.ttl");
    let domain = domain.to_str().expect("path");
    let (code, _, stderr) = semops(&["check", domain, "--severity", "VOC-01=Violation"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("VOC-01 is not a check in this registry -- did you mean VOC-001?"),
        "{stderr}"
    );
    let (code, _, stderr) = semops(&["check", domain, "--severity", "VOC-001"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("ID=LEVEL"), "{stderr}");
}

#[test]
fn json_and_csv_carry_every_finding() {
    let data = fixture("gist_patterns/data.ttl");
    let ontology = fixture("gist_patterns/ontology.ttl");
    let files = [
        ontology.to_str().expect("path"),
        data.to_str().expect("path"),
    ];
    let (_, json, _) = semops(&["check", files[0], files[1], "--format", "json"]);
    let findings: Vec<serde_json::Value> = serde_json::from_str(&json).expect("a JSON array");
    assert_eq!(findings.len(), 16);
    assert!(findings.iter().all(|f| f["check_id"].is_string()));
    let (_, csv, _) = semops(&["check", files[0], files[1], "--format", "csv"]);
    let mut lines = csv.lines();
    assert!(
        lines
            .next()
            .expect("header")
            .starts_with("check_id,category,title,severity,")
    );
    assert_eq!(csv.lines().count(), 17);
}

#[test]
fn each_engine_finds_what_the_suite_finds_with_it() {
    let domain = fixture("ontology/domain.ttl");
    let domain = domain.to_str().expect("path");
    for engine in ["both", "sparql", "shacl"] {
        let (code, stdout, stderr) = semops(&["check", domain, "--engine", engine]);
        assert_eq!(code, 1, "{engine}: {stderr}");
        let expected = if engine == "shacl" {
            "60 findings:"
        } else {
            "70 findings:"
        };
        assert!(stdout.contains(expected), "{engine}: {stdout}");
    }
}

#[test]
fn a_file_that_cannot_be_read_is_exit_2() {
    let (code, _, stderr) = semops(&["check", "no-such-file.ttl"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("no-such-file.ttl"), "{stderr}");
}

#[test]
fn the_registry_can_be_listed() {
    let (code, stdout, _) = semops(&["check", "--list"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("STR-001"));
    assert!(stdout.contains("61 checks"));
    // Each check says how it runs, and the ones nothing runs say so, with the reason.
    let row = |id: &str| {
        stdout
            .lines()
            .find(|l| l.starts_with(id))
            .unwrap_or_else(|| panic!("{id} listed"))
            .to_owned()
    };
    assert!(
        row("STR-001").contains(" sparql+shacl "),
        "{}",
        row("STR-001")
    );
    assert!(row("VOC-001").contains(" native "), "{}", row("VOC-001"));
    assert!(
        row("TQL-004").contains(" with --queries "),
        "{}",
        row("TQL-004")
    );
    assert!(
        row("CNF-003").contains(" with --data/--queries "),
        "{}",
        row("CNF-003")
    );
    assert!(
        stdout.contains(
            "61 run (5 of them only with --data or --queries, 5 only with --queries), 0 do not."
        ),
        "{stdout}"
    );
}

#[test]
fn junit_skips_the_checks_that_do_not_run() {
    let domain = fixture("ontology/domain.ttl");
    let domain = domain.to_str().expect("path");
    let case = |xml: &str, id: &str| -> String {
        let start = xml.find(&format!("name=\"{id}:")).expect(id);
        let end = start + xml[start..].find("</testcase>").expect("closed");
        xml[start..end].to_owned()
    };
    let (_, xml, _) = semops(&["check", domain, "--format", "junit"]);
    assert!(
        xml.contains("skipped=\"10\""),
        "the five TQL checks that need --queries, and the five CNF checks that need --data"
    );
    assert!(case(&xml, "CNF-003").contains("<skipped message=\"compares a data graph"));
    // With the data given apart, CNF runs and only the five TQL checks are skipped.
    let ontology = fixture("conformance/ontology.ttl");
    let data = fixture("conformance/data.ttl");
    let (_, with_data, _) = semops(&[
        "check",
        ontology.to_str().expect("path"),
        "--data",
        data.to_str().expect("path"),
        "--format",
        "junit",
    ]);
    assert!(with_data.contains("skipped=\"5\""), "{with_data}");
    assert!(!case(&with_data, "CNF-003").contains("<skipped"));
    assert!(case(&xml, "TQL-004").contains("<skipped message=\"reads TARQL query files"));
    assert!(
        !case(&xml, "VOC-001").contains("<skipped"),
        "native code runs under every engine"
    );
    // A check with only a query does not run when only the shapes do.
    let (_, xml, _) = semops(&["check", domain, "--format", "junit", "--engine", "shacl"]);
    assert!(case(&xml, "STR-005").contains("<skipped message=\"has no SHACL formulation"));
    assert!(!case(&xml, "STR-001").contains("<skipped"));
}

#[test]
fn junit_has_a_case_per_check_failed_by_findings_at_the_gate() {
    let domain = fixture("ontology/domain.ttl");
    let domain = domain.to_str().expect("path");
    let (code, xml, _) = semops(&["check", domain, "--format", "junit"]);
    assert_eq!(
        code, 1,
        "the exit status follows --fail-on, whatever the format"
    );
    assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert_eq!(xml.matches("<testcase ").count(), 61, "one case per check");
    assert!(xml.contains("<testsuites name=\"semops check\" tests=\"61\""));
    // Every <failure> is a Violation at the default gate; warnings go to system-out.
    let failures = xml.matches("<failure ").count();
    assert!(failures > 0);
    assert!(xml.matches("<failure type=\"Violation\"").count() == failures);
    assert!(xml.contains("<system-out>"));
    assert!(xml.contains(&format!("failures=\"{failures}\"")));
    // With no gate, nothing fails.
    let (code, xml, _) = semops(&["check", domain, "--format", "junit", "--fail-on", "never"]);
    assert_eq!(code, 0);
    assert_eq!(xml.matches("<failure ").count(), 0);
}

#[test]
fn sarif_carries_every_finding_with_a_rule_and_a_place() {
    let data = fixture("gist_patterns/data.ttl");
    let ontology = fixture("gist_patterns/ontology.ttl");
    let files = [
        ontology.to_str().expect("path"),
        data.to_str().expect("path"),
    ];
    let (_, out, _) = semops(&["check", files[0], files[1], "--format", "sarif"]);
    let sarif: serde_json::Value = serde_json::from_str(&out).expect("SARIF is JSON");
    assert_eq!(sarif["version"], "2.1.0");
    let run = &sarif["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], "semops");
    let rules = run["tool"]["driver"]["rules"].as_array().expect("rules");
    assert_eq!(rules.len(), 61);
    assert_eq!(run["invocations"][0]["executionSuccessful"], true);
    let results = run["results"].as_array().expect("results");
    assert_eq!(results.len(), 16, "the same findings --format json gives");
    for r in results {
        assert!(["error", "warning", "note"].contains(&r["level"].as_str().expect("level")));
        let rule = r["ruleIndex"].as_u64().expect("a registered rule") as usize;
        assert_eq!(rules[rule]["id"], r["ruleId"]);
        let location = &r["locations"][0];
        let uri = location["physicalLocation"]["artifactLocation"]["uri"]
            .as_str()
            .expect("uri");
        assert!(uri.ends_with(".ttl") && !uri.contains('\\'), "{uri}");
        assert!(location["logicalLocations"][0]["fullyQualifiedName"].is_string());
        assert!(r["partialFingerprints"]["semopsFinding/v1"].is_string());
    }
    // Named nodes are placed on the line that first writes them.
    assert!(
        results
            .iter()
            .any(|r| r["locations"][0]["physicalLocation"]["region"]["startLine"].is_u64())
    );
}

fn diff_fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../semops-checks/tests/fixtures/diff")
        .join(name)
        .to_str()
        .expect("path")
        .to_owned()
}

#[test]
fn diff_suggests_a_bump_and_gates_on_it() {
    let (v1, major) = (diff_fixture("v1.ttl"), diff_fixture("v2-major.ttl"));
    let (code, text, _) = semops(&["diff", &v1, &major]);
    assert_eq!(code, 0, "--fail-on defaults to never, as in the suite");
    assert!(text.contains("Removed classes [MAJOR]:"), "{text}");
    assert!(
        text.trim_end().ends_with("Suggested version bump: MAJOR"),
        "{text}"
    );
    let (code, _, _) = semops(&["diff", &v1, &major, "--fail-on", "major"]);
    assert_eq!(code, 1);
    let patch = diff_fixture("v2-patch.ttl");
    let (code, json, _) = semops(&[
        "diff",
        &v1,
        &patch,
        "--format",
        "json",
        "--fail-on",
        "minor",
    ]);
    assert_eq!(code, 0, "a patch is below minor");
    let value: serde_json::Value = serde_json::from_str(&json).expect("JSON");
    assert_eq!(value["bump"], "patch");
    let (code, _, stderr) = semops(&["diff", &v1, "no-such-file.ttl"]);
    assert_eq!(code, 2, "{stderr}");
}

/// #58: a release's version claims, checked against the change.
#[test]
fn diff_checks_the_version_claims_and_fails_on_them_when_gating() {
    let (v1, patch) = (
        diff_fixture("claims/v1.ttl"),
        diff_fixture("claims/v2-minor-as-patch.ttl"),
    );
    let (code, text, _) = semops(&["diff", &v1, &patch]);
    assert_eq!(code, 0, "nothing gates without --fail-on");
    assert!(
        text.contains("Version claims the change does not bear out:"),
        "{text}"
    );
    // A minor change with a patch-sized version step: under the threshold, but a claim fails.
    let (code, json, _) = semops(&[
        "diff",
        &v1,
        &patch,
        "--format",
        "json",
        "--fail-on",
        "major",
    ]);
    assert_eq!(code, 1);
    let value: serde_json::Value = serde_json::from_str(&json).expect("JSON");
    assert_eq!(value["version_claims"][0]["kind"], "version-step");
    let honest = diff_fixture("claims/v2-minor-honest.ttl");
    let (code, json, _) = semops(&[
        "diff",
        &v1,
        &honest,
        "--format",
        "json",
        "--fail-on",
        "major",
    ]);
    assert_eq!(code, 0);
    let value: serde_json::Value = serde_json::from_str(&json).expect("JSON");
    assert_eq!(value["version_claims"], serde_json::json!([]));
}

#[test]
fn repair_appends_what_it_adds_and_rewrites_only_when_it_must() {
    let dir = std::env::temp_dir().join(format!("semops-repair-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../semops-checks/tests/fixtures/repair/shop.ttl");
    let file = dir.join("shop.ttl");
    std::fs::copy(&source, &file).expect("copy");
    let file = file.to_str().expect("path");

    // Only the labels: insert repairs, appended after the file's own text, untouched.
    let (code, out, err) = semops(&["repair", file, "--check", "QUA-001"]);
    assert_eq!(code, 0, "{err}");
    let original = std::fs::read_to_string(&source).expect("read");
    assert!(
        out.replace("\r\n", "\n")
            .starts_with(&original.replace("\r\n", "\n"))
    );
    assert!(out.contains("rdfs:label \"Bookshop\"@en"), "{out}");
    assert!(err.contains("2 repairs: 2 insert, 0 replace"), "{err}");

    // Every repair, written back: STY-003 replaces a label, so the file is rewritten, and
    // the checks it fixed no longer fire.
    let (code, _, err) = semops(&["repair", file, "--write"]);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("written out whole"), "{err}");
    let (_, json, _) = semops(&["check", file, "--format", "json"]);
    let findings: Vec<serde_json::Value> = serde_json::from_str(&json).expect("JSON");
    for fixed in ["QUA-001", "QUA-002", "QUA-007", "STY-003", "LOG-003"] {
        assert!(
            !findings.iter().any(|f| f["check_id"] == fixed),
            "{fixed} still fires after its repair"
        );
    }
}

/// `--data`: the data checked against the ontology the files give, as well as with it.
#[test]
fn data_given_apart_is_checked_against_the_ontology() {
    let ontology = fixture("conformance/ontology.ttl");
    let data = fixture("conformance/data.ttl");
    let (code, json, _) = semops(&[
        "check",
        ontology.to_str().expect("path"),
        "--data",
        data.to_str().expect("path"),
        "--format",
        "json",
        "--fail-on",
        "never",
    ]);
    assert_eq!(code, 0);
    let findings: Vec<serde_json::Value> = serde_json::from_str(&json).expect("JSON");
    let cnf: Vec<&serde_json::Value> = findings
        .iter()
        .filter(|f| {
            f["check_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("CNF-"))
        })
        .collect();
    assert_eq!(cnf.len(), 10, "every case the fixture seeds");
    assert!(
        cnf.iter()
            .all(|f| f["sources"] == serde_json::json!(["data"]))
    );
    assert!(cnf.iter().any(|f| f["check_id"] == "CNF-004"
        && f["focus_node"] == "Bob"
        && f["path"] == "https://example.org/cnf/name"));
    // The same files, all given as one graph: no CNF, since nothing tells use from declaration.
    let (_, json, _) = semops(&[
        "check",
        ontology.to_str().expect("path"),
        data.to_str().expect("path"),
        "--format",
        "json",
        "--fail-on",
        "never",
    ]);
    assert!(!json.contains("\"CNF-"));
}

#[test]
fn a_severity_policy_is_applied_and_every_remapping_printed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let module = dir.path().join("module.ttl");
    std::fs::write(&module, NO_VIOLATION).expect("write");
    let policy = dir.path().join("severities.json");
    std::fs::write(
        &policy,
        r#"{ "stages": {
            "draft":   { "VOC-001": "Info" },
            "release": { "extends": "draft", "VOC-001": "Violation" } } }"#,
    )
    .expect("write");
    let (module, policy) = (
        module.to_str().expect("path"),
        policy.to_str().expect("path"),
    );

    let (code, stdout, stderr) = semops(&[
        "check",
        module,
        "--severity-policy",
        policy,
        "--stringency",
        "release",
    ]);
    assert_eq!(code, 1, "the release stage blocks on it: {stdout}{stderr}");
    assert!(
        stderr.contains("Severity policy 'release' from severities.json: 1 check(s) re-mapped"),
        "{stderr}"
    );
    assert!(
        stderr.contains("  VOC-001 Warning -> Violation (1 finding(s))"),
        "{stderr}"
    );

    // The CSV keeps what the check declared, where the policy moved it.
    let (_, csv, _) = semops(&[
        "check",
        module,
        "--severity-policy",
        policy,
        "--stringency",
        "release",
        "--format",
        "csv",
    ]);
    let voc = csv
        .lines()
        .find(|l| l.starts_with("VOC-001,"))
        .expect("a VOC-001 row");
    assert!(voc.contains(",Violation,Warning,"), "{voc}");

    // Several stages and none named; a stage it does not have; a stage with no policy.
    let (code, _, stderr) = semops(&["check", module, "--severity-policy", policy]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("--stringency"), "{stderr}");
    let (code, _, stderr) = semops(&[
        "check",
        module,
        "--severity-policy",
        policy,
        "--stringency",
        "prod",
    ]);
    assert_eq!(code, 2);
    assert!(stderr.contains("no stage 'prod'"), "{stderr}");
    let (code, _, stderr) = semops(&["check", module, "--stringency", "release"]);
    assert_eq!(code, 2);
    assert!(
        stderr.contains("--stringency needs --severity-policy"),
        "{stderr}"
    );

    // off drops the findings; a setting that changes nothing says so.
    let (_, stdout, stderr) = semops(&["check", module, "--severity", "VOC-001=off"]);
    assert!(!stdout.contains("VOC-001"), "{stdout}");
    assert!(
        stderr.contains("VOC-001 Warning -> off (1 finding(s) dropped)"),
        "{stderr}"
    );
    let (_, _, stderr) = semops(&["check", module, "--severity", "VOC-001=Warning"]);
    assert!(stderr.contains("changed nothing"), "{stderr}");
}

#[test]
fn a_run_says_which_checks_it_did_not_run() {
    let domain = fixture("ontology/domain.ttl");
    let domain = domain.to_str().expect("path");
    let (_, _, stderr) = semops(&["check", domain, "--fail-on", "never"]);
    assert!(
        stderr.contains("51 of the registry's 61 checks ran"),
        "{stderr}"
    );
    assert!(
        stderr.contains("--data"),
        "the five CNF checks, and why: {stderr}"
    );
    let ontology = fixture("gist_patterns/ontology.ttl");
    let data = fixture("gist_patterns/data.ttl");
    let (_, _, stderr) = semops(&[
        "check",
        ontology.to_str().expect("path"),
        "--data",
        data.to_str().expect("path"),
        "--fail-on",
        "never",
    ]);
    assert!(
        stderr.contains("56 of the registry's 61 checks ran"),
        "{stderr}"
    );
    // Given the data and TARQL queries too, every check runs, and nothing is said.
    let queries = fixture("tarql/drift");
    let (_, _, stderr) = semops(&[
        "check",
        ontology.to_str().expect("path"),
        "--data",
        data.to_str().expect("path"),
        "--queries",
        queries.to_str().expect("path"),
        "--fail-on",
        "never",
    ]);
    assert!(!stderr.contains("checks ran"), "{stderr}");
}

/// #59: TARQL queries are reviewed beside the ontology, TQL-001 to TQL-005, as the suite's
/// sketch stage reviews them; each report format says where in which query file.
#[test]
fn tarql_queries_are_reviewed_beside_the_ontology() {
    let domain = fixture("ontology/domain.ttl");
    let domain = domain.to_str().expect("path");
    let drift = fixture("tarql/drift");
    let facts = fixture("tarql/facts/catalogue_to_rdf.rq");
    let (drift, facts) = (drift.to_str().expect("path"), facts.to_str().expect("path"));
    let shown = |path: &str| path.replace('\\', "/");
    let tql = |out: &str| -> Vec<String> {
        out.lines()
            .filter(|l| l.contains(" TQL-"))
            .map(|l| l.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
            .collect()
    };

    // A query file among the FILES is a query; a folder with --queries is read for them.
    let (code, text, _) = semops(&["check", domain, facts, "--queries", drift]);
    assert_eq!(code, 1, "TQL-002 and TQL-004 are Violations");
    assert_eq!(
        tql(&text),
        [
            "Violation TQL-002 ?direction_IRI",
            "Violation TQL-004 https://semantechs.co.uk/ontology-quality/tarql/data/catalogue_to_rdf.rq/bind/25",
            "Warning TQL-001 ?road_IRI",
            "Warning TQL-005 https://semantechs.co.uk/ontology-quality/tarql/data/catalogue_to_rdf.rq/bind/33",
            "Info TQL-003 ?roadname",
            "Info TQL-003 ?title",
        ]
    );
    assert!(text.contains(&format!("at {}:25", shown(facts))), "{text}");

    // The CSV's source_file and line columns, which the suite fills the same way.
    let (_, csv, _) = semops(&[
        "check",
        domain,
        facts,
        "--format",
        "csv",
        "--fail-on",
        "never",
    ]);
    let row = csv
        .lines()
        .find(|l| l.starts_with("TQL-004,"))
        .expect("TQL-004");
    assert!(
        row.ends_with(&format!(",sparql,{},25", shown(facts))),
        "{row}"
    );

    // JUnit runs them, and CNF too, over what the templates build; SARIF points at the query
    // file and line.
    let (_, xml, _) = semops(&["check", domain, facts, "--format", "junit"]);
    assert!(xml.contains("skipped=\"0\""), "{xml}");
    let (_, sarif, _) = semops(&["check", domain, facts, "--format", "sarif"]);
    let sarif: serde_json::Value = serde_json::from_str(&sarif).expect("json");
    let result = sarif["runs"][0]["results"]
        .as_array()
        .expect("results")
        .iter()
        .find(|r| r["ruleId"] == "TQL-004")
        .expect("TQL-004")
        .clone();
    let physical = &result["locations"][0]["physicalLocation"];
    assert_eq!(physical["artifactLocation"]["uri"], shown(facts).as_str());
    assert_eq!(physical["region"]["startLine"], 25);

    // What the templates build is checked against the ontology, as the suite's sketch stage
    // checks it: lanes_to_rdf.rq uses ex:hasDirection, which the ontology does not declare.
    let ontology = fixture("tarql/ontology.ttl");
    let (_, json, _) = semops(&[
        "check",
        ontology.to_str().expect("path"),
        "--queries",
        drift,
        "--format",
        "json",
        "--fail-on",
        "never",
    ]);
    let findings: serde_json::Value = serde_json::from_str(&json).expect("json");
    let cnf002 = findings
        .as_array()
        .expect("findings")
        .iter()
        .find(|f| f["check_id"] == "CNF-002")
        .expect("CNF-002");
    assert_eq!(
        cnf002["focus_node"],
        "https://example.org/roads/hasDirection"
    );
    assert_eq!(cnf002["sources"], serde_json::json!(["sketch"]));
    assert!(
        cnf002["message"]
            .as_str()
            .is_some_and(|m| m.contains("in the sketch graph"))
    );

    // The queries are reviewed beside an ontology, not instead of one.
    let (code, _, stderr) = semops(&["check", facts]);
    assert_eq!(code, 2);
    assert!(stderr.contains("no RDF files to check"), "{stderr}");
}

/// #57: `--inference` adds a closure before the checks, so REA-001's disjointness sees a type
/// that only a domain gives.
#[test]
fn inference_lets_the_checks_see_what_follows() {
    let dir = std::env::temp_dir().join(format!("semops-inference-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("o.ttl");
    std::fs::write(
        &file,
        "@prefix ex: <http://example.org/> . @prefix owl: <http://www.w3.org/2002/07/owl#> .
         @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
         ex:A a owl:Class . ex:B a owl:Class . ex:A owl:disjointWith ex:B .
         ex:p a owl:ObjectProperty ; rdfs:domain ex:A .
         ex:x a ex:B ; ex:p ex:y .",
    )
    .expect("write");
    let file = file.to_str().expect("path");
    let rea_001 = |args: &[&str]| -> bool {
        let mut all = vec!["check", file, "--format", "json", "--fail-on", "never"];
        all.extend_from_slice(args);
        let (_, json, _) = semops(&all);
        let findings: serde_json::Value = serde_json::from_str(&json).expect("JSON");
        findings
            .as_array()
            .expect("findings")
            .iter()
            .any(|f| f["check_id"] == "REA-001" && f["focus_node"] == "http://example.org/x")
    };
    assert!(
        !rea_001(&[]),
        "the asserted triples say only that ex:x is a B"
    );
    assert!(
        rea_001(&["--inference", "rdfs"]),
        "the domain makes it an A too"
    );
    assert!(rea_001(&["--inference", "owl-rl"]));
}

/// Decision 0017: each finding says where what it rests on came from, a named graph or a file.
#[test]
fn findings_say_which_graph_or_file_they_come_from() {
    let dir = tempfile::tempdir().expect("tempdir");
    let trig = dir.path().join("closure.trig");
    std::fs::write(
        &trig,
        "@prefix : <https://example.org/m#> .
         @prefix owl: <http://www.w3.org/2002/07/owl#> .
         @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
         <https://example.org/core/1.0> {
           :Person a owl:Class ; rdfs:label \"Person\"@en ; rdfs:comment \"A human being.\"@en .
         }
         <https://example.org/hr/1.0> {
           :Employee a owl:Class ; rdfs:subClassOf :Person ; rdfs:label \"employee \" .
         }",
    )
    .expect("write");
    let (_, stdout, stderr) = semops(&[
        "check",
        trig.to_str().unwrap(),
        "--fail-on",
        "never",
        "--format",
        "json",
    ]);
    let findings: serde_json::Value = serde_json::from_str(&stdout).expect(&stderr);
    let about = |id: &str, focus: &str| {
        findings
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["check_id"] == id && f["focus_node"].as_str().unwrap().ends_with(focus))
            .unwrap_or_else(|| panic!("{id} on {focus}: {stdout}"))
            .clone()
    };
    // The label with a trailing space is the finding's own triple, in hr.
    let sty = about("STY-003", "#Employee");
    assert_eq!(
        sty["origins"],
        serde_json::json!(["https://example.org/hr/1.0"])
    );
    assert_eq!(sty["basis"], "triple");
    // A missing definition rests on nothing that is there: where Employee is described.
    let qua = about("QUA-010", "#Employee");
    assert_eq!(
        qua["origins"],
        serde_json::json!(["https://example.org/hr/1.0"])
    );
    assert_eq!(qua["basis"], "focus");

    // Two files: each finding names its file. One file: no origins, as each would name it.
    let core = dir.path().join("core.ttl");
    let hr = dir.path().join("hr.ttl");
    std::fs::write(&core, "@prefix owl: <http://www.w3.org/2002/07/owl#> . <https://example.org/m#Person> a owl:Class .").expect("write");
    std::fs::write(&hr, "@prefix owl: <http://www.w3.org/2002/07/owl#> . <https://example.org/m#Employee> a owl:Class .").expect("write");
    let (_, stdout, _) = semops(&[
        "check",
        core.to_str().unwrap(),
        hr.to_str().unwrap(),
        "--fail-on",
        "never",
    ]);
    let line = stdout
        .lines()
        .skip_while(|l| !l.contains("#Employee"))
        .nth(1)
        .unwrap_or_default();
    assert!(
        line.trim_start().starts_with("from ")
            && line.ends_with("hr.ttl (where its focus node is described)"),
        "{stdout}"
    );
    let (_, stdout, _) = semops(&["check", hr.to_str().unwrap(), "--fail-on", "never"]);
    assert!(!stdout.contains(" from "), "{stdout}");
}

/// A contradiction across modules names both: REA-005's origins are its premises' graphs.
#[test]
fn an_owl_rl_contradiction_names_the_modules_of_its_premises() {
    let dir = tempfile::tempdir().expect("tempdir");
    let trig = dir.path().join("closure.trig");
    std::fs::write(
        &trig,
        "@prefix : <https://example.org/m#> .
         @prefix owl: <http://www.w3.org/2002/07/owl#> .
         <https://example.org/core/2.0.0> { :a a owl:NamedIndividual ; owl:sameAs :b . }
         <https://example.org/hr/1.2.0> { :b a owl:NamedIndividual . :a owl:differentFrom :b . }",
    )
    .expect("write");
    let (_, stdout, stderr) = semops(&[
        "check",
        trig.to_str().unwrap(),
        "--fail-on",
        "never",
        "--format",
        "json",
    ]);
    let findings: serde_json::Value = serde_json::from_str(&stdout).expect(&stderr);
    let rea = findings
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["check_id"] == "REA-005")
        .unwrap_or_else(|| panic!("REA-005: {stdout}"));
    assert_eq!(rea["basis"], "premises");
    assert_eq!(
        rea["origins"],
        serde_json::json!([
            "https://example.org/core/2.0.0",
            "https://example.org/hr/1.2.0"
        ])
    );
}

/// A construct outside a profile names the module of its axiom, not every module that
/// mentions the property.
#[test]
fn a_profile_finding_names_the_module_of_its_axiom() {
    let dir = tempfile::tempdir().expect("tempdir");
    let trig = dir.path().join("closure.trig");
    std::fs::write(
        &trig,
        "@prefix : <https://example.org/m#> .
         @prefix owl: <http://www.w3.org/2002/07/owl#> .
         @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
         <https://example.org/core/2.0.0> { :A a owl:Class . :B a owl:Class . :p a owl:ObjectProperty . }
         <https://example.org/hr/1.2.0> { :p rdfs:domain [ a owl:Class ; owl:unionOf ( :A :B ) ] . }",
    )
    .expect("write");
    let (_, stdout, stderr) = semops(&[
        "check",
        trig.to_str().unwrap(),
        "--fail-on",
        "never",
        "--format",
        "json",
    ]);
    let findings: serde_json::Value = serde_json::from_str(&stdout).expect(&stderr);
    let el = findings
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["check_id"] == "REA-010")
        .unwrap_or_else(|| panic!("REA-010: {stdout}"));
    assert_eq!(el["basis"], "axiom");
    assert_eq!(
        el["origins"],
        serde_json::json!(["https://example.org/hr/1.2.0"])
    );
}
