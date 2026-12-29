//! OWL 2 EL classification: the class hierarchy, unsatisfiable classes, consistency, and the
//! types of individuals, by consequence-based saturation.
//!
//! The method is ELK's (Kazakov, Krötzsch and Simančík, "The Incredible ELK", Journal of
//! Automated Reasoning 53, 2014), itself the completion rules of EL++ (Baader, Brandt and
//! Lutz, "Pushing the EL Envelope", IJCAI 2005):
//!
//! 1. **Normalise.** Every axiom becomes axioms of six shapes over class names and fresh
//!    names standing for subexpressions: `A ⊑ B`, `A₁ ⊓ A₂ ⊑ B`, `A ⊑ ∃r.B`, `∃r.A ⊑ B`,
//!    `r ⊑ s` and `r₁ ∘ r₂ ⊑ s`. A chain of more than two properties is split, and a
//!    transitive property is the chain `r ∘ r ⊑ r`.
//! 2. **Saturate.** Each class that needs one gets a context: the set of its subsumers, and
//!    its links (`A ⊑ ∃r.B` derived), closed under the completion rules. A context is created
//!    for each named class and individual, and for each filler a derived existential reaches.
//! 3. **Read off.** A class's named subsumers are its superclasses; two classes subsuming
//!    each other are equivalent; a class with `owl:Nothing` among its subsumers is
//!    unsatisfiable; the direct superclasses are what remains once the indirect ones are
//!    taken out.
//!
//! # Ranges
//!
//! The completion rules have no rule for ranges, and adding a range to a shared filler's
//! context would put it on every class that reaches that filler. So `A ⊑ ∃r.B`, where `r` or
//! a superproperty has the range `D`, links `A` to a fresh filler that is `B ⊓ D`. Links a
//! chain derives carry no range of their own: OWL 2 EL's restriction on ranges and chains
//! (Profiles, section 2.2.6) is exactly what makes that complete, and an ontology that breaks
//! it is reported as possibly incomplete.
//!
//! # Individuals
//!
//! An individual is read as a nominal, a class with one member: `ClassAssertion(C a)` is
//! `{a} ⊑ C`, and `ObjectPropertyAssertion(r a b)` is `{a} ⊑ ∃r.{b}`, with `r`'s ranges on
//! `{b}` itself. An individual whose context reaches `owl:Nothing` makes the ontology
//! inconsistent, and the named classes in a consistent individual's context are its types.
//!
//! # What is left out
//!
//! The answers are sound for any ontology: everything reported follows from the axioms.
//! They are complete, every subsumption found, when the ontology is in OWL 2 EL and uses none
//! of the following, which are read in a weaker form; [`Classification::incomplete`] says
//! which of them an ontology uses:
//!
//! - axioms outside OWL 2 EL (unions on the right, universal restrictions, cardinalities,
//!   inverse properties, negation, functional properties): left out, as ELK leaves them out.
//!   A union on the left and a `DisjointUnion`'s subclass and disjointness parts are read,
//!   since they are EL axioms in another form;
//! - nominals in class axioms (`ObjectOneOf`, `ObjectHasValue`): read as classes, without the
//!   rule that a nominal has one member;
//! - `ObjectHasSelf` on the left, and data restrictions on the left other than "has some
//!   value for this property": read as classes;
//! - a chain whose superproperty has a range its last property lacks;
//! - data ranges, functional data properties and datatype definitions: not reasoned about.
//!   They bear on a class only through a class expression that constrains a data property's
//!   value (a data range other than `rdfs:Literal`, or `DataHasValue`), or one that asks for
//!   a value of a property whose range may be empty, and the reason is given only then. A
//!   data range in a class expression that may itself be empty is a reason of its own;
//! - keys, different individuals and negative property assertions: not reasoned about.
//!
//! Some reasons bear only on what is said about individuals, whether the ontology is
//! consistent and their types, and not on the classes: the last of these, and data property
//! assertions where data ranges or functional data properties apply.
//! [`Classification::incomplete_for_individuals`] names them, and
//! [`Classification::classes_complete`] says whether the classes' answers are complete. A
//! class's satisfiability does not depend on the individuals of a consistent ontology without
//! nominals in its class axioms, and those have a reason of their own.

// Class, individual and property ids are `u32`, half the memory of `usize` in the indexes;
// four billion of any of them would exhaust memory long before the ids ran out.
#![allow(clippy::cast_possible_truncation)]
// `names`/`named`, `preds`/`succs`, `t0`/`t1`/`t2`: the names the completion rules use.
#![allow(clippy::similar_names)]

use crate::model::*;
use crate::vocab::*;
use oxrdf::NamedNode;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;

/// The result of classifying an ontology.
#[derive(Clone, Debug, Default)]
pub struct Classification {
    /// Whether the ontology has a model. When it does not, nothing below is computed.
    pub consistent: bool,
    /// Each satisfiable named class, with its direct named superclasses, `owl:Thing` left
    /// out. Sorted by IRI.
    pub superclasses: Vec<(NamedNode, Vec<NamedNode>)>,
    /// The sets of two or more named classes that are equivalent. A class equivalent to
    /// `owl:Thing` is in a set with it.
    pub equivalents: Vec<Vec<NamedNode>>,
    /// The named classes no individual can belong to: equivalent to `owl:Nothing`.
    pub unsatisfiable: Vec<NamedNode>,
    /// Each named individual, with its direct named types.
    pub types: Vec<(NamedNode, Vec<NamedNode>)>,
    /// Why the answers may be incomplete, if they may. Empty means complete.
    pub incomplete: Vec<String>,
    /// The reasons in `incomplete` that bear only on what is said about individuals: whether
    /// the ontology is consistent, and their types. Without nominals in class axioms, which
    /// have a reason of their own, whether a class can have instances does not depend on the
    /// individuals of a consistent ontology, so these leave the classes' answers complete.
    pub incomplete_for_individuals: Vec<String>,
    /// The axioms left out because they are outside OWL 2 EL, as indexes into
    /// [`Ontology::axioms`].
    pub ignored: Vec<usize>,
    /// How much work the saturation did.
    pub stats: Stats,
}

/// How much work a classification did.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// Contexts saturated.
    pub contexts: usize,
    /// Subsumers derived, over every context.
    pub subsumers: usize,
    /// Links derived.
    pub links: usize,
    /// Normalised axioms.
    pub axioms: usize,
}

impl Classification {
    /// Whether every subsumption that follows was found.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.incomplete.is_empty()
    }

    /// Whether every subsumption between named classes, and every unsatisfiable class, was
    /// found: the answers about the classes are complete, whatever is said about individuals.
    #[must_use]
    pub fn classes_complete(&self) -> bool {
        self.incomplete
            .iter()
            .all(|reason| self.incomplete_for_individuals.contains(reason))
    }
}

/// Classify `o`.
#[must_use]
pub fn classify(o: &Ontology) -> Classification {
    let mut n = Normaliser::new();
    n.ontology(o);
    let mut tbox = n.finish();
    let mut out = Classification {
        ignored: std::mem::take(&mut tbox.ignored),
        ..Classification::default()
    };
    if !out.ignored.is_empty() {
        out.incomplete.push(format!(
            "{} axiom{} outside OWL 2 EL {} left out",
            out.ignored.len(),
            if out.ignored.len() == 1 { "" } else { "s" },
            if out.ignored.len() == 1 {
                "was"
            } else {
                "were"
            }
        ));
    }
    out.incomplete_for_individuals = std::mem::take(&mut tbox.weakened_individuals);
    out.incomplete.append(&mut tbox.weakened);
    if !crate::profile::check(o)
        .el
        .violations
        .iter()
        .all(|v| v.rule != "range-chain")
    {
        out.incomplete.push(
            "a chain's superproperty has a range its last property lacks (OWL 2 EL's \
             restriction on ranges and chains)"
                .into(),
        );
    }
    let mut s = Saturation::new(&tbox);
    s.init(TOP);
    for c in 0..tbox.kinds.len() {
        if matches!(tbox.kinds[c], Kind::Class(_) | Kind::Nominal(_)) {
            s.init(c as u32);
        }
    }
    s.run();
    out.stats = Stats {
        contexts: s.contexts.iter().filter(|c| c.is_some()).count(),
        subsumers: s.contexts.iter().flatten().map(|c| c.list.len()).sum(),
        links: s.links.len(),
        axioms: tbox.size,
    };
    // Inconsistent: owl:Thing is empty, or an individual cannot exist.
    let inconsistent = s.has(TOP, BOTTOM)
        || tbox
            .kinds
            .iter()
            .enumerate()
            .any(|(c, k)| matches!(k, Kind::Nominal(_)) && s.has(c as u32, BOTTOM));
    out.consistent = !inconsistent;
    if inconsistent {
        return out;
    }
    read_off(&tbox, &s, &mut out);
    out
}

/// The taxonomy, from the saturated contexts.
#[allow(
    clippy::too_many_lines,
    reason = "superclasses, equivalences, then types, in order"
)]
fn read_off(tbox: &TBox, s: &Saturation, out: &mut Classification) {
    let named: Vec<(u32, &NamedNode)> = tbox
        .kinds
        .iter()
        .enumerate()
        .filter_map(|(c, k)| match k {
            Kind::Class(n) => Some((c as u32, n)),
            _ => None,
        })
        .collect();
    let is_named = |c: u32| matches!(tbox.kinds[c as usize], Kind::Class(_));
    let top_equivalent: FxHashSet<u32> = s
        .subsumers(TOP)
        .iter()
        .copied()
        .filter(|&c| is_named(c))
        .collect();
    // Strict named subsumers of each satisfiable class, and the equivalence classes.
    let mut strict: FxHashMap<u32, FxHashSet<u32>> = FxHashMap::default();
    let mut equivalent: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
    for &(c, iri) in &named {
        if s.has(c, BOTTOM) {
            out.unsatisfiable.push(iri.clone());
            continue;
        }
        let mut set = FxHashSet::default();
        for &d in s.subsumers(c) {
            if d == c || !is_named(d) || top_equivalent.contains(&d) {
                continue;
            }
            if s.has(d, c) {
                equivalent.entry(c).or_default().push(d);
            } else {
                set.insert(d);
            }
        }
        strict.insert(c, set);
    }
    let name = |c: u32| match &tbox.kinds[c as usize] {
        Kind::Class(n) => n.clone(),
        _ => unreachable!("named"),
    };
    // Direct: a strict subsumer no other strict subsumer lies below.
    let direct = |set: &FxHashSet<u32>| -> Vec<NamedNode> {
        let mut keep: FxHashSet<u32> = set.clone();
        for &d in set {
            if let Some(above) = strict.get(&d) {
                for e in above {
                    if *e != d {
                        keep.remove(e);
                    }
                }
            }
        }
        let mut v: Vec<NamedNode> = keep.into_iter().map(name).collect();
        v.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        v
    };
    for &(c, iri) in &named {
        let Some(set) = strict.get(&c) else { continue };
        if top_equivalent.contains(&c) {
            continue;
        }
        out.superclasses.push((iri.clone(), direct(set)));
    }
    out.superclasses
        .sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    // Equivalence sets, once each.
    let mut seen = FxHashSet::default();
    for (&c, others) in &equivalent {
        if seen.contains(&c) {
            continue;
        }
        let mut set: Vec<u32> = vec![c];
        set.extend(others.iter().copied());
        set.sort_unstable();
        set.dedup();
        for &m in &set {
            seen.insert(m);
        }
        let mut names: Vec<NamedNode> = set.into_iter().map(name).collect();
        names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        out.equivalents.push(names);
    }
    if !top_equivalent.is_empty() {
        let mut names: Vec<NamedNode> = top_equivalent.iter().map(|&c| name(c)).collect();
        names.push(NamedNode::new_unchecked(OWL_THING));
        names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        names.dedup();
        out.equivalents.push(names);
    }
    out.equivalents.sort();
    out.unsatisfiable.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    // The types of named individuals.
    for (c, k) in tbox.kinds.iter().enumerate() {
        let Kind::Nominal(Individual::Named(iri)) = k else {
            continue;
        };
        let set: FxHashSet<u32> = s
            .subsumers(c as u32)
            .iter()
            .copied()
            .filter(|&d| is_named(d) && !top_equivalent.contains(&d))
            .collect();
        out.types.push((iri.clone(), direct(&set)));
    }
    out.types.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
}

// --- The normalised ontology

const TOP: u32 = 0;
const BOTTOM: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Thing,
    Nothing,
    Class(NamedNode),
    Nominal(Individual),
    /// A name for a subexpression, or a filler with ranges.
    Fresh,
}

/// The normalised axioms, indexed for the completion rules.
#[derive(Default)]
struct TBox {
    kinds: Vec<Kind>,
    /// `A ⊑ B`, by `A`.
    told: Vec<Vec<u32>>,
    /// `A₁ ⊓ A₂ ⊑ B`, by each of `A₁` and `A₂`: the other conjunct and `B`.
    conj: Vec<Vec<(u32, u32)>>,
    /// `A ⊑ ∃r.B`, by `A`.
    exists: Vec<Vec<(u32, u32)>>,
    /// `∃r.A ⊑ B`, by `A`: `r` and `B`.
    exists_left: Vec<Vec<(u32, u32)>>,
    /// Each property and its superproperties, itself included.
    supers: Vec<Vec<u32>>,
    supers_set: Vec<FxHashSet<u32>>,
    /// `t₁ ∘ t₂ ⊑ s`, by `t₁` (`t₂`, `s`) and by `t₂` (`t₁`, `s`).
    chain_first: Vec<Vec<(u32, u32)>>,
    chain_second: Vec<Vec<(u32, u32)>>,
    reflexive: Vec<u32>,
    /// The classes a property's ranges add, its superproperties' included.
    ranges: Vec<Vec<u32>>,
    /// `∃r.Self`, read on the right: the classes that link to themselves through `r`.
    self_links: Vec<Vec<u32>>,
    ignored: Vec<usize>,
    /// Every reason the answers may be incomplete, sorted.
    weakened: Vec<String>,
    /// Those of them that bear only on individuals, sorted.
    weakened_individuals: Vec<String>,
    size: usize,
}

/// Turns axioms into the normal forms, interning class names, individuals, properties and
/// fresh names.
struct Normaliser {
    kinds: Vec<Kind>,
    concept_ids: FxHashMap<Kind, u32>,
    role_ids: FxHashMap<NamedNode, u32>,
    roles: usize,
    told: Vec<(u32, u32)>,
    conj: Vec<(u32, u32, u32)>,
    exists: Vec<(u32, u32, u32)>,
    exists_left: Vec<(u32, u32, u32)>,
    sub_roles: Vec<(u32, u32)>,
    chains: Vec<(u32, u32, u32)>,
    reflexive: Vec<u32>,
    ranges: Vec<(u32, u32)>,
    domains: Vec<(u32, u32)>,
    self_right: Vec<(u32, u32)>,
    /// `ObjectPropertyAssertion(r a b)`: a link between the individuals themselves.
    assertions: Vec<(u32, u32, u32)>,
    /// Fresh names for expressions already normalised, on the left and on the right.
    left_memo: FxHashMap<ClassExpression, u32>,
    right_memo: FxHashMap<ClassExpression, u32>,
    /// Data restrictions, read as classes: `(property, range)` to the class.
    data_atoms: FxHashMap<(NamedNode, Option<DataRange>), u32>,
    data_props: Vec<(NamedNode, NamedNode)>,
    data_domains: Vec<(NamedNode, u32)>,
    ignored: Vec<usize>,
    weakened: FxHashSet<&'static str>,
    /// Reasons that bear only on individuals (see [`Classification::incomplete_for_individuals`]).
    weakened_individuals: FxHashSet<&'static str>,
    /// Whether data ranges, functional data properties and datatype definitions, which are not
    /// reasoned about, can matter (see [`Normaliser::finish`]).
    data: DataUse,
}

/// What an ontology does with data values, as far as the classifier's completeness depends on
/// it. A data range, a functional data property or a datatype definition bears on a class
/// only through a class expression that restricts a data property's value, or that asks for a
/// value of a property whose range may be empty; and on individuals only through their data
/// property assertions.
#[derive(Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "five independent facts, each set where the axiom that shows it is read"
)]
struct DataUse {
    /// A `DataPropertyRange`, `FunctionalDataProperty` or `DatatypeDefinition`.
    value_axioms: bool,
    /// A data property range that may be empty: not a datatype of the OWL 2 datatype map.
    range_may_be_empty: bool,
    /// A data restriction in a class expression, of any kind.
    restricted: bool,
    /// A data restriction in a class expression that constrains the value: a data range other
    /// than `rdfs:Literal`, or `DataHasValue`.
    value_restricted: bool,
    /// A `DataPropertyAssertion`.
    asserted: bool,
}

/// Whether `r` certainly has a value in it: a datatype of the OWL 2 datatype map, or an
/// enumeration of some literals. Any other data range (an intersection, a complement, a
/// facet restriction, a datatype outside the map or defined in the ontology) may be empty.
fn non_empty(r: &DataRange) -> bool {
    match r {
        DataRange::Datatype(d) => d.as_str() == RDFS_LITERAL || in_datatype_map(d.as_str()),
        DataRange::OneOf(values) => !values.is_empty(),
        _ => false,
    }
}

/// An expression that cannot be read in the position it is in.
struct Unsupported;

type Norm<T> = Result<T, Unsupported>;

impl Normaliser {
    fn new() -> Self {
        let mut n = Self {
            kinds: Vec::new(),
            concept_ids: FxHashMap::default(),
            role_ids: FxHashMap::default(),
            roles: 0,
            told: Vec::new(),
            conj: Vec::new(),
            exists: Vec::new(),
            exists_left: Vec::new(),
            sub_roles: Vec::new(),
            chains: Vec::new(),
            reflexive: Vec::new(),
            ranges: Vec::new(),
            domains: Vec::new(),
            self_right: Vec::new(),
            assertions: Vec::new(),
            left_memo: FxHashMap::default(),
            right_memo: FxHashMap::default(),
            data_atoms: FxHashMap::default(),
            data_props: Vec::new(),
            data_domains: Vec::new(),
            ignored: Vec::new(),
            weakened: FxHashSet::default(),
            weakened_individuals: FxHashSet::default(),
            data: DataUse::default(),
        };
        n.concept(Kind::Thing);
        n.concept(Kind::Nothing);
        n
    }

    fn concept(&mut self, kind: Kind) -> u32 {
        if let Some(&id) = self.concept_ids.get(&kind) {
            return id;
        }
        let id = self.kinds.len() as u32;
        self.kinds.push(kind.clone());
        self.concept_ids.insert(kind, id);
        id
    }

    fn fresh(&mut self) -> u32 {
        let id = self.kinds.len() as u32;
        self.kinds.push(Kind::Fresh);
        id
    }

    fn class(&mut self, iri: &NamedNode) -> u32 {
        match iri.as_str() {
            OWL_THING => TOP,
            OWL_NOTHING => BOTTOM,
            _ => self.concept(Kind::Class(iri.clone())),
        }
    }

    fn nominal(&mut self, i: &Individual) -> u32 {
        self.concept(Kind::Nominal(i.clone()))
    }

    fn role(&mut self, p: &ObjectPropertyExpression) -> Norm<u32> {
        match p {
            ObjectPropertyExpression::Property(iri) => Ok(self.role_named(iri)),
            ObjectPropertyExpression::Inverse(_) => Err(Unsupported),
        }
    }

    fn role_named(&mut self, iri: &NamedNode) -> u32 {
        if let Some(&id) = self.role_ids.get(iri) {
            return id;
        }
        let id = self.roles as u32;
        self.roles += 1;
        self.role_ids.insert(iri.clone(), id);
        id
    }

    fn fresh_role(&mut self) -> u32 {
        let id = self.roles as u32;
        self.roles += 1;
        id
    }

    fn data_atom(&mut self, property: &NamedNode, range: Option<&DataRange>) -> u32 {
        let key = (property.clone(), range.cloned());
        if let Some(&id) = self.data_atoms.get(&key) {
            return id;
        }
        let id = self.fresh();
        self.data_atoms.insert(key, id);
        id
    }

    /// A class that `ce` is a subclass of: `ce ⊑ X`, for `ce` on the left of an axiom.
    fn left(&mut self, ce: &ClassExpression) -> Norm<u32> {
        use ClassExpression as C;
        if let C::Class(iri) = ce {
            return Ok(self.class(iri));
        }
        if let Some(&id) = self.left_memo.get(ce) {
            return Ok(id);
        }
        let id = match ce {
            C::Class(_) => unreachable!("handled above"),
            C::IntersectionOf(cs) => {
                // A₁ ⊓ A₂ ⊓ … ⊑ X, as binary conjunctions.
                let mut acc = self.left(&cs[0])?;
                for c in &cs[1..] {
                    let next = self.left(c)?;
                    let x = self.fresh();
                    self.conj.push((acc, next, x));
                    acc = x;
                }
                acc
            }
            C::SomeValuesFrom(p, filler) => {
                let r = self.role(p)?;
                let a = self.left(filler)?;
                let x = self.fresh();
                self.exists_left.push((r, a, x));
                x
            }
            C::HasValue(p, i) => {
                self.weakened
                    .insert("nominals in class axioms are read as classes");
                let r = self.role(p)?;
                let a = self.nominal(i);
                let x = self.fresh();
                self.exists_left.push((r, a, x));
                x
            }
            C::OneOf(is) if is.len() == 1 => {
                self.weakened
                    .insert("nominals in class axioms are read as classes");
                self.nominal(&is[0])
            }
            C::HasSelf(_) => {
                self.weakened
                    .insert("ObjectHasSelf on the left of an axiom is read as a class");
                self.fresh()
            }
            C::DataSomeValuesFrom(ps, r) if ps.len() == 1 => {
                if !is_literal(r) {
                    self.weakened.insert(
                        "data restrictions on the left of an axiom, other than having some \
                         value, are read as classes",
                    );
                }
                self.data_atom(&ps[0], Some(r))
            }
            C::DataHasValue(p, _) => {
                self.weakened.insert(
                    "data restrictions on the left of an axiom, other than having some value, \
                     are read as classes",
                );
                let x = self.fresh();
                // A value is some value.
                let some = self.data_atom(p, None);
                self.told.push((x, some));
                x
            }
            _ => return Err(Unsupported),
        };
        self.left_memo.insert(ce.clone(), id);
        Ok(id)
    }

    /// A class that is a subclass of `ce`: `X ⊑ ce`, for `ce` on the right of an axiom.
    fn right(&mut self, ce: &ClassExpression) -> Norm<u32> {
        use ClassExpression as C;
        if let C::Class(iri) = ce {
            return Ok(self.class(iri));
        }
        if let Some(&id) = self.right_memo.get(ce) {
            return Ok(id);
        }
        let id = match ce {
            C::Class(_) => unreachable!("handled above"),
            C::IntersectionOf(cs) => {
                let x = self.fresh();
                for c in cs {
                    let y = self.right(c)?;
                    self.told.push((x, y));
                }
                x
            }
            C::SomeValuesFrom(p, filler) => {
                let r = self.role(p)?;
                let b = self.right(filler)?;
                let x = self.fresh();
                self.exists.push((x, r, b));
                x
            }
            C::HasValue(p, i) => {
                let r = self.role(p)?;
                let b = self.nominal(i);
                let x = self.fresh();
                self.exists.push((x, r, b));
                x
            }
            C::OneOf(is) if is.len() == 1 => {
                self.weakened
                    .insert("nominals in class axioms are read as classes");
                self.nominal(&is[0])
            }
            C::HasSelf(p) => {
                let r = self.role(p)?;
                let x = self.fresh();
                self.self_right.push((x, r));
                x
            }
            C::DataSomeValuesFrom(ps, r) if ps.len() == 1 => {
                self.data.restricted = true;
                if !is_literal(r) {
                    self.data.value_restricted = true;
                }
                // `∃p.D` with `D` empty is itself unsatisfiable, which a class standing for the
                // restriction does not show.
                if !non_empty(r) {
                    self.weakened
                        .insert("data ranges that may be empty are not reasoned about");
                }
                let x = self.data_atom(&ps[0], Some(r));
                let some = self.data_atom(&ps[0], None);
                self.told.push((x, some));
                x
            }
            C::DataHasValue(p, _) => {
                self.data.restricted = true;
                self.data.value_restricted = true;
                let x = self.fresh();
                let some = self.data_atom(p, None);
                self.told.push((x, some));
                x
            }
            _ => return Err(Unsupported),
        };
        self.right_memo.insert(ce.clone(), id);
        Ok(id)
    }

    /// `l ⊑ r`. A union on the left is one axiom for each disjunct, and an intersection on
    /// the right one for each conjunct, so that the parts that are EL are read when another
    /// part is not.
    fn sub(&mut self, l: &ClassExpression, r: &ClassExpression) -> Norm<()> {
        let mut result = Ok(());
        if let ClassExpression::UnionOf(ds) = l {
            for d in ds {
                if self.sub(d, r).is_err() {
                    result = Err(Unsupported);
                }
            }
            return result;
        }
        if let ClassExpression::IntersectionOf(cs) = r {
            for c in cs {
                if self.sub(l, c).is_err() {
                    result = Err(Unsupported);
                }
            }
            return result;
        }
        let x = self.left(l)?;
        let y = self.right(r)?;
        self.told.push((x, y));
        Ok(())
    }

    fn disjoint(&mut self, a: &ClassExpression, b: &ClassExpression) -> Norm<()> {
        let x = self.left(a)?;
        let y = self.left(b)?;
        self.conj.push((x, y, BOTTOM));
        Ok(())
    }

    #[allow(clippy::too_many_lines, reason = "one arm per kind of axiom")]
    fn axiom(&mut self, axiom: &Axiom) -> Norm<()> {
        use Axiom as A;
        match axiom {
            A::SubClassOf(l, r) => self.sub(l, r),
            A::EquivalentClasses(cs) => {
                // Each direction on its own: `A ≡ B ⊔ C` still gives `B ⊑ A` and `C ⊑ A`.
                let mut result = Ok(());
                for (i, a) in cs.iter().enumerate() {
                    for (j, b) in cs.iter().enumerate() {
                        if i != j && self.sub(a, b).is_err() {
                            result = Err(Unsupported);
                        }
                    }
                }
                result
            }
            A::DisjointClasses(cs) => {
                let mut result = Ok(());
                for (i, a) in cs.iter().enumerate() {
                    for b in &cs[i + 1..] {
                        if self.disjoint(a, b).is_err() {
                            result = Err(Unsupported);
                        }
                    }
                }
                result
            }
            A::DisjointUnion(c, cs) => {
                // The subclass and disjointness halves are EL; the union is not.
                self.weakened
                    .insert("a DisjointUnion is read without its union");
                let whole = ClassExpression::Class(c.clone());
                for (i, a) in cs.iter().enumerate() {
                    self.sub(a, &whole)?;
                    for b in &cs[i + 1..] {
                        self.disjoint(a, b)?;
                    }
                }
                Ok(())
            }
            A::SubObjectPropertyOf(SubObjectProperty::Expression(a), b) => {
                let (a, b) = (self.role(a)?, self.role(b)?);
                self.sub_roles.push((a, b));
                Ok(())
            }
            A::SubObjectPropertyOf(SubObjectProperty::Chain(chain), sup) => {
                let mut rs = Vec::with_capacity(chain.len());
                for p in chain {
                    rs.push(self.role(p)?);
                }
                let s = self.role(sup)?;
                // r₁ ∘ r₂ ∘ … ∘ rₙ ⊑ s, as binary chains through fresh properties.
                let mut acc = rs[0];
                for (k, &r) in rs.iter().enumerate().skip(1) {
                    let target = if k == rs.len() - 1 {
                        s
                    } else {
                        self.fresh_role()
                    };
                    self.chains.push((acc, r, target));
                    acc = target;
                }
                Ok(())
            }
            A::EquivalentObjectProperties(ps) => {
                let mut rs = Vec::new();
                for p in ps {
                    rs.push(self.role(p)?);
                }
                for &a in &rs {
                    for &b in &rs {
                        if a != b {
                            self.sub_roles.push((a, b));
                        }
                    }
                }
                Ok(())
            }
            A::TransitiveObjectProperty(p) => {
                let r = self.role(p)?;
                self.chains.push((r, r, r));
                Ok(())
            }
            A::ReflexiveObjectProperty(p) => {
                let r = self.role(p)?;
                self.reflexive.push(r);
                Ok(())
            }
            A::ObjectPropertyDomain(p, c) => {
                let r = self.role(p)?;
                let d = self.right(c)?;
                self.domains.push((r, d));
                Ok(())
            }
            A::ObjectPropertyRange(p, c) => {
                let r = self.role(p)?;
                let d = self.right(c)?;
                self.ranges.push((r, d));
                Ok(())
            }
            A::SubDataPropertyOf(a, b) => {
                self.data_props.push((a.clone(), b.clone()));
                Ok(())
            }
            A::EquivalentDataProperties(ps) => {
                for a in ps {
                    for b in ps {
                        if a != b {
                            self.data_props.push((a.clone(), b.clone()));
                        }
                    }
                }
                Ok(())
            }
            A::DataPropertyDomain(p, c) => {
                let d = self.right(c)?;
                self.data_domains.push((p.clone(), d));
                Ok(())
            }
            A::ClassAssertion(c, i) => {
                let a = self.nominal(i);
                let y = self.right(c)?;
                self.told.push((a, y));
                Ok(())
            }
            A::ObjectPropertyAssertion(p, a, b) => {
                let r = self.role(p)?;
                let (a, b) = (self.nominal(a), self.nominal(b));
                // An assertion links the two individuals themselves, ranges included.
                self.assertions.push((a, r, b));
                Ok(())
            }
            A::DataPropertyAssertion(p, a, _) => {
                self.data.asserted = true;
                let a = self.nominal(a);
                let some = self.data_atom(p, None);
                self.told.push((a, some));
                Ok(())
            }
            A::SameIndividual(is) => {
                let ids: Vec<u32> = is.iter().map(|i| self.nominal(i)).collect();
                for &a in &ids {
                    for &b in &ids {
                        if a != b {
                            self.told.push((a, b));
                        }
                    }
                }
                Ok(())
            }
            // A declared class is classified even when no axiom uses it.
            A::Declaration(EntityKind::Class, iri) => {
                self.class(iri);
                Ok(())
            }
            // Nothing to reason about.
            A::Declaration(..)
            | A::AnnotationAssertion(..)
            | A::SubAnnotationPropertyOf(..)
            | A::AnnotationPropertyDomain(..)
            | A::AnnotationPropertyRange(..) => Ok(()),
            // OWL 2 EL, but about data values: read no further. Whether that matters is decided
            // once every axiom is read, in `finish`.
            A::DataPropertyRange(_, r) => {
                self.data.value_axioms = true;
                if !non_empty(r) {
                    self.data.range_may_be_empty = true;
                }
                Ok(())
            }
            A::DatatypeDefinition(..) | A::FunctionalDataProperty(_) => {
                self.data.value_axioms = true;
                Ok(())
            }
            // OWL 2 EL, but only ever an inconsistency, an equality between individuals or a
            // type an individual gains from one: read no further. None of them bears on a
            // class.
            A::HasKey(..)
            | A::DifferentIndividuals(_)
            | A::NegativeObjectPropertyAssertion(..)
            | A::NegativeDataPropertyAssertion(..) => {
                self.weakened_individuals.insert(
                    "keys, different individuals and negative property assertions are not \
                     reasoned about",
                );
                Ok(())
            }
            _ => Err(Unsupported),
        }
    }
}

impl Normaliser {
    fn ontology(&mut self, o: &Ontology) {
        for (ix, rec) in o.axioms.iter().enumerate() {
            if self.axiom(&rec.axiom).is_err() {
                self.ignored.push(ix);
            }
        }
    }

    /// The indexes the completion rules read.
    #[allow(
        clippy::too_many_lines,
        reason = "properties, ranges, data atoms, then the indexes, each once"
    )]
    fn finish(mut self) -> TBox {
        let roles = self.roles;
        // Each property's superproperties, itself included.
        let mut up: Vec<Vec<u32>> = vec![Vec::new(); roles];
        for &(a, b) in &self.sub_roles {
            up[a as usize].push(b);
        }
        let mut supers: Vec<Vec<u32>> = Vec::with_capacity(roles);
        for r in 0..roles {
            let mut seen = FxHashSet::default();
            let mut stack = vec![r as u32];
            while let Some(x) = stack.pop() {
                if seen.insert(x) {
                    stack.extend(up[x as usize].iter().copied());
                }
            }
            let mut v: Vec<u32> = seen.into_iter().collect();
            v.sort_unstable();
            supers.push(v);
        }
        // A property's ranges, its superproperties' included.
        let mut direct_ranges: Vec<Vec<u32>> = vec![Vec::new(); roles];
        for &(r, d) in &self.ranges {
            direct_ranges[r as usize].push(d);
        }
        let ranges: Vec<Vec<u32>> = (0..roles)
            .map(|r| {
                let mut v: Vec<u32> = supers[r]
                    .iter()
                    .flat_map(|&s| direct_ranges[s as usize].iter().copied())
                    .collect();
                v.sort_unstable();
                v.dedup();
                v
            })
            .collect();
        // A reflexive property relates everything to itself, so its ranges hold of
        // everything.
        for &r in &self.reflexive.clone() {
            for &d in &ranges[r as usize] {
                self.told.push((TOP, d));
            }
        }
        // A domain is `∃r.⊤ ⊑ D`.
        for &(r, d) in &self.domains.clone() {
            self.exists_left.push((r, TOP, d));
        }
        // An existential whose property has ranges reaches a filler that is the class and
        // the ranges.
        let mut ranged: FxHashMap<(u32, u32), u32> = FxHashMap::default();
        let exists = std::mem::take(&mut self.exists);
        let mut wrapped = Vec::with_capacity(exists.len());
        for (a, r, b) in exists {
            let rs = &ranges[r as usize];
            if rs.is_empty() {
                wrapped.push((a, r, b));
                continue;
            }
            let x = if let Some(&x) = ranged.get(&(r, b)) {
                x
            } else {
                let x = self.fresh();
                self.told.push((x, b));
                for &d in rs {
                    self.told.push((x, d));
                }
                ranged.insert((r, b), x);
                x
            };
            wrapped.push((a, r, x));
        }
        // An assertion links the individuals themselves; the ranges are the target's.
        for (a, r, b) in std::mem::take(&mut self.assertions) {
            wrapped.push((a, r, b));
            for &d in &ranges[r as usize] {
                self.told.push((b, d));
            }
        }
        // Data restrictions, read as classes: having a value of a subproperty is having one
        // of the property, and a domain applies to whatever has a value.
        let mut data_up: FxHashMap<NamedNode, Vec<NamedNode>> = FxHashMap::default();
        for (a, b) in std::mem::take(&mut self.data_props) {
            data_up.entry(a).or_default().push(b);
        }
        let atoms: Vec<(NamedNode, Option<DataRange>, u32)> = self
            .data_atoms
            .iter()
            .map(|((p, r), &id)| (p.clone(), r.clone(), id))
            .collect();
        for (p, range, id) in atoms {
            if range.is_some() {
                let some = self.data_atom(&p, None);
                self.told.push((id, some));
            }
        }
        let some_atoms: Vec<NamedNode> = self
            .data_atoms
            .keys()
            .filter(|(_, r)| r.is_none())
            .map(|(p, _)| p.clone())
            .collect();
        for p in some_atoms {
            let mut seen = FxHashSet::default();
            let mut stack = vec![p.clone()];
            while let Some(q) = stack.pop() {
                if !seen.insert(q.clone()) {
                    continue;
                }
                if q != p {
                    let (from, to) = (self.data_atom(&p, None), self.data_atom(&q, None));
                    self.told.push((from, to));
                }
                if let Some(next) = data_up.get(&q) {
                    stack.extend(next.iter().cloned());
                }
            }
        }
        for (p, d) in std::mem::take(&mut self.data_domains) {
            let some = self.data_atom(&p, None);
            self.told.push((some, d));
        }

        let n = self.kinds.len();
        let mut t = TBox {
            kinds: std::mem::take(&mut self.kinds),
            told: vec![Vec::new(); n],
            conj: vec![Vec::new(); n],
            exists: vec![Vec::new(); n],
            exists_left: vec![Vec::new(); n],
            supers_set: supers.iter().map(|v| v.iter().copied().collect()).collect(),
            supers,
            chain_first: vec![Vec::new(); roles],
            chain_second: vec![Vec::new(); roles],
            reflexive: std::mem::take(&mut self.reflexive),
            ranges,
            self_links: vec![Vec::new(); n],
            ignored: std::mem::take(&mut self.ignored),
            weakened: Vec::new(),
            weakened_individuals: Vec::new(),
            size: 0,
        };
        // Data ranges, functional data properties and datatype definitions are not reasoned
        // about. A range or a functional property bears on a class only through a class
        // expression that constrains a value of the property, or that asks for a value when
        // a range may be empty; with neither, every class's answer stands without them. Data
        // property assertions are the only other way they matter, and that is about
        // individuals alone (#159).
        let data = &self.data;
        if data.value_axioms {
            if data.value_restricted || (data.range_may_be_empty && data.restricted) {
                self.weakened.insert(
                    "data ranges, functional data properties and datatype definitions are not \
                     reasoned about",
                );
            } else if data.asserted {
                self.weakened_individuals.insert(
                    "individuals' data values are not checked against data ranges, functional \
                     data properties or datatype definitions",
                );
            }
        }
        let sorted = |set: &FxHashSet<&'static str>| {
            let mut v: Vec<String> = set.iter().map(|w| (*w).to_owned()).collect();
            v.sort();
            v
        };
        let mut weakened = sorted(&self.weakened);
        weakened.extend(sorted(&self.weakened_individuals));
        weakened.sort();
        t.weakened = weakened;
        t.weakened_individuals = sorted(&self.weakened_individuals);
        for (a, b) in std::mem::take(&mut self.told) {
            if a != b {
                t.told[a as usize].push(b);
                t.size += 1;
            }
        }
        for (a, b, c) in std::mem::take(&mut self.conj) {
            t.size += 1;
            if a == b {
                t.told[a as usize].push(c);
            } else {
                t.conj[a as usize].push((b, c));
                t.conj[b as usize].push((a, c));
            }
        }
        for (a, r, b) in wrapped {
            t.exists[a as usize].push((r, b));
            t.size += 1;
        }
        for (r, a, b) in std::mem::take(&mut self.exists_left) {
            t.exists_left[a as usize].push((r, b));
            t.size += 1;
        }
        for (a, b, s) in std::mem::take(&mut self.chains) {
            t.chain_first[a as usize].push((b, s));
            t.chain_second[b as usize].push((a, s));
            t.size += 1;
        }
        for (x, r) in std::mem::take(&mut self.self_right) {
            t.self_links[x as usize].push(r);
            t.size += 1;
        }
        t.size += self.sub_roles.len() + t.reflexive.len();
        t
    }
}

fn is_literal(r: &DataRange) -> bool {
    matches!(r, DataRange::Datatype(d) if d.as_str() == RDFS_LITERAL)
}

// --- Saturation

/// A context: a class's subsumers and its links.
#[derive(Default)]
struct Context {
    subs: FxHashSet<u32>,
    list: Vec<u32>,
    /// Links into this context: `(r, D)` for `D ⊑ ∃r.this`.
    preds: Vec<(u32, u32)>,
    /// Links out: `(r, E)` for `this ⊑ ∃r.E`.
    succs: Vec<(u32, u32)>,
}

enum Todo {
    Init(u32),
    Sub(u32, u32),
    Link(u32, u32, u32),
}

struct Saturation<'t> {
    t: &'t TBox,
    contexts: Vec<Option<Box<Context>>>,
    links: FxHashSet<(u32, u32, u32)>,
    queue: VecDeque<Todo>,
}

impl<'t> Saturation<'t> {
    fn new(t: &'t TBox) -> Self {
        let mut contexts = Vec::with_capacity(t.kinds.len());
        contexts.resize_with(t.kinds.len(), || None);
        Self {
            t,
            contexts,
            links: FxHashSet::default(),
            queue: VecDeque::new(),
        }
    }

    fn init(&mut self, c: u32) {
        self.queue.push_back(Todo::Init(c));
    }

    fn has(&self, c: u32, d: u32) -> bool {
        self.contexts[c as usize]
            .as_ref()
            .is_some_and(|ctx| ctx.subs.contains(&d))
    }

    fn subsumers(&self, c: u32) -> &[u32] {
        self.contexts[c as usize]
            .as_ref()
            .map_or(&[], |ctx| ctx.list.as_slice())
    }

    fn run(&mut self) {
        while let Some(todo) = self.queue.pop_front() {
            match todo {
                Todo::Init(c) => self.do_init(c),
                Todo::Sub(c, a) => self.do_sub(c, a),
                Todo::Link(d, r, c) => self.do_link(d, r, c),
            }
        }
    }

    fn do_init(&mut self, c: u32) {
        if self.contexts[c as usize].is_some() {
            return;
        }
        self.contexts[c as usize] = Some(Box::default());
        self.queue.push_back(Todo::Sub(c, c));
        self.queue.push_back(Todo::Sub(c, TOP));
        for &r in &self.t.reflexive {
            self.queue.push_back(Todo::Link(c, r, c));
        }
    }

    fn do_sub(&mut self, c: u32, a: u32) {
        let t = self.t;
        {
            let ctx = self.contexts[c as usize].as_mut().expect("initialised");
            if !ctx.subs.insert(a) {
                return;
            }
            ctx.list.push(a);
        }
        // A ⊑ B
        for &b in &t.told[a as usize] {
            self.queue.push_back(Todo::Sub(c, b));
        }
        // A ⊓ A₂ ⊑ B
        for &(other, b) in &t.conj[a as usize] {
            if self.has(c, other) {
                self.queue.push_back(Todo::Sub(c, b));
            }
        }
        // A ⊑ ∃r.B
        for &(r, b) in &t.exists[a as usize] {
            if self.contexts[b as usize].is_none() {
                self.queue.push_back(Todo::Init(b));
            }
            self.queue.push_back(Todo::Link(c, r, b));
        }
        // A ⊑ ∃r.Self
        for &r in &t.self_links[a as usize] {
            self.queue.push_back(Todo::Link(c, r, c));
        }
        // ∃r.A ⊑ B, through every link into this context, and ⊥ back along them.
        let preds = self.contexts[c as usize]
            .as_ref()
            .expect("initialised")
            .preds
            .clone();
        if !t.exists_left[a as usize].is_empty() {
            for &(r, d) in &preds {
                for &(s, b) in &t.exists_left[a as usize] {
                    if t.supers_set[r as usize].contains(&s) {
                        self.queue.push_back(Todo::Sub(d, b));
                    }
                }
            }
        }
        if a == BOTTOM {
            for &(_, d) in &preds {
                self.queue.push_back(Todo::Sub(d, BOTTOM));
            }
        }
    }

    fn do_link(&mut self, d: u32, r: u32, c: u32) {
        let t = self.t;
        if !self.links.insert((d, r, c)) {
            return;
        }
        self.contexts[c as usize]
            .as_mut()
            .expect("initialised")
            .preds
            .push((r, d));
        self.contexts[d as usize]
            .as_mut()
            .expect("initialised")
            .succs
            .push((r, c));
        // A self-loop puts the ranges on the class itself.
        if d == c {
            for &x in &t.ranges[r as usize] {
                self.queue.push_back(Todo::Sub(c, x));
            }
        }
        // ∃s.A ⊑ B for each A already in the target, r ⊑* s.
        let target = self.contexts[c as usize].as_ref().expect("initialised");
        for &a in &target.list {
            for &(s, b) in &t.exists_left[a as usize] {
                if t.supers_set[r as usize].contains(&s) {
                    self.queue.push_back(Todo::Sub(d, b));
                }
            }
        }
        if target.subs.contains(&BOTTOM) {
            self.queue.push_back(Todo::Sub(d, BOTTOM));
        }
        // Chains: this link first (d -r-> c -r₂-> e), and this link second
        // (x -r₁-> d -r-> c).
        let succs = target.succs.clone();
        let preds = self.contexts[d as usize]
            .as_ref()
            .expect("initialised")
            .preds
            .clone();
        for &t1 in &t.supers[r as usize] {
            for &(t2, s) in &t.chain_first[t1 as usize] {
                for &(r2, e) in &succs {
                    if t.supers_set[r2 as usize].contains(&t2) {
                        self.queue.push_back(Todo::Link(d, s, e));
                    }
                }
            }
            for &(t0, s) in &t.chain_second[t1 as usize] {
                for &(r1, x) in &preds {
                    if t.supers_set[r1 as usize].contains(&t0) {
                        self.queue.push_back(Todo::Link(x, s, c));
                    }
                }
            }
        }
    }
}
