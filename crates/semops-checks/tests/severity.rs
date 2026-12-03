//! Severities set per check, applied to finished findings: `semops check --severity` and
//! `--severity-policy`, Python's `check(severity=..., severity_policy=...)` and WASM's
//! `check(..., severity)` all go through [`run::Severities`], [`run::Policy`] and
//! [`run::Run::set_severities`].
//!
//! The rules are the Ontology Quality Suite's (`checks/severity_policy.py`,
//! `docs/SEVERITY_POLICY.md`), so a policy file means the same in both: what it refuses, and
//! that a finding it moves keeps what the check declared.
//!
//! VOC-001 is a Warning by default. In a modular ontology it caught a module using a term
//! that its pinned dependency's version does not declare, and a gate on Violations let it
//! through: failing on every Warning to catch it would fail on everything else too.

use semops_checks::Registry;
use semops_checks::run::{self, Policy, Severities};

/// `ex:Missing` is in a namespace the graph declares terms in, and nothing declares it:
/// VOC-001. `ex:A` also has no label, which other checks report.
const GRAPH: &str = "@prefix ex: <http://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
ex:A a owl:Class ; rdfs:subClassOf ex:Missing .
";

fn checks_over(turtle: &str) -> run::Run {
    let triples: Vec<oxrdf::Triple> = oxrdfio::RdfParser::from_format(oxrdfio::RdfFormat::Turtle)
        .for_slice(turtle.as_bytes())
        .map(|q| q.map(oxrdf::Triple::from))
        .collect::<Result<_, _>>()
        .expect("parses");
    run::check(&triples).expect("runs")
}

fn run_checks() -> run::Run {
    checks_over(GRAPH)
}

fn severities_of<'a>(run: &'a run::Run, id: &str) -> Vec<&'a str> {
    run.findings
        .iter()
        .filter(|f| f.check_id.as_deref() == Some(id))
        .map(|f| f.severity.as_str())
        .collect()
}

fn set(pairs: &[(&str, &str)]) -> Severities {
    Severities::new(Registry::builtin(), pairs.iter().copied()).expect("valid")
}

#[test]
fn a_set_severity_applies_to_that_check_only_and_reorders() {
    let mut run = run_checks();
    assert_eq!(
        severities_of(&run, "VOC-001"),
        ["Warning"],
        "the default: {:?}",
        run.findings
    );
    let others: Vec<_> = run
        .findings
        .iter()
        .filter(|f| f.check_id.as_deref() != Some("VOC-001"))
        .cloned()
        .collect();
    assert!(!others.is_empty(), "other checks report too");

    let changes = run.set_severities(&set(&[("VOC-001", "Violation")]));

    assert_eq!(severities_of(&run, "VOC-001"), ["Violation"]);
    let after: Vec<_> = run
        .findings
        .iter()
        .filter(|f| f.check_id.as_deref() != Some("VOC-001"))
        .cloned()
        .collect();
    assert_eq!(
        after, others,
        "every other finding as it was, in the same order"
    );
    // Ordered by severity first, as the run orders them.
    let rank = |s: &str| {
        ["Violation", "Warning", "Info"]
            .iter()
            .position(|l| *l == s)
    };
    let ranks: Vec<_> = run.findings.iter().map(|f| rank(&f.severity)).collect();
    let mut sorted = ranks.clone();
    sorted.sort();
    assert_eq!(ranks, sorted);
    // The audit line the CLI prints.
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0].describe(),
        "VOC-001 Warning -> Violation (1 finding(s))"
    );
}

#[test]
fn a_moved_finding_keeps_what_the_check_declared() {
    let mut run = run_checks();
    run.set_severities(&set(&[("VOC-001", "Violation")]));
    let voc = run
        .findings
        .iter()
        .find(|f| f.check_id.as_deref() == Some("VOC-001"))
        .expect("VOC-001");
    assert_eq!(voc.declared_severity.as_deref(), Some("Warning"));
    assert!(
        run.findings
            .iter()
            .filter(|f| f.check_id.as_deref() != Some("VOC-001"))
            .all(|f| f.declared_severity.is_none()),
        "set only where moved, so a value means re-mapped"
    );
    // Set to what it already declares: not moved, not listed as a change.
    let mut run = run_checks();
    let changes = run.set_severities(&set(&[("VOC-001", "Warning")]));
    assert!(changes.is_empty());
    assert!(run.findings.iter().all(|f| f.declared_severity.is_none()));
}

#[test]
fn off_drops_the_checks_findings_and_says_so() {
    let mut run = run_checks();
    let before = run.findings.len();
    let changes = run.set_severities(&set(&[("VOC-001", "off")]));
    assert!(severities_of(&run, "VOC-001").is_empty());
    assert_eq!(run.findings.len(), before - 1);
    assert_eq!(
        changes[0].describe(),
        "VOC-001 Warning -> off (1 finding(s) dropped)"
    );
}

#[test]
fn none_set_leaves_the_run_alone() {
    let before = run_checks();
    let mut after = before.clone();
    assert!(after.set_severities(&Severities::default()).is_empty());
    assert_eq!(after.findings, before.findings);
}

#[test]
fn a_policy_is_exact_and_the_command_line_is_forgiving() {
    let registry = Registry::builtin();
    // As the suite does: a policy's levels are the registry's spelling.
    let err = Severities::new(registry, [("VOC-001", "violation")]).unwrap_err();
    assert!(
        err.to_string().contains("'violation' is not a severity"),
        "{err}"
    );
    // --severity is typed, so its level is read in any case and written properly.
    let mut run = run_checks();
    run.set_severities(&Severities::parse(registry, &[" VOC-001 = info "]).expect("valid"));
    assert_eq!(severities_of(&run, "VOC-001"), ["Info"]);
    assert!(Severities::parse(registry, &["VOC-001=OFF"]).is_ok());
}

#[test]
fn what_a_policy_refuses_names_every_problem() {
    let registry = Registry::builtin();
    // The suite's own examples, from docs/SEVERITY_POLICY.md.
    let err = Severities::new(registry, [("STR-0003", "Violation")]).unwrap_err();
    assert_eq!(
        err.to_string(),
        "STR-0003 is not a check in this registry -- did you mean STR-003?"
    );
    let err = Severities::new(registry, [("STR-002", "Not a worry")]).unwrap_err();
    assert!(
        err.to_string()
            .starts_with("STR-002: 'Not a worry' is not a severity. Use one of Violation, Warning, Info, or 'off'"),
        "{err}"
    );
    // Both at once, so a file is fixed in one go.
    let err = Severities::new(registry, [("NOPE-001", "Info"), ("STR-002", "Bad")]).unwrap_err();
    assert!(err.to_string().contains("NOPE-001") && err.to_string().contains("'Bad'"));
    let err = Severities::parse(registry, &["VOC-001"]).unwrap_err();
    assert!(err.to_string().contains("ID=LEVEL"), "{err}");
    let err = Severities::parse(registry, &["VOC-001=Info", "VOC-001=Warning"]).unwrap_err();
    assert!(err.to_string().contains("twice"), "{err}");
}

const STAGED: &str = r#"{ "stages": {
    "sketch":  { "STR-003": "Info", "QUA-004": "off" },
    "draft":   { "extends": "sketch", "STR-003": "Warning" },
    "release": { "extends": "draft", "STR-003": "Violation", "STR-002": "Violation" } } }"#;

#[test]
fn stages_extend_and_the_nearest_wins() {
    let policy = Policy::from_json(STAGED, "severities.json").expect("valid");
    assert_eq!(policy.stage_names(), ["draft", "release", "sketch"]);
    let (stage, resolved) = policy.resolve(Some("release")).expect("resolves");
    assert_eq!(stage, "release");
    assert_eq!(resolved["STR-003"], "Violation");
    assert_eq!(resolved["QUA-004"], "off", "from sketch, through draft");
    assert_eq!(resolved["STR-002"], "Violation");
    assert!(!resolved.contains_key("extends"));
    let (_, draft) = policy.resolve(Some("draft")).expect("resolves");
    assert_eq!(draft["STR-003"], "Warning");
}

#[test]
fn the_short_forms_are_one_stage() {
    for text in [r#"{ "STR-002": "Info" }"#, r#"[ { "STR-002": "Info" } ]"#] {
        let policy = Policy::from_json(text, "p.json").expect("valid");
        let (stage, resolved) = policy.resolve(None).expect("one stage needs no name");
        assert_eq!(stage, "default");
        assert_eq!(resolved["STR-002"], "Info");
    }
}

#[test]
fn what_a_policy_file_refuses() {
    let refused = |text: &str| Policy::from_json(text, "p.json").unwrap_err().to_string();
    assert!(refused("not json").contains("is not valid JSON"));
    assert!(refused(r#"{ "stages": {} }"#).contains("'stages' must be a non-empty object"));
    assert!(refused(r#"{ "stages": { "a": 3 } }"#).contains("must be an object or a list"));
    assert!(refused(r#"[ "STR-002" ]"#).contains("not an object"));
    assert!(refused(r#"[ { "STR-002": "Info" }, { "STR-002": "Warning" } ]"#).contains("twice"));
    assert!(
        refused(r#"{ "stages": { "a": { "extends": "b" } } }"#)
            .contains("which is not a stage here")
    );
    let cycle = refused(r#"{ "stages": { "a": { "extends": "b" }, "b": { "extends": "a" } } }"#);
    assert!(cycle.contains("cycle: a -> b -> a"), "{cycle}");

    let policy = Policy::from_json(STAGED, "severities.json").expect("valid");
    let several = policy.resolve(None).unwrap_err().to_string();
    assert!(
        several.contains("declares 3 stages") && several.contains("--stringency"),
        "{several}"
    );
    let unknown = policy.resolve(Some("prod")).unwrap_err().to_string();
    assert!(unknown.contains("no stage 'prod'") && unknown.contains("draft, release, sketch"));
}

#[test]
fn a_policy_layered_under_the_command_line() {
    let policy = Policy::from_json(r#"{ "VOC-001": "Info" }"#, "p.json").expect("valid");
    let (_, resolved) = policy.resolve(None).expect("resolves");
    let from_file = Severities::new(Registry::builtin(), resolved).expect("valid");
    let over = Severities::parse(Registry::builtin(), &["VOC-001=Violation"]).expect("valid");
    let mut run = run_checks();
    run.set_severities(&from_file.layered(over));
    assert_eq!(
        severities_of(&run, "VOC-001"),
        ["Violation"],
        "--severity wins"
    );
}

/// An ontology with one undeclared superclass, and Warnings but no Violation: `semops`'s
/// `tests/check.rs` gates on the same graph, passing under `--fail-on Violation` until
/// `--severity VOC-001=Violation` makes it fail.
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
fn the_cli_fixture_has_no_violation_and_a_voc_001_warning() {
    let run = checks_over(NO_VIOLATION);
    let violations: Vec<_> = run
        .findings
        .iter()
        .filter(|f| f.severity == "Violation")
        .collect();
    assert!(violations.is_empty(), "{violations:#?}");
    assert_eq!(severities_of(&run, "VOC-001"), ["Warning"]);
}
