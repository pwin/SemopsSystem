//! The OWL 2 structural specification, as far as an ontology read from RDF needs it.
//!
//! The types follow the specification's names, so that an axiom prints in the functional-style
//! syntax ([`std::fmt::Display`]) and a reader who knows OWL 2 recognises every variant. Terms
//! are oxrdf's, so nothing is converted on the way in.

use crate::vocab;
use oxrdf::{BlankNode, Literal, NamedNode, Triple};
use std::fmt;

/// A named or anonymous individual.
#[allow(
    missing_docs,
    reason = "each variant is the construct of the same name in the OWL 2 structural specification"
)]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Individual {
    Named(NamedNode),
    Anonymous(BlankNode),
}

/// An object property, or the inverse of one.
#[allow(
    missing_docs,
    reason = "each variant is the construct of the same name in the OWL 2 structural specification"
)]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ObjectPropertyExpression {
    Property(NamedNode),
    Inverse(NamedNode),
}

impl ObjectPropertyExpression {
    /// The named property, whichever way round.
    #[must_use]
    pub fn named(&self) -> &NamedNode {
        match self {
            Self::Property(p) | Self::Inverse(p) => p,
        }
    }

    /// The inverse expression, `INV(OPE)` in section 11.1 of the specification.
    #[must_use]
    pub fn inverse(&self) -> Self {
        match self {
            Self::Property(p) => Self::Inverse(p.clone()),
            Self::Inverse(p) => Self::Property(p.clone()),
        }
    }
}

/// A data range.
#[allow(
    missing_docs,
    reason = "each variant is the construct of the same name in the OWL 2 structural specification"
)]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DataRange {
    Datatype(NamedNode),
    IntersectionOf(Vec<DataRange>),
    UnionOf(Vec<DataRange>),
    ComplementOf(Box<DataRange>),
    OneOf(Vec<Literal>),
    /// A datatype and its facet restrictions: `(facet, value)` pairs.
    Restriction(NamedNode, Vec<(NamedNode, Literal)>),
}

/// A class expression.
#[allow(
    missing_docs,
    reason = "each variant is the construct of the same name in the OWL 2 structural specification"
)]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ClassExpression {
    Class(NamedNode),
    IntersectionOf(Vec<ClassExpression>),
    UnionOf(Vec<ClassExpression>),
    ComplementOf(Box<ClassExpression>),
    OneOf(Vec<Individual>),
    SomeValuesFrom(ObjectPropertyExpression, Box<ClassExpression>),
    AllValuesFrom(ObjectPropertyExpression, Box<ClassExpression>),
    HasValue(ObjectPropertyExpression, Individual),
    HasSelf(ObjectPropertyExpression),
    MinCardinality(u32, ObjectPropertyExpression, Option<Box<ClassExpression>>),
    MaxCardinality(u32, ObjectPropertyExpression, Option<Box<ClassExpression>>),
    ExactCardinality(u32, ObjectPropertyExpression, Option<Box<ClassExpression>>),
    DataSomeValuesFrom(Vec<NamedNode>, DataRange),
    DataAllValuesFrom(Vec<NamedNode>, DataRange),
    DataHasValue(NamedNode, Literal),
    DataMinCardinality(u32, NamedNode, Option<DataRange>),
    DataMaxCardinality(u32, NamedNode, Option<DataRange>),
    DataExactCardinality(u32, NamedNode, Option<DataRange>),
}

impl ClassExpression {
    /// `owl:Thing`.
    #[must_use]
    pub fn is_thing(&self) -> bool {
        matches!(self, Self::Class(c) if c.as_str() == vocab::OWL_THING)
    }

    /// The constructor's name in the functional-style syntax: `ObjectUnionOf`, `Class`, …
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Class(_) => "Class",
            Self::IntersectionOf(_) => "ObjectIntersectionOf",
            Self::UnionOf(_) => "ObjectUnionOf",
            Self::ComplementOf(_) => "ObjectComplementOf",
            Self::OneOf(_) => "ObjectOneOf",
            Self::SomeValuesFrom(..) => "ObjectSomeValuesFrom",
            Self::AllValuesFrom(..) => "ObjectAllValuesFrom",
            Self::HasValue(..) => "ObjectHasValue",
            Self::HasSelf(_) => "ObjectHasSelf",
            Self::MinCardinality(..) => "ObjectMinCardinality",
            Self::MaxCardinality(..) => "ObjectMaxCardinality",
            Self::ExactCardinality(..) => "ObjectExactCardinality",
            Self::DataSomeValuesFrom(..) => "DataSomeValuesFrom",
            Self::DataAllValuesFrom(..) => "DataAllValuesFrom",
            Self::DataHasValue(..) => "DataHasValue",
            Self::DataMinCardinality(..) => "DataMinCardinality",
            Self::DataMaxCardinality(..) => "DataMaxCardinality",
            Self::DataExactCardinality(..) => "DataExactCardinality",
        }
    }
}

/// The kinds of entity a declaration can introduce.
#[allow(
    missing_docs,
    reason = "each variant is the construct of the same name in the OWL 2 structural specification"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntityKind {
    Class,
    Datatype,
    ObjectProperty,
    DataProperty,
    AnnotationProperty,
    NamedIndividual,
}

impl EntityKind {
    /// The kind's name in the functional-style syntax.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Class => "Class",
            Self::Datatype => "Datatype",
            Self::ObjectProperty => "ObjectProperty",
            Self::DataProperty => "DataProperty",
            Self::AnnotationProperty => "AnnotationProperty",
            Self::NamedIndividual => "NamedIndividual",
        }
    }

    /// The kind in words, for messages: "object property", …
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::Class => "class",
            Self::Datatype => "datatype",
            Self::ObjectProperty => "object property",
            Self::DataProperty => "data property",
            Self::AnnotationProperty => "annotation property",
            Self::NamedIndividual => "named individual",
        }
    }

    pub(crate) fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// The subject of an annotation assertion.
#[allow(
    missing_docs,
    reason = "each variant is the construct of the same name in the OWL 2 structural specification"
)]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AnnotationSubject {
    Iri(NamedNode),
    Anonymous(BlankNode),
}

/// The value of an annotation.
#[allow(
    missing_docs,
    reason = "each variant is the construct of the same name in the OWL 2 structural specification"
)]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AnnotationValue {
    Iri(NamedNode),
    Anonymous(BlankNode),
    Literal(Literal),
}

/// An annotation, with the annotations on it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Annotation {
    /// The annotation property.
    pub property: NamedNode,
    /// Its value.
    pub value: AnnotationValue,
    /// The annotations on this annotation.
    pub annotations: Vec<Annotation>,
}

/// The subproperty side of an object subproperty axiom: a property expression or a chain.
#[allow(
    missing_docs,
    reason = "each variant is the construct of the same name in the OWL 2 structural specification"
)]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SubObjectProperty {
    Expression(ObjectPropertyExpression),
    Chain(Vec<ObjectPropertyExpression>),
}

/// An axiom, without its annotations (see [`AxiomRecord`]).
#[allow(
    missing_docs,
    reason = "each variant is the construct of the same name in the OWL 2 structural specification"
)]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Axiom {
    Declaration(EntityKind, NamedNode),

    SubClassOf(ClassExpression, ClassExpression),
    EquivalentClasses(Vec<ClassExpression>),
    DisjointClasses(Vec<ClassExpression>),
    DisjointUnion(NamedNode, Vec<ClassExpression>),

    SubObjectPropertyOf(SubObjectProperty, ObjectPropertyExpression),
    EquivalentObjectProperties(Vec<ObjectPropertyExpression>),
    DisjointObjectProperties(Vec<ObjectPropertyExpression>),
    InverseObjectProperties(ObjectPropertyExpression, ObjectPropertyExpression),
    ObjectPropertyDomain(ObjectPropertyExpression, ClassExpression),
    ObjectPropertyRange(ObjectPropertyExpression, ClassExpression),
    FunctionalObjectProperty(ObjectPropertyExpression),
    InverseFunctionalObjectProperty(ObjectPropertyExpression),
    ReflexiveObjectProperty(ObjectPropertyExpression),
    IrreflexiveObjectProperty(ObjectPropertyExpression),
    SymmetricObjectProperty(ObjectPropertyExpression),
    AsymmetricObjectProperty(ObjectPropertyExpression),
    TransitiveObjectProperty(ObjectPropertyExpression),

    SubDataPropertyOf(NamedNode, NamedNode),
    EquivalentDataProperties(Vec<NamedNode>),
    DisjointDataProperties(Vec<NamedNode>),
    DataPropertyDomain(NamedNode, ClassExpression),
    DataPropertyRange(NamedNode, DataRange),
    FunctionalDataProperty(NamedNode),

    DatatypeDefinition(NamedNode, DataRange),
    HasKey(
        ClassExpression,
        Vec<ObjectPropertyExpression>,
        Vec<NamedNode>,
    ),

    SameIndividual(Vec<Individual>),
    DifferentIndividuals(Vec<Individual>),
    ClassAssertion(ClassExpression, Individual),
    ObjectPropertyAssertion(ObjectPropertyExpression, Individual, Individual),
    NegativeObjectPropertyAssertion(ObjectPropertyExpression, Individual, Individual),
    DataPropertyAssertion(NamedNode, Individual, Literal),
    NegativeDataPropertyAssertion(NamedNode, Individual, Literal),

    AnnotationAssertion(NamedNode, AnnotationSubject, AnnotationValue),
    SubAnnotationPropertyOf(NamedNode, NamedNode),
    AnnotationPropertyDomain(NamedNode, NamedNode),
    AnnotationPropertyRange(NamedNode, NamedNode),
}

impl Axiom {
    /// The axiom's name in the functional-style syntax.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Declaration(..) => "Declaration",
            Self::SubClassOf(..) => "SubClassOf",
            Self::EquivalentClasses(_) => "EquivalentClasses",
            Self::DisjointClasses(_) => "DisjointClasses",
            Self::DisjointUnion(..) => "DisjointUnion",
            Self::SubObjectPropertyOf(..) => "SubObjectPropertyOf",
            Self::EquivalentObjectProperties(_) => "EquivalentObjectProperties",
            Self::DisjointObjectProperties(_) => "DisjointObjectProperties",
            Self::InverseObjectProperties(..) => "InverseObjectProperties",
            Self::ObjectPropertyDomain(..) => "ObjectPropertyDomain",
            Self::ObjectPropertyRange(..) => "ObjectPropertyRange",
            Self::FunctionalObjectProperty(_) => "FunctionalObjectProperty",
            Self::InverseFunctionalObjectProperty(_) => "InverseFunctionalObjectProperty",
            Self::ReflexiveObjectProperty(_) => "ReflexiveObjectProperty",
            Self::IrreflexiveObjectProperty(_) => "IrreflexiveObjectProperty",
            Self::SymmetricObjectProperty(_) => "SymmetricObjectProperty",
            Self::AsymmetricObjectProperty(_) => "AsymmetricObjectProperty",
            Self::TransitiveObjectProperty(_) => "TransitiveObjectProperty",
            Self::SubDataPropertyOf(..) => "SubDataPropertyOf",
            Self::EquivalentDataProperties(_) => "EquivalentDataProperties",
            Self::DisjointDataProperties(_) => "DisjointDataProperties",
            Self::DataPropertyDomain(..) => "DataPropertyDomain",
            Self::DataPropertyRange(..) => "DataPropertyRange",
            Self::FunctionalDataProperty(_) => "FunctionalDataProperty",
            Self::DatatypeDefinition(..) => "DatatypeDefinition",
            Self::HasKey(..) => "HasKey",
            Self::SameIndividual(_) => "SameIndividual",
            Self::DifferentIndividuals(_) => "DifferentIndividuals",
            Self::ClassAssertion(..) => "ClassAssertion",
            Self::ObjectPropertyAssertion(..) => "ObjectPropertyAssertion",
            Self::NegativeObjectPropertyAssertion(..) => "NegativeObjectPropertyAssertion",
            Self::DataPropertyAssertion(..) => "DataPropertyAssertion",
            Self::NegativeDataPropertyAssertion(..) => "NegativeDataPropertyAssertion",
            Self::AnnotationAssertion(..) => "AnnotationAssertion",
            Self::SubAnnotationPropertyOf(..) => "SubAnnotationPropertyOf",
            Self::AnnotationPropertyDomain(..) => "AnnotationPropertyDomain",
            Self::AnnotationPropertyRange(..) => "AnnotationPropertyRange",
        }
    }

    /// Whether the axiom says anything about the domain of discourse: not a declaration and
    /// not an annotation axiom.
    #[must_use]
    pub fn is_logical(&self) -> bool {
        !matches!(
            self,
            Self::Declaration(..)
                | Self::AnnotationAssertion(..)
                | Self::SubAnnotationPropertyOf(..)
                | Self::AnnotationPropertyDomain(..)
                | Self::AnnotationPropertyRange(..)
        )
    }
}

/// An axiom as read from a graph: the axiom, its annotations, and the triples it came from
/// (indexes into [`Ontology::triples`]).
#[derive(Clone, Debug)]
pub struct AxiomRecord {
    /// The axiom.
    pub axiom: Axiom,
    /// Its annotations.
    pub annotations: Vec<Annotation>,
    /// The triples it was read from: its main triple first, then the rest.
    pub triples: Vec<usize>,
}

/// An ontology read from an RDF graph by the reverse of the OWL 2 mapping to RDF graphs.
#[derive(Clone, Debug, Default)]
pub struct Ontology {
    /// The ontology IRI, when the header names one.
    pub iri: Option<NamedNode>,
    /// The version IRI, when the header names one.
    pub version_iri: Option<NamedNode>,
    /// The IRIs the header imports. They are not followed.
    pub imports: Vec<NamedNode>,
    /// The ontology's own annotations.
    pub annotations: Vec<Annotation>,
    /// Every axiom, in the order its main triple appears in the input.
    pub axioms: Vec<AxiomRecord>,
    /// The triples the mapping does not account for (indexes into [`Self::triples`]). A graph
    /// with any of these is not an OWL 2 DL ontology: the mapping requires the graph to be
    /// empty once every axiom has been read.
    pub unparsed: Vec<usize>,
    /// Ontology headers beyond the first. A document holds one ontology, but a merged
    /// imports closure holds one header for each, so they are read as headers and noted.
    pub extra_headers: Vec<NamedNode>,
    /// RDF the reader accepted although the mapping would not have written it, the way the
    /// OWL API (and so ROBOT, Protégé and `HermiT`) accepts it: a restriction without
    /// `rdf:type owl:Restriction`, a class typed only `rdfs:Class`, a second ontology header.
    /// None changes what the ontology means, so none changes a profile verdict.
    pub notes: Vec<MappingProblem>,
    /// The graph the ontology was read from.
    pub triples: Vec<Triple>,
}

/// Something the reader accepted that the OWL 2 mapping would not have generated.
#[derive(Clone, Debug)]
pub struct MappingProblem {
    /// What was read, and how the mapping would have written it.
    pub message: String,
    /// The triples concerned, as indexes into [`Ontology::triples`].
    pub triples: Vec<usize>,
}

// --- The functional-style syntax, for messages and for writing axioms out.

/// An IRI, abbreviated when it is in one of the namespaces of [`vocab::PREFIXES`].
pub struct Iri<'a>(
    /// The IRI.
    pub &'a str,
);

impl fmt::Display for Iri<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (prefix, ns) in vocab::PREFIXES {
            if let Some(local) = self.0.strip_prefix(ns) {
                if !local.is_empty()
                    && local
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                {
                    return write!(f, "{prefix}:{local}");
                }
            }
        }
        write!(f, "<{}>", self.0)
    }
}

/// A literal in the functional-style syntax.
pub struct Lit<'a>(
    /// The literal.
    pub &'a Literal,
);

impl fmt::Display for Lit<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lit = self.0;
        f.write_str("\"")?;
        for c in lit.value().chars() {
            match c {
                '"' => f.write_str("\\\"")?,
                '\\' => f.write_str("\\\\")?,
                c => write!(f, "{c}")?,
            }
        }
        f.write_str("\"")?;
        if let Some(lang) = lit.language() {
            write!(f, "@{lang}")?;
            if let Some(dir) = lit.direction() {
                write!(f, "--{dir}")?;
            }
            Ok(())
        } else if lit.datatype().as_str() == vocab::XSD_STRING {
            Ok(())
        } else {
            write!(f, "^^{}", Iri(lit.datatype().as_str()))
        }
    }
}

fn list<T: fmt::Display>(f: &mut fmt::Formatter<'_>, items: &[T]) -> fmt::Result {
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            f.write_str(" ")?;
        }
        write!(f, "{item}")?;
    }
    Ok(())
}

impl fmt::Display for Individual {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Named(n) => write!(f, "{}", Iri(n.as_str())),
            Self::Anonymous(b) => write!(f, "{b}"),
        }
    }
}

impl fmt::Display for ObjectPropertyExpression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Property(p) => write!(f, "{}", Iri(p.as_str())),
            Self::Inverse(p) => write!(f, "ObjectInverseOf({})", Iri(p.as_str())),
        }
    }
}

struct Names<'a>(&'a [NamedNode]);

impl fmt::Display for Names<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, n) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{}", Iri(n.as_str()))?;
        }
        Ok(())
    }
}

impl fmt::Display for DataRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Datatype(d) => write!(f, "{}", Iri(d.as_str())),
            Self::IntersectionOf(rs) => {
                f.write_str("DataIntersectionOf(")?;
                list(f, rs)?;
                f.write_str(")")
            }
            Self::UnionOf(rs) => {
                f.write_str("DataUnionOf(")?;
                list(f, rs)?;
                f.write_str(")")
            }
            Self::ComplementOf(r) => write!(f, "DataComplementOf({r})"),
            Self::OneOf(ls) => {
                f.write_str("DataOneOf(")?;
                for (i, l) in ls.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" ")?;
                    }
                    write!(f, "{}", Lit(l))?;
                }
                f.write_str(")")
            }
            Self::Restriction(d, facets) => {
                write!(f, "DatatypeRestriction({}", Iri(d.as_str()))?;
                for (facet, value) in facets {
                    write!(f, " {} {}", Iri(facet.as_str()), Lit(value))?;
                }
                f.write_str(")")
            }
        }
    }
}

fn cardinality<T: fmt::Display, U: fmt::Display>(
    f: &mut fmt::Formatter<'_>,
    name: &str,
    n: u32,
    property: T,
    filler: Option<U>,
) -> fmt::Result {
    write!(f, "{name}({n} {property}")?;
    if let Some(filler) = filler {
        write!(f, " {filler}")?;
    }
    f.write_str(")")
}

impl fmt::Display for ClassExpression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Class(c) => write!(f, "{}", Iri(c.as_str())),
            Self::IntersectionOf(cs) => {
                f.write_str("ObjectIntersectionOf(")?;
                list(f, cs)?;
                f.write_str(")")
            }
            Self::UnionOf(cs) => {
                f.write_str("ObjectUnionOf(")?;
                list(f, cs)?;
                f.write_str(")")
            }
            Self::ComplementOf(c) => write!(f, "ObjectComplementOf({c})"),
            Self::OneOf(is) => {
                f.write_str("ObjectOneOf(")?;
                list(f, is)?;
                f.write_str(")")
            }
            Self::SomeValuesFrom(p, c) => write!(f, "ObjectSomeValuesFrom({p} {c})"),
            Self::AllValuesFrom(p, c) => write!(f, "ObjectAllValuesFrom({p} {c})"),
            Self::HasValue(p, i) => write!(f, "ObjectHasValue({p} {i})"),
            Self::HasSelf(p) => write!(f, "ObjectHasSelf({p})"),
            Self::MinCardinality(n, p, c) => {
                cardinality(f, "ObjectMinCardinality", *n, p, c.as_deref())
            }
            Self::MaxCardinality(n, p, c) => {
                cardinality(f, "ObjectMaxCardinality", *n, p, c.as_deref())
            }
            Self::ExactCardinality(n, p, c) => {
                cardinality(f, "ObjectExactCardinality", *n, p, c.as_deref())
            }
            Self::DataSomeValuesFrom(ps, r) => write!(f, "DataSomeValuesFrom({} {r})", Names(ps)),
            Self::DataAllValuesFrom(ps, r) => write!(f, "DataAllValuesFrom({} {r})", Names(ps)),
            Self::DataHasValue(p, l) => write!(f, "DataHasValue({} {})", Iri(p.as_str()), Lit(l)),
            Self::DataMinCardinality(n, p, r) => {
                cardinality(f, "DataMinCardinality", *n, Iri(p.as_str()), r.as_ref())
            }
            Self::DataMaxCardinality(n, p, r) => {
                cardinality(f, "DataMaxCardinality", *n, Iri(p.as_str()), r.as_ref())
            }
            Self::DataExactCardinality(n, p, r) => {
                cardinality(f, "DataExactCardinality", *n, Iri(p.as_str()), r.as_ref())
            }
        }
    }
}

impl fmt::Display for AnnotationValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Iri(n) => write!(f, "{}", Iri(n.as_str())),
            Self::Anonymous(b) => write!(f, "{b}"),
            Self::Literal(l) => write!(f, "{}", Lit(l)),
        }
    }
}

impl fmt::Display for AnnotationSubject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Iri(n) => write!(f, "{}", Iri(n.as_str())),
            Self::Anonymous(b) => write!(f, "{b}"),
        }
    }
}

impl fmt::Display for Annotation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Annotation(")?;
        for a in &self.annotations {
            write!(f, "{a} ")?;
        }
        write!(f, "{} {})", Iri(self.property.as_str()), self.value)
    }
}

impl fmt::Display for SubObjectProperty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Expression(e) => write!(f, "{e}"),
            Self::Chain(es) => {
                f.write_str("ObjectPropertyChain(")?;
                list(f, es)?;
                f.write_str(")")
            }
        }
    }
}

impl fmt::Display for Axiom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let k = self.kind();
        match self {
            Self::Declaration(kind, iri) => {
                write!(f, "Declaration({}({}))", kind.name(), Iri(iri.as_str()))
            }
            Self::SubClassOf(a, b) => write!(f, "{k}({a} {b})"),
            Self::EquivalentClasses(cs) | Self::DisjointClasses(cs) => {
                write!(f, "{k}(")?;
                list(f, cs)?;
                f.write_str(")")
            }
            Self::DisjointUnion(c, cs) => {
                write!(f, "{k}({} ", Iri(c.as_str()))?;
                list(f, cs)?;
                f.write_str(")")
            }
            Self::SubObjectPropertyOf(a, b) => write!(f, "{k}({a} {b})"),
            Self::EquivalentObjectProperties(ps) | Self::DisjointObjectProperties(ps) => {
                write!(f, "{k}(")?;
                list(f, ps)?;
                f.write_str(")")
            }
            Self::InverseObjectProperties(a, b) => write!(f, "{k}({a} {b})"),
            Self::ObjectPropertyDomain(p, c) | Self::ObjectPropertyRange(p, c) => {
                write!(f, "{k}({p} {c})")
            }
            Self::FunctionalObjectProperty(p)
            | Self::InverseFunctionalObjectProperty(p)
            | Self::ReflexiveObjectProperty(p)
            | Self::IrreflexiveObjectProperty(p)
            | Self::SymmetricObjectProperty(p)
            | Self::AsymmetricObjectProperty(p)
            | Self::TransitiveObjectProperty(p) => write!(f, "{k}({p})"),
            Self::EquivalentDataProperties(ps) | Self::DisjointDataProperties(ps) => {
                write!(f, "{k}({})", Names(ps))
            }
            Self::DataPropertyDomain(p, c) => write!(f, "{k}({} {c})", Iri(p.as_str())),
            Self::DataPropertyRange(p, r) => write!(f, "{k}({} {r})", Iri(p.as_str())),
            Self::FunctionalDataProperty(p) => write!(f, "{k}({})", Iri(p.as_str())),
            Self::DatatypeDefinition(d, r) => write!(f, "{k}({} {r})", Iri(d.as_str())),
            Self::HasKey(c, ops, dps) => {
                write!(f, "{k}({c} (")?;
                list(f, ops)?;
                write!(f, ") ({}))", Names(dps))
            }
            Self::SameIndividual(is) | Self::DifferentIndividuals(is) => {
                write!(f, "{k}(")?;
                list(f, is)?;
                f.write_str(")")
            }
            Self::ClassAssertion(c, i) => write!(f, "{k}({c} {i})"),
            Self::ObjectPropertyAssertion(p, a, b)
            | Self::NegativeObjectPropertyAssertion(p, a, b) => write!(f, "{k}({p} {a} {b})"),
            Self::DataPropertyAssertion(p, a, l) | Self::NegativeDataPropertyAssertion(p, a, l) => {
                write!(f, "{k}({} {a} {})", Iri(p.as_str()), Lit(l))
            }
            Self::AnnotationAssertion(p, s, v) => write!(f, "{k}({} {s} {v})", Iri(p.as_str())),
            Self::SubDataPropertyOf(a, b)
            | Self::SubAnnotationPropertyOf(a, b)
            | Self::AnnotationPropertyDomain(a, b)
            | Self::AnnotationPropertyRange(a, b) => {
                write!(f, "{k}({} {})", Iri(a.as_str()), Iri(b.as_str()))
            }
        }
    }
}

impl fmt::Display for AxiomRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.annotations.is_empty() {
            return write!(f, "{}", self.axiom);
        }
        // Annotations go first inside the axiom's parentheses.
        let text = self.axiom.to_string();
        let open = text.find('(').unwrap_or(text.len());
        write!(f, "{}(", &text[..open])?;
        for a in &self.annotations {
            write!(f, "{a} ")?;
        }
        write!(f, "{}", &text[open + 1..])
    }
}
