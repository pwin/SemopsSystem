//! RDFC-1.0, against the W3C `rdf-canon` test suite (pwin/SemopsSystem#55).
//!
//! `scripts/fetch-testsuites.sh` puts the suite in `holos/testsuites/rdf-canon`, at the commit
//! it pins. Without it these tests say so and pass, as the other conformance tests do, so a
//! fresh clone still tests green.
//!
//! - An evaluation test's canonical N-Quads must be its expected file, byte for byte.
//! - A map test's blank nodes must be relabelled as its expected JSON says.
//! - The negative test, a poison dataset, must be given up on, here after a short time limit.

use holos_engine::canonical::{
    canonical_nquads, canonical_nquads_within, digest, CanonicalError, Hash,
};
use oxrdf::dataset::{CanonicalizationAlgorithm, CanonicalizationHashAlgorithm};
use oxrdf::{Dataset, NamedNode, Quad, Term};
use oxrdfio::{RdfFormat, RdfParser};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn suite() -> Option<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testsuites/rdf-canon/tests");
    dir.join("manifest.ttl").is_file().then_some(dir)
}

#[derive(Debug)]
struct Case {
    name: String,
    kind: String,
    action: PathBuf,
    result: Option<PathBuf>,
    hash: Hash,
}

fn cases(dir: &Path) -> Vec<Case> {
    let manifest = dir.join("manifest.ttl");
    let base = format!("file:///{}", manifest.to_string_lossy().replace('\\', "/"));
    let quads: Vec<Quad> = RdfParser::from_format(RdfFormat::Turtle)
        .with_base_iri(&base)
        .expect("base")
        .for_reader(std::fs::File::open(&manifest).expect("manifest"))
        .collect::<Result<_, _>>()
        .expect("the manifest parses");
    let mut by_subject: BTreeMap<String, BTreeMap<String, Vec<Term>>> = BTreeMap::new();
    for q in quads {
        by_subject
            .entry(q.subject.to_string())
            .or_default()
            .entry(q.predicate.as_str().to_owned())
            .or_default()
            .push(q.object);
    }
    let local = |iri: &str| iri.rsplit(['#', '/']).next().unwrap_or(iri).to_owned();
    let file = |t: &Term| match t {
        Term::NamedNode(n) => dir.join("rdfc10").join(local(n.as_str())),
        _ => panic!("a file is an IRI"),
    };
    let rdf_type = NamedNode::new_unchecked("http://www.w3.org/1999/02/22-rdf-syntax-ns#type");
    let mf = |l: &str| format!("http://www.w3.org/2001/sw/DataAccess/tests/test-manifest#{l}");
    let mut out = Vec::new();
    for (subject, props) in &by_subject {
        let Some(Term::NamedNode(kind)) = props.get(rdf_type.as_str()).and_then(|v| v.first())
        else {
            continue;
        };
        let kind = local(kind.as_str());
        if !kind.starts_with("RDFC10") {
            continue;
        }
        let hash = match props
            .get("https://w3c.github.io/rdf-canon/tests/vocab#hashAlgorithm")
            .and_then(|v| v.first())
        {
            Some(Term::Literal(l)) if l.value() == "SHA384" => Hash::Sha384,
            _ => Hash::Sha256,
        };
        out.push(Case {
            name: local(subject.trim_matches(['<', '>'])),
            kind,
            action: file(&props[&mf("action")][0]),
            result: props.get(&mf("result")).map(|v| file(&v[0])),
            hash,
        });
    }
    out
}

fn read(path: &Path) -> Vec<Quad> {
    RdfParser::from_format(RdfFormat::NQuads)
        .for_reader(std::fs::File::open(path).expect("input"))
        .collect::<Result<_, _>>()
        .expect("the input parses")
}

#[test]
fn rdfc10_evaluation_tests() {
    let Some(dir) = suite() else {
        eprintln!("the rdf-canon suite is not fetched: run scripts/fetch-testsuites.sh");
        return;
    };
    let cases: Vec<Case> = cases(&dir)
        .into_iter()
        .filter(|c| c.kind == "RDFC10EvalTest")
        .collect();
    assert!(cases.len() >= 60, "{} evaluation tests", cases.len());
    let mut failed = Vec::new();
    for case in &cases {
        let quads = read(&case.action);
        let ours = canonical_nquads(quads.iter().map(Quad::as_ref), case.hash).expect("canonical");
        let expected = std::fs::read_to_string(case.result.as_ref().expect("a result"))
            .expect("expected")
            .replace("\r\n", "\n");
        if ours != expected {
            failed.push(format!(
                "{}:\n  ours:\n{ours}  expected:\n{expected}",
                case.name
            ));
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {} failed:\n{}",
        failed.len(),
        cases.len(),
        failed.join("\n")
    );
}

#[test]
fn rdfc10_map_tests() {
    let Some(dir) = suite() else {
        return;
    };
    let cases: Vec<Case> = cases(&dir)
        .into_iter()
        .filter(|c| c.kind == "RDFC10MapTest")
        .collect();
    assert!(cases.len() >= 20, "{} map tests", cases.len());
    for case in &cases {
        let mut dataset = Dataset::new();
        for q in read(&case.action) {
            dataset.insert(&q);
        }
        let algorithm = CanonicalizationAlgorithm::Rdfc10 {
            hash_algorithm: match case.hash {
                Hash::Sha256 => CanonicalizationHashAlgorithm::Sha256,
                Hash::Sha384 => CanonicalizationHashAlgorithm::Sha384,
            },
        };
        let ours: BTreeMap<String, String> = dataset
            .canonicalize_blank_nodes(algorithm)
            .into_iter()
            .map(|(from, to)| (from.as_str().to_owned(), to.as_str().to_owned()))
            .collect();
        let expected: BTreeMap<String, String> = serde_json::from_str(
            &std::fs::read_to_string(case.result.as_ref().expect("a result")).expect("expected"),
        )
        .expect("JSON");
        assert_eq!(ours, expected, "{}", case.name);
    }
}

#[test]
fn rdfc10_poison_dataset_is_given_up_on() {
    let Some(dir) = suite() else {
        return;
    };
    let cases: Vec<Case> = cases(&dir)
        .into_iter()
        .filter(|c| c.kind == "RDFC10NegativeEvalTest")
        .collect();
    assert!(!cases.is_empty());
    for case in cases {
        let outcome =
            canonical_nquads_within(read(&case.action), case.hash, Duration::from_secs(2));
        assert!(
            matches!(outcome, Err(CanonicalError::TimedOut(_))),
            "{}: {:?}",
            case.name,
            outcome.map(|t| t.len())
        );
    }
}

#[test]
fn the_hash_is_of_the_canonical_text_and_a_triple_term_is_refused() {
    let quads = |text: &str| -> Vec<Quad> {
        RdfParser::from_format(RdfFormat::NQuads)
            .for_slice(text.as_bytes())
            .collect::<Result<_, _>>()
            .expect("parses")
    };
    // The same dataset, its blank nodes labelled and ordered two ways: one hash.
    let a = quads("_:x <urn:p> _:y .\n_:y <urn:q> \"v\" .\n");
    let b = quads("_:b2 <urn:q> \"v\" .\n_:b1 <urn:p> _:b2 .\n");
    let canonical =
        |q: &[Quad]| canonical_nquads(q.iter().map(Quad::as_ref), Hash::Sha256).expect("canonical");
    assert_eq!(canonical(&a), canonical(&b));
    assert_eq!(
        digest(&canonical(&a), Hash::Sha256),
        digest(&canonical(&b), Hash::Sha256)
    );
    assert_eq!(
        digest("", Hash::Sha256),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    // RDFC-1.0 is RDF 1.1's.
    let reified = quads("<urn:a> <urn:said> <<( <urn:s> <urn:p> <urn:o> )>> .\n");
    assert!(matches!(
        canonical_nquads(reified.iter().map(Quad::as_ref), Hash::Sha256),
        Err(CanonicalError::TripleTerm(_))
    ));
}
