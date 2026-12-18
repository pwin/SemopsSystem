//! Reading an ontology from an RDF graph: the reverse of the OWL 2 mapping to RDF graphs
//! (section 3 of the Mapping to RDF Graphs).
//!
//! The order is the specification's: the header, the OWL 1 compatibility rewrites (tables 5
//! and 6), declarations (table 7), annotations (table 10), expressions (tables 11 to 15) as
//! axioms need them, and axioms (tables 16 to 18), annotated ones first. Every triple an
//! axiom, an annotation or an expression accounts for is marked used, and whatever is left
//! at the end is [`Ontology::unparsed`]: the specification requires the graph to be empty by
//! then, so a graph with leftovers is not an OWL 2 DL ontology.
//!
//! # Where it is more lenient than the specification
//!
//! The mapping only reads a property in a restriction, an assertion or a domain axiom as an
//! object, data or annotation property when a declaration says which. An undeclared term
//! would leave the triples behind, and the report would then say "unparsed triple" where the
//! useful message is "undeclared property". So where a term is undeclared, the reader
//! decides from how it is used (a literal value makes a data property, a datatype filler a
//! data restriction, a term in class position a class), as the OWL API does, and the DL
//! check then reports the missing declaration. The verdict is the same either way; the
//! message is better.

use crate::model::*;
use crate::vocab::*;
use oxrdf::{BlankNode, Literal, NamedNode, NamedOrBlankNode, Term, Triple};
use rustc_hash::{FxHashMap, FxHashSet};

/// Read the ontology in `triples`. Imports are not followed: give the reader every graph of
/// an imports closure, merged, to check the closure.
#[must_use]
pub fn read(triples: Vec<Triple>) -> Ontology {
    Reader::new(triples).run()
}

type Ix = usize;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PropKind {
    Object,
    Data,
    Annotation,
    Unknown,
}

/// A reification node: `owl:Axiom` or `owl:Annotation`, with its source, property and target.
struct Reifier {
    node: BlankNode,
    triples: Vec<Ix>,
}

/// The constructors of an object and a data cardinality restriction.
type Ctor = fn(u32, ObjectPropertyExpression, Option<Box<ClassExpression>>) -> ClassExpression;
type DCtor = fn(u32, NamedNode, Option<DataRange>) -> ClassExpression;

struct Reader {
    t: Vec<Triple>,
    used: Vec<bool>,
    by_subject: FxHashMap<NamedOrBlankNode, Vec<Ix>>,
    /// How many triples have each blank node as object, not counting `owl:annotatedTarget`.
    refs: FxHashMap<BlankNode, u32>,
    kinds: FxHashMap<NamedNode, u8>,
    ce_memo: FxHashMap<BlankNode, Option<ClassExpression>>,
    dr_memo: FxHashMap<BlankNode, Option<DataRange>>,
    ope_memo: FxHashMap<BlankNode, Option<ObjectPropertyExpression>>,
    busy: FxHashSet<BlankNode>,
    /// Reification nodes, by the triple they reify.
    reifiers: FxHashMap<(NamedOrBlankNode, NamedNode, Term), Vec<Reifier>>,
    /// Every reification node and node of a blank-node axiom (table 8).
    rind: FxHashSet<BlankNode>,
    /// The annotation triples on each subject, before they are assembled (table 10).
    ann_entries: FxHashMap<NamedOrBlankNode, Vec<Ix>>,
    ann_done: FxHashSet<NamedOrBlankNode>,
    header: Option<NamedOrBlankNode>,
    /// The axioms read so far, by hash, to merge structurally equal ones.
    seen: FxHashMap<u64, Vec<usize>>,
    out: Ontology,
}

fn iri(s: &str) -> NamedNode {
    NamedNode::new_unchecked(s)
}

fn subject_term(s: &NamedOrBlankNode) -> Term {
    match s {
        NamedOrBlankNode::NamedNode(n) => Term::NamedNode(n.clone()),
        NamedOrBlankNode::BlankNode(b) => Term::BlankNode(b.clone()),
    }
}

fn term_node(t: &Term) -> Option<NamedOrBlankNode> {
    match t {
        Term::NamedNode(n) => Some(NamedOrBlankNode::NamedNode(n.clone())),
        Term::BlankNode(b) => Some(NamedOrBlankNode::BlankNode(b.clone())),
        _ => None,
    }
}

fn individual(t: &Term) -> Option<Individual> {
    match t {
        Term::NamedNode(n) => Some(Individual::Named(n.clone())),
        Term::BlankNode(b) => Some(Individual::Anonymous(b.clone())),
        _ => None,
    }
}

fn subject_individual(s: &NamedOrBlankNode) -> Individual {
    match s {
        NamedOrBlankNode::NamedNode(n) => Individual::Named(n.clone()),
        NamedOrBlankNode::BlankNode(b) => Individual::Anonymous(b.clone()),
    }
}

fn is_iri(t: &Term, s: &str) -> bool {
    matches!(t, Term::NamedNode(n) if n.as_str() == s)
}

/// `NN_INT(n)`: a literal whose value is a nonnegative integer.
fn nn_int(t: &Term) -> Option<u32> {
    let Term::Literal(l) = t else { return None };
    let dt = l.datatype().as_str();
    let integer = dt.strip_prefix(XSD).is_some_and(|local| {
        matches!(
            local,
            "nonNegativeInteger"
                | "integer"
                | "positiveInteger"
                | "long"
                | "int"
                | "short"
                | "byte"
                | "unsignedLong"
                | "unsignedInt"
                | "unsignedShort"
                | "unsignedByte"
        )
    });
    if !integer {
        return None;
    }
    let v = l.value().trim();
    let v = v.strip_prefix('+').unwrap_or(v);
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse::<u32>().ok()
}

impl Reader {
    fn new(t: Vec<Triple>) -> Self {
        let mut by_subject: FxHashMap<NamedOrBlankNode, Vec<Ix>> = FxHashMap::default();
        let mut refs: FxHashMap<BlankNode, u32> = FxHashMap::default();
        for (i, tr) in t.iter().enumerate() {
            by_subject.entry(tr.subject.clone()).or_default().push(i);
            if let Term::BlankNode(b) = &tr.object {
                if tr.predicate.as_str() != OWL_ANNOTATED_TARGET {
                    *refs.entry(b.clone()).or_default() += 1;
                }
            }
        }
        let used = vec![false; t.len()];
        Self {
            t,
            used,
            by_subject,
            refs,
            kinds: FxHashMap::default(),
            ce_memo: FxHashMap::default(),
            dr_memo: FxHashMap::default(),
            ope_memo: FxHashMap::default(),
            busy: FxHashSet::default(),
            reifiers: FxHashMap::default(),
            rind: FxHashSet::default(),
            ann_entries: FxHashMap::default(),
            ann_done: FxHashSet::default(),
            header: None,
            seen: FxHashMap::default(),
            out: Ontology::default(),
        }
    }

    // --- Looking things up

    /// The unused triples with subject `s` and predicate `p`.
    fn find(&self, s: &NamedOrBlankNode, p: &str) -> Vec<Ix> {
        self.by_subject
            .get(s)
            .map(|ixs| {
                ixs.iter()
                    .copied()
                    .filter(|&i| !self.used[i] && self.t[i].predicate.as_str() == p)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The one unused triple with subject `s` and predicate `p`, if there is exactly one.
    fn one(&self, s: &NamedOrBlankNode, p: &str) -> Option<Ix> {
        let found = self.find(s, p);
        (found.len() == 1).then(|| found[0])
    }

    /// The unused triple `s rdf:type class`.
    fn typed(&self, s: &NamedOrBlankNode, class: &str) -> Option<Ix> {
        self.find(s, RDF_TYPE)
            .into_iter()
            .find(|&i| is_iri(&self.t[i].object, class))
    }

    fn object(&self, i: Ix) -> Term {
        self.t[i].object.clone()
    }

    fn mark(&mut self, ixs: &[Ix]) {
        for &i in ixs {
            self.used[i] = true;
        }
    }

    fn declared(&self, n: &NamedNode, kind: EntityKind) -> bool {
        if self.kinds.get(n).is_some_and(|k| k & kind.bit() != 0) {
            return true;
        }
        let s = n.as_str();
        match kind {
            EntityKind::Class => s == OWL_THING || s == OWL_NOTHING,
            EntityKind::Datatype => is_built_in_datatype(s),
            EntityKind::ObjectProperty => {
                s == OWL_TOP_OBJECT_PROPERTY || s == OWL_BOTTOM_OBJECT_PROPERTY
            }
            EntityKind::DataProperty => s == OWL_TOP_DATA_PROPERTY || s == OWL_BOTTOM_DATA_PROPERTY,
            EntityKind::AnnotationProperty => BUILT_IN_ANNOTATION_PROPERTIES.contains(&s),
            EntityKind::NamedIndividual => false,
        }
    }

    /// What a property IRI is declared as. A property declared as more than one kind breaks
    /// the typing constraints, which the DL check reports; it is read as the first of object,
    /// data and annotation property here.
    fn prop_kind(&self, p: &NamedNode) -> PropKind {
        if self.declared(p, EntityKind::ObjectProperty) {
            PropKind::Object
        } else if self.declared(p, EntityKind::DataProperty) {
            PropKind::Data
        } else if self.declared(p, EntityKind::AnnotationProperty) {
            PropKind::Annotation
        } else {
            PropKind::Unknown
        }
    }

    /// Whether `t` can only be read as a data range: a datatype, or a blank node shaped like a
    /// data range. Used to decide the kind of an undeclared property from its filler.
    fn data_like(&self, t: &Term) -> bool {
        match t {
            Term::NamedNode(n) => {
                let s = n.as_str();
                (self.declared(n, EntityKind::Datatype) && !self.declared(n, EntityKind::Class))
                    || s.starts_with(XSD)
                    || s == RDFS_LITERAL
                    || (s.starts_with(RDF)
                        && matches!(
                            &s[RDF.len()..],
                            "PlainLiteral"
                                | "XMLLiteral"
                                | "langString"
                                | "dirLangString"
                                | "HTML"
                                | "JSON"
                        ))
            }
            Term::BlankNode(b) => {
                let s = NamedOrBlankNode::BlankNode(b.clone());
                self.typed(&s, RDFS_DATATYPE).is_some()
                    || self.typed(&s, OWL_DATA_RANGE).is_some()
                    || !self.find(&s, OWL_ON_DATATYPE).is_empty()
                    || !self.find(&s, OWL_DATATYPE_COMPLEMENT_OF).is_empty()
            }
            Term::Literal(_) => true,
            Term::Triple(_) => false,
        }
    }

    fn note(&mut self, message: impl Into<String>, triples: Vec<Ix>) {
        self.out.notes.push(MappingProblem {
            message: message.into(),
            triples,
        });
    }

    // --- RDF lists

    /// The members of the well-formed list starting at `head`, and the triples that make it.
    /// A list whose cells are shared, cyclic or malformed is refused.
    fn list(&self, head: &Term) -> Option<(Vec<Term>, Vec<Ix>)> {
        let mut items = Vec::new();
        let mut ixs = Vec::new();
        let mut seen = FxHashSet::default();
        let mut cur = head.clone();
        loop {
            if is_iri(&cur, RDF_NIL) {
                return Some((items, ixs));
            }
            let Term::BlankNode(b) = &cur else {
                return None;
            };
            if !seen.insert(b.clone()) || self.refs.get(b).copied().unwrap_or(0) > 1 {
                return None;
            }
            let s = NamedOrBlankNode::BlankNode(b.clone());
            let first = self.one(&s, RDF_FIRST)?;
            let rest = self.one(&s, RDF_REST)?;
            items.push(self.object(first));
            ixs.push(first);
            ixs.push(rest);
            if let Some(i) = self.typed(&s, RDF_LIST) {
                ixs.push(i);
            }
            cur = self.object(rest);
        }
    }

    // --- Expressions (tables 11 to 15)

    fn ope(&mut self, t: &Term) -> Option<ObjectPropertyExpression> {
        match t {
            Term::NamedNode(n) => {
                if !self.declared(n, EntityKind::ObjectProperty)
                    && (self.declared(n, EntityKind::DataProperty)
                        || self.declared(n, EntityKind::AnnotationProperty))
                {
                    return None;
                }
                Some(ObjectPropertyExpression::Property(n.clone()))
            }
            Term::BlankNode(b) => {
                if let Some(v) = self.ope_memo.get(b) {
                    return v.clone();
                }
                let s = NamedOrBlankNode::BlankNode(b.clone());
                let r = self
                    .one(&s, OWL_INVERSE_OF)
                    .and_then(|i| match self.object(i) {
                        Term::NamedNode(p)
                            if !self.declared(&p, EntityKind::DataProperty)
                                && !self.declared(&p, EntityKind::AnnotationProperty) =>
                        {
                            self.used[i] = true;
                            Some(ObjectPropertyExpression::Inverse(p))
                        }
                        _ => None,
                    });
                self.ope_memo.insert(b.clone(), r.clone());
                r
            }
            _ => None,
        }
    }

    fn dr(&mut self, t: &Term) -> Option<DataRange> {
        match t {
            Term::NamedNode(n) => {
                if self.declared(n, EntityKind::Class) && !self.declared(n, EntityKind::Datatype) {
                    return None;
                }
                Some(DataRange::Datatype(n.clone()))
            }
            Term::BlankNode(b) => {
                if let Some(v) = self.dr_memo.get(b) {
                    return v.clone();
                }
                if !self.busy.insert(b.clone()) {
                    return None;
                }
                let r = self.dr_blank(b);
                self.busy.remove(b);
                self.dr_memo.insert(b.clone(), r.clone());
                r
            }
            _ => None,
        }
    }

    fn dr_blank(&mut self, b: &BlankNode) -> Option<DataRange> {
        let s = NamedOrBlankNode::BlankNode(b.clone());
        let typed = self
            .typed(&s, RDFS_DATATYPE)
            .or_else(|| self.typed(&s, OWL_DATA_RANGE));
        let mut ixs: Vec<Ix> = typed.into_iter().collect();
        let range = if let Some(i) = self.one(&s, OWL_INTERSECTION_OF) {
            typed?;
            let (items, lix) = self.list(&self.object(i))?;
            let mut rs = Vec::new();
            for item in &items {
                rs.push(self.dr(item)?);
            }
            if rs.len() < 2 {
                return None;
            }
            ixs.push(i);
            ixs.extend(lix);
            DataRange::IntersectionOf(rs)
        } else if let Some(i) = self.one(&s, OWL_UNION_OF) {
            typed?;
            let (items, lix) = self.list(&self.object(i))?;
            let mut rs = Vec::new();
            for item in &items {
                rs.push(self.dr(item)?);
            }
            if rs.len() < 2 {
                return None;
            }
            ixs.push(i);
            ixs.extend(lix);
            DataRange::UnionOf(rs)
        } else if let Some(i) = self.one(&s, OWL_DATATYPE_COMPLEMENT_OF) {
            let r = self.dr(&self.object(i))?;
            ixs.push(i);
            if typed.is_none() {
                self.note(
                    format!("{b} is a datatype complement without rdf:type rdfs:Datatype"),
                    vec![i],
                );
            }
            DataRange::ComplementOf(Box::new(r))
        } else if let Some(i) = self.one(&s, OWL_ONE_OF) {
            typed?;
            let (items, lix) = self.list(&self.object(i))?;
            let mut ls = Vec::new();
            for item in items {
                let Term::Literal(l) = item else { return None };
                ls.push(l);
            }
            ixs.push(i);
            ixs.extend(lix);
            if ls.is_empty() {
                // Table 14: an empty enumeration of literals is the empty data range.
                DataRange::ComplementOf(Box::new(DataRange::Datatype(iri(RDFS_LITERAL))))
            } else {
                DataRange::OneOf(ls)
            }
        } else {
            let i = self.one(&s, OWL_ON_DATATYPE)?;
            let Term::NamedNode(dt) = self.object(i) else {
                return None;
            };
            let w = self.one(&s, OWL_WITH_RESTRICTIONS)?;
            let (items, lix) = self.list(&self.object(w))?;
            let mut facets = Vec::new();
            let mut fix = Vec::new();
            for item in items {
                let Term::BlankNode(z) = item else {
                    return None;
                };
                let zs = NamedOrBlankNode::BlankNode(z);
                let zt = self.by_subject.get(&zs)?;
                let live: Vec<Ix> = zt.iter().copied().filter(|&k| !self.used[k]).collect();
                if live.len() != 1 {
                    return None;
                }
                let k = live[0];
                let Term::Literal(value) = self.object(k) else {
                    return None;
                };
                facets.push((self.t[k].predicate.clone(), value));
                fix.push(k);
            }
            ixs.push(i);
            ixs.push(w);
            ixs.extend(lix);
            ixs.extend(fix);
            if typed.is_none() {
                self.note(
                    format!("{b} is a datatype restriction without rdf:type rdfs:Datatype"),
                    vec![i],
                );
            }
            DataRange::Restriction(dt, facets)
        };
        self.mark(&ixs);
        Some(range)
    }

    fn ce(&mut self, t: &Term) -> Option<ClassExpression> {
        match t {
            Term::NamedNode(n) => {
                let s = n.as_str();
                if (self.declared(n, EntityKind::Datatype) && !self.declared(n, EntityKind::Class))
                    || is_built_in_datatype(s)
                {
                    return None;
                }
                // Reserved vocabulary other than owl:Thing and owl:Nothing is not a class.
                if is_reserved(s) && s != OWL_THING && s != OWL_NOTHING {
                    return None;
                }
                Some(ClassExpression::Class(n.clone()))
            }
            Term::BlankNode(b) => {
                if let Some(v) = self.ce_memo.get(b) {
                    return v.clone();
                }
                if !self.busy.insert(b.clone()) {
                    return None;
                }
                let r = self.ce_blank(b);
                self.busy.remove(b);
                self.ce_memo.insert(b.clone(), r.clone());
                r
            }
            _ => None,
        }
    }

    fn ce_list(&mut self, head: &Term) -> Option<(Vec<ClassExpression>, Vec<Ix>)> {
        let (items, ixs) = self.list(head)?;
        let mut cs = Vec::with_capacity(items.len());
        for item in &items {
            cs.push(self.ce(item)?);
        }
        Some((cs, ixs))
    }

    fn ce_blank(&mut self, b: &BlankNode) -> Option<ClassExpression> {
        let s = NamedOrBlankNode::BlankNode(b.clone());
        if self.typed(&s, RDFS_DATATYPE).is_some() || self.typed(&s, OWL_DATA_RANGE).is_some() {
            return None;
        }
        let class_type = self.typed(&s, OWL_CLASS);
        let restriction_type = self.typed(&s, OWL_RESTRICTION);
        let boolean = [
            OWL_INTERSECTION_OF,
            OWL_UNION_OF,
            OWL_COMPLEMENT_OF,
            OWL_ONE_OF,
        ]
        .iter()
        .find_map(|p| self.one(&s, p).map(|i| (*p, i)));
        if let Some((p, i)) = boolean {
            let (ce, mut ixs) = match p {
                OWL_INTERSECTION_OF => {
                    let (mut cs, ixs) = self.ce_list(&self.object(i))?;
                    let ce = match cs.len() {
                        0 => ClassExpression::Class(iri(OWL_THING)),
                        1 => cs.pop().unwrap(),
                        _ => ClassExpression::IntersectionOf(cs),
                    };
                    (ce, ixs)
                }
                OWL_UNION_OF => {
                    let (mut cs, ixs) = self.ce_list(&self.object(i))?;
                    let ce = match cs.len() {
                        0 => ClassExpression::Class(iri(OWL_NOTHING)),
                        1 => cs.pop().unwrap(),
                        _ => ClassExpression::UnionOf(cs),
                    };
                    (ce, ixs)
                }
                OWL_COMPLEMENT_OF => (
                    ClassExpression::ComplementOf(Box::new(self.ce(&self.object(i))?)),
                    Vec::new(),
                ),
                _ => {
                    let (items, ixs) = self.list(&self.object(i))?;
                    let mut is = Vec::new();
                    for item in &items {
                        is.push(individual(item)?);
                    }
                    let ce = if is.is_empty() {
                        ClassExpression::Class(iri(OWL_NOTHING))
                    } else {
                        ClassExpression::OneOf(is)
                    };
                    (ce, ixs)
                }
            };
            ixs.push(i);
            match class_type {
                Some(k) => ixs.push(k),
                None => self.note(
                    format!("{b} is a class expression without rdf:type owl:Class"),
                    vec![i],
                ),
            }
            self.mark(&ixs);
            return Some(ce);
        }
        let (ce, mut ixs) = self.restriction(&s)?;
        match restriction_type {
            Some(k) => ixs.push(k),
            None => self.note(
                format!("{b} is a restriction without rdf:type owl:Restriction"),
                ixs.clone(),
            ),
        }
        // OWL 1 wrote restrictions typed owl:Class as well (table 5).
        if let Some(k) = class_type {
            ixs.push(k);
        }
        if let Some(k) = self.typed(&s, RDFS_CLASS) {
            ixs.push(k);
        }
        self.mark(&ixs);
        Some(ce)
    }

    /// A restriction (the `owl:Restriction` rows of table 13), without its type triple.
    #[allow(clippy::too_many_lines, reason = "one arm per row of table 13")]
    fn restriction(&mut self, s: &NamedOrBlankNode) -> Option<(ClassExpression, Vec<Ix>)> {
        use ClassExpression as C;
        if let Some(pi) = self.one(s, OWL_ON_PROPERTIES) {
            // Data restrictions over several properties.
            let (props, lix) = self.list(&self.object(pi))?;
            let mut ps = Vec::new();
            for p in props {
                let Term::NamedNode(p) = p else { return None };
                ps.push(p);
            }
            if ps.is_empty() {
                return None;
            }
            let mut ixs = vec![pi];
            ixs.extend(lix);
            if let Some(i) = self.one(s, OWL_SOME_VALUES_FROM) {
                let r = self.dr(&self.object(i))?;
                ixs.push(i);
                return Some((C::DataSomeValuesFrom(ps, r), ixs));
            }
            if let Some(i) = self.one(s, OWL_ALL_VALUES_FROM) {
                let r = self.dr(&self.object(i))?;
                ixs.push(i);
                return Some((C::DataAllValuesFrom(ps, r), ixs));
            }
            return None;
        }
        let pi = self.one(s, OWL_ON_PROPERTY)?;
        let prop = self.object(pi);
        let kind = match &prop {
            Term::NamedNode(n) => self.prop_kind(n),
            Term::BlankNode(_) => PropKind::Object,
            _ => return None,
        };
        if kind == PropKind::Annotation {
            return None;
        }
        let mut ixs = vec![pi];
        let data = |me: &Self, filler: Option<&Term>, qualified_data: Option<bool>| match kind {
            PropKind::Object => false,
            PropKind::Data => true,
            _ => qualified_data.unwrap_or_else(|| filler.is_some_and(|f| me.data_like(f))),
        };

        for (pred, all) in [(OWL_SOME_VALUES_FROM, false), (OWL_ALL_VALUES_FROM, true)] {
            if let Some(i) = self.one(s, pred) {
                let filler = self.object(i);
                ixs.push(i);
                if data(self, Some(&filler), None) {
                    let Term::NamedNode(p) = prop else {
                        return None;
                    };
                    let r = self.dr(&filler)?;
                    return Some((
                        if all {
                            C::DataAllValuesFrom(vec![p], r)
                        } else {
                            C::DataSomeValuesFrom(vec![p], r)
                        },
                        ixs,
                    ));
                }
                let p = self.ope(&prop)?;
                let c = Box::new(self.ce(&filler)?);
                return Some((
                    if all {
                        C::AllValuesFrom(p, c)
                    } else {
                        C::SomeValuesFrom(p, c)
                    },
                    ixs,
                ));
            }
        }
        if let Some(i) = self.one(s, OWL_HAS_VALUE) {
            let value = self.object(i);
            ixs.push(i);
            if let Term::Literal(l) = value {
                if kind == PropKind::Object {
                    return None;
                }
                let Term::NamedNode(p) = prop else {
                    return None;
                };
                return Some((C::DataHasValue(p, l), ixs));
            }
            if kind == PropKind::Data {
                return None;
            }
            let p = self.ope(&prop)?;
            return Some((C::HasValue(p, individual(&value)?), ixs));
        }
        if let Some(i) = self.one(s, OWL_HAS_SELF) {
            let Term::Literal(l) = self.object(i) else {
                return None;
            };
            if l.datatype().as_str() != XSD_BOOLEAN || !matches!(l.value(), "true" | "1") {
                return None;
            }
            ixs.push(i);
            return Some((C::HasSelf(self.ope(&prop)?), ixs));
        }
        let cards: [(&str, bool, Ctor, DCtor); 6] = [
            (
                OWL_MIN_QUALIFIED_CARDINALITY,
                true,
                C::MinCardinality,
                C::DataMinCardinality,
            ),
            (
                OWL_MAX_QUALIFIED_CARDINALITY,
                true,
                C::MaxCardinality,
                C::DataMaxCardinality,
            ),
            (
                OWL_QUALIFIED_CARDINALITY,
                true,
                C::ExactCardinality,
                C::DataExactCardinality,
            ),
            (
                OWL_MIN_CARDINALITY,
                false,
                C::MinCardinality,
                C::DataMinCardinality,
            ),
            (
                OWL_MAX_CARDINALITY,
                false,
                C::MaxCardinality,
                C::DataMaxCardinality,
            ),
            (
                OWL_CARDINALITY,
                false,
                C::ExactCardinality,
                C::DataExactCardinality,
            ),
        ];
        for (pred, qualified, object_ctor, data_ctor) in cards {
            let Some(i) = self.one(s, pred) else { continue };
            let n = nn_int(&self.object(i))?;
            ixs.push(i);
            if qualified {
                let on_class = self.one(s, OWL_ON_CLASS);
                let on_range = self.one(s, OWL_ON_DATA_RANGE);
                match (on_class, on_range) {
                    (Some(c), None) if kind != PropKind::Data => {
                        let p = self.ope(&prop)?;
                        let filler = self.ce(&self.object(c))?;
                        ixs.push(c);
                        return Some((object_ctor(n, p, Some(Box::new(filler))), ixs));
                    }
                    (None, Some(r)) if kind != PropKind::Object => {
                        let Term::NamedNode(p) = prop else {
                            return None;
                        };
                        let filler = self.dr(&self.object(r))?;
                        ixs.push(r);
                        return Some((data_ctor(n, p, Some(filler)), ixs));
                    }
                    _ => return None,
                }
            }
            if data(self, None, Some(false)) {
                let Term::NamedNode(p) = prop else {
                    return None;
                };
                return Some((data_ctor(n, p, None), ixs));
            }
            return Some((object_ctor(n, self.ope(&prop)?, None), ixs));
        }
        None
    }

    // --- The steps

    fn run(mut self) -> Ontology {
        self.header();
        self.compatibility();
        self.declarations();
        self.reification();
        self.collect_annotations();
        self.annotated_axioms();
        self.axioms();
        self.annotation_assertions();
        let unparsed: Vec<Ix> = (0..self.t.len()).filter(|&i| !self.used[i]).collect();
        self.out.unparsed = unparsed;
        self.out.triples = std::mem::take(&mut self.t);
        self.out
    }

    /// Table 4: the ontology header.
    fn header(&mut self) {
        let headers: Vec<Ix> = (0..self.t.len())
            .filter(|&i| {
                self.t[i].predicate.as_str() == RDF_TYPE && is_iri(&self.t[i].object, OWL_ONTOLOGY)
            })
            .collect();
        // The header is the one no other header points at (with owl:imports, owl:priorVersion
        // and the like); with several candidates, the first.
        let subjects: Vec<NamedOrBlankNode> =
            headers.iter().map(|&i| self.t[i].subject.clone()).collect();
        let pointed_at = |x: &NamedOrBlankNode| {
            let xt = subject_term(x);
            subjects.iter().any(|h| {
                h != x
                    && self
                        .by_subject
                        .get(h)
                        .is_some_and(|ixs| ixs.iter().any(|&i| self.t[i].object == xt))
            })
        };
        let chosen = headers
            .iter()
            .position(|&i| !pointed_at(&self.t[i].subject))
            .or(if headers.is_empty() { None } else { Some(0) });
        for (k, &i) in headers.iter().enumerate() {
            let s = self.t[i].subject.clone();
            if Some(k) == chosen {
                self.used[i] = true;
                if let NamedOrBlankNode::NamedNode(n) = &s {
                    self.out.iri = Some(n.clone());
                }
                if let Some(v) = self.one(&s, OWL_VERSION_IRI) {
                    if let Term::NamedNode(n) = self.object(v) {
                        self.out.version_iri = Some(n);
                        self.used[v] = true;
                    }
                }
                for m in self.find(&s, OWL_IMPORTS) {
                    if let Term::NamedNode(n) = self.object(m) {
                        self.out.imports.push(n);
                        self.used[m] = true;
                    }
                }
                self.header = Some(s);
            } else {
                // A merged imports closure has a header for each ontology in it. They are
                // read as headers, and noted.
                self.used[i] = true;
                let mut ixs = vec![i];
                for p in [OWL_VERSION_IRI, OWL_IMPORTS] {
                    for m in self.find(&s, p) {
                        if matches!(self.t[m].object, Term::NamedNode(_)) {
                            self.used[m] = true;
                            ixs.push(m);
                        }
                    }
                }
                if let NamedOrBlankNode::NamedNode(n) = &s {
                    self.out.extra_headers.push(n.clone());
                    self.note(
                        format!(
                            "{} is a second ontology header: a document holds one ontology, \
                             but a merged imports closure has one header for each",
                            Iri(n.as_str())
                        ),
                        ixs,
                    );
                }
            }
        }
        // A repeated `x rdf:type owl:Ontology` for the header itself is redundant.
        if let Some(h) = self.header.clone() {
            for i in self.find(&h, RDF_TYPE) {
                if is_iri(&self.t[i].object, OWL_ONTOLOGY) {
                    self.used[i] = true;
                }
            }
        }
    }

    /// Tables 5 and 6: triples OWL 1 DL wrote that OWL 2 makes redundant.
    fn compatibility(&mut self) {
        let redundant: &[(&str, &str)] = &[
            (OWL_CLASS, RDFS_CLASS),
            (RDFS_DATATYPE, RDFS_CLASS),
            (OWL_DATA_RANGE, RDFS_CLASS),
            (OWL_RESTRICTION, RDFS_CLASS),
            (OWL_RESTRICTION, OWL_CLASS),
            (OWL_OBJECT_PROPERTY, RDF_PROPERTY),
            (OWL_FUNCTIONAL_PROPERTY, RDF_PROPERTY),
            (OWL_INVERSE_FUNCTIONAL_PROPERTY, RDF_PROPERTY),
            (OWL_TRANSITIVE_PROPERTY, RDF_PROPERTY),
            (OWL_DATATYPE_PROPERTY, RDF_PROPERTY),
            (OWL_ANNOTATION_PROPERTY, RDF_PROPERTY),
            (OWL_ONTOLOGY_PROPERTY, RDF_PROPERTY),
        ];
        let subjects: Vec<NamedOrBlankNode> = self.by_subject.keys().cloned().collect();
        for s in subjects {
            for (present, remove) in redundant {
                // A restriction keeps its owl:Class typing until the restriction is read, so
                // that a blank node typed both ways is still recognised.
                if *remove == OWL_CLASS {
                    continue;
                }
                if self.typed(&s, present).is_some() {
                    if let Some(i) = self.typed(&s, remove) {
                        self.used[i] = true;
                    }
                }
            }
            if !self.find(&s, RDF_FIRST).is_empty() && !self.find(&s, RDF_REST).is_empty() {
                if let Some(i) = self.typed(&s, RDF_LIST) {
                    self.used[i] = true;
                }
            }
            // Alone, `rdf:Property` says nothing about which kind of property `x` is, and the
            // OWL API ignores it; so does this reader, with a note. A use of `x` still needs a
            // declaration.
            if let (NamedOrBlankNode::NamedNode(n), Some(i)) = (&s, self.typed(&s, RDF_PROPERTY)) {
                self.used[i] = true;
                let message = format!(
                    "{} is typed rdf:Property, which OWL 2 does not read: it declares properties                      with owl:ObjectProperty, owl:DatatypeProperty or owl:AnnotationProperty",
                    Iri(n.as_str())
                );
                self.note(message, vec![i]);
            }
        }
    }

    /// Table 7, with table 6's implied declarations.
    fn declarations(&mut self) {
        for tr in &self.t {
            if tr.predicate.as_str() != RDF_TYPE {
                continue;
            }
            let NamedOrBlankNode::NamedNode(x) = &tr.subject else {
                continue;
            };
            let Term::NamedNode(c) = &tr.object else {
                continue;
            };
            let kind = match c.as_str() {
                OWL_CLASS | RDFS_CLASS => EntityKind::Class,
                RDFS_DATATYPE => EntityKind::Datatype,
                OWL_OBJECT_PROPERTY
                | OWL_INVERSE_FUNCTIONAL_PROPERTY
                | OWL_TRANSITIVE_PROPERTY
                | OWL_SYMMETRIC_PROPERTY => EntityKind::ObjectProperty,
                OWL_DATATYPE_PROPERTY => EntityKind::DataProperty,
                OWL_ANNOTATION_PROPERTY | OWL_ONTOLOGY_PROPERTY => EntityKind::AnnotationProperty,
                OWL_NAMED_INDIVIDUAL => EntityKind::NamedIndividual,
                _ => continue,
            };
            *self.kinds.entry(x.clone()).or_default() |= kind.bit();
        }
    }

    /// Table 8, and an index of the reification nodes by the triple they reify.
    fn reification(&mut self) {
        let mut blank_axioms = Vec::new();
        for (i, tr) in self.t.iter().enumerate() {
            if tr.predicate.as_str() != RDF_TYPE {
                continue;
            }
            let NamedOrBlankNode::BlankNode(b) = &tr.subject else {
                continue;
            };
            let Term::NamedNode(c) = &tr.object else {
                continue;
            };
            match c.as_str() {
                OWL_AXIOM | OWL_ANNOTATION => blank_axioms.push((b.clone(), i)),
                OWL_ALL_DISJOINT_CLASSES
                | OWL_ALL_DISJOINT_PROPERTIES
                | OWL_ALL_DIFFERENT
                | OWL_NEGATIVE_PROPERTY_ASSERTION => {
                    self.rind.insert(b.clone());
                }
                _ => {}
            }
        }
        for (b, type_ix) in blank_axioms {
            self.rind.insert(b.clone());
            let s = NamedOrBlankNode::BlankNode(b.clone());
            let (Some(si), Some(pi), Some(oi)) = (
                self.one(&s, OWL_ANNOTATED_SOURCE),
                self.one(&s, OWL_ANNOTATED_PROPERTY),
                self.one(&s, OWL_ANNOTATED_TARGET),
            ) else {
                continue;
            };
            let (Some(source), Term::NamedNode(property)) =
                (term_node(&self.t[si].object), self.object(pi))
            else {
                continue;
            };
            let target = self.object(oi);
            self.reifiers
                .entry((source, property, target))
                .or_default()
                .push(Reifier {
                    node: b,
                    triples: vec![type_ix, si, pi, oi],
                });
        }
    }

    /// Table 10, first half: find every annotation triple, so that the axiom step leaves them
    /// alone. They are assembled into annotations when their subject's are needed.
    fn collect_annotations(&mut self) {
        for i in 0..self.t.len() {
            if self.used[i] {
                continue;
            }
            let p = &self.t[i].predicate;
            if self.prop_kind(p) != PropKind::Annotation {
                continue;
            }
            self.ann_entries
                .entry(self.t[i].subject.clone())
                .or_default()
                .push(i);
        }
    }

    /// Table 10, second half: the annotations on `x`, each with the annotations on it, from
    /// an `owl:Annotation` (or, for an annotation assertion, `owl:Axiom`) reification.
    fn annotations_of(&mut self, x: &NamedOrBlankNode) -> Vec<Annotation> {
        if !self.ann_done.insert(x.clone()) {
            return Vec::new();
        }
        let entries = self.ann_entries.get(x).cloned().unwrap_or_default();
        let mut out = Vec::new();
        for i in entries {
            if self.used[i] || self.annotation_from(i, Vec::new()).is_none() {
                continue;
            }
            self.used[i] = true;
            let (annotations, _) = self.reified_annotations(i);
            if let Some(a) = self.annotation_from(i, annotations) {
                out.push(a);
            }
        }
        out
    }

    /// The annotations a reification of triple `i` carries, consuming the reification.
    fn reified_annotations(&mut self, i: Ix) -> (Vec<Annotation>, Vec<Ix>) {
        let key = (
            self.t[i].subject.clone(),
            self.t[i].predicate.clone(),
            self.t[i].object.clone(),
        );
        let Some(rs) = self.reifiers.remove(&key) else {
            return (Vec::new(), Vec::new());
        };
        let mut annotations = Vec::new();
        let mut ixs = Vec::new();
        for r in rs {
            self.mark(&r.triples);
            ixs.extend(&r.triples);
            let node = NamedOrBlankNode::BlankNode(r.node);
            annotations.extend(self.annotations_of(&node));
        }
        (annotations, ixs)
    }

    fn annotation_from(&self, i: Ix, annotations: Vec<Annotation>) -> Option<Annotation> {
        let value = match &self.t[i].object {
            Term::NamedNode(n) => AnnotationValue::Iri(n.clone()),
            Term::BlankNode(b) => AnnotationValue::Anonymous(b.clone()),
            Term::Literal(l) => AnnotationValue::Literal(l.clone()),
            // An RDF 1.2 triple term is no annotation value OWL 2 has.
            Term::Triple(_) => return None,
        };
        Some(Annotation {
            property: self.t[i].predicate.clone(),
            value,
            annotations,
        })
    }

    /// Add an axiom. An ontology is a set of axioms, so one structurally equal to an axiom
    /// already read (two blank-node copies of the same restriction, say, in a merged file)
    /// is the same axiom: its triples join the first one's.
    fn push(&mut self, axiom: Axiom, annotations: Vec<Annotation>, triples: Vec<Ix>) {
        use std::hash::{BuildHasher, Hash, Hasher};
        self.mark(&triples);
        let mut h = rustc_hash::FxBuildHasher.build_hasher();
        axiom.hash(&mut h);
        annotations.hash(&mut h);
        let key = h.finish();
        let same = self.seen.get(&key).and_then(|ixs| {
            ixs.iter().copied().find(|&k| {
                let r = &self.out.axioms[k];
                r.axiom == axiom && r.annotations == annotations
            })
        });
        if let Some(k) = same {
            self.out.axioms[k].triples.extend(triples);
            return;
        }
        self.seen
            .entry(key)
            .or_default()
            .push(self.out.axioms.len());
        self.out.axioms.push(AxiomRecord {
            axiom,
            annotations,
            triples,
        });
    }

    /// Table 17: axioms with annotations, whose main triple an `owl:Axiom` node reifies.
    fn annotated_axioms(&mut self) {
        let mut keys: Vec<_> = self
            .reifiers
            .iter()
            .map(|(k, rs)| (rs[0].triples[0], k.clone()))
            .collect();
        keys.sort_by_key(|(first, _)| *first);
        for (_, key) in keys {
            let Some(main) = self.by_subject.get(&key.0).and_then(|ixs| {
                ixs.iter().copied().find(|&i| {
                    !self.used[i] && self.t[i].predicate == key.1 && self.t[i].object == key.2
                })
            }) else {
                continue;
            };
            // Only owl:Axiom nodes annotate axioms.
            let axiom_nodes = self.reifiers.get(&key).is_some_and(|rs| {
                rs.iter()
                    .all(|r| self.t[r.triples[0]].object == Term::NamedNode(iri(OWL_AXIOM)))
            });
            if !axiom_nodes || self.prop_kind(&key.1) == PropKind::Annotation {
                continue;
            }
            let Some((axiom, side)) = self.axiom_from(main) else {
                continue;
            };
            let rs = self.reifiers.remove(&key).unwrap_or_default();
            for r in rs {
                self.mark(&r.triples);
                let node = NamedOrBlankNode::BlankNode(r.node.clone());
                let annotations = self.annotations_of(&node);
                let mut triples = vec![main];
                triples.extend(&side);
                triples.extend(&r.triples);
                self.push(axiom.clone(), annotations, triples);
            }
        }
    }

    /// Tables 16 and 18: axioms without annotations.
    fn axioms(&mut self) {
        for i in 0..self.t.len() {
            if self.used[i] {
                continue;
            }
            if self.prop_kind(&self.t[i].predicate) == PropKind::Annotation {
                continue;
            }
            if let Some((axiom, side)) = self.axiom_from(i) {
                let annotations = match (&axiom, &self.t[i].subject) {
                    // The blank-node axioms carry their annotations on the node itself.
                    (
                        Axiom::DisjointClasses(_)
                        | Axiom::DisjointObjectProperties(_)
                        | Axiom::DisjointDataProperties(_)
                        | Axiom::DifferentIndividuals(_)
                        | Axiom::NegativeObjectPropertyAssertion(..)
                        | Axiom::NegativeDataPropertyAssertion(..),
                        NamedOrBlankNode::BlankNode(b),
                    ) if self.rind.contains(b) => {
                        let node = NamedOrBlankNode::BlankNode(b.clone());
                        self.annotations_of(&node)
                    }
                    _ => Vec::new(),
                };
                let mut triples = vec![i];
                triples.extend(side);
                self.push(axiom, annotations, triples);
            }
        }
    }

    /// The annotations left over once every axiom is read, as annotation assertions on their
    /// subjects; the header's are the ontology's own annotations.
    fn annotation_assertions(&mut self) {
        if let Some(h) = self.header.clone() {
            let annotations = self.annotations_of(&h);
            self.out.annotations = annotations;
        }
        let mut subjects: Vec<(Ix, NamedOrBlankNode)> = self
            .ann_entries
            .iter()
            .filter_map(|(s, ixs)| ixs.first().map(|&i| (i, s.clone())))
            .collect();
        subjects.sort_by_key(|(i, _)| *i);
        for (_, s) in subjects {
            if let NamedOrBlankNode::BlankNode(b) = &s {
                if self.rind.contains(b) {
                    continue;
                }
            }
            if self.ann_done.contains(&s) {
                continue;
            }
            self.ann_done.insert(s.clone());
            let entries = self.ann_entries.get(&s).cloned().unwrap_or_default();
            for i in entries {
                if self.used[i] {
                    continue;
                }
                let Some(a) = self.annotation_from(i, Vec::new()) else {
                    continue;
                };
                self.used[i] = true;
                let (annotations, reification) = self.reified_annotations(i);
                let subject = match &s {
                    NamedOrBlankNode::NamedNode(n) => AnnotationSubject::Iri(n.clone()),
                    NamedOrBlankNode::BlankNode(b) => AnnotationSubject::Anonymous(b.clone()),
                };
                let mut triples = vec![i];
                triples.extend(reification);
                self.push(
                    Axiom::AnnotationAssertion(a.property, subject, a.value),
                    annotations,
                    triples,
                );
            }
        }
    }

    /// The axiom whose main triple is `i`, and the other triples it is made of. Nothing is
    /// marked used here except expressions, which are memoised as the specification's CE,
    /// DR and OPE functions are; the caller marks the axiom's own triples.
    #[allow(clippy::too_many_lines, reason = "one arm per row of tables 16 and 18")]
    fn axiom_from(&mut self, i: Ix) -> Option<(Axiom, Vec<Ix>)> {
        let s = self.t[i].subject.clone();
        let p = self.t[i].predicate.as_str().to_owned();
        let o = self.object(i);
        let st = subject_term(&s);
        match p.as_str() {
            RDF_TYPE => self.typing_axiom(&s, &o),
            RDFS_SUB_CLASS_OF => Some((Axiom::SubClassOf(self.ce(&st)?, self.ce(&o)?), Vec::new())),
            OWL_EQUIVALENT_CLASS => {
                if let NamedOrBlankNode::NamedNode(n) = &s {
                    if self.declared(n, EntityKind::Datatype)
                        && !self.declared(n, EntityKind::Class)
                    {
                        return Some((
                            Axiom::DatatypeDefinition(n.clone(), self.dr(&o)?),
                            Vec::new(),
                        ));
                    }
                }
                Some((
                    Axiom::EquivalentClasses(vec![self.ce(&st)?, self.ce(&o)?]),
                    Vec::new(),
                ))
            }
            OWL_DISJOINT_WITH => Some((
                Axiom::DisjointClasses(vec![self.ce(&st)?, self.ce(&o)?]),
                Vec::new(),
            )),
            OWL_DISJOINT_UNION_OF => {
                let NamedOrBlankNode::NamedNode(c) = &s else {
                    return None;
                };
                let (cs, ixs) = self.ce_list(&o)?;
                (cs.len() >= 2).then(|| (Axiom::DisjointUnion(c.clone(), cs), ixs))
            }
            RDFS_SUB_PROPERTY_OF => self.sub_property(&s, &o),
            OWL_PROPERTY_CHAIN_AXIOM => {
                let sup = self.ope(&st)?;
                let (items, ixs) = self.list(&o)?;
                if items.len() < 2 {
                    return None;
                }
                let mut chain = Vec::new();
                for item in &items {
                    chain.push(self.ope(item)?);
                }
                Some((
                    Axiom::SubObjectPropertyOf(SubObjectProperty::Chain(chain), sup),
                    ixs,
                ))
            }
            OWL_EQUIVALENT_PROPERTY | OWL_PROPERTY_DISJOINT_WITH => {
                let equivalent = p == OWL_EQUIVALENT_PROPERTY;
                match self.pair_kind(&st, &o) {
                    PropKind::Data => {
                        let (Term::NamedNode(a), Term::NamedNode(b)) = (st, o) else {
                            return None;
                        };
                        Some((
                            if equivalent {
                                Axiom::EquivalentDataProperties(vec![a, b])
                            } else {
                                Axiom::DisjointDataProperties(vec![a, b])
                            },
                            Vec::new(),
                        ))
                    }
                    PropKind::Annotation => None,
                    _ => {
                        let ps = vec![self.ope(&st)?, self.ope(&o)?];
                        Some((
                            if equivalent {
                                Axiom::EquivalentObjectProperties(ps)
                            } else {
                                Axiom::DisjointObjectProperties(ps)
                            },
                            Vec::new(),
                        ))
                    }
                }
            }
            RDFS_DOMAIN | RDFS_RANGE => self.domain_range(&s, &o, p == RDFS_DOMAIN),
            OWL_INVERSE_OF => {
                // A blank subject is an inverse property expression, read where it is used.
                let NamedOrBlankNode::NamedNode(_) = &s else {
                    return None;
                };
                Some((
                    Axiom::InverseObjectProperties(self.ope(&st)?, self.ope(&o)?),
                    Vec::new(),
                ))
            }
            OWL_HAS_KEY => {
                let c = self.ce(&st)?;
                let (items, ixs) = self.list(&o)?;
                let mut ops = Vec::new();
                let mut dps = Vec::new();
                for item in items {
                    match &item {
                        Term::NamedNode(n) if self.prop_kind(n) == PropKind::Data => {
                            dps.push(n.clone());
                        }
                        _ => ops.push(self.ope(&item)?),
                    }
                }
                if ops.is_empty() && dps.is_empty() {
                    return None;
                }
                Some((Axiom::HasKey(c, ops, dps), ixs))
            }
            OWL_SAME_AS | OWL_DIFFERENT_FROM => {
                let pair = vec![subject_individual(&s), individual(&o)?];
                Some((
                    if p == OWL_SAME_AS {
                        Axiom::SameIndividual(pair)
                    } else {
                        Axiom::DifferentIndividuals(pair)
                    },
                    Vec::new(),
                ))
            }
            OWL_COMPLEMENT_OF | OWL_UNION_OF | OWL_INTERSECTION_OF | OWL_ONE_OF => {
                // Table 18: OWL 1 DL wrote these on a named class.
                let NamedOrBlankNode::NamedNode(c) = &s else {
                    return None;
                };
                if self.declared(c, EntityKind::Datatype) {
                    return None;
                }
                let named = ClassExpression::Class(c.clone());
                let (ce, ixs) = match p.as_str() {
                    OWL_COMPLEMENT_OF => (
                        ClassExpression::ComplementOf(Box::new(self.ce(&o)?)),
                        Vec::new(),
                    ),
                    OWL_ONE_OF => {
                        let (items, ixs) = self.list(&o)?;
                        let mut is = Vec::new();
                        for item in &items {
                            is.push(individual(item)?);
                        }
                        if is.is_empty() {
                            (ClassExpression::Class(iri(OWL_NOTHING)), ixs)
                        } else {
                            (ClassExpression::OneOf(is), ixs)
                        }
                    }
                    _ => {
                        let union = p == OWL_UNION_OF;
                        let (mut cs, ixs) = self.ce_list(&o)?;
                        let ce = match cs.len() {
                            0 => ClassExpression::Class(iri(if union {
                                OWL_NOTHING
                            } else {
                                OWL_THING
                            })),
                            1 => cs.pop().unwrap(),
                            _ if union => ClassExpression::UnionOf(cs),
                            _ => ClassExpression::IntersectionOf(cs),
                        };
                        (ce, ixs)
                    }
                };
                Some((Axiom::EquivalentClasses(vec![named, ce]), ixs))
            }
            _ => self.assertion(&s, &p, &o),
        }
    }

    fn typing_axiom(&mut self, s: &NamedOrBlankNode, o: &Term) -> Option<(Axiom, Vec<Ix>)> {
        if let Term::BlankNode(_) = o {
            // A class assertion with an anonymous class expression.
            let c = self.ce(o)?;
            return Some((Axiom::ClassAssertion(c, subject_individual(s)), Vec::new()));
        }
        let Term::NamedNode(c) = o else { return None };
        let st = subject_term(s);
        let declaration = |kind| match s {
            NamedOrBlankNode::NamedNode(n) => {
                Some((Axiom::Declaration(kind, n.clone()), Vec::new()))
            }
            NamedOrBlankNode::BlankNode(_) => None,
        };
        match c.as_str() {
            OWL_CLASS => declaration(EntityKind::Class),
            RDFS_CLASS => {
                // Table 5 drops `rdfs:Class` beside `owl:Class`; alone, the OWL API reads it
                // as a class declaration, and so does this reader, with a note.
                let NamedOrBlankNode::NamedNode(n) = s else {
                    return None;
                };
                self.note(
                    format!(
                        "{} is typed rdfs:Class, read as a class: OWL 2 declares classes with \
                         owl:Class",
                        Iri(n.as_str())
                    ),
                    Vec::new(),
                );
                declaration(EntityKind::Class)
            }
            RDFS_DATATYPE => declaration(EntityKind::Datatype),
            OWL_OBJECT_PROPERTY => declaration(EntityKind::ObjectProperty),
            OWL_DATATYPE_PROPERTY => declaration(EntityKind::DataProperty),
            OWL_ANNOTATION_PROPERTY | OWL_ONTOLOGY_PROPERTY => {
                declaration(EntityKind::AnnotationProperty)
            }
            OWL_NAMED_INDIVIDUAL => declaration(EntityKind::NamedIndividual),
            OWL_FUNCTIONAL_PROPERTY => match &st {
                Term::NamedNode(n) if self.prop_kind(n) == PropKind::Data => {
                    Some((Axiom::FunctionalDataProperty(n.clone()), Vec::new()))
                }
                _ => Some((Axiom::FunctionalObjectProperty(self.ope(&st)?), Vec::new())),
            },
            OWL_INVERSE_FUNCTIONAL_PROPERTY => Some((
                Axiom::InverseFunctionalObjectProperty(self.ope(&st)?),
                Vec::new(),
            )),
            OWL_REFLEXIVE_PROPERTY => {
                Some((Axiom::ReflexiveObjectProperty(self.ope(&st)?), Vec::new()))
            }
            OWL_IRREFLEXIVE_PROPERTY => {
                Some((Axiom::IrreflexiveObjectProperty(self.ope(&st)?), Vec::new()))
            }
            OWL_SYMMETRIC_PROPERTY => {
                Some((Axiom::SymmetricObjectProperty(self.ope(&st)?), Vec::new()))
            }
            OWL_ASYMMETRIC_PROPERTY => {
                Some((Axiom::AsymmetricObjectProperty(self.ope(&st)?), Vec::new()))
            }
            OWL_TRANSITIVE_PROPERTY => {
                Some((Axiom::TransitiveObjectProperty(self.ope(&st)?), Vec::new()))
            }
            OWL_DEPRECATED_CLASS | OWL_DEPRECATED_PROPERTY => {
                let NamedOrBlankNode::NamedNode(n) = s else {
                    return None;
                };
                Some((
                    Axiom::AnnotationAssertion(
                        iri(OWL_DEPRECATED),
                        AnnotationSubject::Iri(n.clone()),
                        AnnotationValue::Literal(Literal::new_typed_literal(
                            "true",
                            iri(XSD_BOOLEAN),
                        )),
                    ),
                    Vec::new(),
                ))
            }
            OWL_ALL_DISJOINT_CLASSES | OWL_ALL_DISJOINT_PROPERTIES | OWL_ALL_DIFFERENT => {
                self.all_members(s, c.as_str())
            }
            OWL_NEGATIVE_PROPERTY_ASSERTION => self.negative_assertion(s),
            OWL_THING | OWL_NOTHING => {
                let c = ClassExpression::Class(c.clone());
                Some((Axiom::ClassAssertion(c, subject_individual(s)), Vec::new()))
            }
            other if is_reserved(other) => None,
            _ => {
                // A blank node that is itself an expression is not an individual.
                let c = self.ce(o)?;
                Some((Axiom::ClassAssertion(c, subject_individual(s)), Vec::new()))
            }
        }
    }

    fn all_members(&mut self, s: &NamedOrBlankNode, class: &str) -> Option<(Axiom, Vec<Ix>)> {
        let NamedOrBlankNode::BlankNode(_) = s else {
            return None;
        };
        let (mi, distinct) = match (self.one(s, OWL_MEMBERS), self.one(s, OWL_DISTINCT_MEMBERS)) {
            (Some(m), None) => (m, false),
            (None, Some(m)) if class == OWL_ALL_DIFFERENT => (m, true),
            _ => return None,
        };
        let _ = distinct;
        let (items, mut ixs) = self.list(&self.object(mi))?;
        ixs.push(mi);
        if items.len() < 2 {
            return None;
        }
        let axiom = match class {
            OWL_ALL_DISJOINT_CLASSES => {
                let mut cs = Vec::new();
                for item in &items {
                    cs.push(self.ce(item)?);
                }
                Axiom::DisjointClasses(cs)
            }
            OWL_ALL_DISJOINT_PROPERTIES => {
                let data = items.iter().all(
                    |t| matches!(t, Term::NamedNode(n) if self.prop_kind(n) == PropKind::Data),
                );
                if data {
                    Axiom::DisjointDataProperties(
                        items
                            .iter()
                            .filter_map(|t| match t {
                                Term::NamedNode(n) => Some(n.clone()),
                                _ => None,
                            })
                            .collect(),
                    )
                } else {
                    let mut ps = Vec::new();
                    for item in &items {
                        ps.push(self.ope(item)?);
                    }
                    Axiom::DisjointObjectProperties(ps)
                }
            }
            _ => {
                let mut is = Vec::new();
                for item in &items {
                    is.push(individual(item)?);
                }
                Axiom::DifferentIndividuals(is)
            }
        };
        Some((axiom, ixs))
    }

    fn negative_assertion(&mut self, s: &NamedOrBlankNode) -> Option<(Axiom, Vec<Ix>)> {
        let NamedOrBlankNode::BlankNode(_) = s else {
            return None;
        };
        let si = self.one(s, OWL_SOURCE_INDIVIDUAL)?;
        let pi = self.one(s, OWL_ASSERTION_PROPERTY)?;
        let source = individual(&self.object(si))?;
        let prop = self.object(pi);
        if let Some(ti) = self.one(s, OWL_TARGET_INDIVIDUAL) {
            let target = individual(&self.object(ti))?;
            let p = self.ope(&prop)?;
            return Some((
                Axiom::NegativeObjectPropertyAssertion(p, source, target),
                vec![si, pi, ti],
            ));
        }
        let vi = self.one(s, OWL_TARGET_VALUE)?;
        let Term::Literal(value) = self.object(vi) else {
            return None;
        };
        let Term::NamedNode(p) = prop else {
            return None;
        };
        if self.prop_kind(&p) == PropKind::Object {
            return None;
        }
        Some((
            Axiom::NegativeDataPropertyAssertion(p, source, value),
            vec![si, pi, vi],
        ))
    }

    /// The kind two properties share, for axioms that relate them: what either is declared
    /// as, or unknown.
    fn pair_kind(&self, a: &Term, b: &Term) -> PropKind {
        let kind = |t: &Term| match t {
            Term::NamedNode(n) => self.prop_kind(n),
            Term::BlankNode(_) => PropKind::Object,
            _ => PropKind::Unknown,
        };
        match (kind(a), kind(b)) {
            (PropKind::Unknown, k) | (k, PropKind::Unknown) => k,
            (k, l) if k == l => k,
            // Declared as different kinds: the typing constraints are broken already, and
            // the axiom cannot be read.
            _ => PropKind::Annotation,
        }
    }

    fn sub_property(&mut self, s: &NamedOrBlankNode, o: &Term) -> Option<(Axiom, Vec<Ix>)> {
        let st = subject_term(s);
        let both_annotation = matches!((&st, o), (Term::NamedNode(a), Term::NamedNode(b))
            if self.prop_kind(a) == PropKind::Annotation && self.prop_kind(b) == PropKind::Annotation);
        if both_annotation {
            let (Term::NamedNode(a), Term::NamedNode(b)) = (st, o.clone()) else {
                return None;
            };
            return Some((Axiom::SubAnnotationPropertyOf(a, b), Vec::new()));
        }
        match self.pair_kind(&st, o) {
            PropKind::Data => {
                let (Term::NamedNode(a), Term::NamedNode(b)) = (st, o.clone()) else {
                    return None;
                };
                Some((Axiom::SubDataPropertyOf(a, b), Vec::new()))
            }
            PropKind::Annotation => None,
            _ => Some((
                Axiom::SubObjectPropertyOf(
                    SubObjectProperty::Expression(self.ope(&st)?),
                    self.ope(o)?,
                ),
                Vec::new(),
            )),
        }
    }

    fn domain_range(
        &mut self,
        s: &NamedOrBlankNode,
        o: &Term,
        domain: bool,
    ) -> Option<(Axiom, Vec<Ix>)> {
        let st = subject_term(s);
        let kind = match &st {
            Term::NamedNode(n) => self.prop_kind(n),
            Term::BlankNode(_) => PropKind::Object,
            _ => return None,
        };
        let kind = match kind {
            PropKind::Unknown if !domain && self.data_like(o) => PropKind::Data,
            PropKind::Unknown => PropKind::Object,
            k => k,
        };
        match kind {
            PropKind::Annotation => {
                let (Term::NamedNode(p), Term::NamedNode(v)) = (st, o.clone()) else {
                    return None;
                };
                Some((
                    if domain {
                        Axiom::AnnotationPropertyDomain(p, v)
                    } else {
                        Axiom::AnnotationPropertyRange(p, v)
                    },
                    Vec::new(),
                ))
            }
            PropKind::Data => {
                let Term::NamedNode(p) = st else { return None };
                Some((
                    if domain {
                        Axiom::DataPropertyDomain(p, self.ce(o)?)
                    } else {
                        Axiom::DataPropertyRange(p, self.dr(o)?)
                    },
                    Vec::new(),
                ))
            }
            _ => {
                let p = self.ope(&st)?;
                let c = self.ce(o)?;
                Some((
                    if domain {
                        Axiom::ObjectPropertyDomain(p, c)
                    } else {
                        Axiom::ObjectPropertyRange(p, c)
                    },
                    Vec::new(),
                ))
            }
        }
    }

    /// `x p y` where `p` is not built-in vocabulary: a property assertion.
    fn assertion(&mut self, s: &NamedOrBlankNode, p: &str, o: &Term) -> Option<(Axiom, Vec<Ix>)> {
        let p = iri(p);
        let kind = self.prop_kind(&p);
        if kind == PropKind::Unknown && is_reserved(p.as_str()) {
            return None;
        }
        // A reification node's own triples are not assertions.
        if let NamedOrBlankNode::BlankNode(b) = s {
            if self.rind.contains(b) {
                return None;
            }
        }
        match (kind, o) {
            (PropKind::Data | PropKind::Unknown, Term::Literal(l)) => Some((
                Axiom::DataPropertyAssertion(p, subject_individual(s), l.clone()),
                Vec::new(),
            )),
            (PropKind::Object | PropKind::Unknown, Term::NamedNode(_) | Term::BlankNode(_)) => {
                Some((
                    Axiom::ObjectPropertyAssertion(
                        ObjectPropertyExpression::Property(p),
                        subject_individual(s),
                        individual(o)?,
                    ),
                    Vec::new(),
                ))
            }
            _ => None,
        }
    }
}
