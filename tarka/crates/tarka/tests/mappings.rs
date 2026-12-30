//! Every mapping against its reference output.
//!
//! The references for TARQL are oxi-gen's output (`expected/*.nt`), with one
//! deliberate difference: `extra/bound.rq`, where tarka gives TARQL's answer for
//! `BOUND(?column)`. The references for OTTR are Lutra's.

use holos_engine::oxrdf;
mod common;

use common::*;
use oxrdf::vocab::xsd;
use oxrdf::{Graph, Literal, Term, Triple};
use tarka::io::CsvOptions;

/// (query, CSV, has a header row)
const TARQL_CASES: &[(&str, &str, bool)] = &[
    ("oxigen/escaped_chars.rq", "oxigen/escaped_chars.csv", true),
    ("oxigen/optional_field.rq", "oxigen/optional_field.csv", true),
    ("oxigen/quoted_empty.rq", "oxigen/quoted_empty.csv", true),
    ("oxigen/successor_field.rq", "oxigen/successor_field.csv", true),
    ("oxigen/with_dup.rq", "oxigen/data_100.csv", true),
    ("oxigen/splitfuncs.rq", "oxigen/split.csv", false),
    ("extra/people.rq", "extra/people.csv", true),
    ("extra/orgs.rq", "extra/orgs.csv", true),
    ("extra/constants.rq", "extra/constants.csv", true),
    ("extra/bound.rq", "extra/bound.csv", true),
];

fn expected_for(query: &str) -> Graph {
    let q = fixture(query);
    read_graph(&q.parent().unwrap().join("expected").join(format!("{}.nt", q.file_stem().unwrap().to_string_lossy())))
}

#[test]
fn tarql_mappings() {
    for (query, csv, has_headers) in TARQL_CASES {
        let actual = run_csv(&tarql(&fixture(query)), &fixture(csv), header(*has_headers));
        assert_same(&expected_for(query), &actual, query);
    }
}

const RETAIL: [(&str, &str); 3] = [("customers", "rt:CustomerRow"), ("products", "rt:ProductRow"), ("orders", "rt:OrderRow")];

/// The same transformation written as TARQL and as a modular OTTR library gives the
/// same RDF, term for term, as oxi-gen running the TARQL.
#[test]
fn retail_as_tarql_and_as_ottr() {
    for (dataset, root) in RETAIL {
        let csv = fixture(&format!("retail/{dataset}.csv"));
        let expected = read_graph(&fixture(&format!("retail/expected/{dataset}.nt")));
        let via_tarql = run_csv(&tarql(&fixture(&format!("retail/tarql/{dataset}.rq"))), &csv, CsvOptions::default());
        assert_same(&expected, &via_tarql, &format!("{dataset} (TARQL)"));
        let via_ottr = run_csv(&ottr(&[fixture("retail/ottr")], &[root], &[]), &csv, CsvOptions::default());
        assert_same(&expected, &via_ottr, &format!("{dataset} (OTTR)"));
    }
}

/// ottr2sparql's conversions run as they are: the library decomposed from the TARQL
/// (its root templates carry the WHERE clause in `tq:` annotations), and the library
/// from OTTR → TARQL → OTTR.
///
/// The first gives the native TARQL's output term for term: it keeps the TARQL's casts, and a
/// cast gives the canonical value. The second types the cells for the hand-written OTTR's typed
/// parameters with `STRDT`, which keeps each cell as written (SPARQL 1.1 §17.4.3.10;
/// pwin/SemopsSystem#171), as OTTR keeps an argument's literal as given. So it gives the same
/// values, with the CSV's lexical forms: `"250000.00"^^xsd:decimal` where the native TARQL's
/// cast gives `"250000"`.
#[test]
fn converted_libraries() {
    for (dataset, _) in RETAIL {
        let expected = read_graph(&fixture(&format!("retail/expected/{dataset}.nt")));
        let run = |library: &str| {
            let plan = ottr(&[fixture(library)], &[&format!("http://example.com/retail/q/{dataset}")], &[]);
            run_csv(&plan, &fixture(&format!("retail/{dataset}.csv")), CsvOptions::default())
        };
        assert_same(&expected, &run("retail/converted/ottr-from-tarql"), &format!("ottr-from-tarql {dataset}"));
        let round_trip = run("retail/converted/ottr-round-trip");
        assert_same(&by_value(&expected), &by_value(&round_trip), &format!("ottr-round-trip {dataset}, by value"));
        if dataset == "customers" {
            let as_written = Literal::new_typed_literal("250000.00", xsd::DECIMAL);
            assert!(round_trip.iter().any(|t| t.object == as_written.as_ref().into()), "the round trip keeps the cell as written");
        }
    }
}

#[test]
fn ottr_libraries_match_lutra() {
    let products =
        run_csv(&ottr(&[fixture("extra/products.stottr")], &["t:Product"], &[]), &fixture("extra/products.csv"), CsvOptions::default());
    assert_same(&read_graph(&fixture("extra/expected/products_ottr.nt")), &products, "t:Product");
    let people = fixture("people/people.stottr");
    let person = run_csv(&ottr(std::slice::from_ref(&people), &["ex:Person"], &[]), &fixture("people/people.csv"), CsvOptions::default());
    assert_same(&read_graph(&fixture("people/expected/person.nt")), &person, "ex:Person");
    // a list column: one ex:HasSkill per skill, one record node per person
    let employee = run_csv(&ottr(&[people], &["ex:Employee"], &[("skills", ";")]), &fixture("people/people.csv"), CsvOptions::default());
    assert_same(&read_graph(&fixture("people/expected/employee.nt")), &employee, "ex:Employee");
}

#[test]
fn instances_expand_like_lutra() {
    for (library, instances, expected) in [
        ("extra/products.stottr", "extra/products.inst.stottr", "extra/expected/products_ottr.nt"),
        ("people/people.stottr", "people/person.inst.stottr", "people/expected/person.nt"),
        ("people/people.stottr", "people/employee.inst.stottr", "people/expected/employee.nt"),
    ] {
        let lib = tarka::ottr::Library::load(&[fixture(library)]).unwrap();
        let doc = tarka::ottr::parse_stottr(&std::fs::read_to_string(fixture(instances)).unwrap(), instances).unwrap();
        let mut triples = Vec::new();
        tarka::expand_instances(&lib, &doc.instances, &mut triples).unwrap();
        assert_same(&read_graph(&fixture(expected)), &triples.into_iter().collect(), instances);
    }
}

/// The graph with each literal of an XSD datatype it knows written in that datatype's canonical
/// form, so that equal values are equal terms: `"250000.00"^^xsd:decimal` as `"250000"`.
pub fn by_value(g: &Graph) -> Graph {
    g.iter()
        .map(|t| {
            let t = t.into_owned();
            Triple::new(t.subject, t.predicate, canonical_literal(t.object))
        })
        .collect()
}

fn canonical_literal(term: Term) -> Term {
    use oxsdatatypes::{Boolean, Date, DateTime, Decimal, Double, Float, Integer, Time};
    let Term::Literal(literal) = &term else {
        return term;
    };
    let value = literal.value();
    let canonical = match literal.datatype().as_str().strip_prefix("http://www.w3.org/2001/XMLSchema#") {
        Some("decimal") => value.parse::<Decimal>().ok().map(|v| v.to_string()),
        Some("integer") => value.parse::<Integer>().ok().map(|v| v.to_string()),
        Some("boolean") => value.parse::<Boolean>().ok().map(|v| v.to_string()),
        Some("double") => value.parse::<Double>().ok().map(|v| v.to_string()),
        Some("float") => value.parse::<Float>().ok().map(|v| v.to_string()),
        Some("dateTime") => value.parse::<DateTime>().ok().map(|v| v.to_string()),
        Some("date") => value.parse::<Date>().ok().map(|v| v.to_string()),
        Some("time") => value.parse::<Time>().ok().map(|v| v.to_string()),
        _ => None,
    };
    match canonical {
        Some(lexical) => Literal::new_typed_literal(lexical, literal.datatype().into_owned()).into(),
        None => term,
    }
}
