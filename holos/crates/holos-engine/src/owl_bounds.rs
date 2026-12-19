//! SPARQL over the bounds of an OWL 2 ontology ([`holos_owl::bounds()`]), as PAGOdA answers
//! queries: a monotone query evaluated over the lower bound's model gives answers that
//! certainly follow, and over the upper bound's model every answer that can follow. An answer
//! in the second and not the first is undecided; only an OWL 2 DL reasoner can settle it.
//!
//! Both answer sets hold only when the ontology is consistent (an inconsistent ontology
//! entails everything), and the possible answers are every answer only when
//! [`Bounds::upper_complete`] is true.
//!
//! The query has to be monotone, so that a match in a model that holds less is still a match
//! in one that holds more: basic graph patterns, property paths, `UNION`, `FILTER` and `BIND`
//! without `EXISTS`, `VALUES`, projection, `DISTINCT` and `ORDER BY`. `OPTIONAL`, `MINUS`,
//! `EXISTS`, grouping and aggregates, `LIMIT` and `OFFSET`, `GRAPH`, `SERVICE` and
//! `FROM` are refused, and so are `CONSTRUCT` and `DESCRIBE`. One edge case: a `FILTER` that
//! tells two anonymous individuals apart (`?a != ?b`) can lose a possible answer, because the
//! upper bound gives one fresh constant to all the individuals one existential needs.
//!
//! Each model holds the class and object property assertions of its bound, under every name
//! of each individual, the data property assertions, and the ontology's annotation
//! assertions, so that a query can ask for labels. A row that binds one of the upper bound's
//! fresh constants (an IRI under [`SKOLEM_PREFIX`]) is not an answer, since it names no
//! individual, and is left out of both sets.

use crate::{Engine, EngineError};
use holos_owl::bounds::{Bounds, SKOLEM_PREFIX};
use holos_owl::model::{AnnotationSubject, AnnotationValue};
use holos_owl::{Axiom, Ontology};
use holos_security::Session;
use oxrdf::{GraphName, NamedOrBlankNode, Quad, Term, Triple, Variable};
use spareval::QueryResults;
use spargebra::algebra::{Expression, GraphPattern};
use spargebra::Query;

/// A query's answers over the two bounds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answers {
    /// A `SELECT` query's rows, each a value or nothing for each variable, deduplicated and
    /// sorted.
    Solutions {
        /// The projected variables, in order.
        variables: Vec<Variable>,
        /// Rows over the lower bound: answers that follow.
        certain: Vec<Vec<Option<Term>>>,
        /// Rows over the upper bound that are not over the lower: undecided.
        possible: Vec<Vec<Option<Term>>>,
    },
    /// An `ASK` query's answer.
    Boolean {
        /// True over the lower bound: true.
        certain: bool,
        /// True over the upper bound: may be true. False here is false.
        possible: bool,
    },
}

/// Why a query cannot be answered over the bounds.
#[derive(Debug, thiserror::Error)]
pub enum BoundsQueryError {
    /// The query does not parse.
    #[error(transparent)]
    Syntax(#[from] spargebra::SparqlSyntaxError),
    /// The query uses something that is not monotone, named in the message.
    #[error("{0}")]
    NotMonotone(String),
    /// Evaluation failed.
    #[error(transparent)]
    Engine(#[from] EngineError),
}

/// Parse `query` and answer it over `bounds`, the bounds of `ontology`.
pub fn answer(
    ontology: &Ontology,
    bounds: &Bounds,
    query: &str,
    base_iri: Option<&str>,
) -> Result<Answers, BoundsQueryError> {
    let mut parser = Engine::parser();
    if let Some(base) = base_iri {
        parser = parser.with_base_iri(base).map_err(|e| {
            BoundsQueryError::NotMonotone(format!("the base {base} is not an absolute IRI: {e}"))
        })?;
    }
    let query = parser.parse_query(query)?;
    monotone(&query).map_err(BoundsQueryError::NotMonotone)?;
    let annotations = annotation_triples(ontology);
    let lower = evaluate(&query, &bounds.lower.triples, &annotations)?;
    let upper = evaluate(&query, &bounds.upper.triples, &annotations)?;
    Ok(match (lower, upper) {
        (Evaluated::Boolean(certain), Evaluated::Boolean(possible)) => Answers::Boolean {
            certain,
            possible: possible || certain,
        },
        (Evaluated::Rows(variables, certain), Evaluated::Rows(_, upper)) => {
            let known: rustc_hash::FxHashSet<&Vec<Option<Term>>> = certain.iter().collect();
            let possible = upper
                .iter()
                .filter(|r| !known.contains(r))
                .cloned()
                .collect();
            Answers::Solutions {
                variables,
                certain,
                possible,
            }
        }
        _ => unreachable!("one query gives one kind of result"),
    })
}

/// `Ok` when `query` is monotone in the sense the module documentation gives; otherwise what
/// is not, in words.
pub fn monotone(query: &Query) -> Result<(), String> {
    let (pattern, dataset) = match query {
        Query::Select {
            pattern, dataset, ..
        }
        | Query::Ask {
            pattern, dataset, ..
        } => (pattern, dataset),
        Query::Construct { .. } | Query::Describe { .. } => {
            return Err("only SELECT and ASK queries are answered over the bounds".to_owned())
        }
    };
    if dataset.is_some() {
        return Err("FROM and FROM NAMED are refused: the bounds are one graph".to_owned());
    }
    pattern_monotone(pattern)
}

fn refuse(what: &str) -> Result<(), String> {
    Err(format!(
        "{what} is not monotone: an answer over a bound could be wrong in a larger model, so \
         it is refused"
    ))
}

fn pattern_monotone(p: &GraphPattern) -> Result<(), String> {
    match p {
        GraphPattern::Bgp { .. } | GraphPattern::Path { .. } | GraphPattern::Values { .. } => {
            Ok(())
        }
        GraphPattern::Join { left, right } | GraphPattern::Union { left, right } => {
            pattern_monotone(left)?;
            pattern_monotone(right)
        }
        GraphPattern::Filter { expr, inner } => {
            expression_monotone(expr)?;
            pattern_monotone(inner)
        }
        GraphPattern::Extend {
            inner, expression, ..
        } => {
            expression_monotone(expression)?;
            pattern_monotone(inner)
        }
        GraphPattern::Project { inner, .. }
        | GraphPattern::Distinct { inner }
        | GraphPattern::Reduced { inner }
        | GraphPattern::OrderBy { inner, .. } => pattern_monotone(inner),
        GraphPattern::LeftJoin { .. } => refuse("OPTIONAL"),
        GraphPattern::Minus { .. } => refuse("MINUS"),
        GraphPattern::Group { .. } => refuse("GROUP BY, or an aggregate,"),
        GraphPattern::Slice { .. } => refuse("LIMIT or OFFSET"),
        GraphPattern::Graph { .. } => Err("GRAPH is refused: the bounds are one graph".to_owned()),
        GraphPattern::Service { .. } => Err("SERVICE is refused over the bounds".to_owned()),
    }
}

fn expression_monotone(e: &Expression) -> Result<(), String> {
    use Expression as E;
    match e {
        E::NamedNode(_) | E::Literal(_) | E::Variable(_) | E::Bound(_) => Ok(()),
        E::Exists(_) => refuse("EXISTS, or NOT EXISTS,"),
        E::Or(a, b)
        | E::And(a, b)
        | E::Equal(a, b)
        | E::SameTerm(a, b)
        | E::Greater(a, b)
        | E::GreaterOrEqual(a, b)
        | E::Less(a, b)
        | E::LessOrEqual(a, b)
        | E::Add(a, b)
        | E::Subtract(a, b)
        | E::Multiply(a, b)
        | E::Divide(a, b) => {
            expression_monotone(a)?;
            expression_monotone(b)
        }
        E::UnaryPlus(a) | E::UnaryMinus(a) | E::Not(a) => expression_monotone(a),
        E::In(a, list) => {
            expression_monotone(a)?;
            list.iter().try_for_each(expression_monotone)
        }
        E::If(a, b, c) => {
            expression_monotone(a)?;
            expression_monotone(b)?;
            expression_monotone(c)
        }
        E::Coalesce(list) | E::FunctionCall(_, list) => {
            list.iter().try_for_each(expression_monotone)
        }
    }
}

/// The ontology's annotation assertions, as triples.
fn annotation_triples(o: &Ontology) -> Vec<Triple> {
    o.axioms
        .iter()
        .filter_map(|rec| match &rec.axiom {
            Axiom::AnnotationAssertion(p, s, v) => {
                let subject: NamedOrBlankNode = match s {
                    AnnotationSubject::Iri(n) => n.clone().into(),
                    AnnotationSubject::Anonymous(b) => b.clone().into(),
                };
                let object: Term = match v {
                    AnnotationValue::Iri(n) => n.clone().into(),
                    AnnotationValue::Anonymous(b) => b.clone().into(),
                    AnnotationValue::Literal(l) => l.clone().into(),
                };
                Some(Triple::new(subject, p.clone(), object))
            }
            _ => None,
        })
        .collect()
}

enum Evaluated {
    Rows(Vec<Variable>, Vec<Vec<Option<Term>>>),
    Boolean(bool),
}

fn is_skolem(t: &Term) -> bool {
    matches!(t, Term::NamedNode(n) if n.as_str().starts_with(SKOLEM_PREFIX))
}

/// `query` over one model, in an in-memory store of its own.
fn evaluate(query: &Query, model: &[Triple], extra: &[Triple]) -> Result<Evaluated, EngineError> {
    let mut engine = Engine::new();
    for t in model.iter().chain(extra) {
        let quad = Quad::new(
            t.subject.clone(),
            t.predicate.clone(),
            t.object.clone(),
            GraphName::DefaultGraph,
        );
        engine.store_mut().insert(quad.as_ref())?;
    }
    let session = Session::unrestricted(engine.store())?;
    let view = engine.view(&session);
    let (results, _) =
        Engine::query_prepared_with_options(&view, query, &crate::options::QueryOptions::new())?;
    Ok(match results {
        QueryResults::Boolean(b) => Evaluated::Boolean(b),
        QueryResults::Solutions(solutions) => {
            let variables = solutions.variables().to_vec();
            let mut rows = Vec::new();
            for solution in solutions {
                let solution = solution?;
                let row: Vec<Option<Term>> =
                    variables.iter().map(|v| solution.get(v).cloned()).collect();
                if row.iter().flatten().any(is_skolem) {
                    continue;
                }
                rows.push(row);
            }
            rows.sort_by_cached_key(|r| {
                r.iter()
                    .map(|t| t.as_ref().map(ToString::to_string).unwrap_or_default())
                    .collect::<Vec<_>>()
            });
            rows.dedup();
            Evaluated::Rows(variables, rows)
        }
        QueryResults::Graph(_) => unreachable!("CONSTRUCT and DESCRIBE are refused"),
    })
}
