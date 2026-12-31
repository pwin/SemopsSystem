//! A CONSTRUCT result is a graph, a set of triples (SPARQL 1.2 Query, CONSTRUCT), so a triple the
//! template builds the same way for several solutions comes out once. Upstream spareval left the
//! set out for every triple with a triple term as its object, so those came out once per solution
//! (pwin/SemopsSystem#183). A triple term holding a template blank node is fresh each time, and
//! still comes out once per solution.

use holos_engine::Engine;
use holos_security::Session;
use oxrdfio::RdfFormat;
use spareval::QueryResults;

/// Two triples, so `WHERE { ?s ?p ?o }` has two solutions.
const DATA: &str = "<http://e/a> <http://e/p> <http://e/b> .
<http://e/a> <http://e/q> <http://e/c> .
";

/// The triples `query` constructs over [`DATA`], as N-Triples lines, in the order they come.
fn constructed(query: &str) -> Vec<String> {
    let mut e = Engine::new();
    e.bulk_load(DATA.as_bytes(), RdfFormat::NTriples, None)
        .expect("load");
    let session = Session::unrestricted(e.store()).expect("session");
    let view = e.view(&session);
    let QueryResults::Graph(triples) = Engine::query(&view, query, None).expect("query") else {
        panic!("expected a graph");
    };
    triples.map(|t| t.expect("triple").to_string()).collect()
}

fn count(lines: &[String], needle: &str) -> usize {
    lines.iter().filter(|l| l.contains(needle)).count()
}

#[test]
fn a_constant_reifier_s_triple_comes_out_once() {
    let out = constructed(
        "CONSTRUCT { <http://e/a> <http://e/p> <http://e/b> ~ <http://e/r1> . } WHERE { ?s ?p ?o }",
    );
    assert_eq!(count(&out, "<http://e/r1>"), 1, "{out:#?}");
    assert_eq!(
        out.len(),
        2,
        "the asserted triple and the reifier's, each once: {out:#?}"
    );
}

#[test]
fn a_constant_triple_term_comes_out_once() {
    let out = constructed(
        "CONSTRUCT { <http://e/r2> <http://e/says> <<( <http://e/a> <http://e/p> <http://e/b> )>> . } \
         WHERE { ?s ?p ?o }",
    );
    assert_eq!(out.len(), 1, "{out:#?}");
}

#[test]
fn a_triple_term_built_from_a_variable_comes_out_once_per_value() {
    // ?s is <http://e/a> in both solutions, so the triple is the same both times.
    let out = constructed(
        "CONSTRUCT { <http://e/r3> <http://e/says> <<( ?s <http://e/p> <http://e/b> )>> . } \
         WHERE { ?s ?p ?o }",
    );
    assert_eq!(out.len(), 1, "{out:#?}");
}

#[test]
fn a_triple_term_holding_a_template_blank_node_is_fresh_each_time() {
    let out = constructed(
        "CONSTRUCT { <http://e/r4> <http://e/says> <<( _:x <http://e/p> <http://e/b> )>> . } \
         WHERE { ?s ?p ?o }",
    );
    assert_eq!(
        out.len(),
        2,
        "one per solution, each with its own blank node: {out:#?}"
    );
    assert_ne!(out[0], out[1]);
}

#[test]
fn a_constant_triple_comes_out_once_past_a_million_solutions() {
    // pwin/SemopsSystem#156: upstream emptied its set of emitted triples at 1,048,576, so a
    // triple emitted before then came out again. 1,100 x 1,100 solutions, each building a
    // distinct triple, take it past that; the constant triple must still come out once.
    let values = (0..1100)
        .map(|i| format!("<http://e/n{i}>"))
        .collect::<Vec<_>>()
        .join(" ");
    let query = format!(
        "CONSTRUCT {{ <http://e/k> <http://e/k> <http://e/k> . ?x <http://e/to> ?y }} \
         WHERE {{ VALUES ?x {{ {values} }} VALUES ?y {{ {values} }} }}"
    );
    let mut e = Engine::new();
    let session = Session::unrestricted(e.store()).expect("session");
    let view = e.view(&session);
    let QueryResults::Graph(triples) = Engine::query(&view, &query, None).expect("query") else {
        panic!("expected a graph");
    };
    let mut constant = 0;
    let mut total = 0usize;
    for triple in triples {
        let triple = triple.expect("triple");
        total += 1;
        if triple.subject.to_string() == "<http://e/k>" {
            constant += 1;
        }
    }
    assert_eq!(total, 1100 * 1100 + 1);
    assert_eq!(constant, 1);
    let _ = &mut e;
}
