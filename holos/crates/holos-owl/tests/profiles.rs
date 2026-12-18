//! The profile report against the OWL API's, case by case and on the SPARQL course's files.
//!
//! `cases/` holds one small ontology per rule. `cases/expected.tsv` gives each one's verdicts,
//! which are the OWL API's (ROBOT 1.9.10) except where its note says why not: the OWL API
//! skips some of the specification's restrictions on OWL 2 DL, and this checker does not.

use holos_owl::{check, read, Axiom, Profile, Report};
use oxrdfio::{RdfFormat, RdfParser};
use std::path::{Path, PathBuf};

fn dir(sub: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(sub)
}

fn load(path: &Path) -> Vec<oxrdf::Triple> {
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    RdfParser::from_format(RdfFormat::Turtle)
        .for_reader(file)
        .map(|q| {
            let q = q.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            oxrdf::Triple::new(q.subject, q.predicate, q.object)
        })
        .collect()
}

fn verdicts(r: &Report) -> [bool; 4] {
    Profile::ALL.map(|p| r.get(p).in_profile)
}

#[test]
fn every_case_has_its_expected_verdicts() {
    let manifest = std::fs::read_to_string(dir("cases").join("expected.tsv")).unwrap();
    let mut failures = Vec::new();
    let mut n = 0;
    for line in manifest
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let cols: Vec<&str> = line.split('\t').collect();
        let expected = [cols[1], cols[2], cols[3], cols[4]].map(|v| v == "in");
        let o = read(load(&dir("cases").join(cols[0])));
        let report = check(&o);
        let got = verdicts(&report);
        if got != expected {
            let why: Vec<String> = Profile::ALL
                .iter()
                .flat_map(|&p| {
                    report
                        .get(p)
                        .violations
                        .iter()
                        .map(move |v| format!("{}: {}", p.short(), v.message))
                })
                .collect();
            failures.push(format!(
                "{}: expected {expected:?}, got {got:?}\n    {}",
                cols[0],
                why.join("\n    ")
            ));
        }
        n += 1;
    }
    assert!(n >= 40, "only {n} cases were read");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// SemopsSystem #113: ROBOT's verdicts on the SPARQL course's files, and its counts where a
/// file is in OWL 2 DL.
#[test]
fn the_sparql_course_files_match_robot() {
    // (file, the four verdicts, the EL, QL and RL counts where the file is in OWL 2 DL)
    type Case = (&'static str, [bool; 4], Option<[usize; 3]>);
    let cases: [Case; 3] = [
        (
            "01-vocabulary.ttl",
            [true, false, false, false],
            Some([22, 44, 2]),
        ),
        (
            "bookshop-trail-owl-dl.ttl",
            [true, false, false, false],
            Some([151, 173, 2]),
        ),
        ("bookshop-trail-1.1.ttl", [false; 4], None),
    ];
    for (file, expected, counts) in cases {
        let o = read(load(&dir("data/sparql-course").join(file)));
        assert!(
            o.unparsed.is_empty(),
            "{file}: {} triples unparsed",
            o.unparsed.len()
        );
        let report = check(&o);
        assert_eq!(verdicts(&report), expected, "{file}");
        if let Some([el, ql, rl]) = counts {
            assert_eq!(report.el.violations.len(), el, "{file}: EL");
            assert_eq!(report.ql.violations.len(), ql, "{file}: QL");
            assert_eq!(report.rl.violations.len(), rl, "{file}: RL");
        }
    }
}

#[test]
fn the_rl_violations_name_the_two_union_domains() {
    let o = read(load(&dir("data/sparql-course").join("01-vocabulary.ttl")));
    let report = check(&o);
    let axioms: Vec<String> = report
        .rl
        .violations
        .iter()
        .map(|v| o.axioms[v.axiom.unwrap()].to_string())
        .collect();
    assert!(axioms.iter().any(|a| a.starts_with("ObjectPropertyDomain(")
        && a.contains("locatedIn")
        && a.contains("ObjectUnionOf")));
    assert!(axioms.iter().any(|a| a.starts_with("DataPropertyDomain(")
        && a.contains("founded")
        && a.contains("ObjectUnionOf")));
}

#[test]
fn the_rdf_1_1_file_is_outside_dl_for_its_gyear_and_date_literals() {
    let o = read(load(
        &dir("data/sparql-course").join("bookshop-trail-1.1.ttl"),
    ));
    let report = check(&o);
    assert_eq!(report.dl.violations.len(), 219);
    assert!(report.dl.violations.iter().all(|v| v.rule == "datatype"
        && (v.message.contains("xsd:gYear") || v.message.contains("xsd:date"))));
}

#[test]
fn an_annotated_axiom_keeps_its_annotation_and_its_reification() {
    let o = read(load(&dir("cases").join("annotated-axiom.ttl")));
    let sub = o
        .axioms
        .iter()
        .find(|r| matches!(r.axiom, Axiom::SubClassOf(..)))
        .unwrap();
    assert_eq!(sub.annotations.len(), 1);
    assert_eq!(
        sub.triples.len(),
        5,
        "the main triple and the four of owl:Axiom"
    );
    assert!(o.unparsed.is_empty());
    assert!(sub
        .to_string()
        .starts_with("SubClassOf(Annotation(rdfs:comment \"why\")"));
}

#[test]
fn blank_node_axioms_are_read_whole() {
    let o = read(load(&dir("cases").join("blank-node-axioms.ttl")));
    let kinds: Vec<&str> = o.axioms.iter().map(|r| r.axiom.kind()).collect();
    for k in [
        "DisjointClasses",
        "DifferentIndividuals",
        "NegativeObjectPropertyAssertion",
    ] {
        assert!(kinds.contains(&k), "{k} missing from {kinds:?}");
    }
    assert!(o.unparsed.is_empty());
}

#[test]
fn leniencies_are_notes_not_violations() {
    for file in [
        "restriction-untyped.ttl",
        "two-headers.ttl",
        "rdf-property.ttl",
    ] {
        let o = read(load(&dir("cases").join(file)));
        let report = check(&o);
        assert!(report.dl.in_profile, "{file}");
        assert!(!report.notes.is_empty(), "{file}: no note");
    }
}

#[test]
fn structurally_equal_axioms_are_one_axiom() {
    let ttl = r#"@prefix : <https://example.org/t#> . @prefix owl: <http://www.w3.org/2002/07/owl#> .
        @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
        :A a owl:Class . :B a owl:Class . :C a owl:Class .
        :A rdfs:subClassOf [ a owl:Class ; owl:unionOf ( :B :C ) ] .
        :A rdfs:subClassOf [ a owl:Class ; owl:unionOf ( :B :C ) ] ."#;
    let triples: Vec<_> = RdfParser::from_format(RdfFormat::Turtle)
        .for_slice(ttl.as_bytes())
        .map(|q| {
            let q = q.unwrap();
            oxrdf::Triple::new(q.subject, q.predicate, q.object)
        })
        .collect();
    let o = read(triples);
    let subs: Vec<_> = o
        .axioms
        .iter()
        .filter(|r| matches!(r.axiom, Axiom::SubClassOf(..)))
        .collect();
    assert_eq!(subs.len(), 1);
    assert!(o.unparsed.is_empty());
}

#[test]
fn expressivity_names() {
    let name = |file: &str| check(&read(load(&dir("cases").join(file)))).expressivity;
    assert_eq!(name("chain-regular.ttl"), "EL++");
    assert_eq!(name("qualified-cardinality.ttl"), "ALQ(D)");
    assert_eq!(name("inverse.ttl"), "ALI");
}
