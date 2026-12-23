//! OWL 2 RL, materialised: one test per family of rules, each through a real query over the
//! data and the entailment graph, and one per kind of inconsistency the rules report.

use holos_core::TermId;
use holos_engine::entailment::{self, Profile, Report};
use holos_engine::{Engine, QueryOptions};
use holos_security::Session;
use oxrdfio::RdfFormat;
use spareval::QueryResults;

const PREFIXES: &str = "@prefix ex: <http://example.com/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
";

fn entailed_graph(engine: &mut Engine) -> TermId {
    engine
        .store_mut()
        .encode_quad(
            oxrdf::Quad {
                subject: oxrdf::NamedNode::new_unchecked("http://example.com/marker").into(),
                predicate: oxrdf::NamedNode::new_unchecked("http://example.com/marker"),
                object: oxrdf::Term::NamedNode(oxrdf::NamedNode::new_unchecked(
                    entailment::DEFAULT_GRAPH_IRI,
                )),
                graph_name: oxrdf::GraphName::DefaultGraph,
            }
            .as_ref(),
        )
        .expect("encode")
        .object
}

fn load(turtle: &str) -> Engine {
    let mut engine = Engine::new();
    engine
        .bulk_load(
            format!("{PREFIXES}{turtle}").as_bytes(),
            RdfFormat::Turtle,
            None,
        )
        .expect("load");
    engine
}

fn run_with(engine: &mut Engine, profile: Profile, budget: usize) -> Result<Report, String> {
    let graph = entailed_graph(engine);
    let mut session = Session::unrestricted(engine.store()).expect("session");
    entailment::materialise_profile(engine, &mut session, Some(graph), budget, profile)
        .map_err(|e| e.to_string())
}

fn run(engine: &mut Engine) -> Report {
    run_with(engine, Profile::OwlRl, entailment::DEFAULT_BUDGET).expect("materialise")
}

/// Whether `pattern` matches the data and the entailment graph together.
fn holds(engine: &Engine, pattern: &str) -> bool {
    let session = Session::unrestricted(engine.store()).expect("session");
    let view = engine.view(&session);
    let options = QueryOptions::new()
        .with_default_graph(oxrdf::GraphName::DefaultGraph)
        .with_default_graph(oxrdf::GraphName::NamedNode(
            oxrdf::NamedNode::new_unchecked(entailment::DEFAULT_GRAPH_IRI),
        ));
    let query = format!(
        "PREFIX ex: <http://example.com/> PREFIX owl: <http://www.w3.org/2002/07/owl#> \
         PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#> ASK {{ {pattern} }}"
    );
    let (results, _) = Engine::query_with(&view, &query, &options).expect("query");
    match results {
        QueryResults::Boolean(b) => b,
        _ => panic!("an ASK gives a boolean"),
    }
}

/// Asserts `pattern` holds after the closure and not before, so each test shows the rule at
/// work rather than something the data already said.
fn entails(turtle: &str, pattern: &str) {
    let mut engine = load(turtle);
    assert!(!holds(&engine, pattern), "already holds before: {pattern}");
    let report = run(&mut engine);
    assert!(holds(&engine, pattern), "not entailed: {pattern}");
    assert_eq!(report.clash_count, 0, "{:?}", report.clashes);
}

fn clashes(turtle: &str) -> Report {
    let mut engine = load(turtle);
    run(&mut engine)
}

#[test]
fn the_rdfs_closure_is_part_of_it() {
    entails(
        "ex:hasPet rdfs:domain ex:Person . ex:Person rdfs:subClassOf ex:Agent .
         ex:alice ex:hasPet ex:rex .",
        "ex:alice a ex:Agent",
    );
}

#[test]
fn prp_trp_closes_a_transitive_property() {
    entails(
        "ex:ancestor a owl:TransitiveProperty .
         ex:a ex:ancestor ex:b . ex:b ex:ancestor ex:c . ex:c ex:ancestor ex:d .",
        "ex:a ex:ancestor ex:d",
    );
}

#[test]
fn prp_symp_and_prp_inv_reverse_a_statement() {
    entails(
        "ex:marriedTo a owl:SymmetricProperty . ex:alice ex:marriedTo ex:bob .",
        "ex:bob ex:marriedTo ex:alice",
    );
    entails(
        "ex:parentOf owl:inverseOf ex:childOf . ex:alice ex:parentOf ex:carol .",
        "ex:carol ex:childOf ex:alice",
    );
}

#[test]
fn prp_fp_merges_two_values_and_eq_rep_copies_what_is_said() {
    entails(
        "ex:hasMother a owl:FunctionalProperty .
         ex:carol ex:hasMother ex:alice , ex:alicia . ex:alicia ex:livesIn ex:york .",
        "ex:alice owl:sameAs ex:alicia . ex:alicia owl:sameAs ex:alice . ex:alice ex:livesIn ex:york",
    );
}

#[test]
fn prp_ifp_merges_two_holders_of_a_key_value() {
    entails(
        "ex:email a owl:InverseFunctionalProperty .
         ex:a ex:email \"x@example.com\" . ex:b ex:email \"x@example.com\" .",
        "ex:a owl:sameAs ex:b",
    );
}

#[test]
fn prp_spo2_follows_a_property_chain() {
    entails(
        "ex:hasUncle owl:propertyChainAxiom ( ex:hasParent ex:hasBrother ) .
         ex:carol ex:hasParent ex:alice . ex:alice ex:hasBrother ex:dan .",
        "ex:carol ex:hasUncle ex:dan",
    );
}

#[test]
fn cls_svf1_recognises_an_existential_restriction() {
    entails(
        "ex:DogOwner owl:equivalentClass [ a owl:Restriction ; owl:onProperty ex:owns ;
             owl:someValuesFrom ex:Dog ] .
         ex:alice ex:owns ex:rex . ex:rex a ex:Dog .",
        "ex:alice a ex:DogOwner",
    );
}

/// A datatype as the filler: the literal's own datatype stands in for a type statement no
/// triple can make.
#[test]
fn cls_svf1_reads_a_literals_datatype() {
    entails(
        "ex:Aged owl:equivalentClass [ a owl:Restriction ; owl:onProperty ex:age ;
             owl:someValuesFrom xsd:integer ] .
         ex:alice ex:age 30 .",
        "ex:alice a ex:Aged",
    );
}

#[test]
fn cls_avf_types_every_value() {
    entails(
        "ex:CatFeeder rdfs:subClassOf [ a owl:Restriction ; owl:onProperty ex:feeds ;
             owl:allValuesFrom ex:Cat ] .
         ex:alice a ex:CatFeeder ; ex:feeds ex:tom .",
        "ex:tom a ex:Cat",
    );
}

#[test]
fn cls_hv1_and_cls_hv2_go_both_ways() {
    let schema = "ex:Red owl:equivalentClass [ a owl:Restriction ; owl:onProperty ex:colour ;
             owl:hasValue ex:red ] .";
    entails(
        &format!("{schema} ex:apple a ex:Red ."),
        "ex:apple ex:colour ex:red",
    );
    entails(
        &format!("{schema} ex:cherry ex:colour ex:red ."),
        "ex:cherry a ex:Red",
    );
}

#[test]
fn cls_int1_cls_int2_and_cls_uni() {
    let schema = "ex:Mother owl:intersectionOf ( ex:Woman ex:Parent ) .
                  ex:Person owl:unionOf ( ex:Woman ex:Man ) .";
    entails(
        &format!("{schema} ex:alice a ex:Woman , ex:Parent ."),
        "ex:alice a ex:Mother",
    );
    entails(
        &format!("{schema} ex:beth a ex:Mother ."),
        "ex:beth a ex:Woman , ex:Parent",
    );
    entails(&format!("{schema} ex:dan a ex:Man ."), "ex:dan a ex:Person");
}

#[test]
fn cls_maxc2_merges_the_values_of_a_single_valued_restriction() {
    entails(
        "ex:Monogamous rdfs:subClassOf [ a owl:Restriction ; owl:onProperty ex:spouse ;
             owl:maxCardinality \"1\"^^xsd:nonNegativeInteger ] .
         ex:alice a ex:Monogamous ; ex:spouse ex:bob , ex:robert .",
        "ex:bob owl:sameAs ex:robert",
    );
}

#[test]
fn scm_eqc_makes_equivalent_classes_share_their_instances() {
    let schema = "ex:Human owl:equivalentClass ex:Person .";
    entails(
        &format!("{schema} ex:alice a ex:Human ."),
        "ex:alice a ex:Person",
    );
    entails(
        &format!("{schema} ex:bob a ex:Person ."),
        "ex:bob a ex:Human",
    );
}

#[test]
fn scm_dom1_and_scm_dom2_widen_a_domain() {
    entails(
        "ex:hasPet rdfs:domain ex:Owner . ex:Owner rdfs:subClassOf ex:Person .
         ex:hasDog rdfs:subPropertyOf ex:hasPet .",
        "ex:hasPet rdfs:domain ex:Person . ex:hasDog rdfs:domain ex:Owner",
    );
}

#[test]
fn prp_key_merges_two_instances_that_agree_on_the_key() {
    entails(
        "ex:Person owl:hasKey ( ex:ssn ) .
         ex:a a ex:Person ; ex:ssn \"123\" . ex:b a ex:Person ; ex:ssn \"123\" .
         ex:c a ex:Person ; ex:ssn \"456\" .",
        "ex:a owl:sameAs ex:b",
    );
    let mut engine = load(
        "ex:Person owl:hasKey ( ex:ssn ) .
         ex:a a ex:Person ; ex:ssn \"123\" . ex:c a ex:Person ; ex:ssn \"456\" .",
    );
    run(&mut engine);
    assert!(!holds(&engine, "ex:a owl:sameAs ex:c"));
}

#[test]
fn cls_oo_types_each_member_of_an_enumeration() {
    entails(
        "ex:Primary owl:oneOf ( ex:red ex:green ex:blue ) .",
        "ex:green a ex:Primary",
    );
}

/// eq-ref is left out: a term in no `owl:sameAs` statement is not said to be the same as
/// itself.
#[test]
fn eq_ref_is_left_out() {
    let mut engine = load("ex:Dog a owl:Class . ex:rex a ex:Dog .");
    run(&mut engine);
    assert!(!holds(&engine, "ex:rex owl:sameAs ex:rex"));
}

/// A literal is never written as a subject: an inverse or symmetric data property has a
/// literal value, and the statement that would put it first is true and not writable.
#[test]
fn a_literal_is_never_a_subject() {
    let mut engine = load(
        "ex:age owl:inverseOf ex:ageOf . ex:twin a owl:SymmetricProperty .
         ex:alice ex:age 30 ; ex:twin \"Ann\" .",
    );
    run(&mut engine);
    // The store would refuse to decode such a quad, so reading everything back proves it.
    let count = engine
        .store()
        .quads_for_pattern(None, None, None, holos_store::GraphFilter::Any)
        .count();
    assert!(count > 0);
    assert!(!holds(&engine, "?x ex:ageOf ex:alice"));
}

#[test]
fn running_it_twice_adds_nothing_the_second_time() {
    let mut engine = load(
        "ex:ancestor a owl:TransitiveProperty . ex:a ex:ancestor ex:b . ex:b ex:ancestor ex:c .
         ex:Human owl:equivalentClass ex:Person . ex:a a ex:Human .",
    );
    let first = run(&mut engine);
    assert!(first.added > 0);
    let second = run(&mut engine);
    assert_eq!(second.added, 0);
}

#[test]
fn a_closure_over_budget_is_refused_and_writes_nothing() {
    let mut engine = load(
        "ex:ancestor a owl:TransitiveProperty .
         ex:a ex:ancestor ex:b . ex:b ex:ancestor ex:c . ex:c ex:ancestor ex:d .",
    );
    let before = engine.store().len();
    let outcome = run_with(&mut engine, Profile::OwlRl, 1);
    assert!(outcome.is_err_and(|e| e.contains("exceeded 1")));
    assert_eq!(engine.store().len(), before);
}

/// The RDFS profile through `materialise_profile` is `materialise`, unchanged.
#[test]
fn the_rdfs_profile_is_materialise() {
    let turtle = "ex:hasPet rdfs:domain ex:Person . ex:alice ex:hasPet ex:rex .
                  ex:Human owl:equivalentClass ex:Person .";
    let mut a = load(turtle);
    let mut b = load(turtle);
    let profile = run_with(&mut a, Profile::Rdfs, entailment::DEFAULT_BUDGET).expect("rdfs");
    let graph = entailed_graph(&mut b);
    let mut session = Session::unrestricted(b.store()).expect("session");
    let plain = entailment::materialise(
        &mut b,
        &mut session,
        Some(graph),
        entailment::DEFAULT_BUDGET,
    )
    .expect("materialise");
    assert_eq!(profile.added, plain.added);
    assert!(profile.clashes.is_empty());
    // And RDFS knows nothing of owl:equivalentClass.
    assert!(!holds(&a, "ex:alice a ex:Human"));
}

// The rules whose conclusion is `false`.

fn assert_clash(report: &Report, rule: &str, mentions: &str) {
    assert!(
        report
            .clashes
            .iter()
            .any(|c| c.rule == rule && c.message.contains(mentions)),
        "no {rule} clash mentioning {mentions}: {:?}",
        report.clashes
    );
}

#[test]
fn cax_dw_and_cax_adc_report_an_instance_of_disjoint_classes() {
    let report = clashes("ex:Cat owl:disjointWith ex:Dog . ex:felix a ex:Cat , ex:Dog .");
    assert_eq!(report.clash_count, 1);
    assert_clash(&report, "cax-dw", "http://example.com/felix");
    let report = clashes(
        "[] a owl:AllDisjointClasses ; owl:members ( ex:Cat ex:Dog ex:Fish ) .
         ex:nemo a ex:Fish , ex:Cat .",
    );
    assert_clash(&report, "cax-dw", "http://example.com/nemo");
}

#[test]
fn a_clash_found_through_inference_is_reported() {
    // ex:felix is a Dog only by the subclass axiom.
    let report = clashes(
        "ex:Cat owl:disjointWith ex:Dog . ex:Puppy rdfs:subClassOf ex:Dog .
         ex:felix a ex:Cat , ex:Puppy .",
    );
    assert_clash(&report, "cax-dw", "http://example.com/felix");
}

#[test]
fn eq_diff1_reports_same_and_different() {
    let report = clashes("ex:a owl:sameAs ex:b . ex:a owl:differentFrom ex:b .");
    assert_clash(&report, "eq-diff1", "http://example.com/a");
    let report = clashes(
        "[] a owl:AllDifferent ; owl:distinctMembers ( ex:x ex:y ex:z ) . ex:x owl:sameAs ex:z .",
    );
    assert_clash(&report, "eq-diff2", "http://example.com/z");
}

#[test]
fn one_contradiction_of_equality_is_reported_once() {
    // Equality replacement copies the differentFrom onto each equal term, giving
    // `a differentFrom a` and `b differentFrom b` as well: three pairs, one contradiction.
    let report = clashes("ex:a owl:sameAs ex:b . ex:a owl:differentFrom ex:b .");
    assert_eq!(report.clash_count, 1, "{:?}", report.clashes);
    let message = &report.clashes[0].message;
    assert!(
        message.contains("http://example.com/a") && message.contains("http://example.com/b"),
        "the asserted pair, not a term different from itself: {message}"
    );
    // Three members all the same individual: one contradiction, not one per pair.
    let report = clashes(
        "[] a owl:AllDifferent ; owl:distinctMembers ( ex:x ex:y ex:z ) .
         ex:x owl:sameAs ex:y , ex:z .",
    );
    assert_eq!(report.clash_count, 1, "{:?}", report.clashes);
    // #66: the sameAs inferred, by a functional property through a sub-property.
    let report = clashes(
        "ex:p a owl:FunctionalProperty . ex:q rdfs:subPropertyOf ex:p .
         ex:x ex:p ex:a . ex:x ex:q ex:b . ex:a owl:differentFrom ex:b .",
    );
    assert_eq!(report.clash_count, 1, "{:?}", report.clashes);
    assert_clash(&report, "eq-diff1", "http://example.com/b");
    // Two contradictions stay two.
    let report = clashes(
        "ex:a owl:sameAs ex:b . ex:a owl:differentFrom ex:b .
         ex:c owl:sameAs ex:d . ex:c owl:differentFrom ex:d .",
    );
    assert_eq!(report.clash_count, 2, "{:?}", report.clashes);
    // A term asserted different from itself is still a contradiction.
    let report = clashes("ex:a owl:differentFrom ex:a .");
    assert_eq!(report.clash_count, 1, "{:?}", report.clashes);
}

#[test]
fn property_characteristics_that_forbid_a_statement() {
    let report = clashes("ex:parentOf a owl:IrreflexiveProperty . ex:a ex:parentOf ex:a .");
    assert_clash(&report, "prp-irp", "http://example.com/parentOf");
    let report = clashes(
        "ex:olderThan a owl:AsymmetricProperty . ex:a ex:olderThan ex:b . ex:b ex:olderThan ex:a .",
    );
    assert_eq!(report.clash_count, 1, "{:?}", report.clashes);
    assert_clash(&report, "prp-asyp", "http://example.com/olderThan");
    let report = clashes(
        "ex:likes owl:propertyDisjointWith ex:hates . ex:a ex:likes ex:b ; ex:hates ex:b .",
    );
    assert_clash(&report, "prp-pdw", "http://example.com/hates");
}

#[test]
fn class_axioms_that_forbid_an_instance() {
    let report = clashes("ex:x a owl:Nothing .");
    assert_clash(&report, "cls-nothing2", "http://example.com/x");
    let report = clashes("ex:NonDog owl:complementOf ex:Dog . ex:rex a ex:Dog , ex:NonDog .");
    assert_clash(&report, "cls-com", "http://example.com/rex");
    let report = clashes(
        "ex:Childless rdfs:subClassOf [ a owl:Restriction ; owl:onProperty ex:hasChild ;
             owl:maxCardinality \"0\"^^xsd:nonNegativeInteger ] .
         ex:ann a ex:Childless ; ex:hasChild ex:bea .",
    );
    assert_clash(&report, "cls-maxc1", "http://example.com/bea");
}

#[test]
fn prp_npa_reports_a_denied_statement() {
    let report = clashes(
        "[] a owl:NegativePropertyAssertion ; owl:sourceIndividual ex:a ;
             owl:assertionProperty ex:knows ; owl:targetIndividual ex:b .
         ex:a ex:knows ex:b .",
    );
    assert_clash(&report, "prp-npa", "http://example.com/knows");
}

#[test]
fn a_consistent_graph_has_no_clashes() {
    let report = clashes(
        "ex:Cat owl:disjointWith ex:Dog . ex:felix a ex:Cat . ex:rex a ex:Dog .
         ex:a owl:differentFrom ex:b .",
    );
    assert_eq!(report.clash_count, 0, "{:?}", report.clashes);
}

/// The local names of each clash's terms, rule by rule.
fn named(report: &Report) -> Vec<(String, Vec<String>)> {
    report
        .clashes
        .iter()
        .map(|c| {
            let terms = c
                .terms
                .iter()
                .map(|t| {
                    t.to_string()
                        .trim_start_matches("<http://example.com/")
                        .trim_end_matches('>')
                        .to_owned()
                })
                .collect();
            (c.rule.to_owned(), terms)
        })
        .collect()
}

#[test]
fn a_clash_names_the_same_terms_however_the_data_is_written() {
    // pwin/SemopsSystem#104: the pair went by dictionary id, so by load order, and REA-005's
    // focus node with it.
    let written = [
        "ex:p a owl:FunctionalProperty . ex:x ex:p ex:a . ex:x ex:p ex:b . ex:a owl:differentFrom ex:b .",
        "ex:b owl:differentFrom ex:a . ex:x ex:p ex:b . ex:x ex:p ex:a . ex:p a owl:FunctionalProperty .",
    ];
    for turtle in written {
        assert_eq!(
            named(&clashes(turtle)),
            [("eq-diff1".to_owned(), vec!["a".to_owned(), "b".to_owned()])],
            "{turtle}"
        );
    }
    // eq-diff2, an asymmetric property and disjoint classes, each written both ways round.
    for (one, other, expected) in [
        (
            "[] a owl:AllDifferent ; owl:distinctMembers ( ex:y ex:x ) . ex:y owl:sameAs ex:x .",
            "ex:x owl:sameAs ex:y . [] a owl:AllDifferent ; owl:distinctMembers ( ex:y ex:x ) .",
            ("eq-diff2", vec!["x", "y"]),
        ),
        (
            "ex:older a owl:AsymmetricProperty . ex:m ex:older ex:n . ex:n ex:older ex:m .",
            "ex:n ex:older ex:m . ex:m ex:older ex:n . ex:older a owl:AsymmetricProperty .",
            ("prp-asyp", vec!["m", "older", "n"]),
        ),
        (
            "ex:Dog owl:disjointWith ex:Cat . ex:felix a ex:Dog , ex:Cat .",
            "ex:felix a ex:Cat , ex:Dog . ex:Cat owl:disjointWith ex:Dog .",
            ("cax-dw", vec!["felix", "Cat", "Dog"]),
        ),
    ] {
        let expected = vec![(
            expected.0.to_owned(),
            expected
                .1
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>(),
        )];
        assert_eq!(named(&clashes(one)), expected, "{one}");
        assert_eq!(named(&clashes(other)), expected, "{other}");
    }
}

// Data values (#118): what HermiT and JFact find inconsistent, and the controls they do not.

#[test]
fn prp_fp_on_a_data_property_with_two_values_is_a_clash() {
    for values in [
        "1921 , 1923",
        "\"1921\"^^xsd:gYear , \"1923\"^^xsd:gYear",
        "\"a\" , \"b\"",
    ] {
        let report = clashes(&format!(
            "ex:founded a owl:DatatypeProperty , owl:FunctionalProperty . ex:shop ex:founded {values} ."
        ));
        assert_eq!(report.clash_count, 1, "{values}: {:?}", report.clashes);
        assert_clash(&report, "prp-fp", "http://example.com/shop");
        assert!(
            report.clashes[0].message.contains("functional"),
            "{:?}",
            report.clashes
        );
    }
}

#[test]
fn a_maximum_cardinality_of_one_on_a_data_property_is_checked() {
    let report = clashes(
        "ex:d a owl:DatatypeProperty .
         ex:Q owl:equivalentClass [ a owl:Restriction ; owl:onProperty ex:d ;
             owl:maxCardinality \"1\"^^xsd:nonNegativeInteger ] .
         ex:x a ex:Q ; ex:d 1 , 2 .",
    );
    assert_eq!(report.clash_count, 1, "{:?}", report.clashes);
    assert_clash(&report, "cls-maxc2", "allows one");
}

#[test]
fn an_ill_typed_literal_is_a_clash() {
    let report = clashes("ex:d a owl:DatatypeProperty . ex:x ex:d \"abc\"^^xsd:integer .");
    assert_eq!(report.clash_count, 1, "{:?}", report.clashes);
    assert_clash(&report, "dt-not-type", "not an integer");
    // The same literal in two statements is one clash.
    let report = clashes("ex:x ex:d \"abc\"^^xsd:integer . ex:y ex:e \"abc\"^^xsd:integer .");
    assert_eq!(report.clash_count, 1, "{:?}", report.clashes);
    // Well-typed literals of the checked datatypes are not.
    let report = clashes(
        "ex:x ex:d \"12\"^^xsd:integer , \"-1.5\"^^xsd:decimal , \"1e3\"^^xsd:double ,
             \"true\"^^xsd:boolean , \"2020-01-01T00:00:00Z\"^^xsd:dateTime , \"text\" .",
    );
    assert_eq!(report.clash_count, 0, "{:?}", report.clashes);
}

#[test]
fn one_value_written_two_ways_is_one_value() {
    for values in [
        "1 , \"01\"^^xsd:integer",
        "1 , 1.0",
        "\"a\" , \"a\"^^xsd:string",
        "\"2020-01-01T00:00:00Z\"^^xsd:dateTime , \"2020-01-01T01:00:00+01:00\"^^xsd:dateTime",
    ] {
        let report = clashes(&format!(
            "ex:d a owl:DatatypeProperty , owl:FunctionalProperty . ex:x ex:d {values} ."
        ));
        assert_eq!(report.clash_count, 0, "{values}: {:?}", report.clashes);
    }
}

#[test]
fn the_object_property_case_is_unchanged() {
    let report = clashes(
        "ex:p a owl:ObjectProperty , owl:FunctionalProperty . ex:x ex:p ex:a , ex:b .
         ex:a owl:differentFrom ex:b .",
    );
    assert_eq!(report.clash_count, 1, "{:?}", report.clashes);
    assert_clash(&report, "eq-diff1", "http://example.com/a");
}

#[test]
fn two_names_of_one_individual_are_one_data_clash() {
    let report = clashes(
        "ex:d a owl:DatatypeProperty , owl:FunctionalProperty .
         ex:x owl:sameAs ex:y . ex:x ex:d 1 . ex:y ex:d 2 .",
    );
    assert_eq!(report.clash_count, 1, "{:?}", report.clashes);
}

/// Decision 0017: a clash's premises, each asserted (with its graphs), entailed or implied.
#[test]
fn a_clash_names_its_premises_and_where_they_came_from() {
    use entailment::PremiseStatus;
    let mut engine = Engine::new();
    engine
        .bulk_load(
            format!(
                "{PREFIXES}
                 <http://example.com/core/2.0.0> {{ ex:A owl:disjointWith ex:B . }}
                 <http://example.com/hr/1.2.0> {{ ex:p rdfs:domain ex:A . ex:x ex:p ex:y ; a ex:B . }}"
            )
            .as_bytes(),
            RdfFormat::TriG,
            None,
        )
        .expect("load");
    let premises = |report: &Report| -> Vec<(String, String)> {
        let clash = report
            .clashes
            .iter()
            .find(|c| c.rule == "cax-dw")
            .expect("cax-dw");
        clash
            .premises
            .iter()
            .map(|p| {
                let place = match &p.status {
                    PremiseStatus::Asserted(_) => format!("asserted {}", p.graph_names().join(" ")),
                    _ => p.status_name().to_owned(),
                };
                (p.triple.to_string(), place)
            })
            .collect()
    };
    let ty = "<http://www.w3.org/1999/02/22-rdf-syntax-ns#type>";
    let expected = |a: &str| {
        vec![
            (format!("<http://example.com/x> {ty} <http://example.com/A>"), a.to_owned()),
            (
                format!("<http://example.com/x> {ty} <http://example.com/B>"),
                "asserted http://example.com/hr/1.2.0".to_owned(),
            ),
            (
                "<http://example.com/A> <http://www.w3.org/2002/07/owl#disjointWith> <http://example.com/B>"
                    .to_owned(),
                "asserted http://example.com/core/2.0.0".to_owned(),
            ),
        ]
    };
    assert_eq!(premises(&run(&mut engine)), expected("entailed"));
    // Run again: the entailed premise is now in the entailment graph, and still entailed.
    assert_eq!(premises(&run(&mut engine)), expected("entailed"));
}

#[test]
fn a_disjointness_from_all_disjoint_classes_is_implied() {
    let mut engine = load(
        "ex:x a ex:A , ex:B .
         [] a owl:AllDisjointClasses ; owl:members ( ex:A ex:B ) .",
    );
    let report = run(&mut engine);
    let clash = report
        .clashes
        .iter()
        .find(|c| c.rule == "cax-dw")
        .expect("cax-dw");
    let statuses: Vec<&str> = clash.premises.iter().map(|p| p.status_name()).collect();
    assert_eq!(statuses, ["asserted", "asserted", "implied"]);
    assert_eq!(clash.premises[0].graph_names(), ["default"]);
    assert!(clash.premises[2]
        .triple
        .to_string()
        .contains("disjointWith"));
}
