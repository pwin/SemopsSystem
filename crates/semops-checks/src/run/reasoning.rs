//! `REA-005` and `REA-006`, from the inconsistencies OWL 2 RL finds.
//!
//! The registry declares both, and until now only the VS Code extension ran them, off its EYE
//! ruleset's contradiction reasons (`src/checks/reasoningRunner.ts`); the Python suite lists
//! them as the extension's. HOLOS computes the OWL 2 RL closure since 0.32.0
//! ([`holos_engine::entailment::materialise_profile`]), and the rules whose conclusion is
//! `false` name what disagrees. Here those become findings:
//!
//! - `REA-005`, an individual both `owl:sameAs` and `owl:differentFrom` another (`eq-diff1`,
//!   `eq-diff2`): the focus is the first, the value the other, as the extension reports it.
//! - `REA-006`, a contradiction no other reasoning check names: an individual in a class and
//!   its complement (`cls-com`), a negative property assertion contradicted (`prp-npa`),
//!   disjoint properties both holding (`prp-pdw`), a maximum cardinality broken
//!   (`cls-maxc1`, and `cls-maxc2` for two data values), and any rule added later. Reported rather than dropped, as the registry
//!   asks: an unrecognised contradiction is still one.
//!
//! The clashes `REA-001` to `REA-004` describe (`cax-dw`, `prp-asyp`, `prp-irp`,
//! `cls-nothing2`) are left out: those checks run as queries over the asserted triples, as
//! the suite's ordinary run does, and reporting their closure findings here would change what
//! they find. Their closure forms belong with `--inference owl-rl`. Two checks outside the
//! reasoning category have theirs too, and are left out for the same reason: two values of a
//! functional data property (`prp-fp`) is `LOG-002`'s, and an ill-typed literal
//! (`dt-not-type`) is `DAT-001`'s.
//!
//! A clash found through inference is reported like an asserted one, which is the point:
//! `ex:p a owl:FunctionalProperty . ex:x ex:p ex:a , ex:b . ex:a owl:differentFrom ex:b` is a
//! contradiction no query over the asserted triples sees.

use holos_engine::Engine as Holos;
use holos_engine::entailment::{self, Profile};
use holos_security::Session;
use oxrdf::vocab::rdf;
use oxrdf::{
    BlankNode, Graph, GraphName, Literal, NamedNode, Quad, Term, TermRef, Triple, TripleRef,
};

/// The source their findings carry.
pub const SOURCE: &str = "owl-rl";

/// The checks this runs.
pub const IDS: [&str; 2] = ["REA-005", "REA-006"];

/// The rules whose clash is `REA-005`.
const SAME_AND_DIFFERENT: [&str; 2] = ["eq-diff1", "eq-diff2"];

/// The rules `REA-001` to `REA-004` cover, as queries over the asserted triples, and the two
/// that `LOG-002` (a functional data property's values) and `DAT-001` (an ill-typed literal)
/// cover.
const COVERED_ELSEWHERE: [&str; 6] = [
    "cax-dw",
    "cls-nothing2",
    "prp-asyp",
    "prp-irp",
    "prp-fp",
    "dt-not-type",
];

const SH: &str = "http://www.w3.org/ns/shacl#";

/// The `sh:ValidationResult`s for `REA-005` and `REA-006` over `triples`.
///
/// # Errors
///
/// When the closure cannot be computed: more than the entailment budget of new triples, or
/// a store that will not take the graph. The caller reports the two checks as not run.
pub fn check(triples: &[Triple]) -> Result<Graph, String> {
    let mut store = holos_store::Store::new();
    for triple in triples {
        store
            .insert(
                Quad::new(
                    triple.subject.clone(),
                    triple.predicate.clone(),
                    triple.object.clone(),
                    GraphName::DefaultGraph,
                )
                .as_ref(),
            )
            .map_err(|e| format!("loading the graph: {e}"))?;
    }
    let mut engine = Holos::with_store(store);
    let mut session =
        Session::unrestricted(engine.store()).map_err(|e| format!("opening a session: {e}"))?;
    let report = entailment::materialise_profile(
        &mut engine,
        &mut session,
        None,
        entailment::DEFAULT_BUDGET,
        Profile::OwlRl,
    )
    .map_err(|e| format!("the OWL 2 RL closure: {e}"))?;

    let iri = |local: &str| NamedNode::new_unchecked(format!("{SH}{local}"));
    let (severity, focus, value, component, message, violation) = (
        iri("resultSeverity"),
        iri("focusNode"),
        iri("value"),
        iri("sourceConstraintComponent"),
        iri("resultMessage"),
        iri("Violation"),
    );
    let validation_result = iri("ValidationResult");
    let mut results = Graph::new();
    for clash in &report.clashes {
        if COVERED_ELSEWHERE.contains(&clash.rule) {
            continue;
        }
        let Some((first, rest)) = clash.terms.split_first() else {
            continue;
        };
        let (id, text, values): (&str, String, Vec<&Term>) =
            if SAME_AND_DIFFERENT.contains(&clash.rule) {
                let other = rest.first().map_or_else(|| "?".to_owned(), name);
                (
                    "REA-005",
                    format!(
                        "{} is both owl:sameAs and owl:differentFrom {other}, after the OWL 2 RL \
                         closure (rule {}).",
                        name(first),
                        clash.rule
                    ),
                    rest.iter().take(1).collect(),
                )
            } else {
                (
                    "REA-006",
                    format!(
                        "The OWL 2 RL closure is contradictory: {} (rule {}).",
                        clash.message, clash.rule
                    ),
                    rest.iter().collect(),
                )
            };
        let Some(focus_node) = subject(first) else {
            continue;
        };
        let check = NamedNode::new_unchecked(format!("{}{id}", crate::NAMESPACE));
        let text = Literal::new_simple_literal(text);
        let result = BlankNode::default();
        for (p, o) in [
            (rdf::TYPE, TermRef::from(validation_result.as_ref())),
            (severity.as_ref(), violation.as_ref().into()),
            (focus.as_ref(), focus_node.as_ref()),
            (component.as_ref(), check.as_ref().into()),
            (message.as_ref(), text.as_ref().into()),
        ] {
            results.insert(TripleRef::new(&result, p, o));
        }
        for v in values {
            results.insert(TripleRef::new(&result, value.as_ref(), v.as_ref()));
        }
        // The clash's asserted premises, as triple terms, for the finding's origins
        // (decision 0017); `merge::extract` reads them and the reports leave them out.
        let premise = NamedNode::new_unchecked(super::merge::PREMISE);
        for p in &clash.premises {
            if p.status_name() == "asserted" {
                results.insert(TripleRef::new(
                    &result,
                    premise.as_ref(),
                    TermRef::Triple(&p.triple),
                ));
            }
        }
    }
    Ok(results)
}

/// A term as a message names it: an IRI bare, as the other checks write them.
fn name(term: &Term) -> String {
    match term {
        Term::NamedNode(n) => n.as_str().to_owned(),
        Term::BlankNode(_) => "[a blank node]".to_owned(),
        other => other.to_string(),
    }
}

/// A clash's first term as a focus node: an IRI or a blank node, never a literal.
fn subject(term: &Term) -> Option<Term> {
    match term {
        Term::NamedNode(_) | Term::BlankNode(_) => Some(term.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::check;
    use oxrdf::{Graph, Triple};
    use oxrdfio::{RdfFormat, RdfParser};

    const PREFIXES: &str = "@prefix ex: <http://example.com/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
";

    /// (check, focus, values, message) for each result.
    fn findings(body: &str) -> Vec<(String, String, Vec<String>, String)> {
        let text = format!("{PREFIXES}{body}");
        let triples: Vec<Triple> = RdfParser::from_format(RdfFormat::Turtle)
            .for_slice(text.as_bytes())
            .map(|q| Triple::from(q.expect("parses")))
            .collect();
        let results: Graph = check(&triples).expect("closure");
        let sh =
            |l: &str| oxrdf::NamedNode::new_unchecked(format!("http://www.w3.org/ns/shacl#{l}"));
        let mut out: Vec<_> = results
            .subjects_for_predicate_object(oxrdf::vocab::rdf::TYPE, sh("ValidationResult").as_ref())
            .map(|r| {
                let one = |p: &str| {
                    results
                        .object_for_subject_predicate(r, sh(p).as_ref())
                        .map(|o| match o {
                            oxrdf::TermRef::NamedNode(n) => n.as_str().to_owned(),
                            oxrdf::TermRef::Literal(l) => l.value().to_owned(),
                            other => other.to_string(),
                        })
                        .unwrap_or_default()
                };
                let mut values: Vec<String> = results
                    .objects_for_subject_predicate(r, sh("value").as_ref())
                    .map(|o| o.to_string())
                    .collect();
                values.sort();
                let check = one("sourceConstraintComponent");
                (
                    check
                        .rsplit_once('/')
                        .map_or(check.clone(), |(_, id)| id.to_owned()),
                    one("focusNode"),
                    values,
                    one("resultMessage"),
                )
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn same_and_different_is_rea_005_with_the_other_as_value() {
        let f = findings("ex:a owl:sameAs ex:b . ex:a owl:differentFrom ex:b .");
        assert_eq!(f.len(), 1, "{f:?}");
        let (id, focus, values, message) = &f[0];
        assert_eq!(id, "REA-005");
        // The pair in value order, whatever the load order (pwin/SemopsSystem#104).
        assert!(focus.ends_with("/a"), "{focus}");
        assert_eq!(values.len(), 1);
        assert_eq!(values[0], "<http://example.com/b>");
        let f = findings("ex:b owl:differentFrom ex:a . ex:b owl:sameAs ex:a .");
        assert!(
            f[0].1.ends_with("/a") && f[0].2[0] == "<http://example.com/b>",
            "{f:?}"
        );
        assert!(
            message.contains("owl:sameAs and owl:differentFrom"),
            "{message}"
        );
    }

    #[test]
    fn a_contradiction_only_inference_shows_is_found() {
        // The sameAs comes from a functional property, through a sub-property.
        let f = findings(
            "ex:p a owl:FunctionalProperty . ex:q rdfs:subPropertyOf ex:p .
             ex:x ex:p ex:a . ex:x ex:q ex:b . ex:a owl:differentFrom ex:b .",
        );
        assert_eq!(f.iter().filter(|r| r.0 == "REA-005").count(), 1, "{f:?}");
    }

    #[test]
    fn what_no_other_check_names_is_rea_006() {
        let f = findings("ex:NotA owl:complementOf ex:A . ex:x a ex:NotA , ex:A .");
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].0, "REA-006");
        assert_eq!(f[0].1, "http://example.com/x");
        assert!(f[0].3.contains("rule cls-com"), "{}", f[0].3);
        let f = findings(
            "ex:likes owl:propertyDisjointWith ex:hates . ex:a ex:likes ex:b ; ex:hates ex:b .",
        );
        assert!(
            f.iter()
                .any(|r| r.0 == "REA-006" && r.3.contains("prp-pdw")),
            "{f:?}"
        );
    }

    #[test]
    fn what_rea_001_to_004_cover_is_left_to_them() {
        // Disjoint classes, owl:Nothing, an irreflexive self-loop, an asymmetric pair.
        let f = findings(
            "ex:Cat owl:disjointWith ex:Dog . ex:felix a ex:Cat , ex:Dog .
             ex:z a owl:Nothing .
             ex:parentOf a owl:IrreflexiveProperty . ex:a ex:parentOf ex:a .
             ex:olderThan a owl:AsymmetricProperty . ex:a ex:olderThan ex:b . ex:b ex:olderThan ex:a .",
        );
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn a_consistent_graph_has_none() {
        assert!(findings("ex:a owl:sameAs ex:b . ex:c owl:differentFrom ex:d .").is_empty());
    }
}
