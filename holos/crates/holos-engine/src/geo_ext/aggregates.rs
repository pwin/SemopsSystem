//! The six GeoSPARQL 1.1 spatial aggregates (§10.10).
//!
//! `aggBoundingBox`, `aggBoundingCircle`, `aggCentroid`, `aggConcaveHull`, `aggConvexHull`
//! and `aggUnion`, each over the geometries of a group:
//!
//! ```sparql
//! SELECT ?region (geof:aggUnion(?shape) AS ?all) WHERE { ?parcel :in ?region ; :shape ?shape }
//! GROUP BY ?region
//! ```
//!
//! A custom aggregate has to be declared to the parser as well as to the evaluator, or
//! `geof:aggUnion(?g)` is parsed as an ordinary function call and fails as unknown; that is
//! what [`crate::Engine::parser`] is for.
//!
//! Every geometry is taken in CRS84, since one group may mix reference systems, and the
//! answer is given in the reference system and serialisation of the first geometry
//! (GeoSPARQL 1.1 §10.9.1; see `super::in_first_system`). A value that is not a
//! geometry makes the whole aggregate unbound, as an error does for `SUM`; an empty group
//! has no geometry to answer with, and is unbound too.
//!
//! **`aggUnion` is `geof:union` folded**, so the two agree, and like it takes every kind of
//! geometry: points, lines, polygons and mixtures (see `super::setops`).
//!
//! **`aggConcaveHull` takes the geometry alone.** GeoSPARQL writes it with a second argument,
//! `targetPercent`, but defines it nowhere: no base, range or default. And `spargebra`, like
//! SPARQL's own grammar for the built-in aggregates, gives a custom aggregate one expression.
//! It uses the concavity `geof:concaveHull` does; see [`super::hulls`].

use super::{
    declared_system, detect_kind, extract_geometry, geof_union, hulls, in_first_system, reproject,
    to_literal, Kind,
};
use crate::crs::Crs;
use geo::{BoundingRect, Centroid, ConvexHull, Coord, CoordsIter, Geometry, GeometryCollection};
use oxrdf::{NamedNode, NamedNodeRef, Term};
use spareval::{AggregateFunctionAccumulator, QueryEvaluator};

#[derive(Clone, Copy, Debug)]
enum Op {
    BoundingBox,
    BoundingCircle,
    Centroid,
    ConcaveHull,
    ConvexHull,
    Union,
}

const AGGREGATES: [(NamedNodeRef<'static>, Op); 6] = [
    (
        NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/aggBoundingBox"),
        Op::BoundingBox,
    ),
    (
        NamedNodeRef::new_unchecked(
            "http://www.opengis.net/def/function/geosparql/aggBoundingCircle",
        ),
        Op::BoundingCircle,
    ),
    (
        NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/aggCentroid"),
        Op::Centroid,
    ),
    (
        NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/aggConcaveHull"),
        Op::ConcaveHull,
    ),
    (
        NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/aggConvexHull"),
        Op::ConvexHull,
    ),
    (
        NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/aggUnion"),
        Op::Union,
    ),
];

/// The IRIs of the spatial aggregates, for the parser to be told about.
pub(super) fn iris() -> Vec<NamedNode> {
    AGGREGATES.iter().map(|(iri, _)| iri.into_owned()).collect()
}

/// `evaluator`, with the spatial aggregates registered.
pub(super) fn register(mut evaluator: QueryEvaluator) -> QueryEvaluator {
    for (iri, op) in AGGREGATES {
        evaluator = evaluator.with_custom_aggregate_function(iri.into_owned(), move || {
            Box::new(Accumulator::new(op))
        });
    }
    evaluator
}

/// One group's geometries, gathered until the group ends.
struct Accumulator {
    op: Op,
    /// The serialisation of the first geometry, which the answer is written in.
    kind: Option<Kind>,
    /// The first geometry, whose reference system the answer is given in.
    first: Option<Term>,
    /// Each geometry, in CRS84.
    geometries: Vec<Geometry>,
    /// The literals as given, for `aggUnion`, which folds `geof:union` over them so the two
    /// agree on every answer.
    literals: Vec<Term>,
    /// A value in the group was not a geometry.
    failed: bool,
}

impl Accumulator {
    fn new(op: Op) -> Self {
        Self {
            op,
            kind: None,
            first: None,
            geometries: Vec::new(),
            literals: Vec::new(),
            failed: false,
        }
    }

    fn coords(&self) -> Vec<Coord> {
        self.geometries
            .iter()
            .flat_map(CoordsIter::coords_iter)
            .collect()
    }
}

impl AggregateFunctionAccumulator for Accumulator {
    fn accumulate(&mut self, element: Term) {
        if self.failed {
            return;
        }
        let Some(geometry) = extract_geometry(&element) else {
            self.failed = true;
            return;
        };
        self.kind
            .get_or_insert(detect_kind(&element).unwrap_or(Kind::Wkt));
        if self.first.is_none() {
            self.first = Some(element.clone());
        }
        if matches!(self.op, Op::Union | Op::BoundingBox) {
            self.literals.push(element.clone());
        }
        if matches!(self.op, Op::Union) {
        } else {
            self.geometries.push(geometry);
        }
    }

    fn finish(&mut self) -> Option<Term> {
        let first = self.first.take();
        let answer = self.answer()?;
        Some(match first {
            Some(first) => in_first_system(answer, std::slice::from_ref(&first)),
            None => answer,
        })
    }
}

impl Accumulator {
    /// The group's answer, in CRS84 but for a bounding box, which is in the first geometry's
    /// system already.
    fn answer(&mut self) -> Option<Term> {
        if self.failed {
            return None;
        }
        let kind = self.kind?;
        let answer: Geometry = match self.op {
            Op::Union => {
                let mut literals = std::mem::take(&mut self.literals).into_iter().peekable();
                let first = literals.next()?;
                if literals.peek().is_none() {
                    // A group of one is that geometry, moved into CRS84 as every answer is
                    // before `finish` gives it in the first geometry's system.
                    return Some(to_literal(&extract_geometry(&first)?, kind).into());
                }
                return literals.try_fold(first, |all, next| geof_union(&[all, next]));
            }
            Op::BoundingBox => {
                // In the answer's system, the first geometry's, as `geof:envelope` is: a box
                // aligned with CRS84's axes would come back skewed in any other.
                let first = self.literals.first()?;
                let system = declared_system(first).unwrap_or(Crs::Crs84);
                if system != Crs::Crs84 {
                    let mut parts = Vec::new();
                    for literal in &self.literals {
                        parts.push(match hulls::own_system(literal) {
                            Some((geometry, crs)) if crs == system => geometry,
                            _ => reproject(&extract_geometry(literal)?, Crs::Crs84, system)?,
                        });
                    }
                    let collection = GeometryCollection::new_from(parts);
                    let envelope: Geometry = collection.bounding_rect()?.to_polygon().into();
                    return Some(hulls::in_system(&envelope, system, kind));
                }
                let collection = GeometryCollection::new_from(std::mem::take(&mut self.geometries));
                collection.bounding_rect()?.to_polygon().into()
            }
            Op::Centroid => {
                let collection = GeometryCollection::new_from(std::mem::take(&mut self.geometries));
                collection.centroid()?.into()
            }
            Op::ConvexHull => {
                let collection = GeometryCollection::new_from(std::mem::take(&mut self.geometries));
                collection.convex_hull().into()
            }
            Op::BoundingCircle => hulls::bounding_circle(&self.coords())?,
            Op::ConcaveHull => hulls::concave_hull(&self.coords())?,
        };
        Some(to_literal(&answer, kind).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::{Area, Point, Relate};
    use oxrdf::Literal;

    fn wkt(text: &str) -> Term {
        Literal::new_typed_literal(text.to_owned(), super::super::WKT_LITERAL).into()
    }
    fn aggregate(op: Op, values: &[Term]) -> Option<Geometry> {
        let mut accumulator = Accumulator::new(op);
        for value in values {
            accumulator.accumulate(value.clone());
        }
        accumulator
            .finish()
            .map(|t| extract_geometry(&t).expect("a geometry"))
    }

    fn squares() -> Vec<Term> {
        vec![
            wkt("POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))"),
            wkt("POLYGON((2 2, 3 2, 3 3, 2 3, 2 2))"),
        ]
    }

    #[test]
    fn the_bounding_box_covers_the_group() {
        let rect = aggregate(Op::BoundingBox, &squares()).expect("a box");
        let extent = rect.bounding_rect().expect("extent");
        assert_eq!(
            (
                extent.min().x,
                extent.min().y,
                extent.max().x,
                extent.max().y
            ),
            (0.0, 0.0, 3.0, 3.0)
        );
    }

    #[test]
    fn the_centroid_is_the_groups() {
        let centre = aggregate(Op::Centroid, &squares()).expect("a centroid");
        assert_eq!(centre, Geometry::Point(Point::new(1.5, 1.5)));
    }

    #[test]
    fn the_hulls_and_the_circle_contain_the_group() {
        let group = extract_geometry(&wkt(
            "GEOMETRYCOLLECTION(POLYGON((0 0, 1 0, 1 1, 0 1, 0 0)), POLYGON((2 2, 3 2, 3 3, 2 3, 2 2)))",
        ))
        .expect("group");
        for op in [Op::ConvexHull, Op::BoundingCircle, Op::ConcaveHull] {
            let hull = aggregate(op, &squares()).expect("a hull");
            assert!(
                hull.relate(&group).is_covers(),
                "{op:?} does not cover the group: {hull:?}"
            );
        }
        let convex = aggregate(Op::ConvexHull, &squares()).expect("convex");
        assert!(
            (convex.unsigned_area() - 5.0).abs() < 1e-9,
            "the hexagon around both squares"
        );
    }

    #[test]
    fn the_union_is_geof_union_folded() {
        let union = aggregate(Op::Union, &squares()).expect("a union");
        assert!((union.unsigned_area() - 2.0).abs() < 1e-9);
        let touching = [
            wkt("POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))"),
            wkt("POLYGON((1 0, 2 0, 2 1, 1 1, 1 0))"),
            wkt("POLYGON((2 0, 3 0, 3 1, 2 1, 2 0))"),
        ];
        let strip = aggregate(Op::Union, &touching).expect("a union");
        assert!((strip.unsigned_area() - 3.0).abs() < 1e-9);
        assert_eq!(
            aggregate(Op::Union, &touching[..1]).map(|g| g.unsigned_area()),
            Some(1.0)
        );
    }

    #[test]
    fn a_value_that_is_not_a_geometry_makes_the_aggregate_unbound() {
        let mut values = squares();
        values.push(Literal::from(1).into());
        for op in [Op::BoundingBox, Op::Union, Op::Centroid] {
            assert_eq!(aggregate(op, &values), None, "{op:?}");
        }
        assert_eq!(aggregate(Op::BoundingBox, &[]), None, "an empty group");
    }
}
