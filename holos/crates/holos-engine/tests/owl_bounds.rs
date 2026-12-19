//! Queries over the OWL 2 bounds: which queries are taken, and what their answers are.

use holos_engine::owl_bounds::{answer, Answers, BoundsQueryError};
use oxrdf::Term;
use oxrdfio::{RdfFormat, RdfParser};

const PREFIXES: &str = "@prefix : <https://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
";

fn ask(body: &str, query: &str) -> Result<Answers, BoundsQueryError> {
    let text = format!("{PREFIXES}{body}");
    let triples = RdfParser::from_format(RdfFormat::Turtle)
        .for_slice(text.as_bytes())
        .map(|q| {
            let q = q.expect("parses");
            oxrdf::Triple::new(q.subject, q.predicate, q.object)
        })
        .collect();
    let ontology = holos_owl::read(triples);
    let bounds = holos_owl::bounds(&ontology);
    answer(
        &ontology,
        &bounds,
        &format!("PREFIX : <https://example.org/> {query}"),
        None,
    )
}

fn rows(answers: &Answers) -> (Vec<String>, Vec<String>) {
    let Answers::Solutions {
        certain, possible, ..
    } = answers
    else {
        panic!("a SELECT gives rows")
    };
    let show = |rows: &[Vec<Option<Term>>]| {
        rows.iter()
            .map(|r| {
                r.iter()
                    .map(|t| t.as_ref().map(ToString::to_string).unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    };
    (show(certain), show(possible))
}

#[test]
fn a_fresh_individual_is_not_an_answer() {
    // ann has a child, who is no one named: the upper bound's fresh constant for it is not an
    // answer for ?c, but it is a witness for ?p.
    let body = ":hasChild a owl:ObjectProperty . :Person a owl:Class .
        :Parent a owl:Class ; rdfs:subClassOf
            [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] .
        :ann a :Parent .";
    let a = ask(body, "SELECT ?c WHERE { :ann :hasChild ?c }").expect("answers");
    assert_eq!(rows(&a), (vec![], vec![]));
    let a = ask(body, "SELECT ?p WHERE { ?p :hasChild ?c . ?c a :Person }").expect("answers");
    assert_eq!(
        rows(&a),
        (vec![], vec!["<https://example.org/ann>".to_owned()])
    );
}

#[test]
fn paths_unions_values_and_filters_are_monotone() {
    let body = ":partOf a owl:ObjectProperty , owl:TransitiveProperty .
        :a :partOf :b . :b :partOf :c . :c rdfs:label \"C\" .";
    let a = ask(
        body,
        "SELECT DISTINCT ?x WHERE {
            { ?x :partOf+ ?y } UNION { VALUES ?x { :c } }
            FILTER (?x != :b)
        } ORDER BY ?x",
    )
    .expect("answers");
    assert_eq!(
        rows(&a).0,
        ["<https://example.org/a>", "<https://example.org/c>"]
    );
    // The transitive closure is in the bounds already, and the label came along.
    let a = ask(
        body,
        "ASK { :a :partOf ?z . ?z <http://www.w3.org/2000/01/rdf-schema#label> \"C\" }",
    )
    .expect("answers");
    assert_eq!(
        a,
        Answers::Boolean {
            certain: true,
            possible: true
        }
    );
}

#[test]
fn what_is_not_monotone_is_refused() {
    for (query, what) in [
        ("SELECT ?x WHERE { ?x a ?c MINUS { ?x a :A } }", "MINUS"),
        ("SELECT ?x WHERE { GRAPH ?g { ?x a ?c } }", "GRAPH"),
        (
            "SELECT ?x WHERE { ?x a ?c FILTER EXISTS { ?x ?p ?o } }",
            "EXISTS",
        ),
        (
            "SELECT ?x FROM <https://example.org/g> WHERE { ?x a ?c }",
            "FROM",
        ),
        ("DESCRIBE :a", "only SELECT and ASK"),
    ] {
        match ask(":a a owl:Thing .", query) {
            Err(BoundsQueryError::NotMonotone(m)) => assert!(m.contains(what), "{query}: {m}"),
            other => panic!("{query}: {other:?}"),
        }
    }
    assert!(matches!(
        ask(":a a owl:Thing .", "SELECT WHERE"),
        Err(BoundsQueryError::Syntax(_))
    ));
}
