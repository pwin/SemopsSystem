//! `REA-020`, `REA-021` and `REA-022`: what OWL 2 DL reasoning finds, from HOLOS's own
//! reasoning rather than an external DL reasoner (#57).
//!
//! The registry wrote these for a DL reasoner (HermiT or Pellet through owlready2), which
//! `semops` does not have. It does have two sound OWL 2 reasoners in [`holos_owl`], and
//! between them they decide most of what the checks ask:
//!
//! - **`REA-020`, an inconsistent ontology.** The OWL 2 bounds ([`holos_owl::bounds()`]) find
//!   one when their lower bound, which derives only what follows, derives a contradiction.
//!   OWL 2 EL classification ([`holos_owl::classify`]) finds one through existentials, which
//!   the lower bound leaves out. Either is reported, and both are sound.
//! - **`REA-021`, an unsatisfiable class.** EL classification lists them. The list is sound for
//!   any ontology and complete for one in OWL 2 EL.
//! - **`REA-022`, what is left undecided.** When the bounds cannot prove the ontology
//!   consistent, or EL classification's answers about the classes may be incomplete (an
//!   axiom outside OWL 2 EL, say), so that a class could be unsatisfiable without it seeing
//!   it, one Info finding says so. It also says which, so the reader knows when a full DL
//!   reasoner (`robot reason`) is still worth running. What the classification leaves out
//!   about individuals alone, such as their data values against a data property's range,
//!   does not count: whether that makes the ontology inconsistent is the bounds' question.
//!   An ontology the bounds prove consistent, whose classes EL classification decides, has
//!   nothing undecided, and gets no `REA-022` (#159).
//!
//! The findings are about the ontology as a whole (except each unsatisfiable class), so their
//! focus is the ontology's IRI, or a blank node when it has no header.

use oxrdf::vocab::rdf;
use oxrdf::{BlankNode, Graph, Literal, NamedNode, Term, TermRef, Triple, TripleRef};

/// The source their findings carry.
pub const SOURCE: &str = "owl-reasoning";

/// The checks this runs.
pub const IDS: [&str; 3] = ["REA-020", "REA-021", "REA-022"];

const SH: &str = "http://www.w3.org/ns/shacl#";

/// The `sh:ValidationResult`s for `REA-020`, `REA-021` and `REA-022` over `triples`.
#[must_use]
pub fn check(triples: &[Triple]) -> Graph {
    let ontology = holos_owl::read(triples.to_vec());
    let bounds = holos_owl::bounds(&ontology);
    let classes = holos_owl::classify(&ontology);
    let whole: Term = match &ontology.iri {
        Some(iri) => iri.clone().into(),
        None => BlankNode::default().into(),
    };
    let mut findings: Vec<(&str, &str, Term, String)> = Vec::new();

    let inconsistent_by_bounds = bounds.consistency == holos_owl::Consistency::Inconsistent;
    if inconsistent_by_bounds {
        findings.push((
            "REA-020",
            "Violation",
            whole.clone(),
            format!(
                "The ontology is inconsistent: {}. Found by the lower OWL 2 bound, which \
                 derives only what follows from the axioms.",
                bounds.lower.clash.as_deref().unwrap_or("a contradiction")
            ),
        ));
    } else if !classes.consistent {
        findings.push((
            "REA-020",
            "Violation",
            whole.clone(),
            "The ontology is inconsistent: OWL 2 EL classification derives that an individual \
             is an instance of owl:Nothing."
                .to_owned(),
        ));
    }
    let inconsistent = inconsistent_by_bounds || !classes.consistent;

    if !inconsistent {
        for class in &classes.unsatisfiable {
            findings.push((
                "REA-021",
                "Violation",
                class.clone().into(),
                format!(
                    "{} is unsatisfiable: no individual can be an instance of it. Found by \
                     OWL 2 EL classification.",
                    holos_owl::model::Iri(class.as_str())
                ),
            ));
        }
        let mut undecided = Vec::new();
        if bounds.consistency == holos_owl::Consistency::Unknown {
            undecided.push(
                "whether the ontology is consistent, which the OWL 2 bounds could not prove"
                    .to_owned(),
            );
        }
        if !classes.classes_complete() {
            let about_classes: Vec<&str> = classes
                .incomplete
                .iter()
                .filter(|reason| !classes.incomplete_for_individuals.contains(reason))
                .map(String::as_str)
                .collect();
            undecided.push(format!(
                "whether any other class is unsatisfiable, which OWL 2 EL classification \
                 cannot rule out here ({})",
                about_classes.join("; ")
            ));
        }
        if !undecided.is_empty() {
            findings.push((
                "REA-022",
                "Info",
                whole,
                format!(
                    "semops has no full OWL 2 DL reasoner, and its own reasoning left undecided \
                     {}. A DL reasoner, such as `robot reason --reasoner hermit`, can settle it.",
                    undecided.join(", and ")
                ),
            ));
        }
    }

    let iri = |local: &str| NamedNode::new_unchecked(format!("{SH}{local}"));
    let (severity, focus, component, message, validation_result) = (
        iri("resultSeverity"),
        iri("focusNode"),
        iri("sourceConstraintComponent"),
        iri("resultMessage"),
        iri("ValidationResult"),
    );
    let mut results = Graph::new();
    for (id, level, focus_node, text) in findings {
        let check = NamedNode::new_unchecked(format!("{}{id}", crate::NAMESPACE));
        let level = iri(level);
        let text = Literal::new_simple_literal(text);
        let result = BlankNode::default();
        for (p, o) in [
            (rdf::TYPE, TermRef::from(validation_result.as_ref())),
            (severity.as_ref(), level.as_ref().into()),
            (focus.as_ref(), focus_node.as_ref()),
            (component.as_ref(), check.as_ref().into()),
            (message.as_ref(), text.as_ref().into()),
        ] {
            results.insert(TripleRef::new(&result, p, o));
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::check;
    use oxrdf::Triple;
    use oxrdfio::{RdfFormat, RdfParser};

    /// Each finding as `(check, focus)`, sorted.
    fn results(body: &str) -> Vec<(String, String)> {
        let text = format!(
            "@prefix ex: <http://example.com/> .
             @prefix owl: <http://www.w3.org/2002/07/owl#> .
             @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
             {body}"
        );
        let triples: Vec<Triple> = RdfParser::from_format(RdfFormat::Turtle)
            .for_slice(text.as_bytes())
            .map(|q| Triple::from(q.expect("parses")))
            .collect();
        let graph = check(&triples);
        let sh =
            |l: &str| oxrdf::NamedNode::new_unchecked(format!("http://www.w3.org/ns/shacl#{l}"));
        let mut out: Vec<(String, String)> = graph
            .subjects_for_predicate_object(oxrdf::vocab::rdf::TYPE, sh("ValidationResult").as_ref())
            .map(|r| {
                let get = |p: &str| {
                    graph
                        .object_for_subject_predicate(r, sh(p).as_ref())
                        .map(|o| o.to_string())
                        .unwrap_or_default()
                };
                let check = get("sourceConstraintComponent");
                let id = check.rsplit('/').next().unwrap_or("").trim_end_matches('>');
                (id.to_owned(), get("focusNode"))
            })
            .collect();
        out.sort();
        out
    }

    const HEADER: &str = "<http://example.com/onto> a owl:Ontology .";

    #[test]
    fn an_inconsistent_ontology_is_rea_020() {
        let found = results(&format!(
            "{HEADER} ex:B a owl:Class . ex:C a owl:Class . ex:B owl:disjointWith ex:C .
             ex:x a owl:NamedIndividual , ex:B , ex:C ."
        ));
        assert_eq!(
            found,
            [("REA-020".to_owned(), "<http://example.com/onto>".to_owned())]
        );
    }

    #[test]
    fn an_unsatisfiable_class_is_rea_021() {
        let found = results(&format!(
            "{HEADER} ex:B a owl:Class . ex:C a owl:Class . ex:B owl:disjointWith ex:C .
             ex:A a owl:Class ; rdfs:subClassOf ex:B , ex:C ."
        ));
        assert_eq!(
            found,
            [("REA-021".to_owned(), "<http://example.com/A>".to_owned())]
        );
    }

    #[test]
    fn a_decided_el_ontology_has_no_findings() {
        let found = results(&format!(
            "{HEADER} ex:A a owl:Class ; rdfs:subClassOf ex:B . ex:B a owl:Class .
             ex:x a owl:NamedIndividual , ex:A ."
        ));
        assert_eq!(found, []);
    }

    #[test]
    fn what_is_left_undecided_is_rea_022() {
        // A universal restriction takes it outside OWL 2 EL.
        let found = results(&format!(
            "{HEADER} ex:r a owl:ObjectProperty . ex:A a owl:Class . ex:B a owl:Class .
             ex:A rdfs:subClassOf [ a owl:Restriction ; owl:onProperty ex:r ; owl:allValuesFrom ex:B ] ."
        ));
        assert_eq!(
            found,
            [("REA-022".to_owned(), "<http://example.com/onto>".to_owned())]
        );
    }

    /// A data property with a domain, a range, and functional.
    const NAMED: &str =
        "ex:Person a owl:Class . ex:Employee a owl:Class ; rdfs:subClassOf ex:Person .
        ex:name a owl:DatatypeProperty , owl:FunctionalProperty ; rdfs:domain ex:Person ;
            rdfs:range <http://www.w3.org/2001/XMLSchema#string> .";

    #[test]
    fn a_data_range_no_class_restricts_leaves_nothing_undecided() {
        // #159: the range and the functional property used to be REA-022, with or without
        // a person's name, which the bounds check against them.
        assert_eq!(results(&format!("{HEADER} {NAMED}")), []);
        let found = results(&format!(
            "{HEADER} {NAMED} ex:alice a owl:NamedIndividual , ex:Employee ; ex:name \"Alice\" ."
        ));
        assert_eq!(found, []);
    }

    #[test]
    fn a_restriction_the_range_contradicts_is_still_undecided() {
        // HermiT: Employee is unsatisfiable; EL classification does not see it, and says so.
        let found = results(&format!(
            "{HEADER} {NAMED} ex:Employee rdfs:subClassOf [ a owl:Restriction ;
                owl:onProperty ex:name ; owl:someValuesFrom <http://www.w3.org/2001/XMLSchema#integer> ] ."
        ));
        assert_eq!(
            found,
            [("REA-022".to_owned(), "<http://example.com/onto>".to_owned())]
        );
    }
}
