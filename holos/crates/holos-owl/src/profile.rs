//! The OWL 2 profiles: which of OWL 2 DL, EL, QL and RL an ontology falls in, and why not.
//!
//! OWL 2 DL is the structural specification's typing constraints (section 5.8.1), the
//! reserved vocabulary (sections 2.4 and 5), and the global restrictions (section 11), on top
//! of the mapping to RDF graphs having read every triple. EL, QL and RL are the grammars of
//! OWL 2 Profiles, sections 2 to 4. Each profile is a restriction of OWL 2 DL, so an ontology
//! outside DL is outside all four; the EL, QL and RL reports list only the violations of their
//! own grammar, and their verdict also takes DL's into account.
//!
//! As in the OWL API, annotations are not checked: their values may be any literal, IRI or
//! anonymous individual, whatever datatype or declaration it has.

use crate::model::*;
use crate::vocab::*;
use crate::walk::{self, Part};
use oxrdf::NamedNode;
use rustc_hash::{FxHashMap, FxHashSet};
use std::fmt;

/// An OWL 2 profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Profile {
    /// OWL 2 DL: the structural specification's global restrictions.
    Dl,
    /// OWL 2 EL.
    El,
    /// OWL 2 QL.
    Ql,
    /// OWL 2 RL.
    Rl,
}

impl Profile {
    /// The four, in the order they are reported.
    pub const ALL: [Profile; 4] = [Profile::Dl, Profile::El, Profile::Ql, Profile::Rl];

    /// "DL", "EL", "QL" or "RL".
    #[must_use]
    pub fn short(self) -> &'static str {
        match self {
            Self::Dl => "DL",
            Self::El => "EL",
            Self::Ql => "QL",
            Self::Rl => "RL",
        }
    }

    /// Read "DL", "el", "OWL 2 QL", "owl2-rl" and the like.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_uppercase();
        let s = s
            .trim_start_matches("OWL")
            .trim_start_matches([' ', '2', '-', '_'])
            .trim_start_matches(['2', ' ', '-', '_']);
        match s {
            "DL" => Some(Self::Dl),
            "EL" => Some(Self::El),
            "QL" => Some(Self::Ql),
            "RL" => Some(Self::Rl),
            _ => None,
        }
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OWL 2 {}", self.short())
    }
}

/// One reason an ontology is outside a profile.
#[derive(Clone, Debug)]
pub struct Violation {
    /// A short name for the rule broken: `undeclared`, `axiom`, `superclass`, …
    pub rule: &'static str,
    /// What is wrong, in a sentence.
    pub message: String,
    /// The axiom it is in, as an index into [`Ontology::axioms`].
    pub axiom: Option<usize>,
    /// The triples it concerns, as indexes into [`Ontology::triples`], when no axiom does.
    pub triples: Vec<usize>,
}

/// The verdict for one profile.
#[derive(Clone, Debug)]
pub struct ProfileReport {
    /// The profile.
    pub profile: Profile,
    /// Whether the ontology is in the profile. For EL, QL and RL this needs OWL 2 DL too.
    pub in_profile: bool,
    /// The violations of this profile's own rules.
    pub violations: Vec<Violation>,
}

/// The four verdicts, and the ontology's expressivity.
#[derive(Clone, Debug)]
pub struct Report {
    /// OWL 2 DL's verdict.
    pub dl: ProfileReport,
    /// OWL 2 EL's verdict.
    pub el: ProfileReport,
    /// OWL 2 QL's verdict.
    pub ql: ProfileReport,
    /// OWL 2 RL's verdict.
    pub rl: ProfileReport,
    /// The description logic the axioms use, such as `ALCHIQ(D)` or `EL++`.
    pub expressivity: String,
    /// RDF that is not as the mapping writes it but is read the way the OWL API reads it
    /// (see [`Ontology::notes`]). Notes do not change any verdict.
    pub notes: Vec<Violation>,
}

impl Report {
    /// One profile's verdict.
    #[must_use]
    pub fn get(&self, p: Profile) -> &ProfileReport {
        match p {
            Profile::Dl => &self.dl,
            Profile::El => &self.el,
            Profile::Ql => &self.ql,
            Profile::Rl => &self.rl,
        }
    }
}

/// Check `o` against the four profiles.
#[must_use]
pub fn check(o: &Ontology) -> Report {
    let ctx = Context::new(o);
    let dl = ctx.dl();
    let dl_ok = dl.is_empty();
    let report = |profile, violations: Vec<Violation>| ProfileReport {
        profile,
        in_profile: (profile == Profile::Dl || dl_ok) && violations.is_empty(),
        violations,
    };
    Report {
        el: report(Profile::El, ctx.el()),
        ql: report(Profile::Ql, ctx.ql()),
        rl: report(Profile::Rl, ctx.rl()),
        dl: report(Profile::Dl, dl),
        expressivity: crate::expressivity::of(o),
        notes: o
            .notes
            .iter()
            .map(|n| Violation {
                rule: "note",
                message: n.message.clone(),
                axiom: None,
                triples: n.triples.clone(),
            })
            .collect(),
    }
}

struct Context<'a> {
    o: &'a Ontology,
    kinds: FxHashMap<&'a NamedNode, u8>,
    /// Datatypes with a definition in the ontology, and how many.
    defined: FxHashMap<&'a NamedNode, usize>,
    /// The object property expressions that are not simple (section 11.1).
    non_simple: FxHashSet<ObjectPropertyExpression>,
}

fn v(rule: &'static str, message: String, axiom: usize) -> Violation {
    Violation {
        rule,
        message,
        axiom: Some(axiom),
        triples: Vec::new(),
    }
}

fn name(n: &NamedNode) -> Iri<'_> {
    Iri(n.as_str())
}

impl<'a> Context<'a> {
    fn new(o: &'a Ontology) -> Self {
        let mut kinds: FxHashMap<&NamedNode, u8> = FxHashMap::default();
        let mut defined: FxHashMap<&NamedNode, usize> = FxHashMap::default();
        for rec in &o.axioms {
            match &rec.axiom {
                Axiom::Declaration(kind, n) => *kinds.entry(n).or_default() |= kind.bit(),
                Axiom::DatatypeDefinition(d, _) => *defined.entry(d).or_default() += 1,
                _ => {}
            }
        }
        Self {
            o,
            kinds,
            defined,
            non_simple: non_simple(o),
        }
    }

    fn declared(&self, n: &NamedNode, kind: EntityKind) -> bool {
        if self.kinds.get(n).is_some_and(|k| k & kind.bit() != 0) {
            return true;
        }
        built_in(n.as_str(), kind)
    }

    /// A datatype the ontology may use: built in, or given a definition.
    fn known_datatype(&self, d: &NamedNode) -> bool {
        is_built_in_datatype(d.as_str()) || self.defined.contains_key(d)
    }

    // --- OWL 2 DL

    fn dl(&self) -> Vec<Violation> {
        let o = self.o;
        let mut out = Vec::new();
        for &i in &o.unparsed {
            out.push(Violation {
                rule: "unparsed",
                message: format!(
                    "this triple is not part of any OWL 2 axiom: {}",
                    o.triples[i]
                ),
                axiom: None,
                triples: vec![i],
            });
        }
        self.typing(&mut out);
        for (ix, rec) in o.axioms.iter().enumerate() {
            self.dl_axiom(ix, &rec.axiom, &mut out);
        }
        self.datatype_definitions(&mut out);
        self.property_hierarchy(&mut out);
        self.anonymous_individuals(&mut out);
        out
    }

    /// Section 5.8.1: no IRI is declared as two kinds of property, or as a class and a
    /// datatype.
    fn typing(&self, out: &mut Vec<Violation>) {
        let mut seen = FxHashSet::default();
        for (ix, rec) in self.o.axioms.iter().enumerate() {
            let Axiom::Declaration(_, n) = &rec.axiom else {
                continue;
            };
            if !seen.insert(n) {
                continue;
            }
            let k = self.kinds[n];
            let props: Vec<&str> = [
                EntityKind::ObjectProperty,
                EntityKind::DataProperty,
                EntityKind::AnnotationProperty,
            ]
            .into_iter()
            .filter(|kind| k & kind.bit() != 0)
            .map(super::model::EntityKind::words)
            .collect();
            if props.len() > 1 {
                out.push(v(
                    "typing",
                    format!("{} is declared both as {}", name(n), props.join(" and as ")),
                    ix,
                ));
            }
            if k & EntityKind::Class.bit() != 0 && k & EntityKind::Datatype.bit() != 0 {
                out.push(v(
                    "typing",
                    format!("{} is declared both as a class and as a datatype", name(n)),
                    ix,
                ));
            }
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "every DL check on one axiom, in the order of sections 5.8 and 11"
    )]
    fn dl_axiom<'b>(&self, ix: usize, axiom: &'b Axiom, out: &mut Vec<Violation>) {
        let logical = axiom.is_logical();
        let mut seen: FxHashSet<(EntityKind, &'b NamedNode)> = FxHashSet::default();
        let mut check = |kind: EntityKind, n: &'b NamedNode, out: &mut Vec<Violation>| {
            if !seen.insert((kind, n)) {
                return;
            }
            let s = n.as_str();
            if kind != EntityKind::Datatype && is_reserved(s) && !built_in(s, kind) {
                out.push(v(
                    "reserved",
                    format!(
                        "{} is in the reserved vocabulary, and cannot be used as a {}",
                        name(n),
                        kind.words()
                    ),
                    ix,
                ));
                return;
            }
            if kind == EntityKind::Datatype && !self.known_datatype(n) {
                let message = if s == RDF_DIR_LANG_STRING {
                    "rdf:dirLangString, the datatype of RDF 1.2's direction-tagged strings, is not \
                     in the OWL 2 datatype map, which predates it"
                        .to_owned()
                } else if is_reserved(s) {
                    format!(
                        "{} is not in the OWL 2 datatype map, so OWL 2 DL cannot use it, \
                         declared or not, and a DL reasoner such as HermiT refuses it",
                        name(n)
                    )
                } else if self.declared(n, kind) {
                    format!(
                        "the datatype {} is not in the OWL 2 datatype map, and no datatype \
                         definition defines it",
                        name(n)
                    )
                } else {
                    format!(
                        "the datatype {} is not in the OWL 2 datatype map, and is not declared",
                        name(n)
                    )
                };
                out.push(v("datatype", message, ix));
                return;
            }
            if !self.declared(n, kind) {
                out.push(v(
                    "undeclared",
                    format!(
                        "{} is used as a {} but not declared as one",
                        name(n),
                        kind.words()
                    ),
                    ix,
                ));
            }
        };
        // owl:topDataProperty may only be a superproperty in SubDataPropertyOf.
        let top_data_allowed = match axiom {
            Axiom::SubDataPropertyOf(_, sup) => Some(sup),
            _ => None,
        };
        let mut top_data_misused = false;
        let mut anonymous_in: Option<&'static str> = None;
        walk::axiom(axiom, &mut |part| match part {
            Part::Class(c) => check(EntityKind::Class, c, out),
            Part::Datatype(d) if logical => check(EntityKind::Datatype, d, out),
            Part::Literal(l) if logical => {
                let dt = walk::literal_datatype(l);
                if !is_built_in_datatype(dt) {
                    // A literal's datatype is a datatype the axiom uses.
                    let n = NamedNode::new_unchecked(dt);
                    if !self.defined.contains_key(&n) {
                        out.push(v(
                            "datatype",
                            if dt == RDF_DIR_LANG_STRING {
                                format!(
                                    "the literal {} is direction-tagged, and rdf:dirLangString \
                                     is not in the OWL 2 datatype map, which predates it",
                                    Lit(l)
                                )
                            } else {
                                format!(
                                    "the literal {} has the datatype {}, which is not in the OWL \
                                     2 datatype map and is not defined",
                                    Lit(l),
                                    Iri(dt)
                                )
                            },
                            ix,
                        ));
                    }
                }
            }
            Part::ObjectProperty(p) => check(EntityKind::ObjectProperty, p.named(), out),
            Part::DataProperty(p) => {
                if p.as_str() == OWL_TOP_DATA_PROPERTY && top_data_allowed != Some(p) {
                    top_data_misused = true;
                }
                check(EntityKind::DataProperty, p, out);
            }
            Part::AnnotationProperty(p) => check(EntityKind::AnnotationProperty, p, out),
            Part::Expression(ClassExpression::OneOf(is)) => {
                if is.iter().any(|i| matches!(i, Individual::Anonymous(_))) {
                    anonymous_in = Some("ObjectOneOf");
                }
            }
            Part::Expression(ClassExpression::HasValue(_, Individual::Anonymous(_))) => {
                anonymous_in = Some("ObjectHasValue");
            }
            _ => {}
        });
        if let Axiom::Declaration(kind, n) = axiom {
            if *kind != EntityKind::Datatype
                && is_reserved(n.as_str())
                && !built_in(n.as_str(), *kind)
            {
                out.push(v(
                    "reserved",
                    format!(
                        "{} is in the reserved vocabulary, and cannot be declared as a {}",
                        name(n),
                        kind.words()
                    ),
                    ix,
                ));
            }
        }
        if top_data_misused {
            out.push(v(
                "top-data-property",
                "owl:topDataProperty may only be the superproperty of a SubDataPropertyOf axiom"
                    .into(),
                ix,
            ));
        }
        let anonymous_axiom = match axiom {
            Axiom::SameIndividual(is) | Axiom::DifferentIndividuals(is) => {
                is.iter().any(|i| matches!(i, Individual::Anonymous(_)))
            }
            Axiom::NegativeObjectPropertyAssertion(_, a, b) => {
                matches!(a, Individual::Anonymous(_)) || matches!(b, Individual::Anonymous(_))
            }
            Axiom::NegativeDataPropertyAssertion(_, a, _) => matches!(a, Individual::Anonymous(_)),
            _ => false,
        };
        if anonymous_axiom {
            anonymous_in = Some(axiom.kind());
        }
        if let Some(where_) = anonymous_in {
            out.push(v(
                "anonymous-individual",
                format!("an anonymous individual cannot be used in {where_}"),
                ix,
            ));
        }
        self.simple_roles(ix, axiom, out);
    }

    /// Section 11.2, restrictions on datatypes: a definition does not redefine a built-in
    /// datatype, defines each datatype once, and definitions are acyclic.
    fn datatype_definitions(&self, out: &mut Vec<Violation>) {
        let mut uses: FxHashMap<&NamedNode, Vec<&NamedNode>> = FxHashMap::default();
        for (ix, rec) in self.o.axioms.iter().enumerate() {
            let Axiom::DatatypeDefinition(d, r) = &rec.axiom else {
                continue;
            };
            if is_built_in_datatype(d.as_str()) {
                out.push(v(
                    "datatype-definition",
                    format!("{} is built in, and cannot be given a definition", name(d)),
                    ix,
                ));
            }
            if self.defined[d] > 1 {
                out.push(v(
                    "datatype-definition",
                    format!("{} has more than one datatype definition", name(d)),
                    ix,
                ));
            }
            walk::range(r, &mut |part| {
                if let Part::Datatype(u) = part {
                    uses.entry(d).or_default().push(u);
                }
            });
        }
        // A cycle: a datatype reachable from itself through definitions.
        for (ix, rec) in self.o.axioms.iter().enumerate() {
            let Axiom::DatatypeDefinition(d, _) = &rec.axiom else {
                continue;
            };
            let mut stack: Vec<&NamedNode> = uses.get(d).cloned().unwrap_or_default();
            let mut seen = FxHashSet::default();
            while let Some(u) = stack.pop() {
                if u == d {
                    out.push(v(
                        "datatype-definition",
                        format!("the definition of {} is cyclic", name(d)),
                        ix,
                    ));
                    break;
                }
                if seen.insert(u) {
                    stack.extend(uses.get(u).cloned().unwrap_or_default());
                }
            }
        }
    }

    /// Section 11.2, restriction on simple roles.
    fn simple_roles(&self, ix: usize, axiom: &Axiom, out: &mut Vec<Violation>) {
        let mut needs: Vec<(&ObjectPropertyExpression, &'static str)> = Vec::new();
        match axiom {
            Axiom::FunctionalObjectProperty(p)
            | Axiom::InverseFunctionalObjectProperty(p)
            | Axiom::IrreflexiveObjectProperty(p)
            | Axiom::AsymmetricObjectProperty(p) => needs.push((p, axiom.kind())),
            Axiom::DisjointObjectProperties(ps) => {
                needs.extend(ps.iter().map(|p| (p, "DisjointObjectProperties")));
            }
            _ => {}
        }
        walk::axiom(axiom, &mut |part| {
            if let Part::Expression(ce) = part {
                match ce {
                    ClassExpression::MinCardinality(_, p, _)
                    | ClassExpression::MaxCardinality(_, p, _)
                    | ClassExpression::ExactCardinality(_, p, _)
                    | ClassExpression::HasSelf(p) => needs.push((p, ce.kind())),
                    _ => {}
                }
            }
        });
        for (p, where_) in needs {
            if self.non_simple.contains(p) {
                out.push(v(
                    "simple-property",
                    format!(
                        "{p} is not simple (it is transitive, or has a transitive or chain \
                         subproperty), so it cannot be used in {where_}"
                    ),
                    ix,
                ));
            }
        }
    }
}

/// The object property expressions that are not simple (section 11.1): those with a
/// composite expression below them in the property hierarchy, themselves included.
fn non_simple(o: &Ontology) -> FxHashSet<ObjectPropertyExpression> {
    {
        let mut composite: Vec<ObjectPropertyExpression> = Vec::new();
        let mut edges: FxHashMap<ObjectPropertyExpression, Vec<ObjectPropertyExpression>> =
            FxHashMap::default();
        let mut edge = |a: &ObjectPropertyExpression, b: &ObjectPropertyExpression| {
            edges.entry(a.clone()).or_default().push(b.clone());
            edges.entry(a.inverse()).or_default().push(b.inverse());
        };
        for top in [OWL_TOP_OBJECT_PROPERTY, OWL_BOTTOM_OBJECT_PROPERTY] {
            let p = ObjectPropertyExpression::Property(NamedNode::new_unchecked(top));
            composite.push(p.inverse());
            composite.push(p);
        }
        for rec in &o.axioms {
            match &rec.axiom {
                Axiom::SubObjectPropertyOf(SubObjectProperty::Chain(_), sup)
                | Axiom::TransitiveObjectProperty(sup) => {
                    composite.push(sup.clone());
                    composite.push(sup.inverse());
                }
                Axiom::SubObjectPropertyOf(SubObjectProperty::Expression(a), b) => edge(a, b),
                Axiom::EquivalentObjectProperties(ps) => {
                    for a in ps {
                        for b in ps {
                            if a != b {
                                edge(a, b);
                            }
                        }
                    }
                }
                Axiom::InverseObjectProperties(a, b) => {
                    edge(a, &b.inverse());
                    edge(&b.inverse(), a);
                }
                Axiom::SymmetricObjectProperty(p) => {
                    edge(p, &p.inverse());
                }
                _ => {}
            }
        }
        let mut out = FxHashSet::default();
        let mut stack = composite;
        while let Some(p) = stack.pop() {
            if out.insert(p.clone()) {
                if let Some(next) = edges.get(&p) {
                    stack.extend(next.iter().cloned());
                }
            }
        }
        out
    }
}

impl Context<'_> {
    /// Section 11.2, restriction on the property hierarchy: property chains are not cyclic.
    fn property_hierarchy(&self, out: &mut Vec<Violation>) {
        type Ope = ObjectPropertyExpression;
        // OPEi < OPE, for each chain member not in an exempt position.
        let mut less: FxHashMap<Ope, FxHashSet<Ope>> = FxHashMap::default();
        let mut chains: Vec<(usize, &Ope)> = Vec::new();
        for (ix, rec) in self.o.axioms.iter().enumerate() {
            let Axiom::SubObjectPropertyOf(SubObjectProperty::Chain(chain), sup) = &rec.axiom
            else {
                continue;
            };
            if sup.named().as_str() == OWL_TOP_OBJECT_PROPERTY {
                continue;
            }
            let n = chain.len();
            if n == 2 && chain[0] == *sup && chain[1] == *sup {
                continue;
            }
            chains.push((ix, sup));
            for (i, member) in chain.iter().enumerate() {
                let exempt = (i == 0 || i == n - 1) && member == sup;
                if !exempt {
                    // OP1 < OP2 if and only if INV(OP1) < OP2.
                    less.entry(member.clone()).or_default().insert(sup.clone());
                    less.entry(member.inverse())
                        .or_default()
                        .insert(sup.clone());
                }
            }
        }
        if chains.is_empty() {
            return;
        }
        // Transitive closure from each chain's superproperty: if it reaches itself, no strict
        // order exists. A smaller property is also smaller as its own inverse, so the closure
        // follows `less` from both an expression and its inverse.
        let reaches_itself = |start: &Ope| {
            let mut stack: Vec<Ope> = Vec::new();
            for from in [start.clone(), start.inverse()] {
                if let Some(next) = less.get(&from) {
                    stack.extend(next.iter().cloned());
                }
            }
            let mut seen = FxHashSet::default();
            while let Some(p) = stack.pop() {
                if p == *start || p == start.inverse() {
                    return true;
                }
                if seen.insert(p.clone()) {
                    for from in [p.clone(), p.inverse()] {
                        if let Some(next) = less.get(&from) {
                            stack.extend(next.iter().cloned());
                        }
                    }
                }
            }
            false
        };
        // OPE1 < OPE2 must not hold where OPE2 →* OPE1: a superproperty in the chain of its
        // own subproperty.
        let hierarchy = self.hierarchy();
        for (ix, sup) in chains {
            if reaches_itself(sup) {
                out.push(v(
                    "property-hierarchy",
                    format!(
                        "the property chains defining {sup} are cyclic: it is defined, through \
                         them, in terms of itself"
                    ),
                    ix,
                ));
                continue;
            }
            let Axiom::SubObjectPropertyOf(SubObjectProperty::Chain(chain), _) =
                &self.o.axioms[ix].axiom
            else {
                continue;
            };
            let n = chain.len();
            for (i, member) in chain.iter().enumerate() {
                let exempt = (i == 0 || i == n - 1) && member == sup;
                if !exempt && member != sup && hierarchy.reaches(sup, member) {
                    out.push(v(
                        "property-hierarchy",
                        format!(
                            "{member} is in a chain defining {sup}, and is also one of its \
                             subproperties"
                        ),
                        ix,
                    ));
                    break;
                }
            }
        }
    }

    fn hierarchy(&self) -> Hierarchy {
        let mut edges: FxHashMap<ObjectPropertyExpression, Vec<ObjectPropertyExpression>> =
            FxHashMap::default();
        let mut edge = |a: &ObjectPropertyExpression, b: &ObjectPropertyExpression| {
            edges.entry(a.clone()).or_default().push(b.clone());
            edges.entry(a.inverse()).or_default().push(b.inverse());
        };
        for rec in &self.o.axioms {
            match &rec.axiom {
                Axiom::SubObjectPropertyOf(SubObjectProperty::Expression(a), b) => edge(a, b),
                Axiom::EquivalentObjectProperties(ps) => {
                    for a in ps {
                        for b in ps {
                            if a != b {
                                edge(a, b);
                            }
                        }
                    }
                }
                Axiom::InverseObjectProperties(a, b) => {
                    edge(a, &b.inverse());
                    edge(&b.inverse(), a);
                }
                Axiom::SymmetricObjectProperty(p) => edge(p, &p.inverse()),
                _ => {}
            }
        }
        Hierarchy { edges }
    }

    /// Section 11.2, restrictions on anonymous individuals: assertions connect them in a
    /// forest.
    fn anonymous_individuals(&self, out: &mut Vec<Violation>) {
        fn root<'b>(
            parent: &mut FxHashMap<&'b oxrdf::BlankNode, &'b oxrdf::BlankNode>,
            x: &'b oxrdf::BlankNode,
        ) -> &'b oxrdf::BlankNode {
            let mut r = x;
            while let Some(&p) = parent.get(r) {
                if p == r {
                    break;
                }
                r = p;
            }
            parent.insert(x, r);
            r
        }
        let mut parent: FxHashMap<&oxrdf::BlankNode, &oxrdf::BlankNode> = FxHashMap::default();
        let mut pairs: FxHashSet<(&oxrdf::BlankNode, &oxrdf::BlankNode)> = FxHashSet::default();
        let mut named_links: FxHashMap<&oxrdf::BlankNode, (usize, usize)> = FxHashMap::default();
        for (ix, rec) in self.o.axioms.iter().enumerate() {
            if !rec.axiom.is_logical() {
                continue;
            }
            walk::axiom(&rec.axiom, &mut |part| {
                if let Part::Individual(Individual::Anonymous(b)) = part {
                    parent.entry(b).or_insert(b);
                    named_links.entry(b).or_insert((0, ix));
                }
            });
            let Axiom::ObjectPropertyAssertion(_, a, b) = &rec.axiom else {
                continue;
            };
            match (a, b) {
                (Individual::Anonymous(x), Individual::Anonymous(y)) => {
                    let key = if x.as_str() <= y.as_str() {
                        (x, y)
                    } else {
                        (y, x)
                    };
                    if !pairs.insert(key) {
                        out.push(v(
                            "anonymous-individual",
                            format!(
                                "{x} and {y} are connected by more than one property assertion"
                            ),
                            ix,
                        ));
                        continue;
                    }
                    let (rx, ry) = (root(&mut parent, x), root(&mut parent, y));
                    if rx == ry {
                        out.push(v(
                            "anonymous-individual",
                            format!(
                                "the property assertions between anonymous individuals form a \
                                 cycle through {x} and {y}"
                            ),
                            ix,
                        ));
                    } else {
                        parent.insert(rx, ry);
                    }
                }
                (Individual::Anonymous(x), Individual::Named(_))
                | (Individual::Named(_), Individual::Anonymous(x)) => {
                    let e = named_links.entry(x).or_insert((0, ix));
                    e.0 += 1;
                    e.1 = ix;
                }
                _ => {}
            }
        }
        // The third condition, that each tree has an anonymous individual with at most one
        // assertion linking it to a named individual, is not checked. As written it rules
        // out the specification's own example of a tree that can be rolled up (Francis's
        // unknown child, linked to four named individuals), so the text cannot mean what
        // it says; and the OWL API does not check it either.
        let _ = named_links;
    }

    // --- OWL 2 EL

    fn el(&self) -> Vec<Violation> {
        let mut out = Vec::new();
        for (ix, rec) in self.o.axioms.iter().enumerate() {
            let axiom = &rec.axiom;
            match axiom {
                Axiom::DisjointUnion(..)
                | Axiom::DisjointObjectProperties(_)
                | Axiom::DisjointDataProperties(_)
                | Axiom::InverseObjectProperties(..)
                | Axiom::FunctionalObjectProperty(_)
                | Axiom::InverseFunctionalObjectProperty(_)
                | Axiom::IrreflexiveObjectProperty(_)
                | Axiom::SymmetricObjectProperty(_)
                | Axiom::AsymmetricObjectProperty(_) => out.push(v(
                    "axiom",
                    format!("{} is not allowed in OWL 2 EL", axiom.kind()),
                    ix,
                )),
                _ => {}
            }
            let logical = axiom.is_logical();
            walk::axiom(axiom, &mut |part| match part {
                Part::Expression(ce) => {
                    use ClassExpression as C;
                    let bad = match ce {
                        C::UnionOf(_)
                        | C::ComplementOf(_)
                        | C::AllValuesFrom(..)
                        | C::MinCardinality(..)
                        | C::MaxCardinality(..)
                        | C::ExactCardinality(..)
                        | C::DataAllValuesFrom(..)
                        | C::DataMinCardinality(..)
                        | C::DataMaxCardinality(..)
                        | C::DataExactCardinality(..) => true,
                        C::OneOf(is) => is.len() > 1,
                        _ => false,
                    };
                    if bad {
                        out.push(v(
                            "class-expression",
                            format!("{} is not allowed in OWL 2 EL: {ce}", ce.kind()),
                            ix,
                        ));
                    }
                }
                Part::Range(r) => {
                    let bad = match r {
                        DataRange::UnionOf(_)
                        | DataRange::ComplementOf(_)
                        | DataRange::Restriction(..) => true,
                        DataRange::OneOf(ls) => ls.len() > 1,
                        _ => false,
                    };
                    if bad {
                        out.push(v(
                            "data-range",
                            format!("the data range {r} is not allowed in OWL 2 EL"),
                            ix,
                        ));
                    }
                }
                Part::Datatype(d) if logical && !self.el_ql_known(d.as_str()) => out.push(v(
                    "datatype",
                    format!("the datatype {} is not allowed in OWL 2 EL", name(d)),
                    ix,
                )),
                Part::Literal(l) if logical => {
                    let dt = walk::literal_datatype(l);
                    if is_built_in_datatype(dt) && !el_ql_datatype(dt) {
                        out.push(v(
                            "datatype",
                            format!("the datatype {} is not allowed in OWL 2 EL", Iri(dt)),
                            ix,
                        ));
                    }
                }
                Part::ObjectProperty(p @ ObjectPropertyExpression::Inverse(_)) => out.push(v(
                    "inverse",
                    format!("{p}: inverse object properties are not allowed in OWL 2 EL"),
                    ix,
                )),
                Part::Individual(i @ Individual::Anonymous(_)) if logical => out.push(v(
                    "anonymous-individual",
                    format!("{i}: anonymous individuals are not allowed in OWL 2 EL"),
                    ix,
                )),
                _ => {}
            });
        }
        self.el_range_chains(&mut out);
        out
    }

    fn el_ql_known(&self, d: &str) -> bool {
        el_ql_datatype(d)
            || (!is_built_in_datatype(d) && self.defined.contains_key(&NamedNode::new_unchecked(d)))
    }

    /// OWL 2 Profiles, section 2.2.6: a range imposed on the superproperty of a chain must be
    /// imposed on the chain's last property too.
    fn el_range_chains(&self, out: &mut Vec<Violation>) {
        let mut supers: FxHashMap<&NamedNode, Vec<&NamedNode>> = FxHashMap::default();
        let mut ranges: FxHashMap<&NamedNode, Vec<&ClassExpression>> = FxHashMap::default();
        for rec in &self.o.axioms {
            match &rec.axiom {
                Axiom::SubObjectPropertyOf(
                    SubObjectProperty::Expression(ObjectPropertyExpression::Property(a)),
                    ObjectPropertyExpression::Property(b),
                ) => supers.entry(a).or_default().push(b),
                Axiom::EquivalentObjectProperties(ps) => {
                    for a in ps {
                        for b in ps {
                            if let (
                                ObjectPropertyExpression::Property(a),
                                ObjectPropertyExpression::Property(b),
                            ) = (a, b)
                            {
                                if a != b {
                                    supers.entry(a).or_default().push(b);
                                }
                            }
                        }
                    }
                }
                Axiom::ObjectPropertyRange(ObjectPropertyExpression::Property(p), c) => {
                    ranges.entry(p).or_default().push(c);
                }
                _ => {}
            }
        }
        let imposed = |p: &NamedNode| {
            let mut out: Vec<&ClassExpression> = Vec::new();
            let mut stack = vec![p];
            let mut seen = FxHashSet::default();
            while let Some(q) = stack.pop() {
                if !seen.insert(q) {
                    continue;
                }
                if let Some(rs) = ranges.get(q) {
                    out.extend(rs.iter().copied());
                }
                if let Some(ss) = supers.get(q) {
                    stack.extend(ss.iter().copied());
                }
            }
            out
        };
        for (ix, rec) in self.o.axioms.iter().enumerate() {
            let Axiom::SubObjectPropertyOf(
                SubObjectProperty::Chain(chain),
                ObjectPropertyExpression::Property(sup),
            ) = &rec.axiom
            else {
                continue;
            };
            let Some(ObjectPropertyExpression::Property(last)) = chain.last() else {
                continue;
            };
            let on_sup = imposed(sup);
            if on_sup.is_empty() {
                continue;
            }
            let on_last = imposed(last);
            for c in on_sup {
                if !on_last.contains(&c) {
                    out.push(v(
                        "range-chain",
                        format!(
                            "{} has the range {c}, so the last property of a chain defining it, \
                             {}, must have that range too",
                            name(sup),
                            name(last)
                        ),
                        ix,
                    ));
                }
            }
        }
    }

    // --- OWL 2 QL

    fn ql(&self) -> Vec<Violation> {
        let mut out = Vec::new();
        for (ix, rec) in self.o.axioms.iter().enumerate() {
            let axiom = &rec.axiom;
            let disallowed = matches!(
                axiom,
                Axiom::DisjointUnion(..)
                    | Axiom::SubObjectPropertyOf(SubObjectProperty::Chain(_), _)
                    | Axiom::FunctionalObjectProperty(_)
                    | Axiom::InverseFunctionalObjectProperty(_)
                    | Axiom::TransitiveObjectProperty(_)
                    | Axiom::FunctionalDataProperty(_)
                    | Axiom::HasKey(..)
                    | Axiom::SameIndividual(_)
                    | Axiom::NegativeObjectPropertyAssertion(..)
                    | Axiom::NegativeDataPropertyAssertion(..)
            );
            if disallowed {
                let what = match axiom {
                    Axiom::SubObjectPropertyOf(..) => "a property chain".to_owned(),
                    other => other.kind().to_owned(),
                };
                out.push(v("axiom", format!("{what} is not allowed in OWL 2 QL"), ix));
            }
            let sub = |c: &ClassExpression, out: &mut Vec<Violation>| {
                if !ql_sub(c) {
                    out.push(v(
                        "subclass",
                        format!("{c} is not a subclass expression in OWL 2 QL"),
                        ix,
                    ));
                }
            };
            let sup = |c: &ClassExpression, out: &mut Vec<Violation>| {
                if let Some(bad) = ql_super(c) {
                    out.push(v(
                        "superclass",
                        format!("{bad} is not a superclass expression in OWL 2 QL"),
                        ix,
                    ));
                }
            };
            match axiom {
                Axiom::SubClassOf(a, b) => {
                    sub(a, &mut out);
                    sup(b, &mut out);
                }
                Axiom::EquivalentClasses(cs) | Axiom::DisjointClasses(cs) => {
                    for c in cs {
                        sub(c, &mut out);
                    }
                }
                Axiom::ObjectPropertyDomain(_, c)
                | Axiom::ObjectPropertyRange(_, c)
                | Axiom::DataPropertyDomain(_, c) => sup(c, &mut out),
                Axiom::ClassAssertion(c, _) if !matches!(c, ClassExpression::Class(_)) => {
                    out.push(v(
                        "class-assertion",
                        format!("a class assertion in OWL 2 QL names a class, not {c}"),
                        ix,
                    ));
                }
                _ => {}
            }
            self.simple_data(ix, axiom, "OWL 2 QL", true, &mut out);
        }
        out
    }

    /// The checks EL's neighbours share on data ranges, datatypes and individuals: QL and RL
    /// allow only datatypes and their intersections, and QL no anonymous individuals.
    fn simple_data(
        &self,
        ix: usize,
        axiom: &Axiom,
        profile: &str,
        ql: bool,
        out: &mut Vec<Violation>,
    ) {
        let logical = axiom.is_logical();
        let allowed = |d: &str| {
            if ql {
                self.el_ql_known(d)
            } else {
                rl_datatype(d)
                    || (!is_built_in_datatype(d)
                        && self.defined.contains_key(&NamedNode::new_unchecked(d)))
            }
        };
        walk::axiom(axiom, &mut |part| match part {
            Part::Range(r) => {
                if !matches!(r, DataRange::Datatype(_) | DataRange::IntersectionOf(_)) {
                    out.push(v(
                        "data-range",
                        format!("the data range {r} is not allowed in {profile}"),
                        ix,
                    ));
                }
            }
            Part::Datatype(d) if logical && !allowed(d.as_str()) => out.push(v(
                "datatype",
                format!("the datatype {} is not allowed in {profile}", name(d)),
                ix,
            )),
            Part::Literal(l) if logical => {
                let dt = walk::literal_datatype(l);
                if is_built_in_datatype(dt) && !allowed(dt) {
                    out.push(v(
                        "datatype",
                        format!("the datatype {} is not allowed in {profile}", Iri(dt)),
                        ix,
                    ));
                }
            }
            Part::Individual(i @ Individual::Anonymous(_)) if ql && logical => out.push(v(
                "anonymous-individual",
                format!("{i}: anonymous individuals are not allowed in {profile}"),
                ix,
            )),
            _ => {}
        });
    }

    // --- OWL 2 RL

    fn rl(&self) -> Vec<Violation> {
        let mut out = Vec::new();
        for (ix, rec) in self.o.axioms.iter().enumerate() {
            let axiom = &rec.axiom;
            if matches!(
                axiom,
                Axiom::DisjointUnion(..) | Axiom::ReflexiveObjectProperty(_)
            ) {
                out.push(v(
                    "axiom",
                    format!("{} is not allowed in OWL 2 RL", axiom.kind()),
                    ix,
                ));
            }
            let mut tops = FxHashSet::default();
            walk::axiom(axiom, &mut |part| {
                let p = match part {
                    Part::ObjectProperty(p) => p.named().as_str(),
                    Part::DataProperty(p) => p.as_str(),
                    _ => return,
                };
                if matches!(
                    p,
                    OWL_TOP_OBJECT_PROPERTY
                        | OWL_BOTTOM_OBJECT_PROPERTY
                        | OWL_TOP_DATA_PROPERTY
                        | OWL_BOTTOM_DATA_PROPERTY
                ) {
                    tops.insert(p);
                }
            });
            let mut tops: Vec<_> = tops.into_iter().collect();
            tops.sort_unstable();
            for p in tops {
                out.push(v(
                    "property",
                    format!("{} is not allowed in OWL 2 RL", Iri(p)),
                    ix,
                ));
            }
            let sub = |c: &ClassExpression, out: &mut Vec<Violation>| {
                if let Some(bad) = rl_sub(c) {
                    out.push(v(
                        "subclass",
                        format!("{bad} is not a subclass expression in OWL 2 RL"),
                        ix,
                    ));
                }
            };
            let sup = |c: &ClassExpression, out: &mut Vec<Violation>| {
                if let Some(bad) = rl_super(c) {
                    out.push(v(
                        "superclass",
                        format!("{bad} is not a superclass expression in OWL 2 RL"),
                        ix,
                    ));
                }
            };
            match axiom {
                Axiom::SubClassOf(a, b) => {
                    sub(a, &mut out);
                    sup(b, &mut out);
                }
                Axiom::EquivalentClasses(cs) => {
                    for c in cs {
                        if let Some(bad) = rl_equiv(c) {
                            out.push(v(
                                "equivalent-class",
                                format!(
                                    "{bad} is not allowed in an equivalent classes axiom in OWL 2 RL"
                                ),
                                ix,
                            ));
                        }
                    }
                }
                Axiom::DisjointClasses(cs) => {
                    for c in cs {
                        sub(c, &mut out);
                    }
                }
                Axiom::ObjectPropertyDomain(_, c)
                | Axiom::ObjectPropertyRange(_, c)
                | Axiom::DataPropertyDomain(_, c)
                | Axiom::ClassAssertion(c, _) => sup(c, &mut out),
                Axiom::HasKey(c, _, _) => sub(c, &mut out),
                _ => {}
            }
            self.simple_data(ix, axiom, "OWL 2 RL", false, &mut out);
        }
        out
    }
}

/// A property hierarchy, for `→*` in section 11.1.
struct Hierarchy {
    edges: FxHashMap<ObjectPropertyExpression, Vec<ObjectPropertyExpression>>,
}

impl Hierarchy {
    /// Whether `from →* to`.
    fn reaches(&self, from: &ObjectPropertyExpression, to: &ObjectPropertyExpression) -> bool {
        let mut stack = vec![from.clone()];
        let mut seen = FxHashSet::default();
        while let Some(p) = stack.pop() {
            if p == *to {
                return true;
            }
            if seen.insert(p.clone()) {
                if let Some(next) = self.edges.get(&p) {
                    stack.extend(next.iter().cloned());
                }
            }
        }
        false
    }
}

/// Whether `iri` is built in as an entity of `kind`.
pub(crate) fn built_in(iri: &str, kind: EntityKind) -> bool {
    match kind {
        EntityKind::Class => iri == OWL_THING || iri == OWL_NOTHING,
        EntityKind::Datatype => is_built_in_datatype(iri),
        EntityKind::ObjectProperty => {
            iri == OWL_TOP_OBJECT_PROPERTY || iri == OWL_BOTTOM_OBJECT_PROPERTY
        }
        EntityKind::DataProperty => iri == OWL_TOP_DATA_PROPERTY || iri == OWL_BOTTOM_DATA_PROPERTY,
        EntityKind::AnnotationProperty => BUILT_IN_ANNOTATION_PROPERTIES.contains(&iri),
        EntityKind::NamedIndividual => false,
    }
}

// --- The class expression grammars of OWL 2 QL and RL. Each returns the offending
// subexpression, or nothing when the expression is allowed.

fn ql_sub(c: &ClassExpression) -> bool {
    use ClassExpression as C;
    match c {
        C::Class(_) | C::DataSomeValuesFrom(..) => true,
        C::SomeValuesFrom(_, filler) => filler.is_thing(),
        _ => false,
    }
}

fn ql_super(c: &ClassExpression) -> Option<&ClassExpression> {
    use ClassExpression as C;
    match c {
        C::Class(_) | C::DataSomeValuesFrom(..) => None,
        C::IntersectionOf(cs) => cs.iter().find_map(ql_super),
        C::ComplementOf(inner) => (!ql_sub(inner)).then_some(c),
        C::SomeValuesFrom(_, filler) => (!matches!(**filler, C::Class(_))).then_some(c),
        _ => Some(c),
    }
}

fn rl_sub(c: &ClassExpression) -> Option<&ClassExpression> {
    use ClassExpression as C;
    match c {
        C::Class(_) => c.is_thing().then_some(c),
        C::IntersectionOf(cs) | C::UnionOf(cs) => cs.iter().find_map(rl_sub),
        C::OneOf(_) | C::HasValue(..) | C::DataSomeValuesFrom(..) | C::DataHasValue(..) => None,
        C::SomeValuesFrom(_, filler) => {
            if filler.is_thing() {
                None
            } else {
                rl_sub(filler)
            }
        }
        _ => Some(c),
    }
}

fn rl_super(c: &ClassExpression) -> Option<&ClassExpression> {
    use ClassExpression as C;
    match c {
        C::Class(_) => c.is_thing().then_some(c),
        C::IntersectionOf(cs) => cs.iter().find_map(rl_super),
        C::ComplementOf(inner) => rl_sub(inner),
        C::AllValuesFrom(_, filler) => rl_super(filler),
        C::HasValue(..) | C::DataAllValuesFrom(..) | C::DataHasValue(..) => None,
        C::MaxCardinality(n, _, filler) => {
            if *n > 1 {
                return Some(c);
            }
            match filler {
                Some(f) if !f.is_thing() => rl_sub(f),
                _ => None,
            }
        }
        C::DataMaxCardinality(n, _, _) => (*n > 1).then_some(c),
        _ => Some(c),
    }
}

fn rl_equiv(c: &ClassExpression) -> Option<&ClassExpression> {
    use ClassExpression as C;
    match c {
        C::Class(_) => c.is_thing().then_some(c),
        C::IntersectionOf(cs) => cs.iter().find_map(rl_equiv),
        C::HasValue(..) | C::DataHasValue(..) => None,
        _ => Some(c),
    }
}
