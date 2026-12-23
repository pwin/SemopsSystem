//! `REA-010`, `REA-011` and `REA-012`: what takes an ontology outside OWL 2 EL, QL and RL.
//!
//! The registry declares the three as informational, and until now nothing here ran them:
//! the Python suite has a heuristic, syntactic approximation (`reasoning/profile.py`), and
//! `semops check` said they needed a profile checker. [`holos_owl`] reads the graph's
//! axioms by the reverse of the OWL 2 mapping to RDF graphs and checks them against the
//! grammars of OWL 2 Profiles, as ROBOT's `validate-profile` does. Each violation of EL's,
//! QL's or RL's own rules is one finding, in the Python suite's shape: the focus is the
//! subject of the axiom it is in, the value names the construct, and the message says what
//! is wrong and quotes the axiom.
//!
//! An ontology outside OWL 2 DL is outside all three profiles too, but that is not a
//! construct any of them disallows, so it adds no finding here; `semops profile` reports it.

use oxrdf::vocab::rdf;
use oxrdf::{
    BlankNode, Graph, Literal, NamedNode, NamedOrBlankNode, Term, TermRef, Triple, TripleRef,
};

/// The source their findings carry.
pub const SOURCE: &str = "owl-profile";

/// The checks this runs, for EL, QL and RL.
pub const IDS: [&str; 3] = ["REA-010", "REA-011", "REA-012"];

const SH: &str = "http://www.w3.org/ns/shacl#";

/// The `sh:ValidationResult`s for `REA-010`, `REA-011` and `REA-012` over `triples`.
#[must_use]
pub fn check(triples: &[Triple]) -> Graph {
    let ontology = holos_owl::read(triples.to_vec());
    let report = holos_owl::check(&ontology);
    let iri = |local: &str| NamedNode::new_unchecked(format!("{SH}{local}"));
    let (severity, focus, value, component, message, info, validation_result) = (
        iri("resultSeverity"),
        iri("focusNode"),
        iri("value"),
        iri("sourceConstraintComponent"),
        iri("resultMessage"),
        iri("Info"),
        iri("ValidationResult"),
    );
    let mut results = Graph::new();
    for (id, profile) in IDS.iter().zip([
        holos_owl::Profile::El,
        holos_owl::Profile::Ql,
        holos_owl::Profile::Rl,
    ]) {
        let check = NamedNode::new_unchecked(format!("{}{id}", crate::NAMESPACE));
        for v in &report.get(profile).violations {
            let Some(ix) = v.axiom else { continue };
            let record = &ontology.axioms[ix];
            // The axiom's main triple is the first it came from.
            let Some(&main) = record.triples.first() else {
                continue;
            };
            let focus_node: Term = match &ontology.triples[main].subject {
                NamedOrBlankNode::NamedNode(n) => n.clone().into(),
                NamedOrBlankNode::BlankNode(b) => b.clone().into(),
            };
            let text = Literal::new_simple_literal(format!("{} [{record}]", v.message));
            let construct = Literal::new_simple_literal(v.rule);
            let result = BlankNode::default();
            for (p, o) in [
                (rdf::TYPE, TermRef::from(validation_result.as_ref())),
                (severity.as_ref(), info.as_ref().into()),
                (focus.as_ref(), focus_node.as_ref()),
                (component.as_ref(), check.as_ref().into()),
                (message.as_ref(), text.as_ref().into()),
                (value.as_ref(), construct.as_ref().into()),
            ] {
                results.insert(TripleRef::new(&result, p, o));
            }
            // The axiom's triples, as triple terms, for the finding's origins (decision 0017);
            // `merge::extract` reads them and the reports leave them out.
            let axiom = NamedNode::new_unchecked(super::merge::AXIOM);
            for &ix in &record.triples {
                if let Some(t) = ontology.triples.get(ix) {
                    results.insert(TripleRef::new(&result, axiom.as_ref(), TermRef::Triple(t)));
                }
            }
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::check;
    use oxrdf::Triple;
    use oxrdfio::{RdfFormat, RdfParser};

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
                let check = graph
                    .object_for_subject_predicate(r, sh("sourceConstraintComponent").as_ref())
                    .map(|o| o.to_string())
                    .unwrap_or_default();
                let focus = graph
                    .object_for_subject_predicate(r, sh("focusNode").as_ref())
                    .map(|o| o.to_string())
                    .unwrap_or_default();
                (
                    check
                        .rsplit('/')
                        .next()
                        .unwrap_or("")
                        .trim_end_matches('>')
                        .to_owned(),
                    focus,
                )
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn a_union_domain_is_outside_el_ql_and_rl() {
        let f = results(
            "ex:p a owl:ObjectProperty . ex:A a owl:Class . ex:B a owl:Class .
             ex:p rdfs:domain [ a owl:Class ; owl:unionOf ( ex:A ex:B ) ] .",
        );
        let ids: Vec<&str> = f.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["REA-010", "REA-011", "REA-012"], "{f:?}");
        assert!(f.iter().all(|(_, focus)| focus == "<http://example.com/p>"));
    }

    #[test]
    fn an_rdfs_hierarchy_is_in_every_profile() {
        let f = results("ex:A a owl:Class . ex:B a owl:Class . ex:A rdfs:subClassOf ex:B .");
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn an_existential_superclass_is_outside_ql_and_rl_only() {
        let f = results(
            "ex:p a owl:ObjectProperty . ex:A a owl:Class . ex:B a owl:Class .
             ex:A rdfs:subClassOf [ a owl:Restriction ; owl:onProperty ex:p ; owl:someValuesFrom ex:B ] .",
        );
        let ids: Vec<&str> = f.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["REA-012"], "{f:?}");
    }
}
