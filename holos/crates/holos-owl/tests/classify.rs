//! The OWL 2 EL classifier, one completion rule at a time.
//!
//! Each case's expected hierarchy is ELK's (0.6, through ROBOT 1.9.10), except in two cases
//! where ELK leaves an axiom out whole and this classifier reads its OWL 2 EL part: a data
//! property's domain through a subproperty, and the EL half of an equivalence with a
//! universal restriction. There the expectation is HermiT's, which finds the same. GO's
//! whole taxonomy (57,456 direct subsumptions, equivalences and unsatisfiable classes) was
//! compared with ELK's when this was written and is identical; it is too large to keep here.

use holos_owl::{classify, read, Classification};
use oxrdfio::{RdfFormat, RdfParser};

const PREFIXES: &str = "@prefix : <https://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
";

fn run(body: &str) -> Classification {
    let text = format!("{PREFIXES}{body}");
    let triples = RdfParser::from_format(RdfFormat::Turtle)
        .for_slice(text.as_bytes())
        .map(|q| {
            let q = q.expect("parses");
            oxrdf::Triple::new(q.subject, q.predicate, q.object)
        })
        .collect();
    classify(&read(triples))
}

fn local(iri: &str) -> &str {
    iri.rsplit(['/', '#']).next().unwrap_or(iri)
}

/// The direct named superclasses of `class`, by local name.
fn supers(c: &Classification, class: &str) -> Vec<String> {
    c.superclasses
        .iter()
        .find(|(n, _)| local(n.as_str()) == class)
        .map(|(_, s)| s.iter().map(|n| local(n.as_str()).to_owned()).collect())
        .unwrap_or_else(|| panic!("{class} not classified: {:?}", c.superclasses))
}

fn unsat(c: &Classification) -> Vec<String> {
    c.unsatisfiable
        .iter()
        .map(|n| local(n.as_str()).to_owned())
        .collect()
}

#[test]
fn told_subsumptions_are_reduced_to_the_direct_ones() {
    let c = run(
        ":A a owl:Class ; rdfs:subClassOf :B . :B a owl:Class ; rdfs:subClassOf :C .
                 :C a owl:Class . :A rdfs:subClassOf :C .",
    );
    assert_eq!(supers(&c, "A"), ["B"]);
    assert_eq!(supers(&c, "B"), ["C"]);
    assert!(supers(&c, "C").is_empty());
    assert!(c.consistent && c.is_complete(), "{:?}", c.incomplete);
}

#[test]
fn a_definition_classifies_what_meets_it() {
    // Mother ⊑ Woman ⊓ ∃hasChild.Person, Woman ⊑ Person, Parent ≡ Person ⊓ ∃hasChild.Person.
    let c = run(":hasChild a owl:ObjectProperty .
        :Person a owl:Class . :Woman a owl:Class ; rdfs:subClassOf :Person .
        :Parent a owl:Class ; owl:equivalentClass [ a owl:Class ; owl:intersectionOf ( :Person
            [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] ) ] .
        :Mother a owl:Class ; rdfs:subClassOf :Woman ,
            [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] .");
    assert_eq!(supers(&c, "Mother"), ["Parent", "Woman"]);
    assert_eq!(supers(&c, "Parent"), ["Person"]);
}

#[test]
fn a_subproperty_carries_an_existential_up() {
    let c = run(
        ":hasChild a owl:ObjectProperty . :hasDaughter a owl:ObjectProperty ;
            rdfs:subPropertyOf :hasChild .
        :Person a owl:Class . :X a owl:Class ; rdfs:subClassOf
            [ a owl:Restriction ; owl:onProperty :hasDaughter ; owl:someValuesFrom :Person ] .
        :HasChild a owl:Class ; owl:equivalentClass
            [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] .",
    );
    assert_eq!(supers(&c, "X"), ["HasChild"]);
}

#[test]
fn transitivity_and_chains_compose_links() {
    let c = run(":partOf a owl:ObjectProperty , owl:TransitiveProperty .
        :hasParent a owl:ObjectProperty . :hasBrother a owl:ObjectProperty .
        :hasUncle a owl:ObjectProperty ; owl:propertyChainAxiom ( :hasParent :hasBrother ) .
        :Finger a owl:Class ; rdfs:subClassOf
            [ a owl:Restriction ; owl:onProperty :partOf ; owl:someValuesFrom :Hand ] .
        :Hand a owl:Class ; rdfs:subClassOf
            [ a owl:Restriction ; owl:onProperty :partOf ; owl:someValuesFrom :Arm ] .
        :Arm a owl:Class .
        :ArmPart a owl:Class ; owl:equivalentClass
            [ a owl:Restriction ; owl:onProperty :partOf ; owl:someValuesFrom :Arm ] .
        :Y a owl:Class . :Z a owl:Class ; rdfs:subClassOf [ a owl:Restriction ;
            owl:onProperty :hasParent ; owl:someValuesFrom [ a owl:Restriction ;
                owl:onProperty :hasBrother ; owl:someValuesFrom :Y ] ] .
        :HasUncleY a owl:Class ; owl:equivalentClass
            [ a owl:Restriction ; owl:onProperty :hasUncle ; owl:someValuesFrom :Y ] .");
    assert_eq!(supers(&c, "Finger"), ["ArmPart"]);
    assert_eq!(supers(&c, "Hand"), ["ArmPart"]);
    assert_eq!(supers(&c, "Z"), ["HasUncleY"]);
}

#[test]
fn domains_and_ranges_apply_and_a_range_does_not_leak() {
    let c = run(":teaches a owl:ObjectProperty ; rdfs:domain :Teacher .
        :hasPet a owl:ObjectProperty ; rdfs:range :Animal .
        :Teacher a owl:Class . :Course a owl:Class . :Animal a owl:Class . :Thing2 a owl:Class .
        :Lecturer a owl:Class ; rdfs:subClassOf
            [ a owl:Restriction ; owl:onProperty :teaches ; owl:someValuesFrom :Course ] .
        :PetOwner a owl:Class ; rdfs:subClassOf
            [ a owl:Restriction ; owl:onProperty :hasPet ; owl:someValuesFrom :Thing2 ] .
        :AnimalOwner a owl:Class ; owl:equivalentClass
            [ a owl:Restriction ; owl:onProperty :hasPet ; owl:someValuesFrom :Animal ] .
        :Rock a owl:Class ; rdfs:subClassOf :Thing2 .");
    assert_eq!(supers(&c, "Lecturer"), ["Teacher"]);
    assert_eq!(supers(&c, "PetOwner"), ["AnimalOwner"]);
    // The pet's range is on the pet, not on every Thing2.
    assert_eq!(supers(&c, "Rock"), ["Thing2"]);
    assert!(supers(&c, "Thing2").is_empty());
}

#[test]
fn disjointness_makes_classes_unsatisfiable_and_back_along_links() {
    let c = run(":r a owl:ObjectProperty .
        :B a owl:Class . :C a owl:Class . :B owl:disjointWith :C .
        :A a owl:Class ; rdfs:subClassOf :B , :C .
        :D a owl:Class ; rdfs:subClassOf
            [ a owl:Restriction ; owl:onProperty :r ; owl:someValuesFrom :A ] .
        :E a owl:Class ; rdfs:subClassOf :B .");
    assert_eq!(unsat(&c), ["A", "D"]);
    assert_eq!(supers(&c, "E"), ["B"]);
    assert!(c.consistent);
}

#[test]
fn an_individual_in_two_disjoint_classes_is_inconsistent() {
    let c = run(":B a owl:Class . :C a owl:Class . :B owl:disjointWith :C .
        :a a owl:NamedIndividual , :B , :C .");
    assert!(!c.consistent);
}

#[test]
fn individuals_get_their_direct_types() {
    let c = run(":hasChild a owl:ObjectProperty ; rdfs:range :Person .
        :Person a owl:Class . :Woman a owl:Class ; rdfs:subClassOf :Person .
        :Mother a owl:Class ; owl:equivalentClass [ a owl:Class ; owl:intersectionOf ( :Woman
            [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] ) ] .
        :ann a owl:NamedIndividual , :Woman ; :hasChild :bob . :bob a owl:NamedIndividual .");
    let types = |name: &str| -> Vec<String> {
        c.types
            .iter()
            .find(|(n, _)| local(n.as_str()) == name)
            .map(|(_, t)| t.iter().map(|n| local(n.as_str()).to_owned()).collect())
            .unwrap_or_default()
    };
    assert_eq!(types("ann"), ["Mother"]);
    // bob is a Person through hasChild's range.
    assert_eq!(types("bob"), ["Person"]);
}

#[test]
fn a_union_on_the_left_and_the_el_half_of_an_equivalence_are_read() {
    let c = run(":r a owl:ObjectProperty .
        :B a owl:Class . :C a owl:Class . :D a owl:Class . :E a owl:Class .
        [ a owl:Class ; owl:unionOf ( :B :C ) ] rdfs:subClassOf :D .
        :A a owl:Class ; owl:equivalentClass [ a owl:Class ; owl:intersectionOf ( :E
            [ a owl:Restriction ; owl:onProperty :r ; owl:allValuesFrom :B ] ) ] .");
    assert_eq!(supers(&c, "B"), ["D"]);
    assert_eq!(supers(&c, "C"), ["D"]);
    assert_eq!(supers(&c, "A"), ["E"]);
    // E ⊑ A would need the universal restriction, which is left out and said so.
    assert!(supers(&c, "E").is_empty());
    assert!(!c.is_complete());
    assert_eq!(c.ignored.len(), 1);
}

#[test]
fn a_reflexive_property_links_each_class_to_itself() {
    let c = run(":knows a owl:ObjectProperty , owl:ReflexiveProperty .
        :Person a owl:Class .
        :KnowsAPerson a owl:Class ; owl:equivalentClass
            [ a owl:Restriction ; owl:onProperty :knows ; owl:someValuesFrom :Person ] .");
    assert_eq!(supers(&c, "Person"), ["KnowsAPerson"]);
}

#[test]
fn a_class_equivalent_to_owl_thing_is_reported_with_it() {
    let c = run(":A a owl:Class . :B a owl:Class . owl:Thing rdfs:subClassOf :A .");
    assert!(
        c.equivalents
            .iter()
            .any(|set| set.iter().any(|n| local(n.as_str()) == "A")
                && set.iter().any(|n| local(n.as_str()) == "Thing")),
        "{:?}",
        c.equivalents
    );
    assert!(supers(&c, "B").is_empty());
}

#[test]
fn a_data_property_domain_applies_through_subproperties() {
    let c = run(":age a owl:DatatypeProperty ; rdfs:domain :Living .
        :ageInYears a owl:DatatypeProperty ; rdfs:subPropertyOf :age .
        :Living a owl:Class .
        :Dated a owl:Class ; rdfs:subClassOf [ a owl:Restriction ; owl:onProperty :ageInYears ;
            owl:someValuesFrom xsd:integer ] .");
    assert_eq!(supers(&c, "Dated"), ["Living"]);
}

#[test]
fn a_pure_el_ontology_is_complete_and_its_report_says_so() {
    let c = run(":p a owl:ObjectProperty . :A a owl:Class ; rdfs:subClassOf
        [ a owl:Restriction ; owl:onProperty :p ; owl:someValuesFrom :B ] . :B a owl:Class .");
    assert!(c.is_complete(), "{:?}", c.incomplete);
    assert!(c.ignored.is_empty());
}

// Data ranges, functional data properties and datatype definitions are not reasoned about,
// and the report says so only where they could change an answer (#159).

const NAME: &str = ":Person a owl:Class . :Employee a owl:Class ; rdfs:subClassOf :Person .
    :name a owl:DatatypeProperty , owl:FunctionalProperty ; rdfs:domain :Person ;
        rdfs:range xsd:string .";

#[test]
fn a_data_range_no_class_restricts_leaves_the_answers_complete() {
    let c = run(NAME);
    assert!(c.is_complete(), "{:?}", c.incomplete);
    // Asking only that a value exists constrains none.
    let c = run(&format!(
        "{NAME} :Named a owl:Class ; rdfs:subClassOf [ a owl:Restriction ;
            owl:onProperty :name ; owl:someValuesFrom rdfs:Literal ] ."
    ));
    assert!(c.is_complete(), "{:?}", c.incomplete);
}

#[test]
fn a_restriction_on_a_ranged_value_leaves_the_classes_undecided() {
    // HermiT: Employee is unsatisfiable, since a name is a string and not an integer.
    let c = run(&format!(
        "{NAME} :Employee rdfs:subClassOf [ a owl:Restriction ; owl:onProperty :name ;
            owl:someValuesFrom xsd:integer ] ."
    ));
    assert!(!c.classes_complete(), "{:?}", c.incomplete);
    assert!(c
        .incomplete
        .iter()
        .any(|r| r.starts_with("data ranges, functional")));
    // Two values for a functional property: the same.
    let c = run(&format!(
        "{NAME} :Employee rdfs:subClassOf [ a owl:Restriction ; owl:onProperty :name ;
            owl:hasValue \"a\" ] , [ a owl:Restriction ; owl:onProperty :name ; owl:hasValue \"b\" ] ."
    ));
    assert!(!c.classes_complete(), "{:?}", c.incomplete);
}

#[test]
fn a_range_that_may_be_empty_leaves_any_value_undecided() {
    let c = run(
        ":Person a owl:Class . :Impossible a owl:Class ; rdfs:subClassOf
        [ a owl:Restriction ; owl:onProperty :code ; owl:someValuesFrom rdfs:Literal ] .
        :code a owl:DatatypeProperty ; rdfs:range [ a rdfs:Datatype ;
            owl:intersectionOf ( xsd:string xsd:integer ) ] .",
    );
    assert!(!c.classes_complete(), "{:?}", c.incomplete);
}

#[test]
fn a_data_range_in_a_restriction_that_may_be_empty_is_said_so() {
    // No range axiom at all: the restriction's own range is empty, so Impossible is.
    let c = run(
        ":code a owl:DatatypeProperty . :Impossible a owl:Class ; rdfs:subClassOf
        [ a owl:Restriction ; owl:onProperty :code ; owl:someValuesFrom [ a rdfs:Datatype ;
            owl:intersectionOf ( xsd:string xsd:integer ) ] ] .",
    );
    assert!(!c.classes_complete(), "{:?}", c.incomplete);
    assert!(c.incomplete.iter().any(|r| r.contains("may be empty")));
}

#[test]
fn data_values_and_keys_leave_only_the_individuals_undecided() {
    let c = run(&format!(
        "{NAME} :alice a :Employee ; :name \"Alice\" .
        :Person owl:hasKey ( :name ) ."
    ));
    assert!(!c.is_complete(), "{:?}", c.incomplete);
    assert!(c.classes_complete(), "{:?}", c.incomplete);
    assert_eq!(c.incomplete, c.incomplete_for_individuals);
    assert_eq!(c.incomplete.len(), 2, "{:?}", c.incomplete);
}
