//! `VOC-001`: an axiom that points at an IRI nothing declares.
//!
//! The VS Code extension's `src/checks/vocabularyChecks.ts`, which is where this check has
//! lived: the Python suite lists it as extension-only and has no formulation of it, so the
//! registry carries it with no query and no shape. It is closed-world on purpose. SHACL never
//! flags `ex:Dog rdfs:subClassOf ex:Mammall`, since nothing contradicts `ex:Mammall` existing;
//! it is simply never declared.
//!
//! As there:
//!
//! - Declared means the subject of an `rdf:type` triple whose object is an IRI.
//! - Only the object position of [`TERM_REFERENCING`] counts. The `rdf:type` object is
//!   `STR-001`'s and the predicate position `STR-002`'s; reporting them here gave one defect
//!   two findings under two ids.
//! - Only namespaces the graph already declares a term in, so an external vocabulary that
//!   was never loaded (`dcterms:`, or `gist:` when it isn't imported) is left alone, and
//!   `rdf:`, `rdfs:`, `owl:`, `xsd:` and `sh:` with it, since no ontology declares their terms.
//! - [`BUILT_IN`] counts as declared wherever it is used: RDF's and OWL 2's datatypes, and the
//!   few classes the standard vocabularies define, which no ontology declares either. A
//!   vocabulary that declares one XSD datatype (`xsd:date a rdfs:Datatype`, say) makes `xsd:`
//!   a namespace the graph knows, and every `rdfs:range xsd:string` used to be reported (#186).
//!   A misspelt datatype, `xsd:integr`, still is.
//!
//! One difference: the extension skips a triple whose subject is a blank node, and so never
//! reads `owl:onProperty`, `owl:someValuesFrom` and the other restriction predicates, nor
//! `sh:path` in a property shape, which is where those are written. The registry's description
//! lists them, and this reads them; the finding's focus node is then the blank node.

use oxrdf::vocab::rdf;
use oxrdf::{
    BlankNode, Graph, Literal, NamedNode, NamedNodeRef, NamedOrBlankNode, Term, Triple, TripleRef,
};
use std::collections::{BTreeSet, HashSet};

pub const SOURCE: &str = "vocabulary";

const SH: &str = "http://www.w3.org/ns/shacl#";

/// The predicates whose object is a reference to a class or property, which should resolve to
/// something declared.
pub const TERM_REFERENCING: [&str; 14] = [
    "http://www.w3.org/2000/01/rdf-schema#subClassOf",
    "http://www.w3.org/2000/01/rdf-schema#subPropertyOf",
    "http://www.w3.org/2000/01/rdf-schema#domain",
    "http://www.w3.org/2000/01/rdf-schema#range",
    "http://www.w3.org/2002/07/owl#equivalentClass",
    "http://www.w3.org/2002/07/owl#disjointWith",
    "http://www.w3.org/2002/07/owl#inverseOf",
    "http://www.w3.org/2002/07/owl#onProperty",
    "http://www.w3.org/2002/07/owl#onClass",
    "http://www.w3.org/2002/07/owl#someValuesFrom",
    "http://www.w3.org/2002/07/owl#allValuesFrom",
    "http://www.w3.org/ns/shacl#targetClass",
    "http://www.w3.org/ns/shacl#class",
    "http://www.w3.org/ns/shacl#path",
];

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// The XSD datatypes RDF 1.2 Concepts (section 5.1) lists as usable in RDF, which take in
/// OWL 2's datatype map.
const XSD_DATATYPES: [&str; 37] = [
    "string",
    "boolean",
    "decimal",
    "integer",
    "double",
    "float",
    "date",
    "time",
    "dateTime",
    "dateTimeStamp",
    "gYear",
    "gMonth",
    "gDay",
    "gYearMonth",
    "gMonthDay",
    "duration",
    "yearMonthDuration",
    "dayTimeDuration",
    "byte",
    "short",
    "int",
    "long",
    "unsignedByte",
    "unsignedShort",
    "unsignedInt",
    "unsignedLong",
    "positiveInteger",
    "nonNegativeInteger",
    "negativeInteger",
    "nonPositiveInteger",
    "hexBinary",
    "base64Binary",
    "anyURI",
    "language",
    "normalizedString",
    "token",
    "NMTOKEN",
];

/// Built in, so declared without being declared: RDF's own datatypes, OWL 2's, and the classes
/// the standard vocabularies define that ontologies point at.
const BUILT_IN: [&str; 14] = [
    "http://www.w3.org/2001/XMLSchema#Name",
    "http://www.w3.org/2001/XMLSchema#NCName",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#langString",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#HTML",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#XMLLiteral",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#JSON",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#PlainLiteral",
    "http://www.w3.org/2000/01/rdf-schema#Literal",
    "http://www.w3.org/2000/01/rdf-schema#Resource",
    "http://www.w3.org/2002/07/owl#real",
    "http://www.w3.org/2002/07/owl#rational",
    "http://www.w3.org/2002/07/owl#Thing",
    "http://www.w3.org/2002/07/owl#Nothing",
];

/// Whether `iri` is built into RDF, RDFS or OWL 2, so nothing has to declare it.
pub(crate) fn built_in(iri: &str) -> bool {
    BUILT_IN.contains(&iri)
        || iri
            .strip_prefix(XSD)
            .is_some_and(|local| XSD_DATATYPES.contains(&local))
}

/// Everything up to and including the last `#` or `/`, as the extension has it.
pub(crate) fn namespace(iri: &str) -> &str {
    iri.rfind(['#', '/']).map_or(iri, |i| &iri[..=i])
}

/// A results graph with one `VOC-001` finding per distinct (subject, predicate, IRI) that
/// references an undeclared term in a namespace the graph knows.
pub fn check(triples: &[Triple]) -> Graph {
    let declared: BTreeSet<&str> = triples
        .iter()
        .filter(|t| t.predicate.as_ref() == rdf::TYPE && matches!(t.object, Term::NamedNode(_)))
        .filter_map(|t| match &t.subject {
            NamedOrBlankNode::NamedNode(n) => Some(n.as_str()),
            NamedOrBlankNode::BlankNode(_) => None,
        })
        .collect();
    let known: BTreeSet<&str> = declared.iter().map(|iri| namespace(iri)).collect();

    let iri = |local: &str| NamedNode::new_unchecked(format!("{SH}{local}"));
    let (kind, severity, focus, path, value, component, message, warning) = (
        rdf::TYPE,
        iri("resultSeverity"),
        iri("focusNode"),
        iri("resultPath"),
        iri("value"),
        iri("sourceConstraintComponent"),
        iri("resultMessage"),
        iri("Warning"),
    );
    let validation_result =
        NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#ValidationResult");
    let check = NamedNode::new_unchecked(format!("{}VOC-001", crate::NAMESPACE));

    let mut seen = HashSet::new();
    let mut results = Graph::new();
    for triple in triples {
        if !TERM_REFERENCING.contains(&triple.predicate.as_str()) {
            continue;
        }
        let Term::NamedNode(used) = &triple.object else {
            continue;
        };
        if declared.contains(used.as_str())
            || built_in(used.as_str())
            || !known.contains(namespace(used.as_str()))
        {
            continue;
        }
        if !seen.insert((
            triple.subject.clone(),
            triple.predicate.clone(),
            used.clone(),
        )) {
            continue;
        }
        let subject = match &triple.subject {
            NamedOrBlankNode::NamedNode(n) => n.as_str().to_owned(),
            NamedOrBlankNode::BlankNode(_) => "[a blank node]".to_owned(),
        };
        let text = Literal::new_simple_literal(format!(
            "{subject} references {} via {}, but no class, property or individual with that \
             exact IRI is declared anywhere in the graph checked -- likely a typo, or a term from \
             an ontology that wasn't loaded.",
            used.as_str(),
            triple.predicate.as_str()
        ));
        let result = BlankNode::default();
        for (p, o) in [
            (kind, oxrdf::TermRef::from(validation_result)),
            (severity.as_ref(), warning.as_ref().into()),
            (focus.as_ref(), triple.subject.as_ref().into()),
            (path.as_ref(), triple.predicate.as_ref().into()),
            (value.as_ref(), used.as_ref().into()),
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
    use oxrdf::{Graph, Triple};
    use oxrdfio::{RdfFormat, RdfParser};

    const PREFIXES: &str = "@prefix ex: <http://example.org/clinic#> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix dcterms: <http://purl.org/dc/terms/> .
";

    /// A small ontology every case starts from: it declares terms in `ex:`, so `ex:` is a
    /// namespace the check knows.
    const CLINIC: &str = "
ex:Animal a owl:Class .
ex:Mammal a owl:Class ; rdfs:subClassOf ex:Animal .
ex:Dog a owl:Class ; rdfs:subClassOf ex:Mammal .
ex:Owner a owl:Class .
ex:hasOwner a owl:ObjectProperty ; rdfs:domain ex:Animal ; rdfs:range ex:Owner .
ex:age a owl:DatatypeProperty ; rdfs:range xsd:integer .
";

    fn findings(extra: &str) -> Vec<(String, String, String)> {
        let text = format!("{PREFIXES}{CLINIC}{extra}");
        let triples: Vec<Triple> = RdfParser::from_format(RdfFormat::Turtle)
            .for_slice(text.as_bytes())
            .map(|q| Triple::from(q.expect("parses")))
            .collect();
        let results: Graph = check(&triples);
        let sh =
            |l: &str| oxrdf::NamedNode::new_unchecked(format!("http://www.w3.org/ns/shacl#{l}"));
        let mut out: Vec<_> = results
            .subjects_for_predicate_object(oxrdf::vocab::rdf::TYPE, sh("ValidationResult").as_ref())
            .map(|r| {
                let get = |p: &str| {
                    results
                        .object_for_subject_predicate(r, sh(p).as_ref())
                        .map(|o| match o {
                            oxrdf::TermRef::NamedNode(n) => n.as_str().to_owned(),
                            oxrdf::TermRef::BlankNode(_) => "_".to_owned(),
                            other => other.to_string(),
                        })
                        .unwrap_or_default()
                };
                (get("focusNode"), get("resultPath"), get("value"))
            })
            .collect();
        out.sort();
        out
    }

    const EX: &str = "http://example.org/clinic#";
    const SUBCLASS_OF: &str = "http://www.w3.org/2000/01/rdf-schema#subClassOf";

    #[test]
    fn a_valid_ontology_has_no_findings() {
        assert_eq!(findings(""), []);
    }

    #[test]
    fn a_typo_in_an_axiom_is_flagged() {
        assert_eq!(
            findings("ex:Dog rdfs:subClassOf ex:Mammall ."),
            [(
                format!("{EX}Dog"),
                SUBCLASS_OF.to_owned(),
                format!("{EX}Mammall")
            )]
        );
    }

    #[test]
    fn the_predicate_position_is_str_002s() {
        assert_eq!(findings("ex:Dog ex:hasOwnerx ex:Owner ."), []);
    }

    #[test]
    fn the_rdf_type_object_is_str_001s() {
        assert_eq!(findings("ex:rex a ex:Dogg ."), []);
    }

    #[test]
    fn a_namespace_the_graph_declares_nothing_in_is_left_alone() {
        assert_eq!(
            findings("ex:Dog rdfs:subClassOf <http://example.org/people#Person> ."),
            []
        );
        assert_eq!(
            findings("ex:Dog dcterms:creator <http://example.org/people#alice> ."),
            []
        );
    }

    #[test]
    fn the_standard_vocabularies_are_left_alone() {
        assert_eq!(
            findings("ex:count a owl:DatatypeProperty ; rdfs:range xsd:integer ."),
            []
        );
    }

    #[test]
    fn built_in_datatypes_count_as_declared_when_the_graph_declares_an_xsd_term() {
        // #186: a vocabulary that declares one XSD datatype makes `xsd:` a namespace the graph
        // knows. The datatypes RDF and OWL 2 build in still need no declaration.
        let text = "xsd:date a rdfs:Datatype .
ex:born a owl:DatatypeProperty ; rdfs:range xsd:date .
ex:name a owl:DatatypeProperty ; rdfs:range xsd:string .
ex:label a owl:DatatypeProperty ; rdfs:range rdf:langString .
ex:any a owl:DatatypeProperty ; rdfs:range rdfs:Literal .
ex:Dog rdfs:subClassOf owl:Thing .";
        assert_eq!(
            findings(&format!("@prefix rdf: <{}> .\n{text}", super::RDF)),
            []
        );
    }

    #[test]
    fn a_misspelt_datatype_is_still_flagged() {
        let found = findings(
            "xsd:date a rdfs:Datatype .\nex:count a owl:DatatypeProperty ; rdfs:range xsd:integr .",
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].2.ends_with("XMLSchema#integr"), "{found:?}");
    }

    #[test]
    fn a_repeated_triple_is_one_finding() {
        // The parser yields a triple written twice twice, as two files holding it would.
        assert_eq!(
            findings("ex:Dog rdfs:subClassOf ex:Mammall . ex:Dog rdfs:subClassOf ex:Mammall .")
                .len(),
            1
        );
    }

    /// The case that showed this check missing from `semops check`: a mapping's shape
    /// targeting a misspelt class in a namespace the ontology declares.
    #[test]
    fn a_shape_targeting_an_undeclared_class_is_flagged() {
        assert_eq!(
            findings("ex:EmployeeShape a sh:NodeShape ; sh:targetClass ex:Doggo ."),
            [(
                format!("{EX}EmployeeShape"),
                "http://www.w3.org/ns/shacl#targetClass".to_owned(),
                format!("{EX}Doggo")
            )]
        );
    }

    /// Restrictions and property shapes are blank nodes, which the extension skips.
    #[test]
    fn restrictions_and_property_shapes_are_read() {
        assert_eq!(
            findings(
                "ex:Dog rdfs:subClassOf [ a owl:Restriction ; owl:onProperty ex:hasOwnr ; \
                 owl:someValuesFrom ex:Owner ] .
                 ex:DogShape a sh:NodeShape ; sh:targetClass ex:Dog ; sh:property [ sh:path ex:agee ] ."
            ),
            [
                ("_".to_owned(), "http://www.w3.org/2002/07/owl#onProperty".to_owned(), format!("{EX}hasOwnr")),
                ("_".to_owned(), "http://www.w3.org/ns/shacl#path".to_owned(), format!("{EX}agee")),
            ]
        );
    }

    #[test]
    fn it_is_a_warning() {
        let text = format!("{PREFIXES}{CLINIC}ex:Dog rdfs:subClassOf ex:Mammall .");
        let triples: Vec<Triple> = RdfParser::from_format(RdfFormat::Turtle)
            .for_slice(text.as_bytes())
            .map(|q| Triple::from(q.expect("parses")))
            .collect();
        let results = check(&triples);
        let severity =
            oxrdf::NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#resultSeverity");
        let warning = oxrdf::NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#Warning");
        assert_eq!(
            results
                .triples_for_predicate(severity)
                .filter(|t| t.object == warning.into())
                .count(),
            1
        );
    }
}
