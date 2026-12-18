//! The IRIs the OWL 2 mapping to RDF reads, and the datatype lists of the OWL 2 profiles.

/// The RDF namespace.
pub const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
/// The RDF Schema namespace.
pub const RDFS: &str = "http://www.w3.org/2000/01/rdf-schema#";
/// The OWL namespace.
pub const OWL: &str = "http://www.w3.org/2002/07/owl#";
/// The XML Schema datatypes namespace.
pub const XSD: &str = "http://www.w3.org/2001/XMLSchema#";

macro_rules! iri {
    ($($name:ident = $ns:ident $local:literal;)*) => {
        $(
            #[doc = concat!("`", stringify!($ns), ":", $local, "`")]
            pub const $name: &str = concat_ns!($ns, $local);
        )*
    };
}

macro_rules! concat_ns {
    (RDF, $local:literal) => {
        concat!("http://www.w3.org/1999/02/22-rdf-syntax-ns#", $local)
    };
    (RDFS, $local:literal) => {
        concat!("http://www.w3.org/2000/01/rdf-schema#", $local)
    };
    (OWL, $local:literal) => {
        concat!("http://www.w3.org/2002/07/owl#", $local)
    };
    (XSD, $local:literal) => {
        concat!("http://www.w3.org/2001/XMLSchema#", $local)
    };
}

iri! {
    RDF_TYPE = RDF "type";
    RDF_FIRST = RDF "first";
    RDF_REST = RDF "rest";
    RDF_NIL = RDF "nil";
    RDF_LIST = RDF "List";
    RDF_PROPERTY = RDF "Property";
    RDF_PLAIN_LITERAL = RDF "PlainLiteral";
    RDF_XML_LITERAL = RDF "XMLLiteral";
    RDF_LANG_STRING = RDF "langString";
    RDF_DIR_LANG_STRING = RDF "dirLangString";

    RDFS_CLASS = RDFS "Class";
    RDFS_DATATYPE = RDFS "Datatype";
    RDFS_LITERAL = RDFS "Literal";
    RDFS_SUB_CLASS_OF = RDFS "subClassOf";
    RDFS_SUB_PROPERTY_OF = RDFS "subPropertyOf";
    RDFS_DOMAIN = RDFS "domain";
    RDFS_RANGE = RDFS "range";
    RDFS_LABEL = RDFS "label";
    RDFS_COMMENT = RDFS "comment";
    RDFS_SEE_ALSO = RDFS "seeAlso";
    RDFS_IS_DEFINED_BY = RDFS "isDefinedBy";

    OWL_ONTOLOGY = OWL "Ontology";
    OWL_VERSION_IRI = OWL "versionIRI";
    OWL_IMPORTS = OWL "imports";
    OWL_CLASS = OWL "Class";
    OWL_RESTRICTION = OWL "Restriction";
    OWL_DATA_RANGE = OWL "DataRange";
    OWL_OBJECT_PROPERTY = OWL "ObjectProperty";
    OWL_DATATYPE_PROPERTY = OWL "DatatypeProperty";
    OWL_ANNOTATION_PROPERTY = OWL "AnnotationProperty";
    OWL_ONTOLOGY_PROPERTY = OWL "OntologyProperty";
    OWL_NAMED_INDIVIDUAL = OWL "NamedIndividual";
    OWL_FUNCTIONAL_PROPERTY = OWL "FunctionalProperty";
    OWL_INVERSE_FUNCTIONAL_PROPERTY = OWL "InverseFunctionalProperty";
    OWL_REFLEXIVE_PROPERTY = OWL "ReflexiveProperty";
    OWL_IRREFLEXIVE_PROPERTY = OWL "IrreflexiveProperty";
    OWL_SYMMETRIC_PROPERTY = OWL "SymmetricProperty";
    OWL_ASYMMETRIC_PROPERTY = OWL "AsymmetricProperty";
    OWL_TRANSITIVE_PROPERTY = OWL "TransitiveProperty";
    OWL_DEPRECATED_CLASS = OWL "DeprecatedClass";
    OWL_DEPRECATED_PROPERTY = OWL "DeprecatedProperty";
    OWL_AXIOM = OWL "Axiom";
    OWL_ANNOTATION = OWL "Annotation";
    OWL_ANNOTATED_SOURCE = OWL "annotatedSource";
    OWL_ANNOTATED_PROPERTY = OWL "annotatedProperty";
    OWL_ANNOTATED_TARGET = OWL "annotatedTarget";
    OWL_ALL_DISJOINT_CLASSES = OWL "AllDisjointClasses";
    OWL_ALL_DISJOINT_PROPERTIES = OWL "AllDisjointProperties";
    OWL_ALL_DIFFERENT = OWL "AllDifferent";
    OWL_NEGATIVE_PROPERTY_ASSERTION = OWL "NegativePropertyAssertion";
    OWL_MEMBERS = OWL "members";
    OWL_DISTINCT_MEMBERS = OWL "distinctMembers";
    OWL_SOURCE_INDIVIDUAL = OWL "sourceIndividual";
    OWL_ASSERTION_PROPERTY = OWL "assertionProperty";
    OWL_TARGET_INDIVIDUAL = OWL "targetIndividual";
    OWL_TARGET_VALUE = OWL "targetValue";
    OWL_INTERSECTION_OF = OWL "intersectionOf";
    OWL_UNION_OF = OWL "unionOf";
    OWL_COMPLEMENT_OF = OWL "complementOf";
    OWL_DATATYPE_COMPLEMENT_OF = OWL "datatypeComplementOf";
    OWL_ONE_OF = OWL "oneOf";
    OWL_ON_DATATYPE = OWL "onDatatype";
    OWL_WITH_RESTRICTIONS = OWL "withRestrictions";
    OWL_ON_PROPERTY = OWL "onProperty";
    OWL_ON_PROPERTIES = OWL "onProperties";
    OWL_SOME_VALUES_FROM = OWL "someValuesFrom";
    OWL_ALL_VALUES_FROM = OWL "allValuesFrom";
    OWL_HAS_VALUE = OWL "hasValue";
    OWL_HAS_SELF = OWL "hasSelf";
    OWL_MIN_CARDINALITY = OWL "minCardinality";
    OWL_MAX_CARDINALITY = OWL "maxCardinality";
    OWL_CARDINALITY = OWL "cardinality";
    OWL_MIN_QUALIFIED_CARDINALITY = OWL "minQualifiedCardinality";
    OWL_MAX_QUALIFIED_CARDINALITY = OWL "maxQualifiedCardinality";
    OWL_QUALIFIED_CARDINALITY = OWL "qualifiedCardinality";
    OWL_ON_CLASS = OWL "onClass";
    OWL_ON_DATA_RANGE = OWL "onDataRange";
    OWL_INVERSE_OF = OWL "inverseOf";
    OWL_EQUIVALENT_CLASS = OWL "equivalentClass";
    OWL_DISJOINT_WITH = OWL "disjointWith";
    OWL_DISJOINT_UNION_OF = OWL "disjointUnionOf";
    OWL_PROPERTY_CHAIN_AXIOM = OWL "propertyChainAxiom";
    OWL_EQUIVALENT_PROPERTY = OWL "equivalentProperty";
    OWL_PROPERTY_DISJOINT_WITH = OWL "propertyDisjointWith";
    OWL_HAS_KEY = OWL "hasKey";
    OWL_SAME_AS = OWL "sameAs";
    OWL_DIFFERENT_FROM = OWL "differentFrom";
    OWL_THING = OWL "Thing";
    OWL_NOTHING = OWL "Nothing";
    OWL_TOP_OBJECT_PROPERTY = OWL "topObjectProperty";
    OWL_BOTTOM_OBJECT_PROPERTY = OWL "bottomObjectProperty";
    OWL_TOP_DATA_PROPERTY = OWL "topDataProperty";
    OWL_BOTTOM_DATA_PROPERTY = OWL "bottomDataProperty";
    OWL_DEPRECATED = OWL "deprecated";
    OWL_VERSION_INFO = OWL "versionInfo";
    OWL_PRIOR_VERSION = OWL "priorVersion";
    OWL_BACKWARD_COMPATIBLE_WITH = OWL "backwardCompatibleWith";
    OWL_INCOMPATIBLE_WITH = OWL "incompatibleWith";
    OWL_REAL = OWL "real";
    OWL_RATIONAL = OWL "rational";

    XSD_BOOLEAN = XSD "boolean";
    XSD_STRING = XSD "string";
    XSD_INTEGER = XSD "integer";
    XSD_NON_NEGATIVE_INTEGER = XSD "nonNegativeInteger";
}

/// The built-in annotation properties of OWL 2 (structural specification, section 5.5).
pub const BUILT_IN_ANNOTATION_PROPERTIES: &[&str] = &[
    RDFS_LABEL,
    RDFS_COMMENT,
    RDFS_SEE_ALSO,
    RDFS_IS_DEFINED_BY,
    OWL_DEPRECATED,
    OWL_VERSION_INFO,
    OWL_PRIOR_VERSION,
    OWL_BACKWARD_COMPATIBLE_WITH,
    OWL_INCOMPATIBLE_WITH,
];

/// Local names, in the XSD namespace, of the datatypes in the OWL 2 datatype map
/// (structural specification, section 4).
const MAP_XSD: &[&str] = &[
    "decimal",
    "integer",
    "nonNegativeInteger",
    "nonPositiveInteger",
    "positiveInteger",
    "negativeInteger",
    "long",
    "int",
    "short",
    "byte",
    "unsignedLong",
    "unsignedInt",
    "unsignedShort",
    "unsignedByte",
    "double",
    "float",
    "string",
    "normalizedString",
    "token",
    "language",
    "Name",
    "NCName",
    "NMTOKEN",
    "boolean",
    "hexBinary",
    "base64Binary",
    "anyURI",
    "dateTime",
    "dateTimeStamp",
];

/// Whether `iri` is a datatype of the OWL 2 datatype map. `rdfs:Literal` is not in the map,
/// but is built in all the same: see [`is_built_in_datatype`].
#[must_use]
pub fn in_datatype_map(iri: &str) -> bool {
    if let Some(local) = iri.strip_prefix(XSD) {
        return MAP_XSD.contains(&local);
    }
    matches!(
        iri,
        OWL_REAL | OWL_RATIONAL | RDF_PLAIN_LITERAL | RDF_XML_LITERAL
    )
}

/// `rdfs:Literal` or a datatype of the OWL 2 datatype map: the datatypes every OWL 2
/// ontology declares implicitly.
#[must_use]
pub fn is_built_in_datatype(iri: &str) -> bool {
    iri == RDFS_LITERAL || in_datatype_map(iri)
}

/// The datatypes OWL 2 EL and OWL 2 QL allow, which are the same list.
const EL_QL_DATATYPES: &[&str] = &[
    RDF_PLAIN_LITERAL,
    RDF_XML_LITERAL,
    RDFS_LITERAL,
    OWL_REAL,
    OWL_RATIONAL,
    concat_ns!(XSD, "decimal"),
    concat_ns!(XSD, "integer"),
    concat_ns!(XSD, "nonNegativeInteger"),
    concat_ns!(XSD, "string"),
    concat_ns!(XSD, "normalizedString"),
    concat_ns!(XSD, "token"),
    concat_ns!(XSD, "Name"),
    concat_ns!(XSD, "NCName"),
    concat_ns!(XSD, "NMTOKEN"),
    concat_ns!(XSD, "hexBinary"),
    concat_ns!(XSD, "base64Binary"),
    concat_ns!(XSD, "anyURI"),
    concat_ns!(XSD, "dateTime"),
    concat_ns!(XSD, "dateTimeStamp"),
];

/// Whether OWL 2 EL and OWL 2 QL allow this built-in datatype.
#[must_use]
pub fn el_ql_datatype(iri: &str) -> bool {
    EL_QL_DATATYPES.contains(&iri)
}

/// Whether OWL 2 RL allows this built-in datatype: every one but `owl:real` and
/// `owl:rational`.
#[must_use]
pub fn rl_datatype(iri: &str) -> bool {
    is_built_in_datatype(iri) && iri != OWL_REAL && iri != OWL_RATIONAL
}

/// The facets that apply to a datatype restriction, by namespace.
#[must_use]
pub fn is_facet(iri: &str) -> bool {
    matches!(
        iri.strip_prefix(XSD),
        Some(
            "length"
                | "minLength"
                | "maxLength"
                | "pattern"
                | "minInclusive"
                | "minExclusive"
                | "maxInclusive"
                | "maxExclusive"
                | "totalDigits"
                | "fractionDigits"
        )
    ) || iri == concat_ns!(RDF, "langRange")
}

/// Whether `iri` is in the reserved vocabulary of OWL 2: the rdf:, rdfs:, xsd: and owl:
/// namespaces (structural specification, section 2.4).
#[must_use]
pub fn is_reserved(iri: &str) -> bool {
    iri.starts_with(RDF) || iri.starts_with(RDFS) || iri.starts_with(OWL) || iri.starts_with(XSD)
}

/// The prefixes used to abbreviate IRIs when axioms are written out.
pub const PREFIXES: &[(&str, &str)] = &[("rdf", RDF), ("rdfs", RDFS), ("owl", OWL), ("xsd", XSD)];
