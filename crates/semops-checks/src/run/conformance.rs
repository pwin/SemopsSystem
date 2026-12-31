//! `CNF-001` to `CNF-005`: a data graph checked against an ontology's declarations.
//!
//! The Python suite's `dataquality/data_quality.py` — `ontology_declarations`,
//! `check_conformance` and `conformance_to_rows` — with its rules unchanged, and held to its
//! output by `tests/conformance.rs`. Unlike the registry's other checks these need the
//! ontology and the data apart: "declared in the ontology" and "used in the data" are
//! different graphs, and one graph holding both cannot tell a declaration from a use. So they
//! run only when the data is given on its own (`semops check --data`), through
//! [`super::check_with_data`].
//!
//! As in the suite:
//!
//! - Declared classes are those typed `owl:Class` or `rdfs:Class`, and both ends of every
//!   `rdfs:subClassOf`. Declared properties are those typed as one of the four property types,
//!   and every subject of `rdfs:domain` or `rdfs:range`.
//! - A domain or range written as an `owl:unionOf` means any of its members. gist-style
//!   `domainIncludes` and `rangeIncludes`, matched by local name, count as a domain and range,
//!   but declare nothing: a property known only through them is still undeclared.
//! - Several domains or ranges on one property are alternatives, not a conjunction.
//! - `owl:Thing` and `rdfs:Resource` accept anything, `rdfs:Literal` any literal. A term with no
//!   type, or a domain that is an intersection or a restriction, cannot be judged, and gives
//!   no finding.
//! - A literal's datatype is RDF's: `xsd:string` untagged, `rdf:langString` tagged, so
//!   `"Bob"@en` does not satisfy `rdfs:range xsd:string`.
//! - The built-in OWL and RDFS types are never undeclared classes, and the RDFS and SKOS
//!   annotation and schema predicates are never undeclared properties.
//!
//! The suite's sketch stage runs the same checks over what a set of TARQL queries' CONSTRUCT
//! templates build, labelled `sketch` rather than `data` ([`check_as`], from
//! [`super::tarql::check`]). Its data stage also drops the prefix-legend triples its TARQL
//! visualiser writes, which no input here has.

use super::Finding;
use oxrdf::vocab::{rdf, rdfs};
use oxrdf::{Graph, NamedOrBlankNodeRef, Term, TermRef, Triple};
use std::collections::{HashMap, HashSet};

/// The checks this module runs.
pub const IDS: [&str; 5] = ["CNF-001", "CNF-002", "CNF-003", "CNF-004", "CNF-005"];

/// The source a finding from here carries: the suite's label for its data stage.
pub const SOURCE: &str = "data";

const OWL: &str = "http://www.w3.org/2002/07/owl#";
const SKOS: &str = "http://www.w3.org/2004/02/skos/core#";
const XSD: &str = "http://www.w3.org/2001/XMLSchema#";

fn named(iri: &str) -> Term {
    Term::NamedNode(oxrdf::NamedNode::new_unchecked(iri))
}

/// The built-in vocabulary used as a type without any ontology declaring it.
fn meta_types() -> HashSet<Term> {
    let owl = [
        "Thing",
        "Nothing",
        "Class",
        "Restriction",
        "NamedIndividual",
        "Ontology",
        "ObjectProperty",
        "DatatypeProperty",
        "AnnotationProperty",
        "FunctionalProperty",
        "InverseFunctionalProperty",
        "TransitiveProperty",
        "SymmetricProperty",
        "AsymmetricProperty",
        "ReflexiveProperty",
        "IrreflexiveProperty",
        "AllDisjointClasses",
        "AllDisjointProperties",
        "AllDifferent",
        "NegativePropertyAssertion",
        "Axiom",
    ];
    owl.iter()
        .map(|local| named(&format!("{OWL}{local}")))
        .chain([
            rdfs::RESOURCE.into_owned().into(),
            rdfs::CLASS.into_owned().into(),
            rdfs::DATATYPE.into_owned().into(),
            rdf::PROPERTY.into_owned().into(),
        ])
        .collect()
}

/// Predicates never counted as an undeclared property.
fn skipped_predicates() -> HashSet<Term> {
    let skos = [
        "prefLabel",
        "altLabel",
        "hiddenLabel",
        "definition",
        "note",
        "scopeNote",
        "example",
        "historyNote",
        "editorialNote",
        "changeNote",
    ];
    skos.iter()
        .map(|local| named(&format!("{SKOS}{local}")))
        .chain(
            [
                rdfs::LABEL,
                rdfs::COMMENT,
                rdfs::SUB_CLASS_OF,
                rdfs::DOMAIN,
                rdfs::RANGE,
            ]
            .into_iter()
            .map(|n| n.into_owned().into()),
        )
        .collect()
}

fn subject(term: &Term) -> Option<NamedOrBlankNodeRef<'_>> {
    match term {
        Term::NamedNode(n) => Some(n.into()),
        Term::BlankNode(b) => Some(b.into()),
        _ => None,
    }
}

/// The members of an RDF list, in order, surviving a cycle in `rdf:rest`.
fn list(g: &Graph, head: Term) -> Vec<Term> {
    let mut members = Vec::new();
    let mut seen = HashSet::new();
    let mut node = Some(head);
    while let Some(n) = node {
        if n == Term::from(rdf::NIL.into_owned()) || !seen.insert(n.clone()) {
            break;
        }
        let Some(s) = subject(&n) else { break };
        if let Some(item) = g.object_for_subject_predicate(s, rdf::FIRST) {
            members.push(item.into_owned());
        }
        node = g
            .object_for_subject_predicate(s, rdf::REST)
            .map(TermRef::into_owned);
    }
    members
}

/// A domain or range class, with an `owl:unionOf` expanded into its members, recursively.
/// Anything else, an intersection or a restriction included, is returned as it is.
fn members(g: &Graph, class: &Term, seen: &mut HashSet<Term>) -> HashSet<Term> {
    if !seen.insert(class.clone()) {
        return HashSet::new();
    }
    let union = oxrdf::NamedNode::new_unchecked(format!("{OWL}unionOf"));
    let mut out = HashSet::new();
    if let Some(s) = subject(class) {
        let heads: Vec<Term> = g
            .objects_for_subject_predicate(s, &union)
            .map(TermRef::into_owned)
            .collect();
        for head in heads {
            for member in list(g, head) {
                out.extend(members(g, &member, seen));
            }
        }
    }
    if out.is_empty() {
        out.insert(class.clone());
    }
    out
}

/// The ontology's own declarations: no induction from the data, no fallback.
struct Declarations {
    classes: HashSet<Term>,
    properties: HashSet<Term>,
    domain: HashMap<Term, HashSet<Term>>,
    range: HashMap<Term, HashSet<Term>>,
    parents_of: HashMap<Term, HashSet<Term>>,
}

fn declarations(g: &Graph) -> Declarations {
    let typed = |kind: Term| -> HashSet<Term> {
        let kind = match &kind {
            Term::NamedNode(n) => n.as_ref(),
            _ => return HashSet::new(),
        };
        g.subjects_for_predicate_object(rdf::TYPE, kind)
            .map(|s| Term::from(s.into_owned()))
            .collect()
    };
    let mut classes = typed(named(&format!("{OWL}Class")));
    classes.extend(typed(rdfs::CLASS.into_owned().into()));
    let mut properties = HashSet::new();
    for kind in [
        named(&format!("{OWL}ObjectProperty")),
        named(&format!("{OWL}DatatypeProperty")),
        named(&format!("{OWL}AnnotationProperty")),
        rdf::PROPERTY.into_owned().into(),
    ] {
        properties.extend(typed(kind));
    }

    let mut domain: HashMap<Term, HashSet<Term>> = HashMap::new();
    let mut range: HashMap<Term, HashSet<Term>> = HashMap::new();
    for (predicate, map, declares) in [
        (rdfs::DOMAIN, &mut domain, true),
        (rdfs::RANGE, &mut range, true),
    ] {
        for t in g.triples_for_predicate(predicate) {
            let p = Term::from(t.subject.into_owned());
            let class = t.object.into_owned();
            map.entry(p.clone())
                .or_default()
                .extend(members(g, &class, &mut HashSet::new()));
            if declares {
                properties.insert(p);
            }
        }
    }
    // gist-style, by local name, and declaring nothing.
    let predicates: HashSet<oxrdf::NamedNode> =
        g.iter().map(|t| t.predicate.into_owned()).collect();
    for predicate in predicates {
        let map = match crate::local_name(predicate.as_str()) {
            "domainIncludes" => &mut domain,
            "rangeIncludes" => &mut range,
            _ => continue,
        };
        for t in g.triples_for_predicate(&predicate) {
            let class = t.object.into_owned();
            map.entry(Term::from(t.subject.into_owned()))
                .or_default()
                .extend(members(g, &class, &mut HashSet::new()));
        }
    }

    let mut parents_of: HashMap<Term, HashSet<Term>> = HashMap::new();
    for t in g.triples_for_predicate(rdfs::SUB_CLASS_OF) {
        let child = Term::from(t.subject.into_owned());
        let parent = t.object.into_owned();
        parents_of
            .entry(child.clone())
            .or_default()
            .insert(parent.clone());
        classes.insert(child);
        classes.insert(parent);
    }
    Declarations {
        classes,
        properties,
        domain,
        range,
        parents_of,
    }
}

/// `class` and everything above it, by a plain reachability search: the same set as the
/// suite's memoised walk, cycles included.
fn covered(class: &Term, parents_of: &HashMap<Term, HashSet<Term>>) -> HashSet<Term> {
    let mut reached = HashSet::new();
    let mut stack = vec![class.clone()];
    while let Some(next) = stack.pop() {
        if reached.insert(next.clone())
            && let Some(parents) = parents_of.get(&next)
        {
            stack.extend(parents.iter().cloned());
        }
    }
    reached
}

/// As Python's `str()` of an rdflib term: an IRI bare, a literal's lexical form, a blank
/// node's label.
fn text(term: &Term) -> String {
    match term {
        Term::NamedNode(n) => n.as_str().to_owned(),
        Term::BlankNode(b) => b.as_str().to_owned(),
        Term::Literal(l) => l.value().to_owned(),
        #[allow(unreachable_patterns)]
        other => other.to_string(),
    }
}

/// The findings for `data` against `ontology`'s declarations.
#[must_use]
pub fn check(ontology: &[Triple], data: &[Triple]) -> Vec<Finding> {
    check_as(ontology, data, SOURCE)
}

/// [`check`], with the findings' source, and the graph their messages name, `label`: the
/// suite's `conformance_to_rows(conformance, label)`, which its sketch stage calls with
/// `sketch`.
#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "check_conformance and conformance_to_rows, one after the other, as in the suite"
)]
pub fn check_as(ontology: &[Triple], data: &[Triple], label: &str) -> Vec<Finding> {
    let g: Graph = ontology.iter().collect();
    let d = declarations(&g);
    let meta = meta_types();
    let skipped = skipped_predicates();
    let ty: Term = rdf::TYPE.into_owned().into();
    let thing = named(&format!("{OWL}Thing"));
    let resource: Term = rdfs::RESOURCE.into_owned().into();
    let literal_class: Term = rdfs::LITERAL.into_owned().into();

    let mut types: HashMap<Term, HashSet<Term>> = HashMap::new();
    for t in data {
        if t.predicate == rdf::TYPE {
            types
                .entry(t.subject.clone().into())
                .or_default()
                .insert(t.object.clone());
        }
    }
    // `None` is "cannot be judged": no type to go on, or no named class to compare with.
    let satisfies = |term: &Term, declared: &HashSet<Term>| -> Option<bool> {
        if declared.contains(&thing) || declared.contains(&resource) {
            return Some(true);
        }
        let named: HashSet<&Term> = declared
            .iter()
            .filter(|c| !matches!(c, Term::BlankNode(_)))
            .collect();
        if named.is_empty() {
            return None;
        }
        let asserted = types.get(term).filter(|t| !t.is_empty())?;
        Some(
            asserted
                .iter()
                .any(|t| covered(t, &d.parents_of).iter().any(|c| named.contains(c))),
        )
    };

    let mut undeclared_classes: HashSet<Term> = HashSet::new();
    let mut undeclared_properties: HashSet<Term> = HashSet::new();
    let mut domain_violations: Vec<(Term, Term)> = Vec::new();
    let mut range_violations: Vec<(Term, Term)> = Vec::new();
    let mut seen_domain = HashSet::new();
    let mut seen_range = HashSet::new();
    for t in data {
        let (s, p, o): (Term, Term, &Term) = (
            t.subject.clone().into(),
            t.predicate.clone().into(),
            &t.object,
        );
        if p == ty {
            if !d.classes.contains(o) && !meta.contains(o) {
                undeclared_classes.insert(o.clone());
            }
            continue;
        }
        if skipped.contains(&p) {
            continue;
        }
        if !d.properties.contains(&p) {
            undeclared_properties.insert(p);
            continue;
        }
        if let Some(classes) = d.domain.get(&p).filter(|c| !c.is_empty())
            && satisfies(&s, classes) == Some(false)
            && seen_domain.insert((p.clone(), s.clone()))
        {
            domain_violations.push((p.clone(), s.clone()));
        }
        if let Some(classes) = d.range.get(&p).filter(|c| !c.is_empty()) {
            let violates = if let Term::Literal(l) = o {
                if classes.contains(&literal_class) {
                    false
                } else {
                    let expected: HashSet<&str> = classes
                        .iter()
                        .filter_map(|c| match c {
                            Term::NamedNode(n) if n.as_str().starts_with(XSD) => Some(n.as_str()),
                            _ => None,
                        })
                        .collect();
                    !expected.is_empty() && !expected.contains(l.datatype().as_str())
                }
            } else {
                satisfies(o, classes) == Some(false)
            };
            if violates && seen_range.insert((p.clone(), o.clone())) {
                range_violations.push((p.clone(), o.clone()));
            }
        }
    }
    let populated: HashSet<&Term> = types.values().flatten().collect();

    let row = |id: &str,
               title: &str,
               severity: &str,
               focus: &Term,
               path: Option<&Term>,
               message: String,
               remediation: &str| Finding {
        check_id: Some(id.to_owned()),
        category: Some("conformance".to_owned()),
        title: Some(title.to_owned()),
        severity: severity.to_owned(),
        declared_severity: None,
        focus_node: text(focus),
        path: path.map(text),
        value: None,
        message,
        remediation: Some(remediation.to_owned()),
        sources: vec![label.to_owned()],
        focus_is_blank: matches!(focus, Term::BlankNode(_)),
        origins: Vec::new(),
        basis: None,
        grounds: None,
        source_file: None,
        line: None,
        unmapped_as: None,
    };
    let by_text = |a: &Term, b: &Term| text(a).cmp(&text(b));
    let mut out = Vec::new();

    let mut classes: Vec<&Term> = undeclared_classes.iter().collect();
    classes.sort_by(|a, b| by_text(a, b));
    for c in classes {
        out.push(row(
            "CNF-001",
            "Class used but not declared in the ontology",
            "Warning",
            c,
            None,
            format!(
                "Class {} is used with rdf:type in the {label} graph but is never declared \
                 owl:Class/rdfs:Class in the ontology.",
                text(c)
            ),
            "Declare the class in the ontology, or fix the typo/undeclared-vocabulary use.",
        ));
    }
    let mut properties: Vec<&Term> = undeclared_properties.iter().collect();
    properties.sort_by(|a, b| by_text(a, b));
    for p in properties {
        out.push(row(
            "CNF-002",
            "Property used but not declared in the ontology",
            "Warning",
            p,
            None,
            format!(
                "Property {} is used in the {label} graph but is never declared as a property \
                 in the ontology.",
                text(p)
            ),
            "Declare the property in the ontology, or fix the typo/undeclared-vocabulary use.",
        ));
    }
    domain_violations.sort_by(|a, b| by_text(&a.0, &b.0).then_with(|| by_text(&a.1, &b.1)));
    for (p, s) in &domain_violations {
        out.push(row(
            "CNF-003",
            "rdfs:domain violation",
            "Violation",
            s,
            Some(p),
            format!(
                "{} uses property {} but its type doesn't match (or descend from) any of the \
                 property's declared domain classes -- rdfs:domain, or gist-style \
                 domainIncludes -- in the {label} graph.",
                text(s),
                text(p)
            ),
            "Fix the subject's type, or add/relax the property's declared domain (rdfs:domain \
             or domainIncludes).",
        ));
    }
    range_violations.sort_by(|a, b| by_text(&a.0, &b.0).then_with(|| by_text(&a.1, &b.1)));
    for (p, o) in &range_violations {
        out.push(row(
            "CNF-004",
            "rdfs:range violation",
            "Violation",
            o,
            Some(p),
            format!(
                "Value {} of property {} doesn't match any of the property's declared range \
                 classes/datatypes -- rdfs:range, or gist-style rangeIncludes -- in the \
                 {label} graph.",
                text(o),
                text(p)
            ),
            "Fix the value's type/datatype, or add/relax the property's declared range \
             (rdfs:range or rangeIncludes).",
        ));
    }
    let mut unpopulated: Vec<&Term> = d
        .classes
        .iter()
        .filter(|c| !populated.contains(c))
        .collect();
    unpopulated.sort_by(|a, b| by_text(a, b));
    for c in unpopulated {
        out.push(row(
            "CNF-005",
            "Ontology class never populated",
            "Info",
            c,
            None,
            format!(
                "Class {} is declared in the ontology but the {label} graph never uses it as an \
                 rdf:type.",
                text(c)
            ),
            "Expected for classes outside this batch/sketch's scope; investigate only if the \
             class should always be populated.",
        ));
    }
    out
}
