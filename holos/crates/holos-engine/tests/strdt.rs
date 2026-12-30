//! `STRDT` makes a literal "with lexical form and type as specified by the arguments"
//! (SPARQL 1.1 §17.4.3.10), and that literal is what a variable bound to it holds
//! (pwin/SemopsSystem#171).
//!
//! Upstream spareval turned the literal into its value at once, so a bound `STRDT` came out in
//! the datatype's canonical form and with its primitive datatype: `"5000.00"^^xsd:decimal` as
//! `"5000"`, `"5"^^xsd:int` as `"5"^^xsd:integer`. The value is still what an expression around
//! `STRDT` works with, so arithmetic on it is unchanged.

use holos_engine::Engine;
use holos_security::Session;
use oxrdfio::RdfFormat;
use spareval::QueryResults;

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";

/// The values `?x` takes in `query`, as N-Triples terms, in order.
fn values(data: &str, query: &str) -> Vec<String> {
    let mut e = Engine::new();
    e.bulk_load(data.as_bytes(), RdfFormat::Turtle, None)
        .expect("load");
    let session = Session::unrestricted(e.store()).expect("session");
    let view = e.view(&session);
    let query = format!("PREFIX xsd: <{XSD}> {query}");
    let QueryResults::Solutions(iter) = Engine::query(&view, &query, None).expect("query") else {
        panic!("expected solutions");
    };
    iter.map(|s| {
        s.expect("solution")
            .get("x")
            .map_or_else(|| "unbound".to_owned(), ToString::to_string)
    })
    .collect()
}

/// `?x` bound by one expression, with no data.
fn bound(expression: &str) -> String {
    values(
        "",
        &format!("SELECT ?x WHERE {{ BIND({expression} AS ?x) }}"),
    )
    .remove(0)
}

fn typed(lexical: &str, datatype: &str) -> String {
    format!("\"{lexical}\"^^<{XSD}{datatype}>")
}

#[test]
fn a_bound_strdt_keeps_the_lexical_form_it_is_given() {
    for (lexical, datatype) in [
        ("5000.00", "decimal"),
        ("007", "integer"),
        ("+7", "integer"),
        ("1", "boolean"),
        ("1.0e0", "double"),
        ("2019-03-01+00:00", "date"),
        ("2019-03-01T09:30:00+00:00", "dateTime"),
        ("09:30:00.500Z", "time"),
        ("PT1.50S", "duration"),
    ] {
        assert_eq!(
            bound(&format!("STRDT(\"{lexical}\", xsd:{datatype})")),
            typed(lexical, datatype),
            "{lexical} as xsd:{datatype}"
        );
    }
}

#[test]
fn a_bound_strdt_keeps_a_derived_datatype() {
    assert_eq!(bound("STRDT(\"5\", xsd:int)"), typed("5", "int"));
    assert_eq!(
        bound("STRDT(\"200\", xsd:unsignedByte)"),
        typed("200", "unsignedByte")
    );
    assert_eq!(
        bound("STRDT(\"2019-03-01T09:30:00Z\", xsd:dateTimeStamp)"),
        typed("2019-03-01T09:30:00Z", "dateTimeStamp")
    );
}

#[test]
fn a_canonical_literal_and_an_ill_typed_one_come_out_as_before() {
    assert_eq!(
        bound("STRDT(\"5000\", xsd:decimal)"),
        typed("5000", "decimal")
    );
    assert_eq!(
        bound("STRDT(\"true\", xsd:boolean)"),
        typed("true", "boolean")
    );
    assert_eq!(
        bound("STRDT(\"abc\", xsd:integer)"),
        typed("abc", "integer")
    );
    assert_eq!(bound("STRDT(\"x\", xsd:string)"), "\"x\"");
}

#[test]
fn if_and_coalesce_return_the_literal_as_given() {
    assert_eq!(
        bound("IF(true, STRDT(\"007\", xsd:integer), 0)"),
        typed("007", "integer")
    );
    assert_eq!(
        bound("COALESCE(?nothing, STRDT(\"5\", xsd:int))"),
        typed("5", "int")
    );
}

#[test]
fn arithmetic_and_comparison_still_use_the_value() {
    // Inside another expression STRDT gives its value, as before.
    assert_eq!(
        bound("STRDT(\"007\", xsd:integer) + 1"),
        typed("8", "integer")
    );
    assert_eq!(
        bound("STRDT(\"5000.00\", xsd:decimal) = 5000"),
        typed("true", "boolean")
    );
    // And a variable bound to it is read back as its value.
    assert_eq!(
        values(
            "",
            "SELECT ?x WHERE { BIND(STRDT(\"007\", xsd:integer) AS ?a) BIND(?a + 1 AS ?x) }"
        ),
        vec![typed("8", "integer")]
    );
    assert_eq!(
        values(
            "",
            "SELECT ?x WHERE { BIND(STRDT(\"5\", xsd:int) AS ?x) FILTER(?x > 4) }"
        ),
        vec![typed("5", "int")]
    );
}

#[test]
fn a_projected_strdt_keeps_it_too() {
    assert_eq!(
        values("", "SELECT (STRDT(\"0.50\", xsd:decimal) AS ?x) WHERE {}"),
        vec![typed("0.50", "decimal")]
    );
}
