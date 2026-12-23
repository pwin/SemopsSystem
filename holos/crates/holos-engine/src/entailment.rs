//! RDFS entailment, and OWL 2 RL on top of it, materialised into a named graph.
//!
//! [`materialise`] is RDFS. [`materialise_profile`] with [`Profile::OwlRl`] adds the OWL 2
//! RL/RDF rules, described in [`owl_rl`], and reports the inconsistencies they find.
//!
//! # The gap this closes
//!
//! A store answers what is *in* it. `my:hasExactGeometry rdfs:subPropertyOf geo:hasGeometry`
//! says that every use of the first is a use of the second, and nothing in the query path
//! acts on that: §17's topology rewrite looks for `geo:hasGeometry` and does not find
//! `my:hasExactGeometry`, so a feature-level GeoSPARQL query against the OGC example dataset
//! comes back with the *geometries* rather than the features they belong to. That is the
//! most concrete instance, and the general one is that every SPARQL query is a query over
//! asserted triples only.
//!
//! Materialising the closure makes the entailed triples real, at which point everything that
//! reads the store — the query path, the topology rewrite, SHACL, the statistics — sees them
//! without any of them having to know about entailment.
//!
//! # Why into a separate graph
//!
//! Entailed triples go into a graph of their own, `holos:entailed` by default, rather than
//! alongside the assertions. Three reasons, in order of how much they matter:
//!
//! 1. **They can be removed again.** A schema changes, or the entailment was a mistake;
//!    `DROP GRAPH <holos:entailed>` undoes it exactly. Mixed into the default graph there is
//!    no way to tell an inference from a statement anyone made.
//! 2. **A reader can tell them apart.** "Who said this?" is a question RDF is supposed to be
//!    able to answer, and an inference nobody asserted is a different kind of thing from a
//!    triple in the source document.
//! 3. **§14 already assumes it.** Access policy treats materialised inference as something
//!    that carries information around the scan, so it has to be addressable.
//!
//! The cost is that queries only see them under the union default graph, or by naming the
//! graph. That is the trade, and it is stated rather than hidden.
//!
//! # The rules
//!
//! | Rule | From | Entails |
//! | --- | --- | --- |
//! | rdfs2 | `p rdfs:domain c` and `x p y` | `x rdf:type c` |
//! | rdfs3 | `p rdfs:range c` and `x p y` | `y rdf:type c` |
//! | rdfs5 | `p rdfs:subPropertyOf q`, `q … r` | `p rdfs:subPropertyOf r` |
//! | rdfs7 | `p rdfs:subPropertyOf q` and `x p y` | `x q y` |
//! | rdfs9 | `c rdfs:subClassOf d` and `x rdf:type c` | `x rdf:type d` |
//! | rdfs11 | `c rdfs:subClassOf d`, `d … e` | `c rdfs:subClassOf e` |
//! | rdfs6 | `p` is a property | `p rdfs:subPropertyOf p` |
//! | rdfs10 | `c` is a class | `c rdfs:subClassOf c` |
//! | rdfs12 | `rdf:_n` occurs | `rdf:_n rdfs:subPropertyOf rdfs:member` |
//!
//! rdfs4 — `x rdf:type rdfs:Resource` for every term in the graph — is left out. It is
//! bounded by the size of the *data*, so it roughly doubles a graph, and no query is
//! improved by it.
//!
//! rdfs6 and rdfs10 were left out under the same heading, and that was wrong: they are
//! bounded by the number of properties and classes, which is the size of the *schema*, and
//! a schema is small. Leaving them out is also visible from outside, because
//! `?c rdfs:subClassOf :d` is expected to match `:d` itself — five tests in the W3C
//! entailment suite turn on exactly that. What counts as a class or a property follows from
//! the RDF/RDFS axiomatic `rdfs:domain` and `rdfs:range` declarations, so those positions
//! are read directly rather than materialising the axioms to re-derive them.
//!
//! rdfs12 is stated in RDFS as one axiom per `n`, of which there are infinitely many. Only
//! the ones for an `rdf:_n` the graph actually mentions are produced: an axiom about a
//! container position nothing refers to entails nothing about anything in the graph, and
//! materialising the rest is not possible in any case.
//!
//! The reflexive statements are emitted as facts and are deliberately *not* fed back into
//! the inference maps: `c rdfs:subClassOf c` entails nothing that `c` did not already
//! entail, and a self-loop in the hierarchy makes rdfs7 and rdfs9 rewrite every triple to
//! itself for ever.
//!
//! # Cost
//!
//! The closure of a schema is not linear in its size: `n` classes in a `rdfs:subClassOf`
//! chain entail about `n²/2` transitive statements, and rdfs7 rewrites every matching triple
//! once per super-property. So it runs under a budget and refuses rather than running a
//! machine out of memory — a caller who asked for something expensive gets told, which is
//! more useful than a process that disappears.

pub mod owl_rl;

use crate::{Engine, EngineError};
use holos_core::{vocab, TermId};
use holos_security::{Modes, Session};
use holos_store::{EncodedQuad, GraphFilter};
use rustc_hash::{FxHashMap, FxHashSet};

/// A statement as the store encodes it: subject, predicate, object.
type Triple = (TermId, TermId, TermId);

/// The graph entailed triples are written to unless the caller names another.
pub const DEFAULT_GRAPH_IRI: &str = "https://holos.dev/ns#entailed";

/// Which entailment regime [`materialise_profile`] computes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    /// RDFS: what [`materialise`] computes.
    #[default]
    Rdfs,
    /// The OWL 2 RL/RDF rules, on top of RDFS. See [`owl_rl`].
    OwlRl,
}

/// Something the rules found contradictory: a rule whose conclusion is `false`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clash {
    /// The rule's name in the OWL 2 RL/RDF tables: `cax-dw`, `eq-diff1`, …
    pub rule: &'static str,
    /// What disagrees, with the terms written out.
    pub message: String,
    /// The terms the rule matched, in the rule's order: for `eq-diff1` the two individuals,
    /// for `cax-dw` the individual and the two classes, and so on. What a caller needs to
    /// report the clash as its own finding, without reading the message. Where the rule's
    /// terms are a pair either way round (the two individuals, the two disjoint classes),
    /// they come in value order: IRIs and literals by lexical form, blank nodes last. So the
    /// same data names the same terms however it is written.
    pub terms: Vec<oxrdf::Term>,
    /// The triples that matched the rule's body, rebuilt from the rule and its terms after
    /// the closure: for `cax-dw`, *x* `rdf:type` *C1*, *x* `rdf:type` *C2* and *C1*
    /// `owl:disjointWith` *C2*. Each says whether it was asserted, and in which graphs, or
    /// entailed, or only implied (decision 0017).
    pub premises: Vec<Premise>,
}

/// A triple a clash rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Premise {
    /// The triple, as the rule reads it. A symmetric axiom is given the way round it was
    /// stated.
    pub triple: oxrdf::Triple,
    /// Where it came from.
    pub status: PremiseStatus,
}

/// Where a [`Premise`] came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PremiseStatus {
    /// Stated in these graphs, the default graph among them as
    /// [`oxrdf::GraphName::DefaultGraph`]. The entailment graph is not among them.
    Asserted(Vec<oxrdf::GraphName>),
    /// Concluded by the rules, in this run or written to the entailment graph by an earlier
    /// one. Which rule concluded it is not followed back.
    Entailed,
    /// Neither stated nor written as a triple, but read from the schema: a disjointness from
    /// `owl:AllDisjointClasses`, a difference from `owl:AllDifferent`, and so on. The triple is
    /// the axiom's two-term form.
    Implied,
}

impl Premise {
    /// `asserted`, `entailed` or `implied`, as the reports write it.
    #[must_use]
    pub fn status_name(&self) -> &'static str {
        match self.status {
            PremiseStatus::Asserted(_) => "asserted",
            PremiseStatus::Entailed => "entailed",
            PremiseStatus::Implied => "implied",
        }
    }

    /// The graphs an asserted premise is in, as the reports write them: an IRI bare, a blank
    /// node as `_:label`, and the default graph as `default`. Empty for any other premise.
    #[must_use]
    pub fn graph_names(&self) -> Vec<String> {
        match &self.status {
            PremiseStatus::Asserted(graphs) => graphs
                .iter()
                .map(|g| match g {
                    oxrdf::GraphName::DefaultGraph => "default".to_owned(),
                    oxrdf::GraphName::NamedNode(n) => n.as_str().to_owned(),
                    oxrdf::GraphName::BlankNode(b) => b.to_string(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// What [`materialise_profile`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Triples the closure produced that were not already present.
    pub added: usize,
    /// Rounds of the fixpoint before nothing new appeared.
    pub rounds: usize,
    /// The first [`owl_rl::MAX_CLASHES`] inconsistencies found, under [`Profile::OwlRl`].
    pub clashes: Vec<Clash>,
    /// How many inconsistencies were found in all, which can be more than are listed.
    pub clash_count: usize,
}

/// How many triples the closure may add before it is abandoned.
///
/// Deliberately generous — this is a bound on a mistake, not a tuning knob. A schema that
/// entails ten million triples is a schema worth looking at before materialising it.
pub const DEFAULT_BUDGET: usize = 10_000_000;

/// What a materialisation did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Entailed {
    /// Triples the closure produced that were not already present.
    pub added: usize,
    /// Rounds of the fixpoint before nothing new appeared.
    pub rounds: usize,
}

/// The prefix of a container membership property: `rdf:_1`, `rdf:_2`, and so on.
const CONTAINER_MEMBERSHIP_PREFIX: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#_";

/// The vocabulary terms the rules turn on.
struct Rdfs {
    ty: TermId,
    sub_class_of: TermId,
    sub_property_of: TermId,
    domain: TermId,
    range: TermId,
    member: TermId,
    container_membership_property: TermId,
    reifies: TermId,
    proposition: TermId,
}

impl Rdfs {
    /// All of them are in the well-known table, so this cannot fail in practice; it returns an
    /// `Option` rather than panicking because a table edit is the sort of thing that should
    /// surface as an error and not as a crash in a maintenance command.
    fn new() -> Option<Self> {
        Some(Self {
            ty: vocab::encode_iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#type")?,
            sub_class_of: vocab::encode_iri("http://www.w3.org/2000/01/rdf-schema#subClassOf")?,
            sub_property_of: vocab::encode_iri(
                "http://www.w3.org/2000/01/rdf-schema#subPropertyOf",
            )?,
            domain: vocab::encode_iri("http://www.w3.org/2000/01/rdf-schema#domain")?,
            range: vocab::encode_iri("http://www.w3.org/2000/01/rdf-schema#range")?,
            member: vocab::encode_iri("http://www.w3.org/2000/01/rdf-schema#member")?,
            container_membership_property: vocab::encode_iri(
                "http://www.w3.org/2000/01/rdf-schema#ContainerMembershipProperty",
            )?,
            reifies: vocab::encode_iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies")?,
            proposition: vocab::encode_iri("http://www.w3.org/2000/01/rdf-schema#Proposition")?,
        })
    }
}

/// Materialises the RDFS closure of `engine`'s data into `graph`, or into the default graph
/// when that is `None`.
///
/// A separate graph is the right default and the module note says why. `None` is for the
/// caller who wants the closure to *be* the graph the query reads — which is what SPARQL's
/// entailment regimes actually specify, since there a basic graph pattern is matched against
/// the entailed graph rather than against the assertions plus a second graph beside them.
///
/// Reads every graph, including any previous entailment, so running it twice is idempotent
/// rather than compounding: the second run finds everything already present and adds
/// nothing.
///
/// # Errors
///
/// Storage failures, a write the session's policy refuses, and [`EngineError::BadRequest`]
/// when the closure exceeds `budget`.
#[allow(
    clippy::too_many_lines,
    reason = "the rule set, applied in one fixpoint loop"
)]
pub fn materialise(
    engine: &mut Engine,
    session: &mut Session,
    graph: Option<TermId>,
    budget: usize,
) -> Result<Entailed, EngineError> {
    let Some(rdfs) = Rdfs::new() else {
        return Err(EngineError::Io(std::io::Error::other(
            "the RDFS vocabulary is missing from the well-known table",
        )));
    };

    let mut known = read_all(engine)?;
    let asserted = known.clone();

    let mut fresh_axioms: Vec<(TermId, TermId, TermId)> = Vec::new();

    // The schema, read once. It is tiny next to the data and consulted on every triple, so
    // walking the store for it per round would dominate the whole operation.
    let mut super_properties: FxHashMap<TermId, FxHashSet<TermId>> = FxHashMap::default();
    let mut super_classes: FxHashMap<TermId, FxHashSet<TermId>> = FxHashMap::default();
    let mut domains: FxHashMap<TermId, FxHashSet<TermId>> = FxHashMap::default();
    let mut ranges: FxHashMap<TermId, FxHashSet<TermId>> = FxHashMap::default();
    for &(s, p, o) in &known {
        if p == rdfs.sub_property_of {
            super_properties.entry(s).or_default().insert(o);
        } else if p == rdfs.sub_class_of {
            super_classes.entry(s).or_default().insert(o);
        } else if p == rdfs.domain {
            domains.entry(s).or_default().insert(o);
        } else if p == rdfs.range {
            ranges.entry(s).or_default().insert(o);
        }
    }

    // rdfs12, before the hierarchies are closed so rdfs5 and rdfs7 can build on it.
    for triple in container_axioms(engine, &known, &rdfs)? {
        if known.insert(triple) {
            fresh_axioms.push(triple);
        }
        if triple.1 == rdfs.sub_property_of {
            super_properties
                .entry(triple.0)
                .or_default()
                .insert(triple.2);
        }
    }

    // RDF 1.2 semantics: `rdf:reifies` has range `rdfs:Proposition`. An axiomatic triple, so
    // it goes into the range map for rdfs3 to act on rather than being emitted — what a
    // reader wants is the `rdf:type` statements it produces, not the schema line behind them.
    //
    // Its companion — that a *triple term* denotes a proposition — is deliberately not
    // materialised. Saying so takes a triple whose subject is the triple term, and RDF
    // admits a triple term only in object position, so there is no well-formed triple to
    // write. The entailment is real and is `s p _:b . _:b rdf:type rdfs:Proposition` for a
    // fresh `_:b`; introducing blank nodes into a store to record it would trade a fact
    // nobody asserted for a graph nobody can read back.
    ranges
        .entry(rdfs.reifies)
        .or_default()
        .insert(rdfs.proposition);

    // rdfs5 and rdfs11: transitive closure of the two hierarchies, computed on the maps
    // before touching the data, because every later rule consults them.
    close_transitively(&mut super_properties);
    close_transitively(&mut super_classes);

    let mut fresh: Vec<(TermId, TermId, TermId)> = fresh_axioms;
    let push = |triple: (TermId, TermId, TermId),
                known: &mut FxHashSet<(TermId, TermId, TermId)>,
                fresh: &mut Vec<(TermId, TermId, TermId)>| {
        if known.insert(triple) {
            fresh.push(triple);
        }
    };

    // The transitive hierarchies, as triples. Each map is walked with its own predicate:
    // deciding which one from the contents would misfile a term that is both a sub-property
    // and a sub-class, which nothing forbids.
    for (map, predicate) in [
        (&super_properties, rdfs.sub_property_of),
        (&super_classes, rdfs.sub_class_of),
    ] {
        for (&sub, supers) in map {
            for &sup in supers {
                push((sub, predicate, sup), &mut known, &mut fresh);
            }
        }
    }

    // rdfs2, rdfs3, rdfs7, rdfs9 over the data, to a fixpoint. Each round works from what
    // the previous one produced rather than rescanning everything, so a schema that entails
    // nothing costs one pass.
    let mut frontier: Vec<(TermId, TermId, TermId)> = known.iter().copied().collect();
    let mut rounds = 0usize;
    while !frontier.is_empty() {
        rounds += 1;
        let mut next = Vec::new();
        for (s, p, o) in frontier.drain(..) {
            // rdfs7
            if let Some(supers) = super_properties.get(&p) {
                for &q in supers {
                    push((s, q, o), &mut known, &mut next);
                }
            }
            // rdfs2
            if let Some(classes) = domains.get(&p) {
                for &c in classes {
                    push((s, rdfs.ty, c), &mut known, &mut next);
                }
            }
            // rdfs3.
            //
            // Not emitted when the object is a literal, which is the common case: `ex:age
            // rdfs:range xsd:integer` with `ex:alice ex:age 30` entails that 30 is an
            // integer, and RDF has no way to write that down — a triple needs an IRI or a
            // blank node as its subject. Emitting it anyway produced a quad the store could
            // encode and could not decode, so an ordinary schema statement made the store
            // unreadable. The entailment is true and inexpressible, which is a different
            // thing from false.
            if o.can_be_subject() {
                if let Some(classes) = ranges.get(&p) {
                    for &c in classes {
                        push((o, rdfs.ty, c), &mut known, &mut next);
                    }
                }
            }
            // rdfs9
            if p == rdfs.ty {
                if let Some(supers) = super_classes.get(&o) {
                    for &d in supers {
                        push((s, rdfs.ty, d), &mut known, &mut next);
                    }
                }
            }
        }
        if known.len().saturating_sub(asserted.len()) > budget {
            return Err(EngineError::BadRequest(format!(
                "the RDFS closure exceeded {budget} new triples and was abandoned; nothing \
                 was written. A schema entailing this much is worth reading before it is \
                 materialised."
            )));
        }
        fresh.extend(next.iter().copied());
        frontier = next;
    }

    // rdfs6 and rdfs10. Computed after the fixpoint because the closure creates classes:
    // rdfs2 and rdfs3 produce `rdf:type` statements whose object is a class by definition.
    for triple in reflexive_axioms(&known, &rdfs) {
        if known.insert(triple) {
            fresh.push(triple);
        }
    }
    if known.len().saturating_sub(asserted.len()) > budget {
        return Err(EngineError::BadRequest(format!(
            "the RDFS closure exceeded {budget} new triples and was abandoned; nothing was \
             written. A schema entailing this much is worth reading before it is \
             materialised."
        )));
    }

    // Written only now, so a closure that overruns its budget leaves the store untouched.
    let added = write(engine, session, graph, fresh, &asserted)?;
    Ok(Entailed { added, rounds })
}

/// Materialises `profile`'s closure of `engine`'s data into `graph`, or into the default
/// graph when that is `None`, as [`materialise`] does for RDFS.
///
/// Under [`Profile::OwlRl`] the whole closure, RDFS included, is computed before anything is
/// written, so one over `budget` leaves the store untouched, and the inconsistencies the OWL
/// RL rules find are in the report. The closure is written all the same: under OWL's
/// semantics an inconsistent graph entails everything, and what a reader can use is which
/// statements disagree.
///
/// # Errors
///
/// As [`materialise`].
pub fn materialise_profile(
    engine: &mut Engine,
    session: &mut Session,
    graph: Option<TermId>,
    budget: usize,
    profile: Profile,
) -> Result<Report, EngineError> {
    match profile {
        Profile::Rdfs => {
            let Entailed { added, rounds } = materialise(engine, session, graph, budget)?;
            Ok(Report {
                added,
                rounds,
                ..Report::default()
            })
        }
        Profile::OwlRl => {
            let known = read_all(engine)?;
            let closure = owl_rl::closure(engine, &known, budget, graph)?;
            let added = write(engine, session, graph, closure.fresh, &known)?;
            Ok(Report {
                added,
                rounds: closure.rounds,
                clashes: closure.clashes,
                clash_count: closure.clash_count,
            })
        }
    }
}

/// A graph and its closure under `profile`, text in and text out, for a reader that holds
/// graphs of its own: the SHACL engine's bindings, which validate against the OWL 2 RL
/// closure this way (`inference="owl-rl"`). The SHACL crate cannot call HOLOS itself, since
/// HOLOS depends on it.
///
/// `text` is read as `format` into a store of its own; the closure goes into the default graph
/// beside it; and the whole default graph comes back as N-Triples, with the report.
///
/// # Errors
///
/// If `text` does not parse, or the closure is over `budget` new triples.
pub fn close_text(
    text: &[u8],
    format: oxrdfio::RdfFormat,
    profile: Profile,
    budget: usize,
) -> Result<(String, Report), EngineError> {
    let mut engine = Engine::new();
    engine.bulk_load(text, format, None)?;
    let mut session =
        Session::unrestricted(engine.store()).map_err(|e| EngineError::Refused(e.to_string()))?;
    let report = materialise_profile(&mut engine, &mut session, None, budget, profile)?;
    let view = engine.view(&session);
    let (_, bytes) = crate::dump::write(&view, oxrdfio::RdfFormat::NTriples, Vec::new())?;
    let text = String::from_utf8(bytes).map_err(|e| EngineError::Io(std::io::Error::other(e)))?;
    Ok((text, report))
}

/// Every statement in the store, in any graph, previous entailment included. Held as triples
/// rather than quads: entailment is about the statements, and the same statement in two
/// graphs entails the same things once.
fn read_all(engine: &Engine) -> Result<FxHashSet<Triple>, EngineError> {
    let mut known: FxHashSet<Triple> = FxHashSet::default();
    for quad in engine
        .store()
        .quads_for_pattern(None, None, None, GraphFilter::Any)
    {
        let q = quad?;
        known.insert((q.subject, q.predicate, q.object));
    }
    Ok(known)
}

/// rdfs12, for the container positions `known` mentions.
///
/// Every `rdf:_n` is a container membership property and a sub-property of `rdfs:member`,
/// which is how `<a> rdf:_1 <b>` comes to entail `<a> rdfs:member <b>`. RDFS states this as
/// an axiom per `n`, of which there are infinitely many; the ones for an `n` the graph never
/// mentions entail nothing about it, so only those actually used are produced.
fn container_axioms(
    engine: &Engine,
    known: &FxHashSet<Triple>,
    rdfs: &Rdfs,
) -> Result<Vec<Triple>, EngineError> {
    let mut axioms = Vec::new();
    let mut examined: FxHashSet<TermId> = FxHashSet::default();
    for &(s, p, o) in known {
        for term in [s, p, o] {
            if !examined.insert(term) {
                continue;
            }
            let Some(iri) = engine.store().decode_term(term)?.and_then(|t| match t {
                oxrdf::Term::NamedNode(n) => Some(n.into_string()),
                _ => None,
            }) else {
                continue;
            };
            let Some(index) = iri.strip_prefix(CONTAINER_MEMBERSHIP_PREFIX) else {
                continue;
            };
            if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            axioms.push((term, rdfs.ty, rdfs.container_membership_property));
            axioms.push((term, rdfs.sub_property_of, rdfs.member));
        }
    }
    Ok(axioms)
}

/// rdfs6 and rdfs10: every property a sub-property of itself, every class a sub-class.
///
/// The positions below are the ones the RDF/RDFS axiomatic triples make definitional —
/// `rdfs:subClassOf` has domain and range `rdfs:Class`, `rdf:type` has range `rdfs:Class`,
/// `rdfs:domain` and `rdfs:range` have domain `rdf:Property` and range `rdfs:Class`, and
/// anything used as a predicate is a property. Reading the positions is equivalent to
/// materialising those axioms and applying rdfs2/rdfs3 to them, without putting forty
/// vocabulary triples into everyone's store to get there.
fn reflexive_axioms<'a>(known: impl IntoIterator<Item = &'a Triple>, rdfs: &Rdfs) -> Vec<Triple> {
    let mut classes: FxHashSet<TermId> = FxHashSet::default();
    let mut properties: FxHashSet<TermId> = FxHashSet::default();
    for &(s, p, o) in known {
        properties.insert(p);
        if p == rdfs.ty {
            classes.insert(o);
        } else if p == rdfs.sub_class_of {
            classes.insert(s);
            classes.insert(o);
        } else if p == rdfs.sub_property_of {
            properties.insert(s);
            properties.insert(o);
        } else if p == rdfs.domain || p == rdfs.range {
            properties.insert(s);
            classes.insert(o);
        }
    }
    // What this writes uses `rdfs:subClassOf` and `rdfs:subPropertyOf` as predicates, which
    // makes them properties too. Left to the next run, a second run added
    // `rdfs:subPropertyOf rdfs:subPropertyOf rdfs:subPropertyOf` to a closure that did not
    // already use it.
    if !classes.is_empty() {
        properties.insert(rdfs.sub_class_of);
    }
    if !properties.is_empty() {
        properties.insert(rdfs.sub_property_of);
    }
    // A literal can be neither, and cannot be a subject in any case.
    let classes = classes
        .into_iter()
        .filter(|t| t.can_be_subject())
        .map(|c| (c, rdfs.sub_class_of, c));
    let properties = properties
        .into_iter()
        .filter(|t| t.can_be_subject())
        .map(|p| (p, rdfs.sub_property_of, p));
    classes.chain(properties).collect()
}

/// Writes `fresh` into `graph`, skipping what `asserted` already holds, and returns how many
/// quads were new.
fn write(
    engine: &mut Engine,
    session: &mut Session,
    graph: Option<TermId>,
    fresh: Vec<Triple>,
    asserted: &FxHashSet<Triple>,
) -> Result<usize, EngineError> {
    let mut added = 0usize;
    for (s, p, o) in fresh {
        // Belt and braces. `insert_encoded` does not validate, so a rule that produced an
        // unwritable triple would corrupt the store silently rather than fail loudly, and
        // the guards above are easier to add a rule past than this one.
        debug_assert!(s.can_be_subject(), "{s:?} cannot be a subject");
        if !s.can_be_subject() {
            continue;
        }
        // An entailed triple that repeats an assertion is not worth storing twice; the
        // interesting content of the entailment graph is what was *not* already said.
        if asserted.contains(&(s, p, o)) {
            continue;
        }
        let quad = EncodedQuad {
            subject: s,
            predicate: p,
            object: o,
            graph_name: graph,
        };
        if !session
            .policy(engine.store())?
            .permits_quad(quad, Modes::WRITE)
        {
            return Err(EngineError::AccessDenied);
        }
        if engine.store_mut().insert_encoded(quad)? {
            added += 1;
        }
    }
    Ok(added)
}

/// Replaces each entry with everything reachable from it.
///
/// Iterative rather than recursive, and it tolerates cycles: `a rdfs:subClassOf b` with `b
/// rdfs:subClassOf a` is legal RDFS, means both are equivalent, and a naive walk of it does
/// not terminate.
fn close_transitively(map: &mut FxHashMap<TermId, FxHashSet<TermId>>) {
    let keys: Vec<TermId> = map.keys().copied().collect();
    for key in keys {
        let mut reached: FxHashSet<TermId> = FxHashSet::default();
        let mut stack: Vec<TermId> = map.get(&key).into_iter().flatten().copied().collect();
        while let Some(next) = stack.pop() {
            if !reached.insert(next) {
                continue;
            }
            if let Some(further) = map.get(&next) {
                stack.extend(further.iter().copied());
            }
        }
        // A cycle can put the key back in its own super-set. `x rdfs:subClassOf x` is true
        // and useless, and rdfs9 would then re-derive every type statement for ever.
        reached.remove(&key);
        map.insert(key, reached);
    }
}

#[cfg(test)]
mod close_text_tests {
    use super::*;

    #[test]
    fn close_text_hands_back_the_graph_and_its_closure() {
        let text = b"@prefix ex: <urn:ex:> . @prefix owl: <http://www.w3.org/2002/07/owl#> .
            ex:Human owl:equivalentClass ex:Person . ex:bob a ex:Human .";
        let (closed, report) = close_text(
            text,
            oxrdfio::RdfFormat::Turtle,
            Profile::OwlRl,
            DEFAULT_BUDGET,
        )
        .expect("closes");
        assert!(
            closed.contains("<urn:ex:bob> <urn:ex:Human>")
                || closed.contains(
                    "<urn:ex:bob> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <urn:ex:Human>"
                )
        );
        assert!(
            closed.contains(
                "<urn:ex:bob> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <urn:ex:Person>"
            ),
            "through owl:equivalentClass: {closed}"
        );
        assert!(report.added > 0 && report.clashes.is_empty());
        // RDFS knows no equivalence.
        let (rdfs, _) = close_text(
            text,
            oxrdfio::RdfFormat::Turtle,
            Profile::Rdfs,
            DEFAULT_BUDGET,
        )
        .expect("closes");
        assert!(!rdfs.contains(
            "<urn:ex:bob> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <urn:ex:Person>"
        ));
        assert!(close_text(
            b"not turtle",
            oxrdfio::RdfFormat::Turtle,
            Profile::OwlRl,
            10
        )
        .is_err());
    }
}
