//! Walking the parts of axioms and expressions.

use crate::model::*;
use oxrdf::{Literal, NamedNode};

/// A part found inside an axiom.
pub enum Part<'a> {
    Class(&'a NamedNode),
    Expression(&'a ClassExpression),
    Datatype(&'a NamedNode),
    Range(&'a DataRange),
    ObjectProperty(&'a ObjectPropertyExpression),
    DataProperty(&'a NamedNode),
    AnnotationProperty(&'a NamedNode),
    Individual(&'a Individual),
    Literal(&'a Literal),
}

/// Every part of `axiom`, nested ones included, in no particular order. Annotation values
/// and the subjects of annotation assertions are not parts: OWL 2 places no restriction on
/// them.
#[allow(clippy::too_many_lines, reason = "one arm per kind of axiom")]
pub fn axiom<'a>(axiom: &'a Axiom, f: &mut impl FnMut(Part<'a>)) {
    use Axiom as A;
    match axiom {
        A::Declaration(kind, n) => match kind {
            EntityKind::Class => f(Part::Class(n)),
            EntityKind::Datatype => f(Part::Datatype(n)),
            EntityKind::DataProperty => f(Part::DataProperty(n)),
            EntityKind::AnnotationProperty => f(Part::AnnotationProperty(n)),
            // A declared object property is a name, not an expression; nothing is nested.
            EntityKind::ObjectProperty | EntityKind::NamedIndividual => {}
        },
        A::SubClassOf(a, b) => {
            class(a, f);
            class(b, f);
        }
        A::EquivalentClasses(cs) | A::DisjointClasses(cs) => {
            for c in cs {
                class(c, f);
            }
        }
        A::DisjointUnion(c, cs) => {
            f(Part::Class(c));
            for c in cs {
                class(c, f);
            }
        }
        A::SubObjectPropertyOf(sub, sup) => {
            match sub {
                SubObjectProperty::Expression(e) => f(Part::ObjectProperty(e)),
                SubObjectProperty::Chain(es) => {
                    for e in es {
                        f(Part::ObjectProperty(e));
                    }
                }
            }
            f(Part::ObjectProperty(sup));
        }
        A::EquivalentObjectProperties(ps) | A::DisjointObjectProperties(ps) => {
            for p in ps {
                f(Part::ObjectProperty(p));
            }
        }
        A::InverseObjectProperties(a, b) => {
            f(Part::ObjectProperty(a));
            f(Part::ObjectProperty(b));
        }
        A::ObjectPropertyDomain(p, c) | A::ObjectPropertyRange(p, c) => {
            f(Part::ObjectProperty(p));
            class(c, f);
        }
        A::FunctionalObjectProperty(p)
        | A::InverseFunctionalObjectProperty(p)
        | A::ReflexiveObjectProperty(p)
        | A::IrreflexiveObjectProperty(p)
        | A::SymmetricObjectProperty(p)
        | A::AsymmetricObjectProperty(p)
        | A::TransitiveObjectProperty(p) => f(Part::ObjectProperty(p)),
        A::SubDataPropertyOf(a, b) => {
            f(Part::DataProperty(a));
            f(Part::DataProperty(b));
        }
        A::EquivalentDataProperties(ps) | A::DisjointDataProperties(ps) => {
            for p in ps {
                f(Part::DataProperty(p));
            }
        }
        A::DataPropertyDomain(p, c) => {
            f(Part::DataProperty(p));
            class(c, f);
        }
        A::DataPropertyRange(p, r) => {
            f(Part::DataProperty(p));
            range(r, f);
        }
        A::FunctionalDataProperty(p) => f(Part::DataProperty(p)),
        A::DatatypeDefinition(d, r) => {
            f(Part::Datatype(d));
            range(r, f);
        }
        A::HasKey(c, ops, dps) => {
            class(c, f);
            for p in ops {
                f(Part::ObjectProperty(p));
            }
            for p in dps {
                f(Part::DataProperty(p));
            }
        }
        A::SameIndividual(is) | A::DifferentIndividuals(is) => {
            for i in is {
                f(Part::Individual(i));
            }
        }
        A::ClassAssertion(c, i) => {
            class(c, f);
            f(Part::Individual(i));
        }
        A::ObjectPropertyAssertion(p, a, b) | A::NegativeObjectPropertyAssertion(p, a, b) => {
            f(Part::ObjectProperty(p));
            f(Part::Individual(a));
            f(Part::Individual(b));
        }
        A::DataPropertyAssertion(p, a, l) | A::NegativeDataPropertyAssertion(p, a, l) => {
            f(Part::DataProperty(p));
            f(Part::Individual(a));
            f(Part::Literal(l));
        }
        A::AnnotationAssertion(p, _, _) => f(Part::AnnotationProperty(p)),
        A::SubAnnotationPropertyOf(a, b) => {
            f(Part::AnnotationProperty(a));
            f(Part::AnnotationProperty(b));
        }
        A::AnnotationPropertyDomain(p, _) | A::AnnotationPropertyRange(p, _) => {
            f(Part::AnnotationProperty(p));
        }
    }
}

/// `ce` and everything nested in it.
pub fn class<'a>(ce: &'a ClassExpression, f: &mut impl FnMut(Part<'a>)) {
    use ClassExpression as C;
    f(Part::Expression(ce));
    match ce {
        C::Class(c) => f(Part::Class(c)),
        C::IntersectionOf(cs) | C::UnionOf(cs) => {
            for c in cs {
                class(c, f);
            }
        }
        C::ComplementOf(c) => class(c, f),
        C::OneOf(is) => {
            for i in is {
                f(Part::Individual(i));
            }
        }
        C::SomeValuesFrom(p, c) | C::AllValuesFrom(p, c) => {
            f(Part::ObjectProperty(p));
            class(c, f);
        }
        C::HasValue(p, i) => {
            f(Part::ObjectProperty(p));
            f(Part::Individual(i));
        }
        C::HasSelf(p) => f(Part::ObjectProperty(p)),
        C::MinCardinality(_, p, c) | C::MaxCardinality(_, p, c) | C::ExactCardinality(_, p, c) => {
            f(Part::ObjectProperty(p));
            if let Some(c) = c {
                class(c, f);
            }
        }
        C::DataSomeValuesFrom(ps, r) | C::DataAllValuesFrom(ps, r) => {
            for p in ps {
                f(Part::DataProperty(p));
            }
            range(r, f);
        }
        C::DataHasValue(p, l) => {
            f(Part::DataProperty(p));
            f(Part::Literal(l));
        }
        C::DataMinCardinality(_, p, r)
        | C::DataMaxCardinality(_, p, r)
        | C::DataExactCardinality(_, p, r) => {
            f(Part::DataProperty(p));
            if let Some(r) = r {
                range(r, f);
            }
        }
    }
}

/// `r` and everything nested in it.
pub fn range<'a>(r: &'a DataRange, f: &mut impl FnMut(Part<'a>)) {
    f(Part::Range(r));
    match r {
        DataRange::Datatype(d) => f(Part::Datatype(d)),
        DataRange::IntersectionOf(rs) | DataRange::UnionOf(rs) => {
            for r in rs {
                range(r, f);
            }
        }
        DataRange::ComplementOf(r) => range(r, f),
        DataRange::OneOf(ls) => {
            for l in ls {
                f(Part::Literal(l));
            }
        }
        DataRange::Restriction(d, facets) => {
            f(Part::Datatype(d));
            for (_, l) in facets {
                f(Part::Literal(l));
            }
        }
    }
}

/// The datatype a literal has in OWL 2: a language-tagged string is an `rdf:PlainLiteral`.
pub fn literal_datatype(l: &Literal) -> &str {
    if l.language().is_some() && l.direction().is_none() {
        crate::vocab::RDF_PLAIN_LITERAL
    } else {
        l.datatype().as_str()
    }
}
