//! Lower and upper bounds on what an OWL 2 ontology entails about its individuals, from two
//! Datalog programs, as PAGOdA computes them (Zhou, Cuenca Grau, Nenov, Kaminski and
//! Horrocks, "PAGOdA: Pay-As-You-Go Ontology Query Answering Using a Datalog Reasoner",
//! JAIR 54, 2015).
//!
//! Every axiom is turned into DL-clauses: negation normal form, then a structural
//! transformation that names subexpressions, giving clauses of the shape
//! `B₁(x) ∧ … ∧ R(x, y) ∧ … → H₁ ∨ … ∨ Hₙ` whose head literals are classes, equalities,
//! existentials (`∃R.A`, `≥n R.A`) and at-most restrictions. Then:
//!
//! - **The lower bound** runs the Horn clauses (one head literal, no existential) as Datalog
//!   with equality. Every class and property assertion it derives follows from the ontology:
//!   leaving clauses out only loses consequences. If it derives `owl:Nothing`, the ontology is
//!   inconsistent.
//! - **The upper bound** runs every clause, strengthened into Datalog: a disjunction asserts
//!   all its disjuncts, an existential is satisfied by fresh constants (one set for each
//!   existential in the ontology, whoever needs it), and an at-most restriction merges
//!   everything it counts. The program entails the ontology, so if the ontology is
//!   consistent, everything it entails holds in the upper bound's model: an assertion the
//!   upper bound lacks does not follow. If the upper bound derives no contradiction, its model
//!   is a model of the ontology, and the ontology is consistent.
//! - **Pruning.** An assertion in the upper bound that would complete a contradiction clause
//!   together with what the lower bound has certainly cannot hold if the ontology is
//!   consistent, so it is taken out of the upper bound's assertions. This is what removes
//!   the disjuncts a disjointness rules out: with `Bookshop ⊔ Publisher` as a domain and
//!   `Bookshop` disjoint from `Publisher`, a known bookshop is not a possible publisher.
//!
//! What the two agree on is decided. What only the upper bound has is the gap, and only a
//! full OWL 2 DL reasoner can decide it; on an ontology in OWL 2 RL the gap is usually empty.
//! [`Bounds::exact`] says whether there is one.
//!
//! # Data
//!
//! A data restriction is read as a class over the individuals that have such a value: "has
//! some value for `d`", "has some value of datatype `T` for `d`", "has the value `v` for
//! `d`", related as XSD's datatype hierarchy and the data property hierarchy relate them, with
//! data property domains applied. These are checked as contradictions in both bounds:
//!
//! - an ill-typed literal, such as `"abc"^^xsd:integer` (OWL 2 RL's `dt-not-type`);
//! - a value, or a "some value of datatype" restriction, outside a data property's range,
//!   by datatype family (numbers, strings, booleans, date-times, …);
//! - two different values for a functional data property, or more than a data property's
//!   maximum cardinality allows, values compared by value: `1` and `"01"^^xsd:integer` are one.
//!
//! Finer value-space reasoning (facets, enumerations, unions and complements of data ranges,
//! datatype definitions) is not modelled: the lower bound leaves such axioms out, the upper
//! bound strengthens them, and [`Bounds::notes`] names them. Keys, over object and data
//! properties, merge named individuals by their values in both bounds. A key on a class
//! expression other than a class, and `owl:topObjectProperty` and `owl:bottomObjectProperty`,
//! are not modelled: then [`Bounds::upper_complete`] is false and consistency is not
//! claimed.

// Term, class and property ids are `u32`; four billion of any would exhaust memory first.
#![allow(clippy::cast_possible_truncation)]

use crate::model::*;
use crate::vocab::*;
use oxrdf::{BlankNode, Literal, NamedNode, NamedOrBlankNode, Term, Triple};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::{BTreeSet, VecDeque};

/// The IRI prefix of the fresh constants the upper bound's model uses for existentials. A
/// query answer that binds one is an anonymous individual, not an answer.
pub const SKOLEM_PREFIX: &str = "urn:holos:skolem:";

/// Whether the ontology has a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consistency {
    /// The upper bound's model is one.
    Consistent,
    /// The lower bound derived a contradiction.
    Inconsistent,
    /// Neither: only a DL reasoner can say.
    Unknown,
}

/// One bound's model: the assertions it holds about the ontology's individuals.
#[derive(Clone, Debug, Default)]
pub struct Model {
    /// Named classes and their members, sorted.
    pub classes: Vec<(Individual, NamedNode)>,
    /// Object property assertions, sorted.
    pub properties: Vec<(Individual, NamedNode, Individual)>,
    /// Sets of two or more individuals that are the same individual.
    pub same: Vec<Vec<Individual>>,
    /// The contradiction derived, if one was.
    pub clash: Option<String>,
    /// The model as RDF, for querying: class assertions as `rdf:type`, property assertions,
    /// and the data property assertions, with each individual's facts given under each of
    /// its names. The upper bound's fresh constants are IRIs under [`SKOLEM_PREFIX`].
    pub triples: Vec<Triple>,
    /// Facts derived.
    pub facts: usize,
}

/// The two bounds, and what they decide.
#[derive(Clone, Debug)]
pub struct Bounds {
    /// Whether the ontology is consistent, as far as the bounds can say.
    pub consistency: Consistency,
    /// What certainly follows.
    pub lower: Model,
    /// What may follow: anything outside it does not, if the ontology is consistent.
    pub upper: Model,
    /// Whether the upper bound is one. False when an axiom it needs was not modelled: a key
    /// on a class expression other than a class, or `owl:topObjectProperty` or
    /// `owl:bottomObjectProperty`; [`Bounds::notes`] says which.
    pub upper_complete: bool,
    /// What was not modelled, and how it was treated.
    pub notes: Vec<String>,
    /// Clauses in each program.
    pub rules: (usize, usize),
}

impl Bounds {
    /// Class assertions the upper bound has and the lower does not.
    #[must_use]
    pub fn class_gap(&self) -> Vec<(Individual, NamedNode)> {
        let lower: FxHashSet<&(Individual, NamedNode)> = self.lower.classes.iter().collect();
        self.upper
            .classes
            .iter()
            .filter(|c| !lower.contains(c))
            .cloned()
            .collect()
    }

    /// Property assertions the upper bound has and the lower does not.
    #[must_use]
    pub fn property_gap(&self) -> Vec<(Individual, NamedNode, Individual)> {
        let lower: FxHashSet<&(Individual, NamedNode, Individual)> =
            self.lower.properties.iter().collect();
        self.upper
            .properties
            .iter()
            .filter(|p| !lower.contains(p))
            .cloned()
            .collect()
    }

    /// Whether the lower bound is everything that follows about the named classes and
    /// properties of the individuals: the ontology is consistent, the upper bound is one, and
    /// the two agree.
    #[must_use]
    pub fn exact(&self) -> bool {
        self.consistency == Consistency::Consistent
            && self.upper_complete
            && self.class_gap().is_empty()
            && self.property_gap().is_empty()
    }
}

/// Compute the bounds for `o`.
#[must_use]
pub fn bounds(o: &Ontology) -> Bounds {
    let mut b = Builder::default();
    b.ontology(o);
    b.data_implications();
    let lower_rules: Vec<Rule> = b
        .clauses
        .iter()
        .filter(|c| c.lower)
        .map(|c| c.rule.clone())
        .collect();
    let upper_rules: Vec<Rule> = b.clauses.iter().map(|c| c.rule.clone()).collect();
    let rules = (lower_rules.len(), upper_rules.len());
    let lower_db = Db::computed(o, &b, &lower_rules, Mode::Lower);
    let lower = lower_db.model();
    let mut upper = Db::run(o, &b, &upper_rules, Mode::Upper);
    if lower.clash.is_none() {
        prune(&b, &lower_db, &lower, &mut upper);
    }
    let mut notes: Vec<String> = b.notes.iter().map(|n| (*n).to_owned()).collect();
    notes.sort();
    // The upper bound's model proves consistency when it has no contradiction. When it does,
    // the contradiction may come only from asserting every disjunct, so one disjunct is
    // chosen for each clause instead; a clash-free result is a model too.
    let consistency = if lower.clash.is_some() {
        Consistency::Inconsistent
    } else if b.unmodelled_constraints {
        Consistency::Unknown
    } else if upper.clash.is_none() || Db::run(o, &b, &upper_rules, Mode::Choose).clash.is_none() {
        Consistency::Consistent
    } else {
        Consistency::Unknown
    };
    Bounds {
        consistency,
        lower,
        upper,
        upper_complete: b.upper_complete,
        notes,
        rules,
    }
}

/// Take out of the upper bound the facts the lower bound shows to be impossible, if the
/// ontology is consistent: those that would complete a contradiction clause with certain
/// facts. The upper bound's contradiction-free model is not changed by this, only its list
/// of possible assertions.
fn prune(b: &Builder, lower_db: &Db<'_>, lower: &Model, upper: &mut Model) {
    let term = |i: &Individual| -> Option<u32> {
        let kind = match i {
            Individual::Named(n) => TermKind::Named(n.clone()),
            Individual::Anonymous(bn) => TermKind::Anonymous(bn.clone()),
        };
        b.term_ids.get(&kind).copied()
    };
    let certain_classes: FxHashSet<&(Individual, NamedNode)> = lower.classes.iter().collect();
    let certain_props: FxHashSet<&(Individual, NamedNode, Individual)> =
        lower.properties.iter().collect();
    let mut impossible_classes: FxHashSet<(Individual, NamedNode)> = FxHashSet::default();
    for fact in &upper.classes {
        if certain_classes.contains(fact) {
            continue;
        }
        let (Some(t), Some(&c)) = (term(&fact.0), b.class_ids.get(&fact.1)) else {
            continue;
        };
        if lower_db.rules_out(Fact::Class(c, t)) {
            impossible_classes.insert(fact.clone());
        }
    }
    let mut impossible_props: FxHashSet<(Individual, NamedNode, Individual)> = FxHashSet::default();
    for fact in &upper.properties {
        if certain_props.contains(fact) {
            continue;
        }
        let (Some(s), Some(&r), Some(o)) = (term(&fact.0), b.role_ids.get(&fact.1), term(&fact.2))
        else {
            continue;
        };
        if lower_db.rules_out(Fact::Role(r, s, o)) {
            impossible_props.insert(fact.clone());
        }
    }
    if impossible_classes.is_empty() && impossible_props.is_empty() {
        return;
    }
    upper.classes.retain(|f| !impossible_classes.contains(f));
    upper.properties.retain(|f| !impossible_props.contains(f));
    let individual = |t: &Term| match t {
        Term::NamedNode(n) => Some(Individual::Named(n.clone())),
        Term::BlankNode(bn) => Some(Individual::Anonymous(bn.clone())),
        _ => None,
    };
    upper.triples.retain(|tr| {
        let subject = match &tr.subject {
            NamedOrBlankNode::NamedNode(n) => Individual::Named(n.clone()),
            NamedOrBlankNode::BlankNode(bn) => Individual::Anonymous(bn.clone()),
        };
        if tr.predicate.as_str() == RDF_TYPE {
            if let Term::NamedNode(c) = &tr.object {
                return !impossible_classes.contains(&(subject, c.clone()));
            }
            return true;
        }
        match individual(&tr.object) {
            Some(o) => !impossible_props.contains(&(subject, tr.predicate.clone(), o)),
            None => true,
        }
    });
}

// --- Terms, classes and properties

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum TermKind {
    Named(NamedNode),
    Anonymous(BlankNode),
    Skolem(u32),
}

/// A property, either way round.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Role {
    id: u32,
    inv: bool,
}

/// A class expression in negation normal form, over interned classes and properties.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Ce {
    Top,
    Bot,
    Atom(u32),
    NotAtom(u32),
    And(Vec<Ce>),
    Or(Vec<Ce>),
    Some(Role, Box<Ce>),
    All(Role, Box<Ce>),
    Min(u32, Role, Box<Ce>),
    Max(u32, Role, Box<Ce>),
    Nom(u32),
    NotNom(u32),
    SelfR(Role),
    NotSelf(Role),
    /// `≤ n d [T]`: at most `n` values of data property `d`, of datatype `T`.
    DataMax(u32, u32, Option<NamedNode>),
    /// Something the bounds do not model; the string says what.
    Unmodelled(&'static str),
}

/// A body atom of a clause. Variable 0 is the clause's centre.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum BAtom {
    Class(u32, u8),
    Role(Role, u8, u8),
    /// Any term.
    Top(u8),
    /// The variable is this term.
    IsConst(u8, u32),
    /// The variable is a named individual.
    Named(u8),
}

/// A head literal of a clause.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum HLit {
    Class(u32, u8),
    Role(Role, u8, u8),
    Eq(u8, u8),
    EqConst(u8, u32),
    /// `≥ n R.A` (`∃R.A` when `n` is 1), with fresh constants `skolems` for the upper bound.
    Exists {
        role: Role,
        filler: Option<u32>,
        skolems: Vec<u32>,
    },
    /// `≤ n d [T]`, checked once the model is complete.
    DataMax(u32, u32, Option<NamedNode>),
}

/// A clause as a Datalog rule: the body, then the head as a conjunction. An empty head is
/// `owl:Nothing`.
#[derive(Clone, Debug)]
struct Rule {
    body: Vec<BAtom>,
    head: Vec<HLit>,
    vars: u8,
    /// The axiom it came from, as an index into [`Ontology::axioms`].
    origin: Option<usize>,
}

struct Clause {
    rule: Rule,
    /// Whether the lower bound runs it: one head literal, no existential, nothing left out.
    lower: bool,
}

/// A data restriction read as a class: a data property with any value, a value of a
/// datatype, or one value.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum DataKey {
    Some(u32),
    Typed(u32, NamedNode),
    Value(u32, Literal),
}

#[derive(Default)]
struct Builder {
    terms: Vec<TermKind>,
    term_ids: FxHashMap<TermKind, u32>,
    classes: Vec<Option<NamedNode>>,
    class_ids: FxHashMap<NamedNode, u32>,
    roles: Vec<NamedNode>,
    role_ids: FxHashMap<NamedNode, u32>,
    data_props: Vec<NamedNode>,
    data_prop_ids: FxHashMap<NamedNode, u32>,
    data_atoms: FxHashMap<DataKey, u32>,
    data_super: Vec<(u32, u32)>,
    /// Each data property and its superproperties, itself included.
    data_supers: Vec<Vec<u32>>,
    data_ranges: Vec<(u32, NamedNode, usize)>,
    data_domains: Vec<(u32, u32)>,
    functional_data: FxHashSet<u32>,
    data_values: Vec<(u32, u32, Literal)>,
    /// Keys with data properties: the class (`None` for every individual), the object
    /// properties and the data properties. Applied once the rules are saturated, since they
    /// compare values.
    data_keys: Vec<(Option<u32>, Vec<Role>, Vec<u32>)>,
    clauses: Vec<Clause>,
    facts_class: Vec<(u32, u32)>,
    facts_role: Vec<(u32, u32, u32)>,
    facts_same: Vec<(u32, u32)>,
    different: Vec<(u32, u32)>,
    fillers_pos: FxHashMap<Ce, u32>,
    fillers_neg: FxHashMap<Ce, u32>,
    notes: BTreeSet<&'static str>,
    /// A contradiction the input states outright, such as an ill-typed literal.
    stated_clash: Option<String>,
    /// Constraints not modelled, so a clash-free upper bound proves nothing.
    unmodelled_constraints: bool,
    upper_complete: bool,
    skolems: u32,
    /// The axiom being read, for the rules made from it.
    current: Option<usize>,
}

impl Builder {
    fn term(&mut self, kind: TermKind) -> u32 {
        if let Some(&id) = self.term_ids.get(&kind) {
            return id;
        }
        let id = self.terms.len() as u32;
        self.terms.push(kind.clone());
        self.term_ids.insert(kind, id);
        id
    }

    fn individual(&mut self, i: &Individual) -> u32 {
        match i {
            Individual::Named(n) => self.term(TermKind::Named(n.clone())),
            Individual::Anonymous(b) => self.term(TermKind::Anonymous(b.clone())),
        }
    }

    fn skolem(&mut self) -> u32 {
        let n = self.skolems;
        self.skolems += 1;
        self.term(TermKind::Skolem(n))
    }

    fn init(&mut self) {
        if self.classes.is_empty() {
            self.classes.push(None); // ⊤
            self.classes.push(None); // ⊥
            self.upper_complete = true;
        }
    }

    fn class(&mut self, iri: &NamedNode) -> Ce {
        match iri.as_str() {
            OWL_THING => return Ce::Top,
            OWL_NOTHING => return Ce::Bot,
            _ => {}
        }
        if let Some(&id) = self.class_ids.get(iri) {
            return Ce::Atom(id);
        }
        let id = self.classes.len() as u32;
        self.classes.push(Some(iri.clone()));
        self.class_ids.insert(iri.clone(), id);
        Ce::Atom(id)
    }

    fn fresh(&mut self) -> u32 {
        let id = self.classes.len() as u32;
        self.classes.push(None);
        id
    }

    fn role(&mut self, p: &ObjectPropertyExpression) -> Option<Role> {
        let (iri, inv) = match p {
            ObjectPropertyExpression::Property(n) => (n, false),
            ObjectPropertyExpression::Inverse(n) => (n, true),
        };
        if matches!(
            iri.as_str(),
            OWL_TOP_OBJECT_PROPERTY | OWL_BOTTOM_OBJECT_PROPERTY
        ) {
            self.notes
                .insert("owl:topObjectProperty and owl:bottomObjectProperty are not modelled");
            self.upper_complete = false;
            self.unmodelled_constraints = true;
            return None;
        }
        let id = if let Some(&id) = self.role_ids.get(iri) {
            id
        } else {
            let id = self.roles.len() as u32;
            self.roles.push(iri.clone());
            self.role_ids.insert(iri.clone(), id);
            id
        };
        Some(Role { id, inv })
    }

    fn data_prop(&mut self, iri: &NamedNode) -> u32 {
        if let Some(&id) = self.data_prop_ids.get(iri) {
            return id;
        }
        let id = self.data_props.len() as u32;
        self.data_props.push(iri.clone());
        self.data_prop_ids.insert(iri.clone(), id);
        id
    }

    fn data_atom(&mut self, key: DataKey) -> u32 {
        if let Some(&id) = self.data_atoms.get(&key) {
            return id;
        }
        let id = self.fresh();
        self.data_atoms.insert(key, id);
        id
    }

    /// `ce`, interned and in negation normal form when `neg` is false, its complement when
    /// it is true.
    fn ce(&mut self, ce: &ClassExpression, neg: bool) -> Ce {
        use ClassExpression as C;
        let pos = match ce {
            C::Class(iri) => self.class(iri),
            C::IntersectionOf(cs) => Ce::And(cs.iter().map(|c| self.ce(c, false)).collect()),
            C::UnionOf(cs) => Ce::Or(cs.iter().map(|c| self.ce(c, false)).collect()),
            C::ComplementOf(c) => return self.ce(c, !neg),
            C::OneOf(is) => Ce::Or(is.iter().map(|i| Ce::Nom(self.individual(i))).collect()),
            C::SomeValuesFrom(p, c) => match self.role(p) {
                Some(r) => Ce::Some(r, Box::new(self.ce(c, false))),
                None => Ce::Unmodelled("owl:topObjectProperty"),
            },
            C::AllValuesFrom(p, c) => match self.role(p) {
                Some(r) => Ce::All(r, Box::new(self.ce(c, false))),
                None => Ce::Unmodelled("owl:topObjectProperty"),
            },
            C::HasValue(p, i) => match self.role(p) {
                Some(r) => {
                    let t = self.individual(i);
                    Ce::Some(r, Box::new(Ce::Nom(t)))
                }
                None => Ce::Unmodelled("owl:topObjectProperty"),
            },
            C::HasSelf(p) => match self.role(p) {
                Some(r) => Ce::SelfR(r),
                None => Ce::Unmodelled("owl:topObjectProperty"),
            },
            C::MinCardinality(n, p, c)
            | C::MaxCardinality(n, p, c)
            | C::ExactCardinality(n, p, c) => {
                let Some(r) = self.role(p) else {
                    return Ce::Unmodelled("owl:topObjectProperty");
                };
                let filler = c.as_deref().map_or(Ce::Top, |c| self.ce(c, false));
                let min = Ce::Min(*n, r, Box::new(filler.clone()));
                let max = Ce::Max(*n, r, Box::new(filler));
                match ce {
                    C::MinCardinality(..) => min,
                    C::MaxCardinality(..) => max,
                    _ => Ce::And(vec![min, max]),
                }
            }
            C::DataSomeValuesFrom(ps, DataRange::Datatype(dt)) if ps.len() == 1 => {
                let d = self.data_prop(&ps[0]);
                if dt.as_str() == RDFS_LITERAL {
                    Ce::Atom(self.data_atom(DataKey::Some(d)))
                } else {
                    Ce::Atom(self.data_atom(DataKey::Typed(d, dt.clone())))
                }
            }
            C::DataHasValue(p, v) => {
                let d = self.data_prop(p);
                Ce::Atom(self.data_atom(DataKey::Value(d, v.clone())))
            }
            C::DataMaxCardinality(n, p, r) => {
                let d = self.data_prop(p);
                match r {
                    None => Ce::DataMax(*n, d, None),
                    Some(DataRange::Datatype(dt)) if dt.as_str() == RDFS_LITERAL => {
                        Ce::DataMax(*n, d, None)
                    }
                    Some(DataRange::Datatype(dt)) => Ce::DataMax(*n, d, Some(dt.clone())),
                    Some(_) => Ce::Unmodelled("data ranges other than datatypes"),
                }
            }
            C::DataExactCardinality(n, p, None) => {
                let d = self.data_prop(p);
                let some = if *n > 0 {
                    Ce::Atom(self.data_atom(DataKey::Some(d)))
                } else {
                    Ce::Top
                };
                Ce::And(vec![some, Ce::DataMax(*n, d, None)])
            }
            C::DataMinCardinality(n, p, None) if *n >= 1 => {
                // At least one value is "some value"; how many more is not modelled.
                let d = self.data_prop(p);
                let some = Ce::Atom(self.data_atom(DataKey::Some(d)));
                if *n == 1 {
                    some
                } else {
                    Ce::And(vec![some, Ce::Unmodelled("data cardinalities above one")])
                }
            }
            C::DataSomeValuesFrom(..)
            | C::DataAllValuesFrom(..)
            | C::DataMinCardinality(..)
            | C::DataExactCardinality(..) => {
                Ce::Unmodelled("data restrictions over data ranges other than datatypes")
            }
        };
        if neg {
            negate(pos)
        } else {
            pos
        }
    }

    /// A class that is a subclass of `c`: an atom, or a fresh one with `X ⊑ c`.
    fn filler_pos(&mut self, c: Ce) -> Option<u32> {
        match c {
            Ce::Atom(a) => Some(a),
            Ce::Top => None,
            c => {
                if let Some(&x) = self.fillers_pos.get(&c) {
                    return Some(x);
                }
                let x = self.fresh();
                self.fillers_pos.insert(c.clone(), x);
                self.gci(Ce::Or(vec![Ce::NotAtom(x), c]));
                Some(x)
            }
        }
    }

    /// A class that `c` is a subclass of: an atom, or a fresh one with `c ⊑ X`.
    fn filler_neg(&mut self, c: Ce) -> Option<u32> {
        match c {
            Ce::Atom(a) => Some(a),
            Ce::Top => None,
            c => {
                if let Some(&x) = self.fillers_neg.get(&c) {
                    return Some(x);
                }
                let x = self.fresh();
                self.fillers_neg.insert(c.clone(), x);
                self.gci(Ce::Or(vec![negate(c), Ce::Atom(x)]));
                Some(x)
            }
        }
    }

    /// `⊤ ⊑ e`, with `e` in negation normal form, as a clause and the clauses of any names
    /// it introduces.
    #[allow(
        clippy::too_many_lines,
        reason = "one match over the class expression shapes, each a few lines"
    )]
    fn gci(&mut self, e: Ce) {
        let mut disjuncts = Vec::new();
        flatten(e, &mut disjuncts);
        let mut body: Vec<BAtom> = Vec::new();
        let mut head: Vec<HLit> = Vec::new();
        let mut vars: u8 = 1;
        let mut lower = true;
        let new_var = |vars: &mut u8| {
            let v = *vars;
            *vars += 1;
            v
        };
        for d in disjuncts {
            match d {
                Ce::Top => return,
                Ce::Bot | Ce::Or(_) => {}
                Ce::Atom(a) => head.push(HLit::Class(a, 0)),
                Ce::NotAtom(a) => body.push(BAtom::Class(a, 0)),
                Ce::Nom(t) => head.push(HLit::EqConst(0, t)),
                Ce::NotNom(t) => body.push(BAtom::IsConst(0, t)),
                Ce::And(_) => {
                    let x = self.filler_pos(d).expect("a conjunction is not ⊤");
                    head.push(HLit::Class(x, 0));
                }
                Ce::Some(r, c) => {
                    let filler = self.filler_pos(*c);
                    head.push(HLit::Exists {
                        role: r,
                        filler,
                        skolems: Vec::new(),
                    });
                    lower = false;
                }
                Ce::Min(n, r, c) => {
                    if n == 0 {
                        return;
                    }
                    let filler = self.filler_pos(*c);
                    head.push(HLit::Exists {
                        role: r,
                        filler,
                        skolems: vec![0; n as usize],
                    });
                    lower = false;
                }
                Ce::All(r, c) => match *c {
                    Ce::Top => return,
                    Ce::Bot => {
                        let y = new_var(&mut vars);
                        body.push(BAtom::Role(r, 0, y));
                    }
                    Ce::Atom(a) => {
                        let y = new_var(&mut vars);
                        body.push(BAtom::Role(r, 0, y));
                        head.push(HLit::Class(a, y));
                    }
                    Ce::NotAtom(a) => {
                        let y = new_var(&mut vars);
                        body.push(BAtom::Role(r, 0, y));
                        body.push(BAtom::Class(a, y));
                    }
                    Ce::Nom(t) => {
                        let y = new_var(&mut vars);
                        body.push(BAtom::Role(r, 0, y));
                        head.push(HLit::EqConst(y, t));
                    }
                    Ce::NotNom(t) => {
                        let y = new_var(&mut vars);
                        body.push(BAtom::Role(r, 0, y));
                        body.push(BAtom::IsConst(y, t));
                    }
                    c => {
                        let x = self.filler_pos(c).expect("not ⊤");
                        let y = new_var(&mut vars);
                        body.push(BAtom::Role(r, 0, y));
                        head.push(HLit::Class(x, y));
                    }
                },
                Ce::Max(n, r, c) => {
                    let filler = self.filler_neg(*c);
                    // ≤0 is "no such successor"; ≤1 merges two; above one the clause is
                    // disjunctive, and the upper bound merges every successor (≤1 implies
                    // ≤n).
                    let count = if n == 0 { 1 } else { 2 };
                    let ys: Vec<u8> = (0..count).map(|_| new_var(&mut vars)).collect();
                    for &y in &ys {
                        body.push(BAtom::Role(r, 0, y));
                        if let Some(f) = filler {
                            body.push(BAtom::Class(f, y));
                        }
                    }
                    if n >= 1 {
                        head.push(HLit::Eq(ys[0], ys[1]));
                    }
                    if n >= 2 {
                        lower = false;
                    }
                }
                Ce::SelfR(r) => head.push(HLit::Role(r, 0, 0)),
                Ce::NotSelf(r) => body.push(BAtom::Role(r, 0, 0)),
                Ce::DataMax(n, p, t) => head.push(HLit::DataMax(n, p, t)),
                Ce::Unmodelled(what) => {
                    self.notes.insert(what);
                    lower = false;
                }
            }
        }
        if head.len() > 1 {
            lower = false;
        }
        let binds_centre = body.iter().any(|a| match a {
            BAtom::Class(_, v) | BAtom::IsConst(v, _) | BAtom::Top(v) | BAtom::Named(v) => *v == 0,
            BAtom::Role(_, a, b) => *a == 0 || *b == 0,
        });
        if !binds_centre {
            body.insert(0, BAtom::Top(0));
        }
        // Each existential gets its fresh constants now, once.
        for h in &mut head {
            if let HLit::Exists { skolems, .. } = h {
                let n = skolems.len().max(1);
                *skolems = vec![0; n];
            }
        }
        let mut rule = Rule {
            body,
            head,
            vars,
            origin: self.current,
        };
        for h in &mut rule.head {
            if let HLit::Exists { skolems, .. } = h {
                for s in skolems.iter_mut() {
                    *s = self.skolem();
                }
                for (i, &a) in skolems.iter().enumerate() {
                    for &b in &skolems[i + 1..] {
                        self.different.push((a, b));
                    }
                }
            }
        }
        self.clauses.push(Clause { rule, lower });
    }

    fn sub(&mut self, l: &ClassExpression, r: &ClassExpression) {
        let e = Ce::Or(vec![self.ce(l, true), self.ce(r, false)]);
        self.gci(e);
    }

    fn rule(&mut self, body: Vec<BAtom>, head: Vec<HLit>) {
        let vars = body
            .iter()
            .flat_map(|a| match a {
                BAtom::Class(_, v) | BAtom::Top(v) | BAtom::IsConst(v, _) | BAtom::Named(v) => {
                    vec![*v]
                }
                BAtom::Role(_, a, b) => vec![*a, *b],
            })
            .max()
            .unwrap_or(0)
            + 1;
        let lower = head.len() <= 1;
        self.clauses.push(Clause {
            rule: Rule {
                body,
                head,
                vars,
                origin: self.current,
            },
            lower,
        });
    }

    #[allow(clippy::too_many_lines, reason = "one arm per kind of axiom")]
    fn ontology(&mut self, o: &Ontology) {
        self.init();
        // Every individual is in the domain, whether or not an assertion names it.
        for rec in &o.axioms {
            if let Axiom::Declaration(EntityKind::NamedIndividual, n) = &rec.axiom {
                self.term(TermKind::Named(n.clone()));
            }
        }
        for (ix, rec) in o.axioms.iter().enumerate() {
            use Axiom as A;
            self.current = Some(ix);
            match &rec.axiom {
                A::SubClassOf(l, r) => self.sub(l, r),
                A::EquivalentClasses(cs) => {
                    for (i, a) in cs.iter().enumerate() {
                        for (j, b) in cs.iter().enumerate() {
                            if i != j {
                                self.sub(a, b);
                            }
                        }
                    }
                }
                A::DisjointClasses(cs) => {
                    for (i, a) in cs.iter().enumerate() {
                        for b in &cs[i + 1..] {
                            let e = Ce::Or(vec![self.ce(a, true), self.ce(b, true)]);
                            self.gci(e);
                        }
                    }
                }
                A::DisjointUnion(c, cs) => {
                    let whole = ClassExpression::Class(c.clone());
                    self.sub(&whole, &ClassExpression::UnionOf(cs.clone()));
                    for (i, a) in cs.iter().enumerate() {
                        self.sub(a, &whole);
                        for b in &cs[i + 1..] {
                            let e = Ce::Or(vec![self.ce(a, true), self.ce(b, true)]);
                            self.gci(e);
                        }
                    }
                }
                A::SubObjectPropertyOf(SubObjectProperty::Expression(a), b) => {
                    if let (Some(a), Some(b)) = (self.role(a), self.role(b)) {
                        self.rule(vec![BAtom::Role(a, 0, 1)], vec![HLit::Role(b, 0, 1)]);
                    }
                }
                A::SubObjectPropertyOf(SubObjectProperty::Chain(chain), sup) => {
                    let rs: Option<Vec<Role>> = chain.iter().map(|p| self.role(p)).collect();
                    if let (Some(rs), Some(s)) = (rs, self.role(sup)) {
                        let body = rs
                            .iter()
                            .enumerate()
                            .map(|(i, &r)| BAtom::Role(r, i as u8, i as u8 + 1))
                            .collect();
                        let end = rs.len() as u8;
                        self.rule(body, vec![HLit::Role(s, 0, end)]);
                    }
                }
                A::EquivalentObjectProperties(ps) => {
                    let rs: Vec<Role> = ps.iter().filter_map(|p| self.role(p)).collect();
                    for &a in &rs {
                        for &b in &rs {
                            if a != b {
                                self.rule(vec![BAtom::Role(a, 0, 1)], vec![HLit::Role(b, 0, 1)]);
                            }
                        }
                    }
                }
                A::DisjointObjectProperties(ps) => {
                    let rs: Vec<Role> = ps.iter().filter_map(|p| self.role(p)).collect();
                    for (i, &a) in rs.iter().enumerate() {
                        for &b in &rs[i + 1..] {
                            self.rule(vec![BAtom::Role(a, 0, 1), BAtom::Role(b, 0, 1)], vec![]);
                        }
                    }
                }
                A::InverseObjectProperties(a, b) => {
                    if let (Some(a), Some(b)) = (self.role(a), self.role(b)) {
                        self.rule(vec![BAtom::Role(a, 0, 1)], vec![HLit::Role(b, 1, 0)]);
                        self.rule(vec![BAtom::Role(b, 0, 1)], vec![HLit::Role(a, 1, 0)]);
                    }
                }
                A::ObjectPropertyDomain(p, c) => {
                    if let Some(r) = self.role(p) {
                        let e = Ce::Or(vec![Ce::All(r, Box::new(Ce::Bot)), self.ce(c, false)]);
                        self.gci(e);
                    }
                }
                A::ObjectPropertyRange(p, c) => {
                    if let Some(r) = self.role(p) {
                        let e = Ce::All(r, Box::new(self.ce(c, false)));
                        self.gci(e);
                    }
                }
                A::FunctionalObjectProperty(p) => {
                    if let Some(r) = self.role(p) {
                        self.rule(
                            vec![BAtom::Role(r, 0, 1), BAtom::Role(r, 0, 2)],
                            vec![HLit::Eq(1, 2)],
                        );
                    }
                }
                A::InverseFunctionalObjectProperty(p) => {
                    if let Some(r) = self.role(p) {
                        self.rule(
                            vec![BAtom::Role(r, 1, 0), BAtom::Role(r, 2, 0)],
                            vec![HLit::Eq(1, 2)],
                        );
                    }
                }
                A::ReflexiveObjectProperty(p) => {
                    if let Some(r) = self.role(p) {
                        self.rule(vec![BAtom::Top(0)], vec![HLit::Role(r, 0, 0)]);
                    }
                }
                A::IrreflexiveObjectProperty(p) => {
                    if let Some(r) = self.role(p) {
                        self.rule(vec![BAtom::Role(r, 0, 0)], vec![]);
                    }
                }
                A::SymmetricObjectProperty(p) => {
                    if let Some(r) = self.role(p) {
                        self.rule(vec![BAtom::Role(r, 0, 1)], vec![HLit::Role(r, 1, 0)]);
                    }
                }
                A::AsymmetricObjectProperty(p) => {
                    if let Some(r) = self.role(p) {
                        self.rule(vec![BAtom::Role(r, 0, 1), BAtom::Role(r, 1, 0)], vec![]);
                    }
                }
                A::TransitiveObjectProperty(p) => {
                    if let Some(r) = self.role(p) {
                        self.rule(
                            vec![BAtom::Role(r, 0, 1), BAtom::Role(r, 1, 2)],
                            vec![HLit::Role(r, 0, 2)],
                        );
                    }
                }
                A::SubDataPropertyOf(a, b) => {
                    let (a, b) = (self.data_prop(a), self.data_prop(b));
                    self.data_super.push((a, b));
                }
                A::EquivalentDataProperties(ps) => {
                    let ids: Vec<u32> = ps.iter().map(|p| self.data_prop(p)).collect();
                    for &a in &ids {
                        for &b in &ids {
                            if a != b {
                                self.data_super.push((a, b));
                            }
                        }
                    }
                }
                A::DataPropertyDomain(p, c) => {
                    let d = self.data_prop(p);
                    let x = self.ce(c, false);
                    if let Some(x) = self.filler_pos(x) {
                        self.data_domains.push((d, x));
                    }
                }
                A::DataPropertyRange(p, DataRange::Datatype(dt)) => {
                    let d = self.data_prop(p);
                    self.data_ranges.push((d, dt.clone(), ix));
                }
                A::DataPropertyRange(..) => {
                    self.notes
                        .insert("data property ranges other than datatypes are not modelled");
                    self.unmodelled_constraints = true;
                }
                A::FunctionalDataProperty(p) => {
                    let d = self.data_prop(p);
                    self.functional_data.insert(d);
                }
                A::DisjointDataProperties(_) | A::NegativeDataPropertyAssertion(..) => {
                    self.notes.insert(
                        "disjoint data properties and negative data property assertions are \
                         not modelled",
                    );
                    self.unmodelled_constraints = true;
                }
                A::DatatypeDefinition(..) => {
                    self.notes.insert("datatype definitions are not modelled");
                    self.unmodelled_constraints = true;
                }
                A::HasKey(c, ops, dps) => self.key(c, ops, dps),
                A::SameIndividual(is) => {
                    let ids: Vec<u32> = is.iter().map(|i| self.individual(i)).collect();
                    for w in ids.windows(2) {
                        self.facts_same.push((w[0], w[1]));
                    }
                }
                A::DifferentIndividuals(is) => {
                    let ids: Vec<u32> = is.iter().map(|i| self.individual(i)).collect();
                    for (i, &a) in ids.iter().enumerate() {
                        for &b in &ids[i + 1..] {
                            self.different.push((a, b));
                        }
                    }
                }
                A::ClassAssertion(c, i) => {
                    let t = self.individual(i);
                    match self.ce(c, false) {
                        Ce::Atom(a) => self.facts_class.push((a, t)),
                        Ce::Top => {}
                        c => {
                            // {i} ⊑ c
                            let e = Ce::Or(vec![Ce::NotNom(t), c]);
                            self.gci(e);
                        }
                    }
                }
                A::ObjectPropertyAssertion(p, a, b) => {
                    let (a, b) = (self.individual(a), self.individual(b));
                    if let Some(r) = self.role(p) {
                        let (s, o) = if r.inv { (b, a) } else { (a, b) };
                        self.facts_role.push((r.id, s, o));
                    }
                }
                A::NegativeObjectPropertyAssertion(p, a, b) => {
                    let (a, b) = (self.individual(a), self.individual(b));
                    if let Some(r) = self.role(p) {
                        self.rule(
                            vec![
                                BAtom::IsConst(0, a),
                                BAtom::IsConst(1, b),
                                BAtom::Role(r, 0, 1),
                            ],
                            vec![],
                        );
                    }
                }
                A::DataPropertyAssertion(p, a, v) => {
                    let (d, t) = (self.data_prop(p), self.individual(a));
                    self.data_values.push((d, t, v.clone()));
                    if let Some(why) = ill_typed(v) {
                        self.stated_clash.get_or_insert_with(|| {
                            format!("the literal {} is ill-typed: {why}", Lit(v))
                        });
                    }
                }
                A::Declaration(..)
                | A::AnnotationAssertion(..)
                | A::SubAnnotationPropertyOf(..)
                | A::AnnotationPropertyDomain(..)
                | A::AnnotationPropertyRange(..) => {}
            }
        }
    }

    fn key(&mut self, c: &ClassExpression, ops: &[ObjectPropertyExpression], dps: &[NamedNode]) {
        let class = match self.ce(c, false) {
            Ce::Atom(a) => Some(a),
            Ce::Top => None,
            _ => {
                self.notes.insert(
                    "keys on class expressions other than classes are not modelled, so the \
                     upper bound may lack equalities they would make",
                );
                self.upper_complete = false;
                self.unmodelled_constraints = true;
                return;
            }
        };
        let Some(roles) = ops
            .iter()
            .map(|p| self.role(p))
            .collect::<Option<Vec<Role>>>()
        else {
            return;
        };
        if !dps.is_empty() {
            let dps = dps.iter().map(|p| self.data_prop(p)).collect();
            self.data_keys.push((class, roles, dps));
            return;
        }
        let mut body = vec![BAtom::Named(0), BAtom::Named(1)];
        if let Some(a) = class {
            body.push(BAtom::Class(a, 0));
            body.push(BAtom::Class(a, 1));
        }
        for (k, r) in roles.into_iter().enumerate() {
            let z = 2 + k as u8;
            body.push(BAtom::Role(r, 0, z));
            body.push(BAtom::Role(r, 1, z));
        }
        self.rule(body, vec![HLit::Eq(0, 1)]);
    }

    /// The data restrictions read as classes, related: a value is a value of its datatype and
    /// some value; a datatype's value is its supertypes'; a subproperty's value is its
    /// superproperties'; a domain applies to anything with a value; a range rules out values
    /// of other datatype families.
    #[allow(
        clippy::too_many_lines,
        reason = "the four kinds of implication, in the order the documentation gives them"
    )]
    fn data_implications(&mut self) {
        self.current = None;
        // The data values asserted, as facts on the atoms.
        let values = std::mem::take(&mut self.data_values);
        for (d, t, v) in &values {
            let some = self.data_atom(DataKey::Some(*d));
            self.facts_class.push((some, *t));
            let dt = literal_datatype(v);
            let typed = self.data_atom(DataKey::Typed(*d, dt));
            self.facts_class.push((typed, *t));
            if let Some(&id) = self.data_atoms.get(&DataKey::Value(*d, v.clone())) {
                self.facts_class.push((id, *t));
            }
        }
        self.data_values = values;
        // Superproperties, transitively.
        let n = self.data_props.len();
        let mut up: Vec<Vec<u32>> = vec![Vec::new(); n];
        for &(a, b) in &self.data_super {
            up[a as usize].push(b);
        }
        let supers: Vec<Vec<u32>> = (0..n)
            .map(|d| {
                let mut seen = BTreeSet::new();
                let mut stack = vec![d as u32];
                while let Some(x) = stack.pop() {
                    if seen.insert(x) {
                        stack.extend(up[x as usize].iter().copied());
                    }
                }
                seen.into_iter().collect()
            })
            .collect();
        let mut implications: Vec<(u32, u32)> = Vec::new();
        let keys: Vec<(DataKey, u32)> = self
            .data_atoms
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        for (key, id) in keys {
            let d = match &key {
                DataKey::Some(d) | DataKey::Typed(d, _) | DataKey::Value(d, _) => *d,
            };
            for &e in &supers[d as usize] {
                let same_on_e = match &key {
                    DataKey::Some(_) => DataKey::Some(e),
                    DataKey::Typed(_, t) => DataKey::Typed(e, t.clone()),
                    DataKey::Value(_, v) => DataKey::Value(e, v.clone()),
                };
                let target = self.data_atom(same_on_e);
                if target != id {
                    implications.push((id, target));
                }
            }
            match &key {
                DataKey::Value(d, v) => {
                    let typed = self.data_atom(DataKey::Typed(*d, literal_datatype(v)));
                    implications.push((id, typed));
                }
                DataKey::Typed(d, t) => {
                    for sup in datatype_supers(t.as_str()) {
                        let sup: &str = sup;
                        let sup = if sup == RDFS_LITERAL {
                            self.data_atom(DataKey::Some(*d))
                        } else {
                            self.data_atom(DataKey::Typed(*d, NamedNode::new_unchecked(sup)))
                        };
                        if sup != id {
                            implications.push((id, sup));
                        }
                    }
                    let some = self.data_atom(DataKey::Some(*d));
                    implications.push((id, some));
                }
                DataKey::Some(_) => {}
            }
        }
        for (a, b) in implications {
            self.rule(vec![BAtom::Class(a, 0)], vec![HLit::Class(b, 0)]);
        }
        for (d, c) in std::mem::take(&mut self.data_domains) {
            for (key, &id) in &self.data_atoms.clone() {
                if matches!(key, DataKey::Some(e) if supers[*e as usize].contains(&d) || *e == d) {
                    self.rule(vec![BAtom::Class(id, 0)], vec![HLit::Class(c, 0)]);
                }
            }
        }
        // Ranges: a value, or a typed restriction, of another family is a contradiction.
        let ranges = std::mem::take(&mut self.data_ranges);
        for (d, range, ix) in &ranges {
            for (key, &id) in &self.data_atoms.clone() {
                let (e, t) = match key {
                    DataKey::Typed(e, t) => (*e, t.clone()),
                    DataKey::Value(e, v) => (*e, literal_datatype(v)),
                    DataKey::Some(_) => continue,
                };
                if supers[e as usize].contains(d) && disjoint_datatypes(t.as_str(), range.as_str())
                {
                    self.current = Some(*ix);
                    self.rule(vec![BAtom::Class(id, 0)], vec![]);
                    self.current = None;
                }
            }
        }
        self.data_ranges = ranges;
        self.data_supers = supers;
    }
}

/// The disjuncts of a disjunction, flattened.
fn flatten(e: Ce, out: &mut Vec<Ce>) {
    match e {
        Ce::Or(ds) => {
            for d in ds {
                flatten(d, out);
            }
        }
        d => out.push(d),
    }
}

/// The negation normal form of `¬c`, for `c` already in negation normal form.
fn negate(c: Ce) -> Ce {
    match c {
        Ce::Top | Ce::Min(0, ..) => Ce::Bot,
        Ce::Bot => Ce::Top,
        Ce::Atom(a) => Ce::NotAtom(a),
        Ce::NotAtom(a) => Ce::Atom(a),
        Ce::And(cs) => Ce::Or(cs.into_iter().map(negate).collect()),
        Ce::Or(cs) => Ce::And(cs.into_iter().map(negate).collect()),
        Ce::Some(r, c) => Ce::All(r, Box::new(negate(*c))),
        Ce::All(r, c) => Ce::Some(r, Box::new(negate(*c))),
        Ce::Min(n, r, c) => Ce::Max(n - 1, r, c),
        Ce::Max(n, r, c) => Ce::Min(n + 1, r, c),
        Ce::Nom(t) => Ce::NotNom(t),
        Ce::NotNom(t) => Ce::Nom(t),
        Ce::SelfR(r) => Ce::NotSelf(r),
        Ce::NotSelf(r) => Ce::SelfR(r),
        Ce::DataMax(..) => Ce::Unmodelled("data cardinalities on the left of an axiom"),
        Ce::Unmodelled(what) => Ce::Unmodelled(what),
    }
}

// --- Datatypes

/// The datatype a literal has in OWL 2: a language-tagged string is an `rdf:PlainLiteral`.
fn literal_datatype(v: &Literal) -> NamedNode {
    match (v.language(), v.direction()) {
        (Some(_), Some(_)) => NamedNode::new_unchecked(RDF_DIR_LANG_STRING),
        (Some(_), None) => NamedNode::new_unchecked(RDF_PLAIN_LITERAL),
        _ => v.datatype().into_owned(),
    }
}

macro_rules! xsd {
    ($local:literal) => {
        concat!("http://www.w3.org/2001/XMLSchema#", $local)
    };
}

/// A datatype's parent in the XSD and OWL 2 datatype hierarchy.
fn datatype_parent(t: &str) -> &'static str {
    match t {
        OWL_RATIONAL => return OWL_REAL,
        RDF_PLAIN_LITERAL | OWL_REAL => return RDFS_LITERAL,
        _ => {}
    }
    let Some(local) = t.strip_prefix(XSD) else {
        return RDFS_LITERAL;
    };
    match local {
        "byte" => xsd!("short"),
        "short" => xsd!("int"),
        "int" => xsd!("long"),
        "long" | "nonNegativeInteger" | "nonPositiveInteger" => xsd!("integer"),
        "integer" => xsd!("decimal"),
        "decimal" => OWL_RATIONAL,
        "unsignedByte" => xsd!("unsignedShort"),
        "unsignedShort" => xsd!("unsignedInt"),
        "unsignedInt" => xsd!("unsignedLong"),
        "unsignedLong" | "positiveInteger" => xsd!("nonNegativeInteger"),
        "negativeInteger" => xsd!("nonPositiveInteger"),
        "NCName" => xsd!("Name"),
        "Name" | "NMTOKEN" | "language" => xsd!("token"),
        "token" => xsd!("normalizedString"),
        "normalizedString" => XSD_STRING,
        "string" => RDF_PLAIN_LITERAL,
        "dateTimeStamp" => xsd!("dateTime"),
        _ => RDFS_LITERAL,
    }
}

/// A datatype's ancestors, `rdfs:Literal` last.
fn datatype_supers(t: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut cur = t;
    while cur != RDFS_LITERAL {
        let next = datatype_parent(cur);
        out.push(next);
        cur = next;
    }
    out
}

/// The value-space family of a datatype, for telling disjoint datatypes apart; `None` for
/// `rdfs:Literal` and for datatypes outside the OWL 2 datatype map.
fn family(t: &str) -> Option<&'static str> {
    match t {
        OWL_REAL | OWL_RATIONAL => return Some("number"),
        RDF_PLAIN_LITERAL | RDF_LANG_STRING => return Some("string"),
        RDF_XML_LITERAL => return Some("XML"),
        _ => {}
    }
    let local = t.strip_prefix(XSD)?;
    Some(match local {
        "decimal" | "integer" | "nonNegativeInteger" | "nonPositiveInteger" | "positiveInteger"
        | "negativeInteger" | "long" | "int" | "short" | "byte" | "unsignedLong"
        | "unsignedInt" | "unsignedShort" | "unsignedByte" => "number",
        "double" => "double",
        "float" => "float",
        "string" | "normalizedString" | "token" | "language" | "Name" | "NCName" | "NMTOKEN" => {
            "string"
        }
        "boolean" => "boolean",
        "dateTime" | "dateTimeStamp" => "dateTime",
        "anyURI" => "anyURI",
        "hexBinary" => "hexBinary",
        "base64Binary" => "base64Binary",
        _ => return None,
    })
}

/// Whether two datatypes have no value in common, by family.
fn disjoint_datatypes(a: &str, b: &str) -> bool {
    matches!((family(a), family(b)), (Some(x), Some(y)) if x != y)
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn decimal_lexical(s: &str) -> bool {
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    match s.split_once('.') {
        Some((a, b)) => {
            (a.is_empty() || digits(a))
                && (b.is_empty() || digits(b))
                && !(a.is_empty() && b.is_empty())
        }
        None => digits(s),
    }
}

/// Why a literal is not in its datatype's lexical space, for the datatypes checked here;
/// `None` when it is, or when its datatype is not checked.
fn ill_typed(v: &Literal) -> Option<&'static str> {
    let local = v.datatype().as_str().strip_prefix(XSD)?;
    let s = v.value().trim();
    match local {
        "integer" | "long" | "int" | "short" | "byte" | "nonNegativeInteger"
        | "nonPositiveInteger" | "positiveInteger" | "negativeInteger" | "unsignedLong"
        | "unsignedInt" | "unsignedShort" | "unsignedByte" => {
            if !digits(s.strip_prefix(['+', '-']).unwrap_or(s)) {
                return Some("not an integer");
            }
            let Ok(n) = s.parse::<i128>() else {
                // Longer than i128 holds: in range only for the unbounded types.
                let unbounded = matches!(
                    local,
                    "integer"
                        | "nonNegativeInteger"
                        | "positiveInteger"
                        | "nonPositiveInteger"
                        | "negativeInteger"
                );
                return (!unbounded).then_some("out of the datatype's range");
            };
            let (lo, hi): (i128, i128) = match local {
                "long" => (i64::MIN.into(), i64::MAX.into()),
                "int" => (i32::MIN.into(), i32::MAX.into()),
                "short" => (i16::MIN.into(), i16::MAX.into()),
                "byte" => (i8::MIN.into(), i8::MAX.into()),
                "nonNegativeInteger" => (0, i128::MAX),
                "positiveInteger" => (1, i128::MAX),
                "nonPositiveInteger" => (i128::MIN, 0),
                "negativeInteger" => (i128::MIN, -1),
                "unsignedLong" => (0, u64::MAX.into()),
                "unsignedInt" => (0, u32::MAX.into()),
                "unsignedShort" => (0, u16::MAX.into()),
                "unsignedByte" => (0, u8::MAX.into()),
                _ => (i128::MIN, i128::MAX),
            };
            (n < lo || n > hi).then_some("out of the datatype's range")
        }
        "decimal" => (!decimal_lexical(s)).then_some("not a decimal"),
        "double" | "float" => {
            let number = || {
                let (mantissa, exponent) = match s.find(['e', 'E']) {
                    Some(i) => (&s[..i], Some(&s[i + 1..])),
                    None => (s, None),
                };
                decimal_lexical(mantissa)
                    && exponent.is_none_or(|e| digits(e.strip_prefix(['+', '-']).unwrap_or(e)))
            };
            let ok = matches!(s, "INF" | "+INF" | "-INF" | "NaN") || number();
            (!ok).then_some("not a floating-point number")
        }
        "boolean" => (!matches!(s, "true" | "false" | "1" | "0")).then_some("not a boolean"),
        "dateTime" | "dateTimeStamp" => {
            let shape = s.len() >= 19 && s.find('T').is_some_and(|t| t >= 10);
            let tail = &s[s.len().saturating_sub(6)..];
            let zoned = s.ends_with('Z') || tail.starts_with(['+', '-']);
            if !shape {
                Some("not a date-time")
            } else if local == "dateTimeStamp" && !zoned {
                Some("a dateTimeStamp needs a time zone")
            } else {
                None
            }
        }
        _ => None,
    }
}

/// A literal's value, as a key two literals share exactly when they are the same value.
fn value_key(v: &Literal) -> String {
    let t = literal_datatype(v);
    let s = v.value().trim();
    match family(t.as_str()) {
        Some("number") => {
            let (neg, rest) = match s.as_bytes().first() {
                Some(b'-') => (true, &s[1..]),
                Some(b'+') => (false, &s[1..]),
                _ => (false, s),
            };
            let (int, frac) = rest.split_once('.').unwrap_or((rest, ""));
            let int = int.trim_start_matches('0');
            let frac = frac.trim_end_matches('0');
            let body = match (int.is_empty(), frac.is_empty()) {
                (true, true) => "0".to_owned(),
                (_, true) => int.to_owned(),
                (true, false) => format!("0.{frac}"),
                (false, false) => format!("{int}.{frac}"),
            };
            if neg && body != "0" {
                format!("number:-{body}")
            } else {
                format!("number:{body}")
            }
        }
        Some(f @ ("double" | "float")) => match s.parse::<f64>() {
            Ok(0.0) => format!("{f}:0"),
            Ok(x) => format!("{f}:{x}"),
            Err(_) => format!("{f}:{s}"),
        },
        Some("boolean") => format!("boolean:{}", matches!(s, "true" | "1")),
        Some("string") => format!(
            "string:{}@{}",
            v.value(),
            v.language().unwrap_or("").to_ascii_lowercase()
        ),
        _ => format!("{}|{}", t.as_str(), v.value()),
    }
}

/// Whether a value's datatype is `t` or below it.
fn value_in(v: &Literal, t: &NamedNode) -> bool {
    let d = literal_datatype(v);
    d == *t || datatype_supers(d.as_str()).contains(&t.as_str())
}

// --- Datalog with equality

/// How a run treats existentials and disjunctions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// The lower bound: Horn clauses only.
    Lower,
    /// The upper bound: every disjunct, and fresh constants for existentials.
    Upper,
    /// A model, if one is found: disjunctive clauses satisfied by one disjunct, chosen once
    /// the Horn clauses are saturated, without going back.
    Choose,
}

#[derive(Clone, Copy, Debug)]
enum Fact {
    Term(u32),
    Class(u32, u32),
    Role(u32, u32, u32),
    Eq(u32, u32),
}

/// The binding a fact gives a rule's matching atom: a variable and its term, and for a
/// property atom the second.
type Start = Option<(u8, u32, Option<(u8, u32)>)>;

struct Db<'b> {
    b: &'b Builder,
    o: &'b Ontology,
    rules: &'b [Rule],
    mode: Mode,
    parent: Vec<u32>,
    members: Vec<Vec<u32>>,
    live: Vec<bool>,
    domain: Vec<u32>,
    unary: FxHashSet<(u32, u32)>,
    by_class: Vec<Vec<u32>>,
    term_classes: Vec<Vec<u32>>,
    binary: FxHashSet<(u32, u32, u32)>,
    by_role: Vec<Vec<(u32, u32)>>,
    fwd: FxHashMap<(u32, u32), Vec<u32>>,
    bwd: FxHashMap<(u32, u32), Vec<u32>>,
    term_roles: Vec<Vec<(u32, u32, u32)>>,
    different: Vec<Vec<u32>>,
    class_rules: Vec<Vec<(usize, usize)>>,
    role_rules: Vec<Vec<(usize, usize)>>,
    top_rules: Vec<(usize, usize)>,
    queue: VecDeque<Fact>,
    /// Under [`Mode::Choose`], disjunctive clauses waiting for a choice.
    deferred: Vec<(usize, Vec<u32>)>,
    clash: Option<String>,
    facts: usize,
}

impl<'b> Db<'b> {
    fn run(o: &'b Ontology, b: &'b Builder, rules: &'b [Rule], mode: Mode) -> Model {
        Self::computed(o, b, rules, mode).model()
    }

    /// The database for `rules`, saturated.
    fn computed(o: &'b Ontology, b: &'b Builder, rules: &'b [Rule], mode: Mode) -> Self {
        let terms = b.terms.len();
        let mut db = Db {
            b,
            o,
            rules,
            mode,
            parent: (0..terms as u32).collect(),
            members: (0..terms as u32).map(|t| vec![t]).collect(),
            live: vec![false; terms],
            domain: Vec::new(),
            unary: FxHashSet::default(),
            by_class: vec![Vec::new(); b.classes.len()],
            term_classes: vec![Vec::new(); terms],
            binary: FxHashSet::default(),
            by_role: vec![Vec::new(); b.roles.len()],
            fwd: FxHashMap::default(),
            bwd: FxHashMap::default(),
            term_roles: vec![Vec::new(); terms],
            different: vec![Vec::new(); terms],
            class_rules: vec![Vec::new(); b.classes.len()],
            role_rules: vec![Vec::new(); b.roles.len()],
            top_rules: Vec::new(),
            queue: VecDeque::new(),
            deferred: Vec::new(),
            clash: b.stated_clash.clone(),
            facts: 0,
        };
        for (r, rule) in rules.iter().enumerate() {
            if matches!(rule.head.as_slice(), [HLit::DataMax(..)]) {
                continue; // checked once the model is complete
            }
            for (i, atom) in rule.body.iter().enumerate() {
                match atom {
                    BAtom::Class(c, _) => db.class_rules[*c as usize].push((r, i)),
                    BAtom::Role(role, ..) => db.role_rules[role.id as usize].push((r, i)),
                    BAtom::Top(_) => db.top_rules.push((r, i)),
                    BAtom::IsConst(..) | BAtom::Named(_) => {}
                }
            }
        }
        for &(a, c) in &b.different {
            db.different[a as usize].push(c);
            db.different[c as usize].push(a);
        }
        for (t, kind) in b.terms.iter().enumerate() {
            if !matches!(kind, TermKind::Skolem(_)) {
                db.queue.push_back(Fact::Term(t as u32));
            }
        }
        for &(c, t) in &b.facts_class {
            db.queue.push_back(Fact::Class(c, t));
        }
        for &(r, s, o) in &b.facts_role {
            db.queue.push_back(Fact::Role(r, s, o));
        }
        for &(x, y) in &b.facts_same {
            db.queue.push_back(Fact::Eq(x, y));
        }
        // A rule whose body is only constants fires once, from nothing.
        for (r, rule) in rules.iter().enumerate() {
            let body = &rule.body;
            if !body.is_empty() && body.iter().all(|a| matches!(a, BAtom::IsConst(..))) {
                db.fire(r, None);
            }
        }
        db.saturate();
        if mode == Mode::Choose {
            db.choose();
        }
        // Keys over data values, until they merge nothing more.
        while db.clash.is_none() {
            let merges = db.key_merges();
            if merges.is_empty() {
                break;
            }
            for (a, c) in merges {
                db.queue.push_back(Fact::Eq(a, c));
            }
            db.saturate();
            if mode == Mode::Choose {
                db.choose();
            }
        }
        if db.clash.is_none() {
            db.data_checks();
        }
        db
    }

    fn find(&self, mut t: u32) -> u32 {
        while self.parent[t as usize] != t {
            t = self.parent[t as usize];
        }
        t
    }

    fn saturate(&mut self) {
        while let Some(f) = self.queue.pop_front() {
            match f {
                Fact::Term(t) => {
                    let t = self.find(t);
                    if self.live[t as usize] {
                        continue;
                    }
                    self.live[t as usize] = true;
                    self.domain.push(t);
                    for k in 0..self.top_rules.len() {
                        let (r, i) = self.top_rules[k];
                        if let BAtom::Top(v) = self.rules[r].body[i] {
                            self.fire(r, Some((v, t, None)));
                        }
                    }
                }
                Fact::Class(c, t) => {
                    let t = self.find(t);
                    if !self.unary.insert((c, t)) {
                        continue;
                    }
                    self.facts += 1;
                    self.by_class[c as usize].push(t);
                    self.term_classes[t as usize].push(c);
                    if !self.live[t as usize] {
                        self.queue.push_back(Fact::Term(t));
                    }
                    for k in 0..self.class_rules[c as usize].len() {
                        let (r, i) = self.class_rules[c as usize][k];
                        if let BAtom::Class(_, v) = self.rules[r].body[i] {
                            self.fire(r, Some((v, t, None)));
                        }
                    }
                }
                Fact::Role(r, s, o) => {
                    let (s, o) = (self.find(s), self.find(o));
                    if !self.binary.insert((r, s, o)) {
                        continue;
                    }
                    self.facts += 1;
                    self.by_role[r as usize].push((s, o));
                    self.fwd.entry((r, s)).or_default().push(o);
                    self.bwd.entry((r, o)).or_default().push(s);
                    self.term_roles[s as usize].push((r, s, o));
                    if o != s {
                        self.term_roles[o as usize].push((r, s, o));
                    }
                    for t in [s, o] {
                        if !self.live[t as usize] {
                            self.queue.push_back(Fact::Term(t));
                        }
                    }
                    for k in 0..self.role_rules[r as usize].len() {
                        let (rule, i) = self.role_rules[r as usize][k];
                        if let BAtom::Role(role, a, b) = self.rules[rule].body[i] {
                            let (x, y) = if role.inv { (o, s) } else { (s, o) };
                            if a == b && x != y {
                                continue;
                            }
                            self.fire(rule, Some((a, x, Some((b, y)))));
                        }
                    }
                }
                Fact::Eq(a, b) => self.merge(a, b),
            }
        }
    }

    fn merge(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        if a == b {
            return;
        }
        let (keep, gone) = if self.members[a as usize].len() >= self.members[b as usize].len() {
            (a, b)
        } else {
            (b, a)
        };
        self.parent[gone as usize] = keep;
        let moved = std::mem::take(&mut self.members[gone as usize]);
        self.members[keep as usize].extend(moved);
        let gone_different = std::mem::take(&mut self.different[gone as usize]);
        self.different[keep as usize].extend(gone_different);
        if self.different[keep as usize]
            .iter()
            .any(|&d| self.find(d) == keep)
        {
            self.contradiction(keep, "individuals stated to be different are the same");
        }
        if self.live[gone as usize] && !self.live[keep as usize] {
            self.queue.push_back(Fact::Term(keep));
        }
        for c in std::mem::take(&mut self.term_classes[gone as usize]) {
            self.queue.push_back(Fact::Class(c, keep));
        }
        for (r, s, o) in std::mem::take(&mut self.term_roles[gone as usize]) {
            let s = if s == gone { keep } else { s };
            let o = if o == gone { keep } else { o };
            self.queue.push_back(Fact::Role(r, s, o));
        }
    }

    fn name(&self, t: u32) -> String {
        let t = self.find(t);
        let m = &self.members[t as usize];
        let best = m
            .iter()
            .find(|&&x| matches!(self.b.terms[x as usize], TermKind::Named(_)))
            .or_else(|| m.first())
            .copied()
            .unwrap_or(t);
        match &self.b.terms[best as usize] {
            TermKind::Named(n) => Iri(n.as_str()).to_string(),
            TermKind::Anonymous(b) => b.to_string(),
            TermKind::Skolem(_) => "an individual an existential requires".to_owned(),
        }
    }

    fn contradiction(&mut self, t: u32, why: &str) {
        if self.clash.is_none() {
            self.clash = Some(format!("{}: {why}", self.name(t)));
        }
    }

    /// Fire rule `r` from a fact matched to one of its atoms, or from nothing.
    fn fire(&mut self, r: usize, start: Start) {
        let rule = &self.rules[r];
        let mut binding: Vec<Option<u32>> = vec![None; rule.vars as usize];
        let mut done = vec![false; rule.body.len()];
        if let Some((v, t, second)) = start {
            binding[v as usize] = Some(t);
            if let Some((w, u)) = second {
                if binding[w as usize].is_some_and(|x| x != u) {
                    return;
                }
                binding[w as usize] = Some(u);
            }
        }
        let mut results = Vec::new();
        self.join(rule, &mut done, &mut binding, &mut results);
        for b in results {
            self.apply(r, &b);
        }
    }

    fn bind(
        &self,
        rule: &Rule,
        v: u8,
        t: u32,
        done: &mut [bool],
        binding: &mut [Option<u32>],
        out: &mut Vec<Vec<u32>>,
    ) {
        let old = binding[v as usize];
        binding[v as usize] = Some(t);
        self.join(rule, done, binding, out);
        binding[v as usize] = old;
    }

    fn is_named(&self, t: u32) -> bool {
        self.members[t as usize]
            .iter()
            .any(|&m| matches!(self.b.terms[m as usize], TermKind::Named(_)))
    }

    #[allow(clippy::too_many_lines, reason = "one arm per kind of body atom")]
    fn join(
        &self,
        rule: &Rule,
        done: &mut [bool],
        binding: &mut [Option<u32>],
        out: &mut Vec<Vec<u32>>,
    ) {
        // The next atom: one that only checks, then one that binds from a bound variable,
        // then one that has to scan.
        let bound = |v: u8, binding: &[Option<u32>]| binding[v as usize].is_some();
        let cost = |a: &BAtom, binding: &[Option<u32>]| -> u8 {
            match a {
                BAtom::Class(_, v) | BAtom::Top(v) | BAtom::Named(v) | BAtom::IsConst(v, _)
                    if bound(*v, binding) =>
                {
                    0
                }
                BAtom::Role(_, x, y) if bound(*x, binding) && bound(*y, binding) => 0,
                BAtom::IsConst(..) => 1,
                BAtom::Role(_, x, y) if bound(*x, binding) || bound(*y, binding) => 2,
                BAtom::Class(..) => 3,
                BAtom::Named(_) => 4,
                BAtom::Top(_) => 5,
                BAtom::Role(..) => 6,
            }
        };
        let next = (0..rule.body.len())
            .filter(|&i| !done[i])
            .min_by_key(|&i| cost(&rule.body[i], binding));
        let Some(i) = next else {
            if binding.iter().all(Option::is_some) {
                out.push(binding.iter().map(|b| b.unwrap_or(0)).collect());
            }
            return;
        };
        done[i] = true;
        match &rule.body[i] {
            BAtom::Class(c, v) => {
                if let Some(t) = binding[*v as usize] {
                    if self.unary.contains(&(*c, t)) {
                        self.join(rule, done, binding, out);
                    }
                } else {
                    let mut seen = FxHashSet::default();
                    for &t in &self.by_class[*c as usize] {
                        let t = self.find(t);
                        if seen.insert(t) && self.unary.contains(&(*c, t)) {
                            self.bind(rule, *v, t, done, binding, out);
                        }
                    }
                }
            }
            BAtom::Role(prop, a, b) => {
                let (sv, ov) = if prop.inv { (*b, *a) } else { (*a, *b) };
                match (binding[sv as usize], binding[ov as usize]) {
                    (Some(s), Some(o)) => {
                        if self.binary.contains(&(prop.id, s, o)) {
                            self.join(rule, done, binding, out);
                        }
                    }
                    (Some(s), None) => {
                        let mut seen = FxHashSet::default();
                        for &o in self.fwd.get(&(prop.id, s)).map_or(&[][..], Vec::as_slice) {
                            let o = self.find(o);
                            if seen.insert(o) && self.binary.contains(&(prop.id, s, o)) {
                                self.bind(rule, ov, o, done, binding, out);
                            }
                        }
                    }
                    (None, Some(o)) => {
                        let mut seen = FxHashSet::default();
                        for &s in self.bwd.get(&(prop.id, o)).map_or(&[][..], Vec::as_slice) {
                            let s = self.find(s);
                            if seen.insert(s) && self.binary.contains(&(prop.id, s, o)) {
                                self.bind(rule, sv, s, done, binding, out);
                            }
                        }
                    }
                    (None, None) => {
                        let mut seen = FxHashSet::default();
                        for &(s, o) in &self.by_role[prop.id as usize] {
                            let (s, o) = (self.find(s), self.find(o));
                            if (sv == ov && s != o)
                                || !seen.insert((s, o))
                                || !self.binary.contains(&(prop.id, s, o))
                            {
                                continue;
                            }
                            let (old_s, old_o) = (binding[sv as usize], binding[ov as usize]);
                            binding[sv as usize] = Some(s);
                            binding[ov as usize] = Some(o);
                            self.join(rule, done, binding, out);
                            binding[sv as usize] = old_s;
                            binding[ov as usize] = old_o;
                        }
                    }
                }
            }
            BAtom::Top(v) => {
                if binding[*v as usize].is_some() {
                    self.join(rule, done, binding, out);
                } else {
                    let mut seen = FxHashSet::default();
                    for &t in &self.domain {
                        let t = self.find(t);
                        if seen.insert(t) {
                            self.bind(rule, *v, t, done, binding, out);
                        }
                    }
                }
            }
            BAtom::IsConst(v, c) => {
                let c = self.find(*c);
                match binding[*v as usize] {
                    Some(t) if t == c => self.join(rule, done, binding, out),
                    Some(_) => {}
                    None => self.bind(rule, *v, c, done, binding, out),
                }
            }
            BAtom::Named(v) => {
                if let Some(t) = binding[*v as usize] {
                    if self.is_named(t) {
                        self.join(rule, done, binding, out);
                    }
                } else {
                    let mut seen = FxHashSet::default();
                    for &t in &self.domain {
                        let t = self.find(t);
                        if seen.insert(t) && self.is_named(t) {
                            self.bind(rule, *v, t, done, binding, out);
                        }
                    }
                }
            }
        }
        done[i] = false;
    }

    fn apply(&mut self, r: usize, b: &[u32]) {
        let rule = &self.rules[r];
        if rule.head.is_empty() {
            let why = match rule.origin {
                Some(ix) => format!("this contradicts {}", self.o.axioms[ix]),
                None => "the axioms rule this out".to_owned(),
            };
            self.contradiction(b[0], &why);
            return;
        }
        if self.mode == Mode::Choose && rule.head.len() > 1 {
            self.deferred.push((r, b.to_vec()));
            return;
        }
        self.assert_literals(r, b, &rule.head);
    }

    fn assert_literals(&mut self, _r: usize, b: &[u32], head: &[HLit]) {
        let mut facts = Vec::new();
        for h in head {
            match h {
                HLit::Class(c, v) => facts.push(Fact::Class(*c, b[*v as usize])),
                HLit::Role(role, x, y) => {
                    let (x, y) = (b[*x as usize], b[*y as usize]);
                    let (s, o) = if role.inv { (y, x) } else { (x, y) };
                    facts.push(Fact::Role(role.id, s, o));
                }
                HLit::Eq(x, y) => facts.push(Fact::Eq(b[*x as usize], b[*y as usize])),
                HLit::EqConst(x, t) => facts.push(Fact::Eq(b[*x as usize], *t)),
                HLit::Exists {
                    role,
                    filler,
                    skolems,
                } => {
                    if self.mode == Mode::Lower {
                        continue;
                    }
                    for &k in skolems {
                        facts.push(Fact::Term(k));
                        if let Some(f) = filler {
                            facts.push(Fact::Class(*f, k));
                        }
                        let (s, o) = if role.inv { (k, b[0]) } else { (b[0], k) };
                        facts.push(Fact::Role(role.id, s, o));
                    }
                }
                HLit::DataMax(..) => {}
            }
        }
        self.queue.extend(facts);
    }

    /// Whether `fact` would satisfy a contradiction clause together with what this database
    /// already holds: then, if the ontology is consistent, it does not hold. Used on the lower
    /// bound's database to take impossible facts out of the upper bound.
    fn rules_out(&self, fact: Fact) -> bool {
        for rule in self.rules {
            if !rule.head.is_empty() {
                continue;
            }
            for (i, atom) in rule.body.iter().enumerate() {
                let mut binding: Vec<Option<u32>> = vec![None; rule.vars as usize];
                let matched = match (atom, fact) {
                    (BAtom::Class(c, v), Fact::Class(d, t)) if *c == d => {
                        binding[*v as usize] = Some(self.find(t));
                        true
                    }
                    (BAtom::Role(role, a, b), Fact::Role(r, s, o)) if role.id == r => {
                        let (x, y) = if role.inv { (o, s) } else { (s, o) };
                        let (x, y) = (self.find(x), self.find(y));
                        if a == b && x != y {
                            false
                        } else {
                            binding[*a as usize] = Some(x);
                            binding[*b as usize] = Some(y);
                            true
                        }
                    }
                    _ => false,
                };
                if !matched {
                    continue;
                }
                let mut done = vec![false; rule.body.len()];
                done[i] = true;
                let mut out = Vec::new();
                self.join(rule, &mut done, &mut binding, &mut out);
                if !out.is_empty() {
                    return true;
                }
            }
        }
        false
    }

    /// Under [`Mode::Choose`]: satisfy each disjunctive clause by a disjunct that already
    /// holds, or else its first, saturating after each round, until every one is satisfied.
    fn choose(&mut self) {
        while !self.deferred.is_empty() {
            let pending = std::mem::take(&mut self.deferred);
            let mut chose = false;
            for (r, b) in pending {
                let head = &self.rules[r].head;
                if head.iter().any(|h| self.holds(h, &b)) {
                    continue;
                }
                let first = head
                    .iter()
                    .find(|h| !matches!(h, HLit::DataMax(..)))
                    .cloned();
                if let Some(h) = first {
                    self.assert_literals(r, &b, std::slice::from_ref(&h));
                    chose = true;
                }
            }
            if !chose {
                break;
            }
            self.saturate();
        }
    }

    /// Whether a head literal already holds under a binding.
    fn holds(&self, h: &HLit, b: &[u32]) -> bool {
        let t = |v: &u8| self.find(b[*v as usize]);
        match h {
            HLit::Class(c, v) => self.unary.contains(&(*c, t(v))),
            HLit::Role(role, x, y) => {
                let (s, o) = if role.inv { (t(y), t(x)) } else { (t(x), t(y)) };
                self.binary.contains(&(role.id, s, o))
            }
            HLit::Eq(x, y) => t(x) == t(y),
            HLit::EqConst(x, c) => t(x) == self.find(*c),
            HLit::Exists {
                role,
                filler,
                skolems,
            } => {
                let x = self.find(b[0]);
                let next = if role.inv {
                    self.bwd.get(&(role.id, x))
                } else {
                    self.fwd.get(&(role.id, x))
                };
                let found: FxHashSet<u32> = next
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|&y| self.find(y))
                    .filter(|&y| filler.is_none_or(|f| self.unary.contains(&(f, y))))
                    .collect();
                found.len() >= skolems.len().max(1)
            }
            HLit::DataMax(..) => true,
        }
    }

    /// The pairs of named individuals a key over data properties makes the same: members of
    /// its class with a common value for each key data property, compared by value, and a
    /// common successor for each key object property.
    fn key_merges(&self) -> Vec<(u32, u32)> {
        let b = self.b;
        if b.data_keys.is_empty() {
            return Vec::new();
        }
        let mut values: FxHashMap<(u32, u32), FxHashSet<String>> = FxHashMap::default();
        for (d, t, v) in &b.data_values {
            let rep = self.find(*t);
            for &e in &b.data_supers[*d as usize] {
                values.entry((rep, e)).or_default().insert(value_key(v));
            }
        }
        let mut merges = Vec::new();
        for (class, roles, dps) in &b.data_keys {
            let members: Vec<u32> = {
                let mut seen = FxHashSet::default();
                self.domain
                    .iter()
                    .map(|&t| self.find(t))
                    .filter(|&t| seen.insert(t) && self.is_named(t))
                    .filter(|&t| class.is_none_or(|c| self.unary.contains(&(c, t))))
                    .collect()
            };
            // Bucket by the first data property's values, then compare within a bucket.
            let mut buckets: FxHashMap<&String, Vec<u32>> = FxHashMap::default();
            for &t in &members {
                if let Some(vs) = values.get(&(t, dps[0])) {
                    for v in vs {
                        buckets.entry(v).or_default().push(t);
                    }
                }
            }
            let successors = |t: u32, r: Role| -> FxHashSet<u32> {
                let list = if r.inv {
                    self.bwd.get(&(r.id, t))
                } else {
                    self.fwd.get(&(r.id, t))
                };
                list.map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|&y| self.find(y))
                    .collect()
            };
            for group in buckets.values() {
                for (i, &x) in group.iter().enumerate() {
                    for &y in &group[i + 1..] {
                        if x == y || self.find(x) == self.find(y) {
                            continue;
                        }
                        let data_match = dps[1..].iter().all(|&d| {
                            match (values.get(&(x, d)), values.get(&(y, d))) {
                                (Some(a), Some(c)) => !a.is_disjoint(c),
                                _ => false,
                            }
                        });
                        let object_match = roles
                            .iter()
                            .all(|&r| !successors(x, r).is_disjoint(&successors(y, r)));
                        if data_match && object_match {
                            merges.push((x, y));
                        }
                    }
                }
            }
        }
        merges
    }

    /// Functional data properties and maximum data cardinalities, values compared by value.
    fn data_checks(&mut self) {
        let b = self.b;
        let mut values: FxHashMap<(u32, u32), Vec<&Literal>> = FxHashMap::default();
        for (d, t, v) in &b.data_values {
            let rep = self.find(*t);
            for &e in &b.data_supers[*d as usize] {
                values.entry((rep, e)).or_default().push(v);
            }
        }
        let distinct = |vs: &[&Literal], t: Option<&NamedNode>| -> usize {
            vs.iter()
                .filter(|v| t.is_none_or(|t| value_in(v, t)))
                .map(|v| value_key(v))
                .collect::<FxHashSet<_>>()
                .len()
        };
        let mut found: Option<(u32, String)> = None;
        let mut keys: Vec<&(u32, u32)> = values.keys().collect();
        keys.sort_unstable();
        for &&(rep, d) in &keys {
            if b.functional_data.contains(&d) && distinct(&values[&(rep, d)], None) > 1 {
                let property = Iri(b.data_props[d as usize].as_str()).to_string();
                found = Some((
                    rep,
                    format!("two different values for the functional data property {property}"),
                ));
                break;
            }
        }
        if found.is_none() {
            'rules: for rule in self.rules {
                let [HLit::DataMax(n, d, t)] = rule.head.as_slice() else {
                    continue;
                };
                let mut results = Vec::new();
                let mut binding = vec![None; rule.vars as usize];
                let mut done = vec![false; rule.body.len()];
                self.join(rule, &mut done, &mut binding, &mut results);
                for bnd in results {
                    let rep = self.find(bnd[0]);
                    let count = values
                        .get(&(rep, *d))
                        .map_or(0, |vs| distinct(vs, t.as_ref()));
                    if count > *n as usize {
                        let property = Iri(b.data_props[*d as usize].as_str()).to_string();
                        found = Some((
                            rep,
                            format!("{count} values for {property}, which allows at most {n}"),
                        ));
                        break 'rules;
                    }
                }
            }
        }
        if let Some((rep, why)) = found {
            self.contradiction(rep, &why);
        }
    }

    fn individual(&self, t: u32) -> Option<Individual> {
        match &self.b.terms[t as usize] {
            TermKind::Named(n) => Some(Individual::Named(n.clone())),
            TermKind::Anonymous(b) => Some(Individual::Anonymous(b.clone())),
            TermKind::Skolem(_) => None,
        }
    }

    fn subject(&self, t: u32) -> NamedOrBlankNode {
        match &self.b.terms[t as usize] {
            TermKind::Named(n) => n.clone().into(),
            TermKind::Anonymous(b) => b.clone().into(),
            TermKind::Skolem(k) => NamedNode::new_unchecked(format!("{SKOLEM_PREFIX}{k}")).into(),
        }
    }

    fn object(&self, t: u32) -> Term {
        match self.subject(t) {
            NamedOrBlankNode::NamedNode(n) => n.into(),
            NamedOrBlankNode::BlankNode(b) => b.into(),
        }
    }

    fn model(&self) -> Model {
        let b = self.b;
        let mut reps: Vec<u32> = self
            .domain
            .iter()
            .map(|&t| self.find(t))
            .collect::<FxHashSet<_>>()
            .into_iter()
            .collect();
        reps.sort_unstable();
        let key = |i: &Individual| i.to_string();
        let rdf_type = NamedNode::new_unchecked(RDF_TYPE);
        let mut m = Model {
            clash: self.clash.clone(),
            facts: self.facts,
            ..Model::default()
        };
        for &t in &reps {
            let members = &self.members[t as usize];
            let names: Vec<Individual> =
                members.iter().filter_map(|&x| self.individual(x)).collect();
            if names.len() > 1 {
                let mut set = names;
                set.sort_by_key(key);
                m.same.push(set);
            }
            for &c in &self.term_classes[t as usize] {
                let Some(class) = b.classes[c as usize].as_ref() else {
                    continue;
                };
                for &x in members {
                    if let Some(i) = self.individual(x) {
                        m.classes.push((i, class.clone()));
                    }
                    m.triples.push(Triple::new(
                        self.subject(x),
                        rdf_type.clone(),
                        class.clone(),
                    ));
                }
            }
            for &(r, s, o) in &self.term_roles[t as usize] {
                if s != t {
                    continue; // each assertion once, from its subject
                }
                let property = &b.roles[r as usize];
                let o = self.find(o);
                for &x in members {
                    for &y in &self.members[o as usize] {
                        if let (Some(i), Some(j)) = (self.individual(x), self.individual(y)) {
                            m.properties.push((i, property.clone(), j));
                        }
                        m.triples.push(Triple::new(
                            self.subject(x),
                            property.clone(),
                            self.object(y),
                        ));
                    }
                }
            }
        }
        for (d, t, v) in &b.data_values {
            let rep = self.find(*t);
            for &x in &self.members[rep as usize] {
                m.triples.push(Triple::new(
                    self.subject(x),
                    b.data_props[*d as usize].clone(),
                    v.clone(),
                ));
            }
        }
        m.classes
            .sort_by(|a, b| (key(&a.0), a.1.as_str()).cmp(&(key(&b.0), b.1.as_str())));
        m.classes.dedup();
        m.properties.sort_by(|a, b| {
            (key(&a.0), a.1.as_str(), key(&a.2)).cmp(&(key(&b.0), b.1.as_str(), key(&b.2)))
        });
        m.properties.dedup();
        m.same
            .sort_by_key(|s| s.iter().map(key).collect::<Vec<_>>());
        m
    }
}
