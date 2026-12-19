//! The lower and upper bounds, against HermiT.
//!
//! The invariant, on every consistent ontology: everything the lower bound derives follows
//! (HermiT derives it), and everything that follows is in the upper bound. On 245 files from
//! the courses and the modularisation workbook it held for all 234 HermiT finds consistent,
//! with the lower bound equal to HermiT's realisation on 232; the bounds proved 220 of them
//! consistent, and found all 9 inconsistent ones inconsistent. The cases here are smaller,
//! each with HermiT's answer.

use holos_owl::model::Individual;
use holos_owl::{bounds, read, Bounds, Consistency};
use oxrdfio::{RdfFormat, RdfParser};

const PREFIXES: &str = "@prefix : <https://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
";

fn run(body: &str) -> Bounds {
    let text = format!("{PREFIXES}{body}");
    let triples = RdfParser::from_format(RdfFormat::Turtle)
        .for_slice(text.as_bytes())
        .map(|q| {
            let q = q.expect("parses");
            oxrdf::Triple::new(q.subject, q.predicate, q.object)
        })
        .collect();
    bounds(&read(triples))
}

fn local(iri: &str) -> &str {
    iri.rsplit(['/', '#']).next().unwrap_or(iri)
}

fn name(i: &Individual) -> String {
    match i {
        Individual::Named(n) => local(n.as_str()).to_owned(),
        Individual::Anonymous(b) => b.to_string(),
    }
}

/// `individual:Class` for each class assertion in a model.
fn types(model: &holos_owl::bounds::Model) -> Vec<String> {
    model
        .classes
        .iter()
        .map(|(i, c)| format!("{}:{}", name(i), local(c.as_str())))
        .collect()
}

#[test]
fn issue_118_a_functional_data_property_with_two_values_is_inconsistent() {
    let b = run(":d a owl:DatatypeProperty , owl:FunctionalProperty . :x :d 1921 , 1923 .");
    assert_eq!(b.consistency, Consistency::Inconsistent);
    let clash = b.lower.clash.as_deref().unwrap_or_default();
    assert!(clash.contains("functional data property"), "{clash}");
    // Strings and years too.
    let b = run(":d a owl:DatatypeProperty , owl:FunctionalProperty . :x :d \"a\" , \"b\" .");
    assert_eq!(b.consistency, Consistency::Inconsistent);
}

#[test]
fn issue_118_one_value_written_two_ways_is_one_value() {
    let b =
        run(":d a owl:DatatypeProperty , owl:FunctionalProperty . :x :d 1 , \"01\"^^xsd:integer .");
    assert_eq!(
        b.consistency,
        Consistency::Consistent,
        "{:?}",
        b.lower.clash
    );
}

#[test]
fn issue_118_a_data_max_cardinality_is_checked() {
    let b = run(":d a owl:DatatypeProperty .
        :Q a owl:Class ; owl:equivalentClass [ a owl:Restriction ; owl:onProperty :d ;
            owl:maxCardinality \"1\"^^xsd:nonNegativeInteger ] .
        :x a :Q ; :d 1 , 2 .");
    assert_eq!(b.consistency, Consistency::Inconsistent);
    assert!(b
        .lower
        .clash
        .as_deref()
        .unwrap_or_default()
        .contains("at most 1"));
}

#[test]
fn issue_118_an_ill_typed_literal_is_inconsistent() {
    let b = run(":d a owl:DatatypeProperty . :x :d \"abc\"^^xsd:integer .");
    assert_eq!(b.consistency, Consistency::Inconsistent);
    assert!(b
        .lower
        .clash
        .as_deref()
        .unwrap_or_default()
        .contains("ill-typed"));
}

#[test]
fn a_value_outside_a_data_range_is_inconsistent() {
    let b = run(":d a owl:DatatypeProperty ; rdfs:range xsd:integer . :x :d \"text\" .");
    assert_eq!(b.consistency, Consistency::Inconsistent);
}

#[test]
fn a_union_domain_leaves_a_gap_and_consistency_is_still_proved() {
    // HermiT: x is a Bookshop or a Publisher, so neither is entailed; y is typed.
    let b = run(":locatedIn a owl:ObjectProperty ;
            rdfs:domain [ a owl:Class ; owl:unionOf ( :Bookshop :Publisher ) ] .
        :Bookshop a owl:Class . :Publisher a owl:Class . :Bookshop owl:disjointWith :Publisher .
        :x :locatedIn :town . :y a :Bookshop ; :locatedIn :town .");
    assert_eq!(b.consistency, Consistency::Consistent);
    assert_eq!(types(&b.lower), ["y:Bookshop"]);
    let gap: Vec<String> = b
        .class_gap()
        .iter()
        .map(|(i, c)| format!("{}:{}", name(i), local(c.as_str())))
        .collect();
    assert_eq!(gap, ["x:Bookshop", "x:Publisher"]);
    assert!(!b.exact());
}

#[test]
fn an_rl_ontology_is_decided_exactly() {
    let b = run(
        ":worksFor a owl:ObjectProperty ; rdfs:domain :Employee ; rdfs:range :Org .
        :Employee a owl:Class ; rdfs:subClassOf :Person . :Person a owl:Class . :Org a owl:Class .
        :partOf a owl:ObjectProperty , owl:TransitiveProperty .
        :ann :worksFor :acme . :acme :partOf :group . :group :partOf :holding .",
    );
    assert_eq!(b.consistency, Consistency::Consistent);
    assert!(b.exact(), "gap: {:?} {:?}", b.class_gap(), b.property_gap());
    assert_eq!(types(&b.lower), ["acme:Org", "ann:Employee", "ann:Person"]);
    assert!(b.lower.properties.iter().any(|(a, p, c)| name(a) == "acme"
        && local(p.as_str()) == "partOf"
        && name(c) == "holding"));
}

#[test]
fn an_existential_reaches_a_class_only_through_the_upper_bound() {
    // Parent ⊑ ∃hasChild.Person, ∃hasChild.Person ⊑ HasChild: HermiT puts ann in HasChild,
    // which needs the existential's successor, so only the upper bound has it.
    let b = run(":hasChild a owl:ObjectProperty . :Person a owl:Class .
        :Parent a owl:Class ; rdfs:subClassOf
            [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] .
        :HasChild a owl:Class ; owl:equivalentClass
            [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] .
        :ann a :Parent .");
    assert!(types(&b.upper).contains(&"ann:HasChild".to_owned()));
    assert!(!types(&b.lower).contains(&"ann:HasChild".to_owned()));
    assert_eq!(b.consistency, Consistency::Consistent);
}

#[test]
fn inverses_chains_and_functional_properties() {
    let b = run(":hasParent a owl:ObjectProperty ; owl:inverseOf :hasChild .
        :hasChild a owl:ObjectProperty .
        :hasBrother a owl:ObjectProperty .
        :hasUncle a owl:ObjectProperty ; owl:propertyChainAxiom ( :hasParent :hasBrother ) .
        :hasMother a owl:ObjectProperty , owl:FunctionalProperty .
        :bob :hasChild :cat . :bob :hasBrother :dan .
        :cat :hasMother :eve , :evelyn .");
    let has = |s: &str, p: &str, o: &str| {
        b.lower
            .properties
            .iter()
            .any(|(a, q, c)| name(a) == s && local(q.as_str()) == p && name(c) == o)
    };
    assert!(has("cat", "hasParent", "bob"));
    assert!(has("cat", "hasUncle", "dan"));
    assert!(b
        .lower
        .same
        .iter()
        .any(|set| set.iter().map(name).collect::<Vec<_>>() == ["eve", "evelyn"]));
}

#[test]
fn same_and_different_is_a_contradiction() {
    let b = run(":a owl:sameAs :b . :a owl:differentFrom :b .");
    assert_eq!(b.consistency, Consistency::Inconsistent);
}

#[test]
fn a_key_over_a_data_property_merges_individuals_by_value() {
    // Two works with one ISBN, written two ways, are one work.
    let b = run(
        ":isbn a owl:DatatypeProperty . :Work a owl:Class ; owl:hasKey ( :isbn ) .
        :w1 a owl:NamedIndividual , :Work ; :isbn \"0123\" .
        :w2 a owl:NamedIndividual , :Work ; :isbn \"0123\" .
        :w3 a owl:NamedIndividual , :Work ; :isbn \"9999\" .",
    );
    assert!(b.upper_complete);
    let same: Vec<Vec<String>> = b
        .lower
        .same
        .iter()
        .map(|s| s.iter().map(name).collect())
        .collect();
    assert_eq!(same, [["w1", "w2"]]);
}

#[test]
fn an_unsatisfiable_class_with_a_member_is_inconsistent() {
    let b = run(":B a owl:Class . :C a owl:Class . :B owl:disjointWith :C .
        :A a owl:Class ; rdfs:subClassOf :B , :C . :x a :A .");
    assert_eq!(b.consistency, Consistency::Inconsistent);
    assert!(b
        .lower
        .clash
        .as_deref()
        .unwrap_or_default()
        .contains("DisjointClasses"));
}

#[test]
fn the_upper_model_names_its_fresh_constants() {
    let b = run(":r a owl:ObjectProperty . :A a owl:Class ; rdfs:subClassOf
        [ a owl:Restriction ; owl:onProperty :r ; owl:someValuesFrom :B ] . :B a owl:Class .
        :x a :A .");
    assert!(b.upper.triples.iter().any(|t| t
        .object
        .to_string()
        .contains(holos_owl::bounds::SKOLEM_PREFIX)));
    assert!(!b.lower.triples.iter().any(|t| t
        .object
        .to_string()
        .contains(holos_owl::bounds::SKOLEM_PREFIX)));
}
