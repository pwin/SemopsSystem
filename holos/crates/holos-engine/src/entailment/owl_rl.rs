//! OWL 2 RL, materialised: the OWL 2 RL/RDF rules of the OWL 2 Profiles recommendation
//! (§4.3, tables 4 to 9), over the store's encoded triples, as the parent module does RDFS.
//!
//! Everything is read into memory, the closure computed there, and only what is new written
//! back, into the entailment graph. The closure includes RDFS's: the rules below cover
//! rdfs2, 3, 5, 7, 9 and 11 under their OWL names (`prp-dom`, `prp-rng`, `scm-spo`,
//! `prp-spo1`, `cax-sco`, `scm-sco`), and rdfs6, 10 and 12 and the `rdf:reifies` range are
//! taken from the parent module unchanged.
//!
//! # Shape
//!
//! RDFS can read its schema once, because none of its data rules produce schema. OWL RL's
//! do — `owl:sameAs` between two classes merges what is said about them — and its schema
//! rules are more than two transitive closures. So the closure runs in two stages, repeated
//! until neither adds anything:
//!
//! 1. The schema rules (`scm-*`, and `cls-oo`, `cls-thing`, `cls-nothing1`), to their own
//!    fixpoint. They range over classes and properties, which is the small part of a graph.
//! 2. The data rules, semi-naively: each round joins only what the last one produced with
//!    everything known, through indexes on subject, object, predicate and the pairs. A data
//!    rule that produces schema sends the closure back to stage 1, and stage 2 then starts
//!    over against the new schema. `prp-key`, which compares every instance of a class with
//!    every other, runs when a round produces nothing.
//!
//! # What is left out
//!
//! - `eq-ref`, every term `owl:sameAs` itself. It is bounded by the size of the *data*, and
//!   rdfs4 is left out of the RDFS closure for the same reason.
//! - `prp-ap` and `dt-type1`, the declarations of the built-in annotation properties and
//!   datatypes: axioms, and RDFS does not materialise its own either.
//! - `dt-type2`, `dt-eq` and `dt-diff`, which are statements about literals: RDF cannot put
//!   one in subject position. Where they matter, for two values of a functional data property
//!   or of a maximum cardinality of 1, the comparison is made directly: see below.
//! - Any conclusion with a literal as its subject or a non-IRI as its predicate, for the same
//!   reason: true, and not writable. `cls-svf1` with a datatype as the filler still applies,
//!   by reading the literal's own datatype rather than a `rdf:type` statement about it.
//!
//! # Inconsistencies
//!
//! The rules whose conclusion is `false` (`eq-diff1` to `3`, `prp-irp`, `prp-asyp`,
//! `prp-pdw`, `prp-adp`, `prp-npa1` and `2`, `cls-nothing2`, `cls-com`, `cls-maxc1`,
//! `cls-maxqc1` and `2`, `cax-dw`, `cax-adc`, `dt-not-type`) are evaluated once the closure is
//! complete, and each match is a [`Clash`]. Nothing about a clash stops the closure.
//!
//! So are three that need literals compared by value (#118). Two values of a functional
//! property, or of a property with a maximum cardinality of 1, are `owl:sameAs` by `prp-fp`
//! and `cls-maxc2`; two literals with different values are `owl:differentFrom` by `dt-diff`;
//! and `eq-diff1` makes that `false`. RDF cannot hold those statements about literals, so the
//! clash is reported directly, as `prp-fp` or `cls-maxc2`, comparing values as
//! [`holos_owl::literal::value_key`] does: `1` and `"01"^^xsd:integer` are one value. An
//! ill-typed literal, such as `"abc"^^xsd:integer`, is `dt-not-type`.
//!
//! # Cost
//!
//! Everything in the store is held in memory five times over, once per index. `owl:sameAs`
//! is the expensive part: the `eq-rep-*` rules copy every statement about a term to each
//! term it is the same as, so a clique of `n` names multiplies what is said about it by `n`.
//! The budget is what stops that, as it stops a deep hierarchy under RDFS.

use super::{Clash, Premise, PremiseStatus, Rdfs, Triple};
use crate::{Engine, EngineError};
use holos_core::{vocab, Tag, TermId};
use rustc_hash::{FxHashMap, FxHashSet};

/// How many clashes a report lists; [`super::Report::clash_count`] counts them all.
pub const MAX_CLASHES: usize = 1000;

const OWL: &str = "http://www.w3.org/2002/07/owl#";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const RDFS: &str = "http://www.w3.org/2000/01/rdf-schema#";

/// What [`closure`] found.
pub(super) struct Closure {
    /// What the closure adds, in the order it was derived.
    pub fresh: Vec<Triple>,
    pub rounds: usize,
    pub clashes: Vec<Clash>,
    pub clash_count: usize,
}

/// The vocabulary. The terms the rules conclude with are all in the well-known table; the
/// ones that only appear in their premises are looked up in the store, and a term the store
/// has never seen is in no triple, so the rules that need it cannot fire.
struct Vocab {
    ty: TermId,
    sco: TermId,
    spo: TermId,
    eqc: TermId,
    eqp: TermId,
    domain: TermId,
    range: TermId,
    same_as: TermId,
    different_from: TermId,
    inverse_of: TermId,
    disjoint_with: TermId,
    thing: TermId,
    nothing: TermId,
    class: TermId,
    object_property: TermId,
    datatype_property: TermId,
    functional: TermId,
    inverse_functional: TermId,
    symmetric: TermId,
    transitive: TermId,
    first: TermId,
    rest: TermId,
    nil: TermId,
    literal: Option<TermId>,
    asymmetric: Option<TermId>,
    irreflexive: Option<TermId>,
    property_disjoint_with: Option<TermId>,
    property_chain_axiom: Option<TermId>,
    has_key: Option<TermId>,
    on_property: Option<TermId>,
    on_class: Option<TermId>,
    some_values_from: Option<TermId>,
    all_values_from: Option<TermId>,
    has_value: Option<TermId>,
    max_cardinality: Option<TermId>,
    max_qualified_cardinality: Option<TermId>,
    intersection_of: Option<TermId>,
    union_of: Option<TermId>,
    one_of: Option<TermId>,
    complement_of: Option<TermId>,
    members: Option<TermId>,
    distinct_members: Option<TermId>,
    all_different: Option<TermId>,
    all_disjoint_classes: Option<TermId>,
    all_disjoint_properties: Option<TermId>,
    source_individual: Option<TermId>,
    assertion_property: Option<TermId>,
    target_individual: Option<TermId>,
    target_value: Option<TermId>,
}

impl Vocab {
    fn new(engine: &Engine) -> Result<Self, EngineError> {
        let table = |iri: String| {
            vocab::encode_iri(&iri).ok_or_else(|| {
                EngineError::Io(std::io::Error::other(format!(
                    "{iri} is missing from the well-known table"
                )))
            })
        };
        let owl = |local: &str| table(format!("{OWL}{local}"));
        let seen = |iri: String| -> Result<Option<TermId>, EngineError> {
            Ok(engine
                .store()
                .lookup_term(oxrdf::NamedNodeRef::new_unchecked(&iri).into())?)
        };
        let owl_seen = |local: &str| seen(format!("{OWL}{local}"));
        Ok(Self {
            ty: table(format!("{RDF}type"))?,
            sco: table(format!("{RDFS}subClassOf"))?,
            spo: table(format!("{RDFS}subPropertyOf"))?,
            eqc: owl("equivalentClass")?,
            eqp: owl("equivalentProperty")?,
            domain: table(format!("{RDFS}domain"))?,
            range: table(format!("{RDFS}range"))?,
            same_as: owl("sameAs")?,
            different_from: owl("differentFrom")?,
            inverse_of: owl("inverseOf")?,
            disjoint_with: owl("disjointWith")?,
            thing: owl("Thing")?,
            nothing: owl("Nothing")?,
            class: owl("Class")?,
            object_property: owl("ObjectProperty")?,
            datatype_property: owl("DatatypeProperty")?,
            functional: owl("FunctionalProperty")?,
            inverse_functional: owl("InverseFunctionalProperty")?,
            symmetric: owl("SymmetricProperty")?,
            transitive: owl("TransitiveProperty")?,
            first: table(format!("{RDF}first"))?,
            rest: table(format!("{RDF}rest"))?,
            nil: table(format!("{RDF}nil"))?,
            literal: seen(format!("{RDFS}Literal"))?,
            asymmetric: owl_seen("AsymmetricProperty")?,
            irreflexive: owl_seen("IrreflexiveProperty")?,
            property_disjoint_with: owl_seen("propertyDisjointWith")?,
            property_chain_axiom: owl_seen("propertyChainAxiom")?,
            has_key: owl_seen("hasKey")?,
            on_property: owl_seen("onProperty")?,
            on_class: owl_seen("onClass")?,
            some_values_from: owl_seen("someValuesFrom")?,
            all_values_from: owl_seen("allValuesFrom")?,
            has_value: owl_seen("hasValue")?,
            max_cardinality: owl_seen("maxCardinality")?,
            max_qualified_cardinality: owl_seen("maxQualifiedCardinality")?,
            intersection_of: owl_seen("intersectionOf")?,
            union_of: owl_seen("unionOf")?,
            one_of: owl_seen("oneOf")?,
            complement_of: owl_seen("complementOf")?,
            members: owl_seen("members")?,
            distinct_members: owl_seen("distinctMembers")?,
            all_different: owl_seen("AllDifferent")?,
            all_disjoint_classes: owl_seen("AllDisjointClasses")?,
            all_disjoint_properties: owl_seen("AllDisjointProperties")?,
            source_individual: owl_seen("sourceIndividual")?,
            assertion_property: owl_seen("assertionProperty")?,
            target_individual: owl_seen("targetIndividual")?,
            target_value: owl_seen("targetValue")?,
        })
    }

    /// Whether a new triple can change what [`Schema::build`] reads.
    fn is_schema(&self, (_, p, o): Triple) -> bool {
        let fixed = [
            self.sco,
            self.spo,
            self.eqc,
            self.eqp,
            self.domain,
            self.range,
            self.inverse_of,
            self.disjoint_with,
            self.first,
            self.rest,
        ];
        let seen = [
            self.property_disjoint_with,
            self.property_chain_axiom,
            self.has_key,
            self.on_property,
            self.on_class,
            self.some_values_from,
            self.all_values_from,
            self.has_value,
            self.max_cardinality,
            self.max_qualified_cardinality,
            self.intersection_of,
            self.union_of,
            self.one_of,
            self.complement_of,
            self.members,
            self.distinct_members,
            self.source_individual,
            self.assertion_property,
            self.target_individual,
            self.target_value,
        ];
        if fixed.contains(&p) || seen.contains(&Some(p)) {
            return true;
        }
        if p != self.ty {
            return false;
        }
        let kinds = [
            self.class,
            self.object_property,
            self.datatype_property,
            self.functional,
            self.inverse_functional,
            self.symmetric,
            self.transitive,
        ];
        let seen_kinds = [
            self.asymmetric,
            self.irreflexive,
            self.all_different,
            self.all_disjoint_classes,
            self.all_disjoint_properties,
        ];
        kinds.contains(&o) || seen_kinds.contains(&Some(o))
    }
}

/// Whether a triple can be written: an IRI or blank node as subject, an IRI as predicate.
fn writable((s, p, _): Triple) -> bool {
    s.can_be_subject() && is_predicate(p)
}

fn is_predicate(t: TermId) -> bool {
    matches!(t.tag(), Tag::Iri | Tag::Vocab)
}

/// The closure's working graph, indexed for the joins the rules make.
#[derive(Default)]
struct Graph {
    all: FxHashSet<Triple>,
    sp: FxHashMap<(TermId, TermId), Vec<TermId>>,
    po: FxHashMap<(TermId, TermId), Vec<TermId>>,
    by_s: FxHashMap<TermId, Vec<(TermId, TermId)>>,
    by_o: FxHashMap<TermId, Vec<(TermId, TermId)>>,
    by_p: FxHashMap<TermId, Vec<(TermId, TermId)>>,
}

impl Graph {
    fn insert(&mut self, t: Triple) -> bool {
        if !self.all.insert(t) {
            return false;
        }
        let (s, p, o) = t;
        self.sp.entry((s, p)).or_default().push(o);
        self.po.entry((p, o)).or_default().push(s);
        self.by_s.entry(s).or_default().push((p, o));
        self.by_o.entry(o).or_default().push((s, p));
        self.by_p.entry(p).or_default().push((s, o));
        true
    }

    fn has(&self, s: TermId, p: TermId, o: TermId) -> bool {
        self.all.contains(&(s, p, o))
    }

    fn objects(&self, s: TermId, p: TermId) -> &[TermId] {
        self.sp.get(&(s, p)).map_or(&[], Vec::as_slice)
    }

    fn subjects(&self, p: TermId, o: TermId) -> &[TermId] {
        self.po.get(&(p, o)).map_or(&[], Vec::as_slice)
    }

    /// `(predicate, object)` for every statement about `s`.
    fn about(&self, s: TermId) -> &[(TermId, TermId)] {
        self.by_s.get(&s).map_or(&[], Vec::as_slice)
    }

    /// `(subject, predicate)` for every statement whose object is `o`.
    fn referring(&self, o: TermId) -> &[(TermId, TermId)] {
        self.by_o.get(&o).map_or(&[], Vec::as_slice)
    }

    /// `(subject, object)` for every statement with predicate `p`.
    fn with(&self, p: TermId) -> &[(TermId, TermId)] {
        self.by_p.get(&p).map_or(&[], Vec::as_slice)
    }

    /// `(subject, object)` for `p`, when the store has ever seen `p`.
    fn with_seen(&self, p: Option<TermId>) -> &[(TermId, TermId)] {
        p.map_or(&[], |p| self.with(p))
    }

    /// The members of the RDF list at `head`, or `None` for one that is not a list: a node
    /// without a first or a rest, or a cycle.
    fn list(&self, v: &Vocab, head: TermId) -> Option<Vec<TermId>> {
        let mut members = Vec::new();
        let mut visited = FxHashSet::default();
        let mut node = head;
        while node != v.nil {
            if !visited.insert(node) {
                return None;
            }
            // `owl:sameAs` on a list node can give it a second first or rest; the first one
            // indexed is the one asserted.
            members.push(*self.objects(node, v.first).first()?);
            node = *self.objects(node, v.rest).first()?;
        }
        Some(members)
    }

    /// The lists `x p head` names, for every `x` typed `kind`.
    fn lists_of(&self, v: &Vocab, kind: Option<TermId>, p: Option<TermId>) -> Vec<Vec<TermId>> {
        let (Some(kind), Some(p)) = (kind, p) else {
            return Vec::new();
        };
        self.subjects(v.ty, kind)
            .iter()
            .flat_map(|&x| self.objects(x, p))
            .filter_map(|&head| self.list(v, head))
            .collect()
    }
}

/// The schema, read from the graph once stage 1 has closed it.
#[derive(Default)]
struct Schema {
    super_classes: FxHashMap<TermId, Vec<TermId>>,
    super_props: FxHashMap<TermId, Vec<TermId>>,
    domains: FxHashMap<TermId, Vec<TermId>>,
    ranges: FxHashMap<TermId, Vec<TermId>>,
    inverse: FxHashMap<TermId, Vec<TermId>>,
    symmetric: FxHashSet<TermId>,
    transitive: FxHashSet<TermId>,
    functional: FxHashSet<TermId>,
    inverse_functional: FxHashSet<TermId>,
    /// `(super-property, chain)`, and the positions each property holds in them.
    chains: Vec<(TermId, Vec<TermId>)>,
    chain_index: FxHashMap<TermId, Vec<(usize, usize)>>,
    keys: Vec<(TermId, Vec<TermId>)>,
    /// `(class, members)`, indexed by member and by class.
    intersections: Vec<(TermId, Vec<TermId>)>,
    intersection_by_member: FxHashMap<TermId, Vec<usize>>,
    intersection_by_class: FxHashMap<TermId, Vec<usize>>,
    /// Member class → the unions it is in.
    unions: FxHashMap<TermId, Vec<TermId>>,
    /// Property → `(restriction, filler)`; filler class → `(restriction, property)`.
    svf_by_p: FxHashMap<TermId, Vec<(TermId, TermId)>>,
    svf_by_c: FxHashMap<TermId, Vec<(TermId, TermId)>>,
    /// Restriction → `(property, filler)`; property → `(restriction, filler)`.
    avf_by_r: FxHashMap<TermId, Vec<(TermId, TermId)>>,
    avf_by_p: FxHashMap<TermId, Vec<(TermId, TermId)>>,
    /// Restriction → `(property, value)`; `(property, value)` → restrictions.
    hv_by_r: FxHashMap<TermId, Vec<(TermId, TermId)>>,
    hv_by_pv: FxHashMap<(TermId, TermId), Vec<TermId>>,
    /// Maximum cardinality 1: restriction → `(property, class)`, property → `(restriction,
    /// class)`, class → `(restriction, property)`. No class means any (`owl:Thing`).
    max1_by_r: FxHashMap<TermId, Vec<(TermId, Option<TermId>)>>,
    max1_by_p: FxHashMap<TermId, Vec<(TermId, Option<TermId>)>>,
    max1_by_class: FxHashMap<TermId, Vec<(TermId, TermId)>>,
    // Read only to find clashes.
    max0: Vec<(TermId, TermId, Option<TermId>)>,
    asymmetric: FxHashSet<TermId>,
    irreflexive: FxHashSet<TermId>,
    disjoint_classes: FxHashSet<(TermId, TermId)>,
    disjoint_props: FxHashSet<(TermId, TermId)>,
    complements: Vec<(TermId, TermId)>,
    all_different: Vec<Vec<TermId>>,
    /// `(source, property, target)` of each negative property assertion.
    npa: Vec<(TermId, TermId, TermId)>,
}

/// An unordered pair, so a symmetric fact is held once.
fn pair(a: TermId, b: TermId) -> (TermId, TermId) {
    if a.to_raw() <= b.to_raw() {
        (a, b)
    } else {
        (b, a)
    }
}

/// A literal's value as a whole number: a cardinality.
fn cardinality(engine: &Engine, id: TermId) -> Option<u64> {
    match engine.store().decode_term(id).ok()?? {
        oxrdf::Term::Literal(l) => l.value().trim().parse().ok(),
        _ => None,
    }
}

impl Schema {
    #[allow(
        clippy::too_many_lines,
        reason = "one reading per kind of axiom the rules consult"
    )]
    fn build(g: &Graph, v: &Vocab, rdfs: &Rdfs, engine: &Engine) -> Self {
        let mut s = Self::default();
        let add = |map: &mut FxHashMap<TermId, Vec<TermId>>, k: TermId, x: TermId| {
            map.entry(k).or_default().push(x);
        };
        // Self-loops entail nothing, and fed back they rewrite every triple to itself.
        for &(a, b) in g.with(v.sco) {
            if a != b {
                add(&mut s.super_classes, a, b);
            }
        }
        for &(a, b) in g.with(v.spo) {
            if a != b {
                add(&mut s.super_props, a, b);
            }
        }
        for &(p, c) in g.with(v.domain) {
            add(&mut s.domains, p, c);
        }
        for &(p, c) in g.with(v.range) {
            add(&mut s.ranges, p, c);
        }
        // RDF 1.2: `rdf:reifies` has range `rdfs:Proposition`, as under RDFS.
        add(&mut s.ranges, rdfs.reifies, rdfs.proposition);
        for &(a, b) in g.with(v.inverse_of) {
            add(&mut s.inverse, a, b);
            add(&mut s.inverse, b, a);
        }
        let typed = |kind: TermId| -> FxHashSet<TermId> {
            g.subjects(v.ty, kind).iter().copied().collect()
        };
        s.symmetric = typed(v.symmetric);
        s.transitive = typed(v.transitive);
        s.functional = typed(v.functional);
        s.inverse_functional = typed(v.inverse_functional);
        s.asymmetric = v.asymmetric.map(typed).unwrap_or_default();
        s.irreflexive = v.irreflexive.map(typed).unwrap_or_default();

        for &(q, head) in g.with_seen(v.property_chain_axiom) {
            if let Some(chain) = g.list(v, head).filter(|c| !c.is_empty()) {
                let index = s.chains.len();
                for (position, &p) in chain.iter().enumerate() {
                    s.chain_index.entry(p).or_default().push((index, position));
                }
                s.chains.push((q, chain));
            }
        }
        for &(c, head) in g.with_seen(v.has_key) {
            if let Some(props) = g.list(v, head).filter(|k| !k.is_empty()) {
                s.keys.push((c, props));
            }
        }
        for &(c, head) in g.with_seen(v.intersection_of) {
            if let Some(members) = g.list(v, head) {
                let index = s.intersections.len();
                for &m in &members {
                    s.intersection_by_member.entry(m).or_default().push(index);
                }
                s.intersection_by_class.entry(c).or_default().push(index);
                s.intersections.push((c, members));
            }
        }
        for &(c, head) in g.with_seen(v.union_of) {
            for m in g.list(v, head).unwrap_or_default() {
                add(&mut s.unions, m, c);
            }
        }
        for &(c1, c2) in g.with_seen(v.complement_of) {
            s.complements.push((c1, c2));
        }

        for &(r, p) in g.with_seen(v.on_property) {
            for &c in v.some_values_from.map_or(&[][..], |f| g.objects(r, f)) {
                s.svf_by_p.entry(p).or_default().push((r, c));
                if c != v.thing {
                    s.svf_by_c.entry(c).or_default().push((r, p));
                }
            }
            for &c in v.all_values_from.map_or(&[][..], |f| g.objects(r, f)) {
                s.avf_by_r.entry(r).or_default().push((p, c));
                s.avf_by_p.entry(p).or_default().push((r, c));
            }
            for &value in v.has_value.map_or(&[][..], |f| g.objects(r, f)) {
                s.hv_by_r.entry(r).or_default().push((p, value));
                s.hv_by_pv.entry((p, value)).or_default().push(r);
            }
            let max = |n: Option<u64>, class: Option<TermId>, s: &mut Self| match n {
                Some(0) => s.max0.push((r, p, class)),
                Some(1) => {
                    s.max1_by_r.entry(r).or_default().push((p, class));
                    s.max1_by_p.entry(p).or_default().push((r, class));
                    if let Some(c) = class {
                        s.max1_by_class.entry(c).or_default().push((r, p));
                    }
                }
                _ => {}
            };
            for &n in v.max_cardinality.map_or(&[][..], |f| g.objects(r, f)) {
                max(cardinality(engine, n), None, &mut s);
            }
            for &n in v
                .max_qualified_cardinality
                .map_or(&[][..], |f| g.objects(r, f))
            {
                let class = v
                    .on_class
                    .and_then(|f| g.objects(r, f).first().copied())
                    .filter(|&c| c != v.thing);
                max(cardinality(engine, n), class, &mut s);
            }
        }

        for &(a, b) in g.with(v.disjoint_with) {
            s.disjoint_classes.insert(pair(a, b));
        }
        for members in g.lists_of(v, v.all_disjoint_classes, v.members) {
            for (i, &a) in members.iter().enumerate() {
                for &b in &members[i + 1..] {
                    s.disjoint_classes.insert(pair(a, b));
                }
            }
        }
        for &(a, b) in g.with_seen(v.property_disjoint_with) {
            s.disjoint_props.insert(pair(a, b));
        }
        for members in g.lists_of(v, v.all_disjoint_properties, v.members) {
            for (i, &a) in members.iter().enumerate() {
                for &b in &members[i + 1..] {
                    s.disjoint_props.insert(pair(a, b));
                }
            }
        }
        s.all_different = g.lists_of(v, v.all_different, v.members);
        s.all_different
            .extend(g.lists_of(v, v.all_different, v.distinct_members));

        if let (Some(source), Some(property)) = (v.source_individual, v.assertion_property) {
            for &(x, i1) in g.with(source) {
                for &p in g.objects(x, property) {
                    for target in [v.target_individual, v.target_value].into_iter().flatten() {
                        for &t in g.objects(x, target) {
                            s.npa.push((i1, p, t));
                        }
                    }
                }
            }
        }
        s
    }
}

/// One pass of the schema rules over everything known.
#[allow(
    clippy::too_many_lines,
    reason = "the scm rules, one block each, as the recommendation tabulates them"
)]
fn schema_rules(g: &Graph, v: &Vocab) -> Vec<Triple> {
    let mut out = Vec::new();
    // cls-thing, cls-nothing1
    out.push((v.thing, v.ty, v.class));
    out.push((v.nothing, v.ty, v.class));
    // scm-cls
    for &c in g.subjects(v.ty, v.class) {
        out.extend([
            (c, v.sco, c),
            (c, v.eqc, c),
            (c, v.sco, v.thing),
            (v.nothing, v.sco, c),
        ]);
    }
    // scm-op, scm-dp
    for kind in [v.object_property, v.datatype_property] {
        for &p in g.subjects(v.ty, kind) {
            out.extend([(p, v.spo, p), (p, v.eqp, p)]);
        }
    }
    // scm-eqc1, scm-eqp1
    for &(a, b) in g.with(v.eqc) {
        out.extend([(a, v.sco, b), (b, v.sco, a)]);
    }
    for &(a, b) in g.with(v.eqp) {
        out.extend([(a, v.spo, b), (b, v.spo, a)]);
    }
    // scm-int, scm-uni
    for &(c, head) in g.with_seen(v.intersection_of) {
        for m in g.list(v, head).unwrap_or_default() {
            out.push((c, v.sco, m));
        }
    }
    for &(c, head) in g.with_seen(v.union_of) {
        for m in g.list(v, head).unwrap_or_default() {
            out.push((m, v.sco, c));
        }
    }
    // cls-oo: schema-bounded, so here rather than among the data rules.
    for &(c, head) in g.with_seen(v.one_of) {
        for m in g.list(v, head).unwrap_or_default() {
            out.push((m, v.ty, c));
        }
    }
    // scm-sco, scm-spo, as one closure each rather than a step per round.
    for predicate in [v.sco, v.spo] {
        let mut map: FxHashMap<TermId, FxHashSet<TermId>> = FxHashMap::default();
        for &(a, b) in g.with(predicate) {
            if a != b {
                map.entry(a).or_default().insert(b);
            }
        }
        super::close_transitively(&mut map);
        for (&a, bs) in &map {
            for &b in bs {
                out.push((a, predicate, b));
            }
        }
    }
    // scm-eqc2, scm-eqp2
    for (sub, equivalent) in [(v.sco, v.eqc), (v.spo, v.eqp)] {
        for &(a, b) in g.with(sub) {
            if a != b && g.has(b, sub, a) {
                out.push((a, equivalent, b));
            }
        }
    }
    // scm-dom1, scm-rng1: a wider class. scm-dom2, scm-rng2: a narrower property.
    for which in [v.domain, v.range] {
        for &(p, c1) in g.with(which) {
            for &c2 in g.objects(c1, v.sco) {
                out.push((p, which, c2));
            }
            for &p1 in g.subjects(v.spo, p) {
                out.push((p1, which, c1));
            }
        }
    }
    // scm-hv, scm-svf1, scm-svf2, scm-avf1, scm-avf2: one restriction under another.
    if let Some(on) = v.on_property {
        let restrictions = g.with(on);
        let with_filler = |filler: Option<TermId>| -> Vec<(TermId, TermId, TermId)> {
            let Some(f) = filler else {
                return Vec::new();
            };
            restrictions
                .iter()
                .flat_map(|&(r, p)| g.objects(r, f).iter().map(move |&y| (r, p, y)))
                .collect()
        };
        let sub_property = |a: TermId, b: TermId| a == b || g.has(a, v.spo, b);
        let sub_class = |a: TermId, b: TermId| a == b || g.has(a, v.sco, b);
        let hv = with_filler(v.has_value);
        for &(c1, p1, i1) in &hv {
            for &(c2, p2, i2) in &hv {
                if c1 != c2 && i1 == i2 && sub_property(p1, p2) {
                    out.push((c1, v.sco, c2));
                }
            }
        }
        let svf = with_filler(v.some_values_from);
        for &(c1, p1, y1) in &svf {
            for &(c2, p2, y2) in &svf {
                if c1 != c2
                    && ((p1 == p2 && sub_class(y1, y2)) || (y1 == y2 && sub_property(p1, p2)))
                {
                    out.push((c1, v.sco, c2));
                }
            }
        }
        let avf = with_filler(v.all_values_from);
        for &(c1, p1, y1) in &avf {
            for &(c2, p2, y2) in &avf {
                if c1 == c2 {
                    continue;
                }
                if p1 == p2 && sub_class(y1, y2) {
                    out.push((c1, v.sco, c2));
                }
                if y1 == y2 && sub_property(p1, p2) {
                    out.push((c2, v.sco, c1));
                }
            }
        }
    }
    out
}

/// Whether `value` is an instance of `class`: by an `rdf:type` statement, or, for a literal,
/// by its datatype, which no statement can record (`dt-type2`).
fn instance_of(g: &Graph, v: &Vocab, engine: &Engine, value: TermId, class: TermId) -> bool {
    if value.can_be_subject() {
        return g.has(value, v.ty, class);
    }
    if Some(class) == v.literal {
        return true;
    }
    let (Ok(Some(oxrdf::Term::Literal(l))), Ok(Some(oxrdf::Term::NamedNode(c)))) = (
        engine.store().decode_term(value),
        engine.store().decode_term(class),
    ) else {
        return false;
    };
    l.datatype() == c.as_ref()
}

/// The `owl:sameAs` statements among `values`, both ways.
fn same(values: &[TermId], v: &Vocab, out: &mut Vec<Triple>) {
    for (i, &a) in values.iter().enumerate() {
        for &b in &values[i + 1..] {
            if a != b {
                out.extend([(a, v.same_as, b), (b, v.same_as, a)]);
            }
        }
    }
}

/// Nodes `x` with a path `x chain[0] … chain[k-1] node`.
fn back(g: &Graph, chain: &[TermId], k: usize, node: TermId) -> FxHashSet<TermId> {
    let mut reached: FxHashSet<TermId> = std::iter::once(node).collect();
    for &p in chain[..k].iter().rev() {
        reached = reached
            .iter()
            .flat_map(|&n| g.subjects(p, n).iter().copied())
            .collect();
    }
    reached
}

/// Nodes `z` with a path `node chain[k+1] … chain[n-1] z`.
fn forward(g: &Graph, chain: &[TermId], k: usize, node: TermId) -> FxHashSet<TermId> {
    let mut reached: FxHashSet<TermId> = std::iter::once(node).collect();
    for &p in &chain[k + 1..] {
        reached = reached
            .iter()
            .flat_map(|&n| g.objects(n, p).iter().copied())
            .collect();
    }
    reached
}

/// The data rules, for one triple the last round produced, joined with everything known.
#[allow(
    clippy::too_many_lines,
    reason = "the data rules, one block each, as the recommendation tabulates them"
)]
fn data_rules(
    t: Triple,
    g: &Graph,
    v: &Vocab,
    sc: &Schema,
    engine: &Engine,
    out: &mut Vec<Triple>,
) {
    let (s, p, o) = t;
    let o_named = o.can_be_subject();

    // prp-dom, prp-rng, prp-spo1 (rdfs2, rdfs3, rdfs7)
    for &c in sc.domains.get(&p).into_iter().flatten() {
        out.push((s, v.ty, c));
    }
    if o_named {
        for &c in sc.ranges.get(&p).into_iter().flatten() {
            out.push((o, v.ty, c));
        }
    }
    for &q in sc.super_props.get(&p).into_iter().flatten() {
        out.push((s, q, o));
    }
    // prp-inv1, prp-inv2, prp-symp
    if o_named {
        for &q in sc.inverse.get(&p).into_iter().flatten() {
            out.push((o, q, s));
        }
        if sc.symmetric.contains(&p) {
            out.push((o, p, s));
        }
    }
    // prp-trp
    if sc.transitive.contains(&p) {
        for &z in g.objects(o, p) {
            out.push((s, p, z));
        }
        for &x in g.subjects(p, s) {
            out.push((x, p, o));
        }
    }
    // prp-fp, prp-ifp
    if o_named && sc.functional.contains(&p) {
        for &y in g.objects(s, p) {
            if y != o && y.can_be_subject() {
                out.extend([(o, v.same_as, y), (y, v.same_as, o)]);
            }
        }
    }
    if sc.inverse_functional.contains(&p) {
        for &x in g.subjects(p, o) {
            if x != s {
                out.extend([(s, v.same_as, x), (x, v.same_as, s)]);
            }
        }
    }
    // prp-spo2
    for &(index, k) in sc.chain_index.get(&p).into_iter().flatten() {
        let (q, chain) = &sc.chains[index];
        let ends = forward(g, chain, k, o);
        for x in back(g, chain, k, s) {
            for &z in &ends {
                out.push((x, *q, z));
            }
        }
    }

    // eq-sym, eq-trans, and eq-rep-s, eq-rep-p, eq-rep-o from the owl:sameAs side.
    if p == v.same_as {
        out.push((o, v.same_as, s));
        for &z in g.objects(o, v.same_as) {
            out.push((s, v.same_as, z));
        }
        for &x in g.subjects(v.same_as, s) {
            out.push((x, v.same_as, o));
        }
        for &(q, z) in g.about(s) {
            out.push((o, q, z));
        }
        for &(x, q) in g.referring(s) {
            out.push((x, q, o));
        }
        if is_predicate(s) && is_predicate(o) {
            for &(x, z) in g.with(s) {
                out.push((x, o, z));
            }
        }
    }
    // eq-rep-s, eq-rep-p, eq-rep-o from the statement's side.
    for &s2 in g.objects(s, v.same_as) {
        out.push((s2, p, o));
    }
    for &p2 in g.objects(p, v.same_as) {
        out.push((s, p2, o));
    }
    if o_named {
        for &o2 in g.objects(o, v.same_as) {
            out.push((s, p, o2));
        }
    }

    if p == v.ty {
        // cax-sco (rdfs9), with cax-eqc1 and cax-eqc2 through scm-eqc1.
        for &d in sc.super_classes.get(&o).into_iter().flatten() {
            out.push((s, v.ty, d));
        }
        // cls-int1
        for &index in sc.intersection_by_member.get(&o).into_iter().flatten() {
            let (c, members) = &sc.intersections[index];
            if members.iter().all(|&m| m == o || g.has(s, v.ty, m)) {
                out.push((s, v.ty, *c));
            }
        }
        // cls-int2
        for &index in sc.intersection_by_class.get(&o).into_iter().flatten() {
            for &m in &sc.intersections[index].1 {
                out.push((s, v.ty, m));
            }
        }
        // cls-uni
        for &c in sc.unions.get(&o).into_iter().flatten() {
            out.push((s, v.ty, c));
        }
        // cls-svf1, from the value's type.
        for &(r, q) in sc.svf_by_c.get(&o).into_iter().flatten() {
            for &x in g.subjects(q, s) {
                out.push((x, v.ty, r));
            }
        }
        // cls-avf, from the restriction's type.
        for &(q, c) in sc.avf_by_r.get(&o).into_iter().flatten() {
            for &y in g.objects(s, q) {
                if y.can_be_subject() {
                    out.push((y, v.ty, c));
                }
            }
        }
        // cls-hv1
        for &(q, value) in sc.hv_by_r.get(&o).into_iter().flatten() {
            out.push((s, q, value));
        }
        // cls-maxc2, cls-maxqc3, cls-maxqc4, from the restriction's type.
        for &(q, class) in sc.max1_by_r.get(&o).into_iter().flatten() {
            let values: Vec<TermId> = g
                .objects(s, q)
                .iter()
                .copied()
                .filter(|&y| y.can_be_subject() && class.is_none_or(|c| g.has(y, v.ty, c)))
                .collect();
            same(&values, v, out);
        }
        // cls-maxqc3, from a value's type.
        for &(r, q) in sc.max1_by_class.get(&o).into_iter().flatten() {
            for &x in g.subjects(q, s) {
                if !g.has(x, v.ty, r) {
                    continue;
                }
                for &y in g.objects(x, q) {
                    if y != s && y.can_be_subject() && g.has(y, v.ty, o) {
                        out.extend([(s, v.same_as, y), (y, v.same_as, s)]);
                    }
                }
            }
        }
    }
    // cls-svf1 and cls-svf2, from the property.
    for &(r, c) in sc.svf_by_p.get(&p).into_iter().flatten() {
        if c == v.thing || instance_of(g, v, engine, o, c) {
            out.push((s, v.ty, r));
        }
    }
    // cls-avf, from the property.
    if o_named {
        for &(r, c) in sc.avf_by_p.get(&p).into_iter().flatten() {
            if g.has(s, v.ty, r) {
                out.push((o, v.ty, c));
            }
        }
    }
    // cls-hv2
    for &r in sc.hv_by_pv.get(&(p, o)).into_iter().flatten() {
        out.push((s, v.ty, r));
    }
    // cls-maxc2, cls-maxqc3, cls-maxqc4, from the property.
    if o_named {
        for &(r, class) in sc.max1_by_p.get(&p).into_iter().flatten() {
            if !g.has(s, v.ty, r) || class.is_some_and(|c| !g.has(o, v.ty, c)) {
                continue;
            }
            for &y in g.objects(s, p) {
                if y != o && y.can_be_subject() && class.is_none_or(|c| g.has(y, v.ty, c)) {
                    out.extend([(o, v.same_as, y), (y, v.same_as, o)]);
                }
            }
        }
    }
}

/// prp-key: two instances of a class that agree on every key property are the same.
fn keys(g: &Graph, v: &Vocab, sc: &Schema) -> Vec<Triple> {
    let mut out = Vec::new();
    for (c, props) in &sc.keys {
        let mut by_first: FxHashMap<TermId, Vec<TermId>> = FxHashMap::default();
        for &x in g.subjects(v.ty, *c) {
            for &value in g.objects(x, props[0]) {
                by_first.entry(value).or_default().push(x);
            }
        }
        for group in by_first.values() {
            for (i, &x) in group.iter().enumerate() {
                for &y in &group[i + 1..] {
                    let agree = props[1..]
                        .iter()
                        .all(|&q| g.objects(x, q).iter().any(|&z| g.has(y, q, z)));
                    if x != y && agree {
                        out.extend([(x, v.same_as, y), (y, v.same_as, x)]);
                    }
                }
            }
        }
    }
    out
}

/// The terms of a clash, written out once the closure is done.
struct Found {
    rule: &'static str,
    terms: Vec<TermId>,
}

/// How clashes order the terms they name: by value, never by dictionary id.
///
/// Ids are issued in the order terms are loaded, so ordering by them made which individual a
/// clash names first, the focus node `REA-005` reports, depend on how a file happened to be
/// written (pwin/SemopsSystem#104). rdflib's N-Triples output follows Python's hash seed, so
/// the same ontology named a different individual between runs. IRIs and literals go by
/// their lexical form, a tie between kinds by the N-Triples form, and blank nodes after them
/// by label. The Ontology Quality Suite sorts the same way.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ValueKey {
    blank: bool,
    lexical: String,
    written: String,
}

/// Each term's [`ValueKey`], decoded once.
struct ByValue<'e> {
    engine: &'e Engine,
    keys: std::cell::RefCell<FxHashMap<TermId, ValueKey>>,
}

impl<'e> ByValue<'e> {
    fn new(engine: &'e Engine) -> Self {
        Self {
            engine,
            keys: std::cell::RefCell::default(),
        }
    }

    fn key(&self, id: TermId) -> ValueKey {
        if let Some(key) = self.keys.borrow().get(&id) {
            return key.clone();
        }
        let key = match self.engine.store().decode_term(id).ok().flatten() {
            Some(oxrdf::Term::NamedNode(n)) => ValueKey {
                blank: false,
                lexical: n.as_str().to_owned(),
                written: n.to_string(),
            },
            Some(oxrdf::Term::Literal(l)) => ValueKey {
                blank: false,
                lexical: l.value().to_owned(),
                written: l.to_string(),
            },
            Some(oxrdf::Term::BlankNode(b)) => ValueKey {
                blank: true,
                lexical: b.as_str().to_owned(),
                written: b.to_string(),
            },
            Some(other) => ValueKey {
                blank: false,
                lexical: other.to_string(),
                written: other.to_string(),
            },
            // A term the store cannot decode: last, by its id, so the order is still total.
            None => ValueKey {
                blank: true,
                lexical: String::new(),
                written: format!("{:020}", id.to_raw()),
            },
        };
        self.keys.borrow_mut().insert(id, key.clone());
        key
    }

    /// The two in value order.
    fn pair(&self, a: TermId, b: TermId) -> (TermId, TermId) {
        if self.key(a) <= self.key(b) {
            (a, b)
        } else {
            (b, a)
        }
    }
}

/// The rules whose conclusion is `false`, over the finished closure, ordered by rule and then
/// by the [`ValueKey`]s of the terms each names.
fn clashes(g: &Graph, v: &Vocab, sc: &Schema, order: &ByValue<'_>) -> Vec<Found> {
    let mut found = Vec::new();
    let mut add = |rule: &'static str, terms: Vec<TermId>| found.push(Found { rule, terms });
    // cls-nothing2
    for &x in g.subjects(v.ty, v.nothing) {
        add("cls-nothing2", vec![x]);
    }
    // cax-dw, cax-adc
    for &(c1, c2) in &sc.disjoint_classes {
        for &x in g.subjects(v.ty, c1) {
            if g.has(x, v.ty, c2) {
                let (c1, c2) = order.pair(c1, c2);
                add("cax-dw", vec![x, c1, c2]);
            }
        }
    }
    // cls-com
    for &(c1, c2) in &sc.complements {
        for &x in g.subjects(v.ty, c1) {
            if g.has(x, v.ty, c2) {
                add("cls-com", vec![x, c1, c2]);
            }
        }
    }
    // A term's equality class, named by its least member: the closure holds `owl:sameAs`
    // symmetric and transitive, so a term's objects under it are the whole class. Only for
    // telling classes apart, which any member would do; the terms a clash names are chosen
    // by value, below.
    let class = |x: TermId| -> TermId { g.objects(x, v.same_as).iter().copied().fold(x, Ord::min) };
    // eq-diff1. With eq-ref left out, `x owl:differentFrom x` is checked directly. Equality
    // replacement copies a differentFrom onto every equal term, so `a sameAs b . a
    // differentFrom b` also yields `a differentFrom a` and `b differentFrom b`: three pairs,
    // one contradiction. It is reported once per pair of classes, by two distinct terms when
    // there are any, and by the least by value, so the same data names the same pair
    // however it is written.
    let mut by_class: FxHashMap<(TermId, TermId), (TermId, TermId)> = FxHashMap::default();
    for &(x, y) in g.with(v.different_from) {
        if x == y || g.has(x, v.same_as, y) {
            let candidate = order.pair(x, y);
            let rank = |(a, b): (TermId, TermId)| (a == b, order.key(a), order.key(b));
            by_class
                .entry(pair(class(x), class(y)))
                .and_modify(|kept| {
                    if rank(candidate) < rank(*kept) {
                        *kept = candidate;
                    }
                })
                .or_insert(candidate);
        }
    }
    for (x, y) in by_class.into_values() {
        add("eq-diff1", vec![x, y]);
    }
    // eq-diff2, eq-diff3: likewise once per pair of classes, so three members that are all
    // one individual are one contradiction, the pair in value order.
    let mut seen = FxHashSet::default();
    for members in &sc.all_different {
        for (i, &x) in members.iter().enumerate() {
            for &y in &members[i + 1..] {
                if (x == y || g.has(x, v.same_as, y)) && seen.insert(pair(class(x), class(y))) {
                    let (x, y) = order.pair(x, y);
                    add("eq-diff2", vec![x, y]);
                }
            }
        }
    }
    // prp-irp
    for &p in &sc.irreflexive {
        for &(x, y) in g.with(p) {
            if x == y {
                add("prp-irp", vec![x, p]);
            }
        }
    }
    // prp-asyp
    for &p in &sc.asymmetric {
        for &(x, y) in g.with(p) {
            // Each pair once, named from the end that is first by value.
            if g.has(y, p, x) && order.key(x) <= order.key(y) {
                add("prp-asyp", vec![x, p, y]);
            }
        }
    }
    // prp-pdw, prp-adp
    for &(p1, p2) in &sc.disjoint_props {
        for &(x, y) in g.with(p1) {
            if g.has(x, p2, y) {
                let (p1, p2) = order.pair(p1, p2);
                add("prp-pdw", vec![x, p1, p2, y]);
            }
        }
    }
    // prp-npa1, prp-npa2
    for &(x, p, y) in &sc.npa {
        if g.has(x, p, y) {
            add("prp-npa", vec![x, p, y]);
        }
    }
    // cls-maxc1, cls-maxqc1, cls-maxqc2
    for &(r, p, class) in &sc.max0 {
        for &x in g.subjects(v.ty, r) {
            for &y in g.objects(x, p) {
                if class.is_none_or(|c| g.has(y, v.ty, c)) {
                    add("cls-maxc1", vec![x, p, y, r]);
                }
            }
        }
    }
    found.extend(data_clashes(g, v, sc, order));
    // The rules in the order above, each rule's clashes by value: the report keeps only the
    // first thousand, and which those are should not depend on load order either.
    let mut rank: FxHashMap<&'static str, usize> = FxHashMap::default();
    for f in &found {
        let next = rank.len();
        rank.entry(f.rule).or_insert(next);
    }
    found.sort_by_cached_key(|f| {
        (
            rank[f.rule],
            f.terms.iter().map(|&t| order.key(t)).collect::<Vec<_>>(),
        )
    });
    found
}

/// The clashes over data values: see the comment at its start. Found here rather than in
/// [`clashes`], which sorts them with the rest.
fn data_clashes(g: &Graph, v: &Vocab, sc: &Schema, order: &ByValue<'_>) -> Vec<Found> {
    let mut found = Vec::new();
    let class = |x: TermId| -> TermId { g.objects(x, v.same_as).iter().copied().fold(x, Ord::min) };
    // Data values (#118). For two values of a functional property, or of a property with a
    // maximum cardinality of 1, prp-fp and cls-maxc2 conclude `y1 owl:sameAs y2`; for two
    // literals with different values dt-diff concludes `y1 owl:differentFrom y2`; and eq-diff1
    // makes the pair `false`. RDF cannot hold a literal as a subject, so the closure never
    // writes those, and the comparison is made here instead, by value: `1` and
    // `"01"^^xsd:integer` are one value, `1921` and `1923` two, and so are `"a"` and `"b"`.
    let literal = |id: TermId| -> Option<oxrdf::Literal> {
        if id.can_be_subject() {
            return None;
        }
        match order.engine.store().decode_term(id) {
            Ok(Some(oxrdf::Term::Literal(l))) => Some(l),
            _ => None,
        }
    };
    // Two literals among `values` with different values, the first two by value; `None` when
    // every literal there is one value.
    let two_values = |values: &[TermId]| -> Option<(TermId, TermId)> {
        let mut literals: Vec<(TermId, String)> = values
            .iter()
            .filter_map(|&y| literal(y).map(|l| (y, holos_owl::literal::value_key(&l))))
            .collect();
        literals.sort_by_cached_key(|&(y, _)| order.key(y));
        let (first, key) = literals.first()?;
        let (second, _) = literals.iter().find(|(_, k)| k != key)?;
        Some((*first, *second))
    };
    // Each subject once per equality class, as eq-diff1 reports a pair of classes once.
    let mut seen = FxHashSet::default();
    for &p in &sc.functional {
        for &(x, _) in g.with(p) {
            if !seen.insert((class(x), p)) {
                continue;
            }
            if let Some((a, b)) = two_values(g.objects(x, p)) {
                found.push(Found {
                    rule: "prp-fp",
                    terms: vec![x, p, a, b],
                });
            }
        }
    }
    for (&r, restricted) in &sc.max1_by_r {
        for &(p, qualified) in restricted {
            if qualified.is_some() {
                continue;
            }
            for &x in g.subjects(v.ty, r) {
                if !seen.insert((class(x), r)) {
                    continue;
                }
                if let Some((a, b)) = two_values(g.objects(x, p)) {
                    found.push(Found {
                        rule: "cls-maxc2",
                        terms: vec![x, p, a, b, r],
                    });
                }
            }
        }
    }
    // dt-not-type: a literal outside its datatype's lexical space, such as
    // `"abc"^^xsd:integer`, once per literal, named with the first statement that has it as
    // its object. The store keeps the literals it can read inline (integers, floats,
    // date-times, booleans) only when they are well-typed, so only a dictionary literal can be
    // ill-typed.
    let mut ill_typed: FxHashMap<TermId, (TermId, TermId)> = FxHashMap::default();
    for (&p, pairs) in &g.by_p {
        for &(x, y) in pairs {
            if y.tag() != Tag::Literal {
                continue;
            }
            if let Some(kept) = ill_typed.get_mut(&y) {
                if (order.key(x), order.key(p)) < (order.key(kept.0), order.key(kept.1)) {
                    *kept = (x, p);
                }
            } else if literal(y).is_some_and(|l| holos_owl::literal::ill_typed(&l).is_some()) {
                ill_typed.insert(y, (x, p));
            }
        }
    }
    for (y, (x, p)) in ill_typed {
        found.push(Found {
            rule: "dt-not-type",
            terms: vec![x, p, y],
        });
    }
    found
}

/// What a clash needs to say where its premises came from.
struct Provenance<'a> {
    g: &'a Graph,
    v: &'a Vocab,
    /// What this run concluded.
    fresh: FxHashSet<Triple>,
    /// The graph the closure is written to, whose triples an earlier run concluded.
    target: Option<TermId>,
}

/// A clash as the report gives it: the rule, the message, the terms decoded, and the
/// premises.
fn clash(engine: &Engine, found: &Found, provenance: &Provenance<'_>) -> Clash {
    Clash {
        rule: found.rule,
        message: describe(engine, found),
        terms: found
            .terms
            .iter()
            .filter_map(|&id| engine.store().decode_term(id).ok().flatten())
            .collect(),
        premises: premise_patterns(found, provenance.g, provenance.v)
            .iter()
            .filter_map(|alternatives| premise(engine, alternatives, provenance))
            .collect(),
    }
}

/// The body of `found`'s rule, bound to its terms: one entry per premise, each the ways it
/// can be written (a symmetric axiom either way round), the first the one to report when
/// none is in the closure. A premise read from a list or a structure (the members of an
/// `owl:AllDisjointClasses`, a negative property assertion) is given by its two-term form, or
/// left out when it has none.
fn premise_patterns(found: &Found, g: &Graph, v: &Vocab) -> Vec<Vec<Triple>> {
    let t = &found.terms;
    let both = |s: TermId, p: TermId, o: TermId| vec![(s, p, o), (o, p, s)];
    let one = |s: TermId, p: TermId, o: TermId| vec![(s, p, o)];
    // A restriction's cardinality triple, whichever of the two properties it uses.
    let cardinality = |r: TermId| -> Option<Vec<Triple>> {
        [v.max_cardinality, v.max_qualified_cardinality]
            .into_iter()
            .flatten()
            .find_map(|p| g.objects(r, p).first().map(|&o| vec![(r, p, o)]))
    };
    let typed = |x: TermId, class: Option<TermId>| class.map(|c| one(x, v.ty, c));
    match (found.rule, t.as_slice()) {
        ("cls-nothing2", &[x]) => vec![one(x, v.ty, v.nothing)],
        ("cax-dw", &[x, c1, c2]) => vec![
            one(x, v.ty, c1),
            one(x, v.ty, c2),
            both(c1, v.disjoint_with, c2),
        ],
        ("cls-com", &[x, c1, c2]) => [
            Some(one(x, v.ty, c1)),
            Some(one(x, v.ty, c2)),
            v.complement_of.map(|co| both(c1, co, c2)),
        ]
        .into_iter()
        .flatten()
        .collect(),
        ("eq-diff1" | "eq-diff2", &[x, y]) => {
            let mut out = Vec::new();
            if x != y {
                out.push(both(x, v.same_as, y));
            }
            out.push(both(x, v.different_from, y));
            out
        }
        ("prp-irp", &[x, p]) => [typed(p, v.irreflexive), Some(one(x, p, x))]
            .into_iter()
            .flatten()
            .collect(),
        ("prp-asyp", &[x, p, y]) => [
            typed(p, v.asymmetric),
            Some(one(x, p, y)),
            Some(one(y, p, x)),
        ]
        .into_iter()
        .flatten()
        .collect(),
        ("prp-pdw", &[x, p1, p2, y]) => [
            v.property_disjoint_with.map(|pdw| both(p1, pdw, p2)),
            Some(one(x, p1, y)),
            Some(one(x, p2, y)),
        ]
        .into_iter()
        .flatten()
        .collect(),
        ("prp-npa" | "dt-not-type", &[x, p, y]) => vec![one(x, p, y)],
        ("cls-maxc1", &[x, p, y, r]) => [
            Some(one(x, v.ty, r)),
            v.on_property.map(|on| one(r, on, p)),
            cardinality(r),
            Some(one(x, p, y)),
        ]
        .into_iter()
        .flatten()
        .collect(),
        ("prp-fp", &[x, p, a, b]) => vec![one(p, v.ty, v.functional), one(x, p, a), one(x, p, b)],
        ("cls-maxc2", &[x, p, a, b, r]) => [
            Some(one(x, v.ty, r)),
            v.on_property.map(|on| one(r, on, p)),
            cardinality(r),
            Some(one(x, p, a)),
            Some(one(x, p, b)),
        ]
        .into_iter()
        .flatten()
        .collect(),
        _ => Vec::new(),
    }
}

/// One premise: the first of its `alternatives` in the closure, and where it came from.
fn premise(
    engine: &Engine,
    alternatives: &[Triple],
    provenance: &Provenance<'_>,
) -> Option<Premise> {
    let found = alternatives
        .iter()
        .copied()
        .find(|&(s, p, o)| provenance.g.has(s, p, o));
    let (s, p, o) = found.or_else(|| alternatives.first().copied())?;
    let status = match found {
        None => PremiseStatus::Implied,
        Some(t) if provenance.fresh.contains(&t) => PremiseStatus::Entailed,
        Some(_) => {
            let mut graphs: Vec<Option<TermId>> = engine
                .store()
                .quads_for_pattern(Some(s), Some(p), Some(o), holos_store::GraphFilter::Any)
                .filter_map(Result::ok)
                .map(|q| q.graph_name)
                .filter(|g| provenance.target.is_none() || *g != provenance.target)
                .collect();
            graphs.sort();
            graphs.dedup();
            if graphs.is_empty() {
                PremiseStatus::Entailed
            } else {
                PremiseStatus::Asserted(
                    graphs
                        .into_iter()
                        .filter_map(|g| match g {
                            None => Some(oxrdf::GraphName::DefaultGraph),
                            Some(id) => match engine.store().decode_term(id).ok().flatten()? {
                                oxrdf::Term::NamedNode(n) => Some(n.into()),
                                oxrdf::Term::BlankNode(b) => Some(b.into()),
                                _ => None,
                            },
                        })
                        .collect(),
                )
            }
        }
    };
    let decode = |id: TermId| engine.store().decode_term(id).ok().flatten();
    let subject = match decode(s)? {
        oxrdf::Term::NamedNode(n) => oxrdf::NamedOrBlankNode::from(n),
        oxrdf::Term::BlankNode(b) => b.into(),
        _ => return None,
    };
    let oxrdf::Term::NamedNode(predicate) = decode(p)? else {
        return None;
    };
    Some(Premise {
        triple: oxrdf::Triple::new(subject, predicate, decode(o)?),
        status,
    })
}

fn describe(engine: &Engine, found: &Found) -> String {
    let names: Vec<String> = found
        .terms
        .iter()
        .map(|&id| match engine.store().decode_term(id) {
            Ok(Some(term)) => term.to_string(),
            _ => format!("{id:?}"),
        })
        .collect();
    let t = |i: usize| names.get(i).map_or("?", String::as_str);
    match found.rule {
        "cls-nothing2" => format!("{} is an instance of owl:Nothing", t(0)),
        "cax-dw" => format!(
            "{} is an instance of {} and of {}, which are disjoint",
            t(0),
            t(1),
            t(2)
        ),
        "cls-com" => format!(
            "{} is an instance of {} and of its complement {}",
            t(0),
            t(1),
            t(2)
        ),
        "eq-diff1" => format!(
            "{} and {} are both owl:sameAs and owl:differentFrom each other",
            t(0),
            t(1)
        ),
        "eq-diff2" => format!(
            "{} and {} are owl:sameAs, but are listed as all different",
            t(0),
            t(1)
        ),
        "prp-irp" => format!("{} {} {}, but {} is irreflexive", t(0), t(1), t(0), t(1)),
        "prp-asyp" => format!(
            "{} {} {} and the other way round, but {} is asymmetric",
            t(0),
            t(1),
            t(2),
            t(1)
        ),
        "prp-pdw" => format!(
            "{} is related to {} by both {} and {}, which are disjoint properties",
            t(0),
            t(3),
            t(1),
            t(2)
        ),
        "prp-npa" => format!(
            "{} {} {}, which a negative property assertion denies",
            t(0),
            t(1),
            t(2)
        ),
        "cls-maxc1" => format!(
            "{} has the {} value {}, but is an instance of {}, which allows none",
            t(0),
            t(1),
            t(2),
            t(3)
        ),
        "prp-fp" => format!(
            "{} has two different values for {}, which is functional: {} and {}",
            t(0),
            t(1),
            t(2),
            t(3)
        ),
        "cls-maxc2" => format!(
            "{} has two different values for {}, but is an instance of {}, which allows one: \
             {} and {}",
            t(0),
            t(1),
            t(4),
            t(2),
            t(3)
        ),
        "dt-not-type" => {
            let why = found
                .terms
                .get(2)
                .and_then(|&id| match engine.store().decode_term(id) {
                    Ok(Some(oxrdf::Term::Literal(l))) => holos_owl::literal::ill_typed(&l),
                    _ => None,
                })
                .unwrap_or("not in its datatype's lexical space");
            format!(
                "the literal {}, the {} of {}, is ill-typed: {why}",
                t(2),
                t(1),
                t(0)
            )
        }
        _ => names.join(" "),
    }
}

/// The OWL 2 RL closure of `known`, RDFS's included, and the clashes in it. `target` is the
/// graph the closure is written to (`None` for the default graph): a premise found only
/// there was concluded by an earlier run.
///
/// # Errors
///
/// [`EngineError::BadRequest`] when the closure exceeds `budget` new triples, and storage
/// failures reading terms.
pub(super) fn closure(
    engine: &Engine,
    known: &FxHashSet<Triple>,
    budget: usize,
    target: Option<TermId>,
) -> Result<Closure, EngineError> {
    let v = Vocab::new(engine)?;
    let Some(rdfs) = Rdfs::new() else {
        return Err(EngineError::Io(std::io::Error::other(
            "the RDFS vocabulary is missing from the well-known table",
        )));
    };
    let mut g = Graph::default();
    for &t in known {
        g.insert(t);
    }
    let start = g.all.len();
    let mut fresh: Vec<Triple> = Vec::new();
    let mut rounds = 0usize;

    // Inserts what is new and writable, and returns it.
    let insert = |g: &mut Graph, out: Vec<Triple>, fresh: &mut Vec<Triple>| -> Vec<Triple> {
        let mut new = Vec::new();
        for t in out {
            if writable(t) && g.insert(t) {
                fresh.push(t);
                new.push(t);
            }
        }
        new
    };
    let over = |g: &Graph| -> Result<(), EngineError> {
        if g.all.len() - start > budget {
            return Err(EngineError::BadRequest(format!(
                "the OWL 2 RL closure exceeded {budget} new triples and was abandoned; \
                 nothing was written. owl:sameAs between terms with much said about them is \
                 the usual cause."
            )));
        }
        Ok(())
    };

    // rdfs12, which nothing below derives more of.
    insert(
        &mut g,
        super::container_axioms(engine, known, &rdfs)?,
        &mut fresh,
    );

    loop {
        // Stage 1: the schema rules, to their own fixpoint.
        loop {
            rounds += 1;
            let out = schema_rules(&g, &v);
            let new = insert(&mut g, out, &mut fresh);
            over(&g)?;
            if new.is_empty() {
                break;
            }
        }
        let schema = Schema::build(&g, &v, &rdfs, engine);

        // Stage 2: the data rules, from everything, then from what each round adds.
        let mut frontier: Vec<Triple> = g.all.iter().copied().collect();
        let mut schema_moved = false;
        while !schema_moved {
            while !frontier.is_empty() && !schema_moved {
                rounds += 1;
                let mut out = Vec::new();
                for &t in &frontier {
                    data_rules(t, &g, &v, &schema, engine, &mut out);
                }
                frontier = insert(&mut g, out, &mut fresh);
                over(&g)?;
                schema_moved = frontier.iter().any(|&t| v.is_schema(t));
            }
            if schema_moved {
                break;
            }
            let out = keys(&g, &v, &schema);
            frontier = insert(&mut g, out, &mut fresh);
            over(&g)?;
            if frontier.is_empty() {
                break;
            }
            schema_moved = frontier.iter().any(|&t| v.is_schema(t));
        }
        if !schema_moved {
            break;
        }
    }

    // rdfs6 and rdfs10, which feed nothing back.
    let reflexive = super::reflexive_axioms(&g.all, &rdfs);
    insert(&mut g, reflexive, &mut fresh);
    over(&g)?;

    let schema = Schema::build(&g, &v, &rdfs, engine);
    let found = clashes(&g, &v, &schema, &ByValue::new(engine));
    let clash_count = found.len();
    let provenance = Provenance {
        g: &g,
        v: &v,
        fresh: fresh.iter().copied().collect(),
        target,
    };
    let clashes = found
        .iter()
        .take(MAX_CLASHES)
        .map(|f| clash(engine, f, &provenance))
        .collect();
    Ok(Closure {
        fresh,
        rounds,
        clashes,
        clash_count,
    })
}
