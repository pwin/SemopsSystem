//! `geof:boundingCircle`, `geof:concaveHull` and `geof:envelope`, and the hulls the aggregates
//! share.
//!
//! GeoSPARQL 1.1 says the two hulls calculate "in the spatial reference system of geom"
//! (§10.9.5, §10.9.10), so a geometry is taken in the system its literal declares — metres
//! for the British National Grid, degrees for CRS84 — and the answer is given in that system
//! too (§10.9.1). The envelope is taken the same way, as `minX` and its kin are: a box aligned
//! with one system's axes is not aligned with another's, so a box computed in CRS84 and moved
//! into the British National Grid would come back skewed.
//!
//! **The bounding circle is a polygon.** WKT and GeoJSON have no circle, and the
//! specification does not say what to return instead. It is the regular 64-gon *around* the
//! minimum enclosing circle, its edges tangent to the circle, so it contains every point the
//! circle does and `geof:sfContains(geof:boundingCircle(?g), ?g)` holds. The circle itself is
//! Welzl's, over the geometry's vertices. A single point, whose circle has no radius, is
//! answered with the point.
//!
//! **The concave hull's concavity is 2.** The specification leaves it to the
//! implementation, and asks that the default be documented: "Implementers should make clear
//! any default values used to calculate a concave hull". It is the hull of `geo`'s
//! concaveman-style algorithm with concaveman's own default, 2, on a scale where 1 follows
//! the points closely and infinity is the convex hull. Fewer than three distinct points have
//! no area to enclose, and are answered with the point or the line between them.

use super::{extract_geometry, own_wkt, pick_output_kind, to_literal, Kind, WKT_LITERAL};
use crate::crs::Crs;
use geo::{
    BoundingRect, ConcaveHull, Coord, CoordsIter, Geometry, LineString, MultiPoint, Point, Polygon,
};
use oxrdf::{Literal, Term};
use wkt::{ToWkt, TryFromWkt};

/// The concavity `geof:concaveHull` and `geof:aggConcaveHull` use. See the module notes.
pub(super) const CONCAVITY: f64 = 2.0;

/// How many sides the bounding circle's polygon has.
const CIRCLE_SIDES: u32 = 64;

/// `geof:boundingCircle(geom)`.
pub(super) fn geof_bounding_circle(args: &[Term]) -> Option<Term> {
    in_own_system(args, bounding_circle)
}

/// `geof:concaveHull(geom)`.
pub(super) fn geof_concave_hull(args: &[Term]) -> Option<Term> {
    in_own_system(args, concave_hull)
}

/// `geof:envelope(geom)`: the bounding box, in the literal's own system.
pub(super) fn geof_envelope(args: &[Term]) -> Option<Term> {
    let [term] = args else {
        return None;
    };
    let (geometry, crs) = own_system(term)?;
    let envelope: Geometry = geometry.bounding_rect()?.to_polygon().into();
    Some(in_system(&envelope, crs, pick_output_kind(args)))
}

/// One geometry argument, its vertices in its own system handed to `hull`, and the answer
/// given in that system.
fn in_own_system(args: &[Term], hull: impl Fn(&[Coord]) -> Option<Geometry>) -> Option<Term> {
    let [term] = args else {
        return None;
    };
    let (geometry, crs) = own_system(term)?;
    let points: Vec<Coord> = geometry.coords_iter().collect();
    Some(in_system(&hull(&points)?, crs, pick_output_kind(args)))
}

/// A geometry as a literal in `crs`: as [`to_literal`] writes it in CRS84, and otherwise as
/// WKT naming the system, since GeoJSON can only be CRS84.
pub(super) fn in_system(geometry: &Geometry, crs: Crs, kind: Kind) -> Term {
    if crs == Crs::Crs84 {
        to_literal(geometry, kind).into()
    } else {
        Literal::new_typed_literal(
            format!("<{}> {}", crs.uri(), geometry.wkt_string()),
            WKT_LITERAL,
        )
        .into()
    }
}

/// A geometry literal in the reference system it declares, and that system.
///
/// Refused when no other function here could read it either, so these two are not the one
/// place a malformed literal, or one in a system the engine does not know, gets an answer.
pub(super) fn own_system(term: &Term) -> Option<(Geometry, Crs)> {
    let in_crs84 = extract_geometry(term)?;
    match own_wkt(term) {
        Some((crs, text)) => Some((Geometry::try_from_wkt_str(&text).ok()?, crs)),
        // GeoJSON is CRS84 by definition.
        None => Some((in_crs84, Crs::Crs84)),
    }
}

/// The distinct points among `points`, in a fixed order.
fn distinct(points: &[Coord]) -> Vec<Coord> {
    let mut points = points.to_vec();
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    points
}

/// The polygon around the minimum enclosing circle of `points`, or the point itself when
/// there is only one. `None` for no points at all.
pub(super) fn bounding_circle(points: &[Coord]) -> Option<Geometry> {
    let (centre, radius) = enclosing_circle(&distinct(points))?;
    if radius == 0.0 {
        return Some(Point::from(centre).into());
    }
    // Tangent edges: the vertices sit at r / cos(π/n), so the polygon contains the circle.
    let sides = f64::from(CIRCLE_SIDES);
    let outer = radius / (std::f64::consts::PI / sides).cos();
    let ring: Vec<Coord> = (0..=CIRCLE_SIDES)
        .map(|i| {
            let angle = 2.0 * std::f64::consts::PI * f64::from(i % CIRCLE_SIDES) / sides;
            Coord {
                x: centre.x + outer * angle.cos(),
                y: centre.y + outer * angle.sin(),
            }
        })
        .collect();
    Some(Polygon::new(LineString::new(ring), vec![]).into())
}

/// The concave hull of `points` at [`CONCAVITY`], or the point or line when there are fewer
/// than three distinct points. `None` for no points at all.
pub(super) fn concave_hull(points: &[Coord]) -> Option<Geometry> {
    let points = distinct(points);
    Some(match points.as_slice() {
        [] => return None,
        [only] => Point::from(*only).into(),
        [a, b] => LineString::new(vec![*a, *b]).into(),
        _ => MultiPoint::from(points).concave_hull(CONCAVITY).into(),
    })
}

/// Welzl's minimum enclosing circle, as its centre and radius.
///
/// The iterative form, over the points in a fixed pseudo-random order: shuffled, the
/// expected cost is linear, and a fixed seed keeps the answer the same from run to run.
fn enclosing_circle(points: &[Coord]) -> Option<(Coord, f64)> {
    let mut points = points.to_vec();
    shuffle(&mut points);
    let first = *points.first()?;
    let mut circle = (first, 0.0);
    for i in 1..points.len() {
        if inside(circle, points[i]) {
            continue;
        }
        circle = (points[i], 0.0);
        for j in 0..i {
            if inside(circle, points[j]) {
                continue;
            }
            circle = through_two(points[i], points[j]);
            for k in 0..j {
                if !inside(circle, points[k]) {
                    circle = through_three(points[i], points[j], points[k]);
                }
            }
        }
    }
    Some(circle)
}

/// Whether a point is in a circle, allowing for rounding at its edge.
fn inside((centre, radius): (Coord, f64), point: Coord) -> bool {
    let distance = (point.x - centre.x).hypot(point.y - centre.y);
    distance <= radius * (1.0 + 1e-12) + 1e-12
}

/// The smallest circle through two points: the one on the segment between them.
fn through_two(a: Coord, b: Coord) -> (Coord, f64) {
    let centre = Coord {
        x: f64::midpoint(a.x, b.x),
        y: f64::midpoint(a.y, b.y),
    };
    (centre, (a.x - centre.x).hypot(a.y - centre.y))
}

/// The circle through three points, or, when they are in a line and no circle passes
/// through all three, the smallest circle around them, which is the one on the two
/// furthest apart.
fn through_three(a: Coord, b: Coord, c: Coord) -> (Coord, f64) {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if d.abs() < f64::EPSILON {
        return [through_two(a, b), through_two(a, c), through_two(b, c)]
            .into_iter()
            .max_by(|p, q| p.1.total_cmp(&q.1))
            .unwrap_or((a, 0.0));
    }
    let (a2, b2, c2) = (
        a.x * a.x + a.y * a.y,
        b.x * b.x + b.y * b.y,
        c.x * c.x + c.y * c.y,
    );
    let centre = Coord {
        x: (a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d,
        y: (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d,
    };
    (centre, (a.x - centre.x).hypot(a.y - centre.y))
}

/// Fisher–Yates with a fixed xorshift seed: random enough to defeat an adversarial order,
/// and the same every time.
fn shuffle(points: &mut [Coord]) {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    for i in (1..points.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let j = usize::try_from(state % (i as u64 + 1)).unwrap_or(0);
        points.swap(i, j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::{Area, Contains, Relate};
    use oxrdf::Literal;

    fn wkt(text: &str) -> Term {
        Literal::new_typed_literal(text.to_owned(), super::super::WKT_LITERAL).into()
    }
    fn geometry(term: Option<Term>) -> Geometry {
        extract_geometry(&term.expect("an answer")).expect("a geometry")
    }

    #[test]
    fn the_circle_around_a_square_is_centred_on_it_and_contains_it() {
        let square = wkt("POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))");
        let circle = geometry(geof_bounding_circle(std::slice::from_ref(&square)));
        let r = 0.5_f64.hypot(0.5);
        let area = circle.unsigned_area();
        let disc = std::f64::consts::PI * r * r;
        assert!(area > disc && area < disc * 1.01, "{area} against {disc}");
        assert!(circle
            .relate(&extract_geometry(&square).expect("square"))
            .is_contains());
        let Geometry::Polygon(polygon) = &circle else {
            panic!("a polygon");
        };
        assert_eq!(polygon.exterior().0.len(), 65, "64 sides, closed");
    }

    #[test]
    fn the_circle_is_the_minimum_one() {
        // Three points of an equilateral-ish triangle and one inside: the circle is the
        // triangle's circumcircle, not a bigger one.
        let points = [
            Coord { x: 0.0, y: 0.0 },
            Coord { x: 4.0, y: 0.0 },
            Coord { x: 2.0, y: 3.0 },
            Coord { x: 2.0, y: 1.0 },
        ];
        let (centre, radius) = enclosing_circle(&points).expect("a circle");
        for p in points {
            assert!(inside((centre, radius), p));
        }
        // Circumcircle of (0,0), (4,0), (2,3): centre (2, 5/6), radius 13/6.
        assert!((centre.x - 2.0).abs() < 1e-9 && (centre.y - 5.0 / 6.0).abs() < 1e-9);
        assert!((radius - 13.0 / 6.0).abs() < 1e-9);
        // In a line, the circle is on the two ends.
        let line = [
            Coord { x: 0.0, y: 0.0 },
            Coord { x: 1.0, y: 0.0 },
            Coord { x: 3.0, y: 0.0 },
        ];
        let (centre, radius) = enclosing_circle(&line).expect("a circle");
        assert_eq!((centre.x, centre.y, radius), (1.5, 0.0, 1.5));
    }

    #[test]
    fn a_point_is_its_own_bounding_circle() {
        let circle = geometry(geof_bounding_circle(&[wkt("POINT(3 4)")]));
        assert_eq!(circle, Geometry::Point(Point::new(3.0, 4.0)));
    }

    #[test]
    fn the_circle_is_calculated_in_the_literals_own_system() {
        // Two points 2 km apart on the British National Grid: a circle 1 km in radius on
        // the ground, which in CRS84 is wider in longitude than in latitude at 51°N.
        let grid = wkt(
            "<http://www.opengis.net/def/crs/EPSG/0/27700> MULTIPOINT((530000 180000), (532000 180000))",
        );
        let circle = geometry(geof_bounding_circle(&[grid]));
        let rect = geo::BoundingRect::bounding_rect(&circle).expect("extent");
        let (wide, tall) = (rect.width(), rect.height());
        assert!(
            wide > tall * 1.4,
            "{wide} by {tall}: not a ground circle at 51°N"
        );
    }

    #[test]
    fn the_concave_hull_follows_the_points_closer_than_the_convex_one() {
        // An L: the convex hull fills the missing corner, the concave one does not.
        let l = wkt("MULTIPOINT((0 0), (1 0), (2 0), (3 0), (3 1), (1 1), (1 2), (1 3), (0 3), (0 2), (0 1))");
        let concave = geometry(geof_concave_hull(std::slice::from_ref(&l)));
        let convex = geo::ConvexHull::convex_hull(&extract_geometry(&l).expect("points"));
        assert!(concave.unsigned_area() < convex.unsigned_area() * 0.9);
        for p in extract_geometry(&l).expect("points").coords_iter() {
            assert!(
                concave.contains(&Point::from(p))
                    || concave.relate(&Point::from(p)).is_intersects(),
                "{p:?} left out"
            );
        }
    }

    #[test]
    fn a_hull_of_too_few_points_is_the_point_or_the_line() {
        assert_eq!(
            geometry(geof_concave_hull(&[wkt("MULTIPOINT((1 1), (1 1))")])),
            Geometry::Point(Point::new(1.0, 1.0))
        );
        assert!(matches!(
            geometry(geof_concave_hull(&[wkt("MULTIPOINT((0 0), (2 2))")])),
            Geometry::LineString(_)
        ));
        // Three in a line: something, and no panic.
        assert!(geof_concave_hull(&[wkt("LINESTRING(0 0, 1 1, 2 2)")]).is_some());
    }

    #[test]
    fn what_cannot_be_read_has_no_hull() {
        let unknown = wkt("<http://www.opengis.net/def/crs/EPSG/0/2154> POINT(650000 6860000)");
        assert_eq!(geof_bounding_circle(std::slice::from_ref(&unknown)), None);
        assert_eq!(geof_concave_hull(&[unknown]), None);
        assert_eq!(geof_concave_hull(&[wkt("POINT EMPTY")]), None);
    }
}
