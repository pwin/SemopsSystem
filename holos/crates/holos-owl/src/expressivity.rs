//! The description logic an ontology's axioms use, named the usual way: `ALC`, `SHOIN(D)`,
//! `SROIQ(D)`, `EL++`.
//!
//! The letters are the conventional ones. `AL` has intersection, universal restrictions,
//! existentials to `owl:Thing` and atomic negation; `C` complex negation (with it, union and
//! full existentials come free); `U` union; `E` full existentials; `S` is `ALC` with
//! transitive properties; `H` property hierarchies; `R` complex property inclusions, with
//! reflexive, irreflexive, asymmetric and disjoint properties and self restrictions, and
//! takes `H` in; `O` nominals; `I` inverses; `F`, `N`, `Q` functional properties, number
//! restrictions and qualified number restrictions, each taking in the one before; `(D)`
//! datatypes. An ontology with only intersections and existentials is in the EL family:
//! `EL`, or `EL++` with nominals, chains, or the bottom class.

use crate::model::*;
use crate::vocab::*;
use crate::walk::{self, Part};

#[derive(Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per construct the name has a letter for, set once and read once"
)]
struct Flags {
    universal: bool,
    atomic_negation: bool,
    complement: bool,
    union: bool,
    existential: bool,
    transitive: bool,
    hierarchy: bool,
    complex_roles: bool,
    nominals: bool,
    inverse: bool,
    functional: bool,
    number: bool,
    qualified: bool,
    data: bool,
    bottom: bool,
}

/// The expressivity of `o`'s logical axioms.
#[must_use]
pub fn of(o: &Ontology) -> String {
    let mut f = Flags::default();
    for rec in &o.axioms {
        let axiom = &rec.axiom;
        if !axiom.is_logical() {
            continue;
        }
        match axiom {
            Axiom::DisjointClasses(_) => f.atomic_negation = true,
            Axiom::DisjointUnion(..) => {
                f.atomic_negation = true;
                f.union = true;
            }
            Axiom::SubObjectPropertyOf(..) | Axiom::EquivalentObjectProperties(_)
                if !matches!(
                    axiom,
                    Axiom::SubObjectPropertyOf(SubObjectProperty::Chain(_), _)
                ) =>
            {
                f.hierarchy = true;
            }
            Axiom::SubDataPropertyOf(..) | Axiom::EquivalentDataProperties(_) => {
                f.hierarchy = true;
                f.data = true;
            }
            Axiom::SubObjectPropertyOf(..)
            | Axiom::DisjointObjectProperties(_)
            | Axiom::ReflexiveObjectProperty(_)
            | Axiom::IrreflexiveObjectProperty(_)
            | Axiom::AsymmetricObjectProperty(_) => f.complex_roles = true,
            Axiom::InverseObjectProperties(..) | Axiom::SymmetricObjectProperty(_) => {
                f.inverse = true;
            }
            Axiom::FunctionalObjectProperty(_) => f.functional = true,
            Axiom::InverseFunctionalObjectProperty(_) => {
                f.functional = true;
                f.inverse = true;
            }
            Axiom::TransitiveObjectProperty(_) => f.transitive = true,
            Axiom::ObjectPropertyRange(..) => f.universal = true,
            Axiom::FunctionalDataProperty(_) => {
                f.functional = true;
                f.data = true;
            }
            Axiom::DisjointDataProperties(_) => {
                f.complex_roles = true;
                f.data = true;
            }
            _ => {}
        }
        walk::axiom(axiom, &mut |part| match part {
            Part::Expression(ce) => {
                use ClassExpression as C;
                match ce {
                    C::Class(c) if c.as_str() == OWL_NOTHING => f.bottom = true,
                    C::UnionOf(_) => f.union = true,
                    C::ComplementOf(inner) => {
                        if matches!(**inner, C::Class(_)) {
                            f.atomic_negation = true;
                        } else {
                            f.complement = true;
                        }
                    }
                    C::OneOf(_) | C::HasValue(..) => f.nominals = true,
                    C::SomeValuesFrom(_, filler) => {
                        if !filler.is_thing() {
                            f.existential = true;
                        }
                    }
                    C::AllValuesFrom(..) => f.universal = true,
                    C::HasSelf(_) => f.complex_roles = true,
                    C::MinCardinality(n, _, filler)
                    | C::MaxCardinality(n, _, filler)
                    | C::ExactCardinality(n, _, filler) => {
                        let qualified = filler.as_deref().is_some_and(|c| !c.is_thing());
                        if qualified {
                            f.qualified = true;
                        } else if *n <= 1 && matches!(ce, C::MaxCardinality(..)) {
                            f.functional = true;
                        } else {
                            f.number = true;
                        }
                    }
                    C::DataMinCardinality(..)
                    | C::DataMaxCardinality(..)
                    | C::DataExactCardinality(..)
                    | C::DataSomeValuesFrom(..)
                    | C::DataAllValuesFrom(..)
                    | C::DataHasValue(..) => f.data = true,
                    _ => {}
                }
            }
            Part::ObjectProperty(ObjectPropertyExpression::Inverse(_)) => f.inverse = true,
            Part::DataProperty(_) | Part::Range(_) | Part::Literal(_) => f.data = true,
            Part::ObjectProperty(p) if p.named().as_str() == OWL_TOP_OBJECT_PROPERTY => {
                f.complex_roles = true;
            }
            _ => {}
        });
    }
    name(&f)
}

fn name(f: &Flags) -> String {
    let d = if f.data { "(D)" } else { "" };
    let el = !(f.universal
        || f.atomic_negation
        || f.complement
        || f.union
        || f.inverse
        || f.functional
        || f.number
        || f.qualified);
    if el {
        // Role hierarchies and transitivity are in EL++ as chains.
        let plus = f.nominals || f.complex_roles || f.bottom || f.transitive || f.hierarchy;
        return format!("EL{}{d}", if plus { "++" } else { "" });
    }
    let c = f.complement || (f.union && f.existential);
    let mut s = String::new();
    if c {
        s.push_str(if f.transitive { "S" } else { "ALC" });
    } else {
        s.push_str("AL");
        if f.union {
            s.push('U');
        }
        if f.existential {
            s.push('E');
        }
        if f.transitive {
            s.push('+');
        }
    }
    if f.complex_roles {
        s.push('R');
    } else if f.hierarchy {
        s.push('H');
    }
    if f.nominals {
        s.push('O');
    }
    if f.inverse {
        s.push('I');
    }
    if f.qualified {
        s.push('Q');
    } else if f.number {
        s.push('N');
    } else if f.functional {
        s.push('F');
    }
    s.push_str(d);
    s
}
