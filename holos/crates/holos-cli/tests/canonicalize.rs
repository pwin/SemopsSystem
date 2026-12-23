//! `holos canonicalize`: RDFC-1.0 canonical N-Quads and the dataset hash (#55).

use std::path::Path;
use std::process::{Command, Output};

fn write(dir: &Path, name: &str, body: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, body).expect("write");
    path.to_string_lossy().into_owned()
}

fn holos(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_holos"))
        .args(args)
        .output()
        .expect("run holos")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// An OWL restriction, the shape that made a closure's hash change from run to run.
const RESTRICTION: &str = "@prefix : <https://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
:Parent rdfs:subClassOf [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] .
";

#[test]
fn the_same_dataset_written_two_ways_has_one_canonical_form_and_hash() {
    let dir = tempfile::tempdir().expect("tempdir");
    let turtle = write(dir.path(), "a.ttl", RESTRICTION);
    let ntriples = write(
        dir.path(),
        "b.nt",
        "_:r <http://www.w3.org/2002/07/owl#someValuesFrom> <https://example.org/Person> .
_:r <http://www.w3.org/2002/07/owl#onProperty> <https://example.org/hasChild> .
<https://example.org/Parent> <http://www.w3.org/2000/01/rdf-schema#subClassOf> _:r .
_:r <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2002/07/owl#Restriction> .
",
    );
    let a = holos(&["canonicalize", "--data", &turtle]);
    let b = holos(&["canonicalize", "--data", &ntriples]);
    assert!(a.status.success(), "{}", String::from_utf8_lossy(&a.stderr));
    assert_eq!(stdout(&a), stdout(&b));
    assert!(
        stdout(&a).contains("_:c14n0 <http://www.w3.org/2002/07/owl#onProperty>"),
        "{}",
        stdout(&a)
    );
    assert_eq!(stdout(&a).lines().count(), 4);
    let hash =
        |file: &str, alg: &str| stdout(&holos(&["canonicalize", "--data", file, "--hash", alg]));
    assert_eq!(hash(&turtle, "sha256"), hash(&ntriples, "sha256"));
    assert_eq!(hash(&turtle, "sha256").trim().len(), 64);
    assert_eq!(hash(&turtle, "sha384").trim().len(), 96);
}

#[test]
fn two_files_keep_their_own_blank_nodes() {
    // The same `_:r` in two files is two nodes, as RDF scopes a label to its document.
    let dir = tempfile::tempdir().expect("tempdir");
    let one = write(dir.path(), "one.nt", "_:r <urn:p> <urn:a> .\n");
    let two = write(dir.path(), "two.nt", "_:r <urn:p> <urn:b> .\n");
    let out = holos(&["canonicalize", "--data", &one, "--data", &two]);
    let text = stdout(&out);
    assert!(
        text.contains("_:c14n0") && text.contains("_:c14n1"),
        "{text}"
    );
}

#[test]
fn a_triple_term_and_an_unknown_hash_are_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let reified = write(
        dir.path(),
        "r.nt",
        "<urn:a> <urn:said> <<( <urn:s> <urn:p> <urn:o> )>> .\n",
    );
    let out = holos(&["canonicalize", "--data", &reified]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("RDFC-1.0 is defined for RDF 1.1"));
    let plain = write(dir.path(), "p.nt", "<urn:a> <urn:b> <urn:c> .\n");
    let out = holos(&["canonicalize", "--data", &plain, "--hash", "md5"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("expected sha256 or sha384"));
}
