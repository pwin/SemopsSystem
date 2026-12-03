//! The eight GeoSPARQL functions whose `spargeo` answer is not the one GeoSPARQL 1.1 defines.
//!
//! Each was found by putting the specification's own cases to the engine, and each is a
//! different function under the right name rather than an edge case:
//!
//! - **Five Egenhofer relations.** `spargeo` builds `ehInside` and `ehContains` from
//!   within/contains less equality, and `ehCovers`, `ehCoveredBy` and `ehOverlap` from the
//!   Simple Features relations of similar name. GeoSPARQL 1.1 defines each by its own
//!   intersection pattern (Table 7, §11.4), and they differ: Egenhofer's *inside* forbids
//!   the boundaries to meet and its *covers* requires them to, so a square sharing two edges
//!   with its container was "inside" it and a square floating in the middle was "covered".
//!   `ehOverlap` applies to every pair of geometry types, where `sfOverlaps` is defined only
//!   for two of the same dimension, so a line crossing a polygon did not overlap it. Here
//!   each relation is its pattern, matched against the DE-9IM matrix.
//! - **`isSimple`** returned whether the geometry was *valid*, and a self-crossing line is
//!   valid. GeoSPARQL's `isSimple` is "no anomalous geometric points, such as self
//!   intersection or self tangency" (§10.9.23).
//! - **`coordinateDimension` and `spatialDimension`.** The first was always 2 and the second
//!   was the topological dimension, so a point's spatial dimension was 0. They are the number
//!   of values in a position, with and without a measure (§10.9.11, §10.9.35 and §10.7.3).
//!   The geometry library is two-dimensional and drops Z and M when it reads WKT, so these
//!   read the literal with the `wkt` crate, which keeps them.
//!
//! `ehEquals`, `ehDisjoint` and `ehMeet` stay `spargeo`'s: they agree with Table 7 for every
//! pair it applies to. So do the RCC8 relations, which apply to two areas only.

use super::{declared_crs, extract_geometry, GEO_JSON_LITERAL, WKT_LITERAL};
use geo::algorithm::line_intersection::LineIntersection;
use geo::algorithm::sweep::{Cross, Intersections};
use geo::{Coord, Geometry, Line, LineString, Polygon, Relate};
use geojson::GeoJson;
use oxrdf::{Literal, NamedNodeRef, Term};
use std::str::FromStr;

/// `geof:ehOverlap`.
pub(super) const EH_OVERLAP: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/ehOverlap");
/// `geof:ehCovers`.
pub(super) const EH_COVERS: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/ehCovers");
/// `geof:ehCoveredBy`.
pub(super) const EH_COVERED_BY: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/ehCoveredBy");
/// `geof:ehInside`.
pub(super) const EH_INSIDE: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/ehInside");
/// `geof:ehContains`.
pub(super) const EH_CONTAINS: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/ehContains");
/// `geof:isSimple`.
pub(super) const IS_SIMPLE: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/isSimple");
/// `geof:coordinateDimension`.
pub(super) const COORDINATE_DIMENSION: NamedNodeRef<'_> = NamedNodeRef::new_unchecked(
    "http://www.opengis.net/def/function/geosparql/coordinateDimension",
);
/// `geof:spatialDimension`.
pub(super) const SPATIAL_DIMENSION: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/spatialDimension");

// ---------------------------------------------------------------------------------
// Egenhofer relations, as GeoSPARQL 1.1 Table 7 writes them
// ---------------------------------------------------------------------------------

/// Whether the DE-9IM matrix of two geometry literals matches an intersection pattern.
fn relation(args: &[Term], pattern: &str) -> Option<Term> {
    let [a, b] = args else {
        return None;
    };
    let a = extract_geometry(a)?;
    let b = extract_geometry(b)?;
    let holds = a.relate(&b).matches(pattern).ok()?;
    Some(Literal::from(holds).into())
}

/// `geof:ehOverlap`: `T*T***T**`, for every pair of geometry types.
pub(super) fn geof_eh_overlap(args: &[Term]) -> Option<Term> {
    relation(args, "T*T***T**")
}

/// `geof:ehCovers`: `T*TFT*FF*`. The boundaries must meet.
pub(super) fn geof_eh_covers(args: &[Term]) -> Option<Term> {
    relation(args, "T*TFT*FF*")
}

/// `geof:ehCoveredBy`: `TFF*TFT**`. The boundaries must meet.
pub(super) fn geof_eh_covered_by(args: &[Term]) -> Option<Term> {
    relation(args, "TFF*TFT**")
}

/// `geof:ehInside`: `TFF*FFT**`. The boundaries must not meet.
pub(super) fn geof_eh_inside(args: &[Term]) -> Option<Term> {
    relation(args, "TFF*FFT**")
}

/// `geof:ehContains`: `T*TFF*FF*`. The boundaries must not meet.
pub(super) fn geof_eh_contains(args: &[Term]) -> Option<Term> {
    relation(args, "T*TFF*FF*")
}

// ---------------------------------------------------------------------------------
// isSimple
// ---------------------------------------------------------------------------------

/// `geof:isSimple`: whether a geometry has no self-intersection or self-tangency.
pub(super) fn geof_is_simple(args: &[Term]) -> Option<Term> {
    let [term] = args else {
        return None;
    };
    Some(Literal::from(is_simple(&extract_geometry(term)?)).into())
}

/// Simplicity as Simple Features defines it, and as JTS and GEOS test it.
///
/// - A point is simple, and a multipoint is simple when no point repeats.
/// - A line is simple when it passes through no point twice, except that a closed line
///   ends where it began.
/// - The lines of a multiline may meet each other only at points on the boundary of both,
///   that is, at the ends of lines that are not closed.
/// - A polygon is simple when each of its rings is. Whether rings touch each other is a
///   question of validity, not simplicity.
/// - A collection is simple when each member is.
fn is_simple(geometry: &Geometry) -> bool {
    match geometry {
        Geometry::Point(_) | Geometry::Line(_) | Geometry::Rect(_) | Geometry::Triangle(_) => true,
        Geometry::MultiPoint(points) => {
            let mut coords: Vec<Coord> = points.iter().map(|point| point.0).collect();
            coords.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
            coords.windows(2).all(|pair| pair[0] != pair[1])
        }
        Geometry::LineString(line) => lines_are_simple(std::slice::from_ref(line)),
        Geometry::MultiLineString(lines) => lines_are_simple(&lines.0),
        Geometry::Polygon(polygon) => polygon_is_simple(polygon),
        Geometry::MultiPolygon(polygons) => polygons.iter().all(polygon_is_simple),
        Geometry::GeometryCollection(members) => members.iter().all(is_simple),
    }
}

/// Each ring tested on its own, as a closed line.
fn polygon_is_simple(polygon: &Polygon) -> bool {
    std::iter::once(polygon.exterior())
        .chain(polygon.interiors())
        .all(|ring| lines_are_simple(std::slice::from_ref(ring)))
}

/// One segment of one of the lines being tested, knowing where it came from.
#[derive(Clone)]
struct Segment {
    /// Which line.
    part: usize,
    /// Which segment of that line, from 0.
    index: usize,
    line: Line,
}

impl Cross for Segment {
    type Scalar = f64;

    fn line(&self) -> Line {
        self.line
    }
}

/// What the test needs to know about each line.
struct Part {
    segments: usize,
    closed: bool,
    ends: [Coord; 2],
}

/// Whether a set of lines is simple, taken as the members of one multiline.
///
/// A plane sweep finds every pair of segments that meet, and each meeting is then judged:
/// consecutive segments of one line may share their common vertex and nothing else, other
/// segments of one line may not meet at all, and segments of two different lines may meet
/// only at an end of both. A shared stretch, rather than a point, is never allowed.
fn lines_are_simple(lines: &[LineString]) -> bool {
    let mut parts = Vec::with_capacity(lines.len());
    let mut segments = Vec::new();
    for (part, line) in lines.iter().enumerate() {
        // A repeated vertex is a zero-length segment, which would meet both its neighbours
        // everywhere; dropping it changes nothing about where the line goes.
        let mut coords = line.0.clone();
        coords.dedup();
        let (Some(&first), Some(&last)) = (coords.first(), coords.last()) else {
            parts.push(Part {
                segments: 0,
                closed: false,
                ends: [Coord::zero(); 2],
            });
            continue;
        };
        segments.extend(coords.windows(2).enumerate().map(|(index, pair)| Segment {
            part,
            index,
            line: Line::new(pair[0], pair[1]),
        }));
        parts.push(Part {
            segments: coords.len().saturating_sub(1),
            closed: coords.len() > 1 && first == last,
            ends: [first, last],
        });
    }
    Intersections::from_iter(segments).all(|(a, b, meeting)| allowed(&parts, &a, &b, meeting))
}

/// Whether one meeting of two segments is allowed in a simple geometry.
fn allowed(parts: &[Part], a: &Segment, b: &Segment, meeting: LineIntersection<f64>) -> bool {
    let LineIntersection::SinglePoint {
        intersection: point,
        ..
    } = meeting
    else {
        return false;
    };
    if a.part == b.part {
        shared_vertex(&parts[a.part], a, b) == Some(point)
    } else {
        on_boundary(&parts[a.part], point) && on_boundary(&parts[b.part], point)
    }
}

/// The vertex two segments of one line have in common, if they follow one another,
/// counting the last and first segments of a closed line as following one another.
fn shared_vertex(part: &Part, a: &Segment, b: &Segment) -> Option<Coord> {
    let (earlier, later) = if a.index < b.index { (a, b) } else { (b, a) };
    if later.index == earlier.index + 1 {
        Some(earlier.line.end)
    } else if part.closed && earlier.index == 0 && later.index + 1 == part.segments {
        Some(earlier.line.start)
    } else {
        None
    }
}

/// Whether a point is on a line's boundary: one of its ends, unless it is closed and so has
/// no boundary at all.
fn on_boundary(part: &Part, point: Coord) -> bool {
    !part.closed && part.ends.contains(&point)
}

// ---------------------------------------------------------------------------------
// coordinateDimension and spatialDimension
// ---------------------------------------------------------------------------------

/// `geof:coordinateDimension`: the number of values in each position, Z and M included.
pub(super) fn geof_coordinate_dimension(args: &[Term]) -> Option<Term> {
    let (coordinate, _) = dimensions(args)?;
    Some(Literal::from(coordinate).into())
}

/// `geof:spatialDimension`: the number of values in each position that place it, which is
/// the coordinate dimension less a measure.
pub(super) fn geof_spatial_dimension(args: &[Term]) -> Option<Term> {
    let (_, spatial) = dimensions(args)?;
    Some(Literal::from(spatial).into())
}

/// A geometry literal's coordinate and spatial dimensions.
///
/// A literal no other function here can read is refused here too, so the two functions
/// cannot be the one place a malformed geometry, or one in a system this engine does not
/// know, gets an answer. `geof:is3D` and `geof:isMeasured` read the same pair.
pub(super) fn dimensions(args: &[Term]) -> Option<(i64, i64)> {
    let [term] = args else {
        return None;
    };
    extract_geometry(term)?;
    let Term::Literal(literal) = term else {
        return None;
    };
    let value = literal.value().trim();
    if literal.datatype() == WKT_LITERAL {
        let (_, text) = declared_crs(value)?;
        let parsed = wkt::Wkt::<f64>::from_str(text).ok()?;
        Some(match parsed.dimension() {
            wkt::types::Dimension::XY => (2, 2),
            wkt::types::Dimension::XYZ => (3, 3),
            wkt::types::Dimension::XYM => (3, 2),
            wkt::types::Dimension::XYZM => (4, 3),
        })
    } else if literal.datatype() == GEO_JSON_LITERAL {
        // A GeoJSON position is longitude, latitude and an optional altitude; RFC 7946 has
        // no measure, and says positions should not carry more than three values.
        let widest = match GeoJson::from_str(value).ok()? {
            GeoJson::Geometry(geometry) => widest_position(&geometry.value),
            GeoJson::Feature(feature) => widest_position(&feature.geometry?.value),
            GeoJson::FeatureCollection(collection) => collection
                .features
                .iter()
                .filter_map(|feature| feature.geometry.as_ref())
                .map(|geometry| widest_position(&geometry.value))
                .max()
                .unwrap_or(2),
        };
        let dimension = if widest >= 3 { 3 } else { 2 };
        Some((dimension, dimension))
    } else {
        None
    }
}

/// The most values any position in a GeoJSON geometry carries.
fn widest_position(value: &geojson::Value) -> usize {
    use geojson::Value;
    let widest = |positions: &[Vec<f64>]| positions.iter().map(Vec::len).max().unwrap_or(0);
    match value {
        Value::Point(position) => position.len(),
        Value::MultiPoint(positions) | Value::LineString(positions) => widest(positions),
        Value::MultiLineString(lines) | Value::Polygon(lines) => {
            lines.iter().map(|line| widest(line)).max().unwrap_or(0)
        }
        Value::MultiPolygon(polygons) => polygons
            .iter()
            .flatten()
            .map(|ring| widest(ring))
            .max()
            .unwrap_or(0),
        Value::GeometryCollection(members) => members
            .iter()
            .map(|member| widest_position(&member.value))
            .max()
            .unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wkt(text: &str) -> Term {
        Literal::new_typed_literal(text.to_owned(), WKT_LITERAL).into()
    }
    fn geojson(text: &str) -> Term {
        Literal::new_typed_literal(text.to_owned(), GEO_JSON_LITERAL).into()
    }
    fn truth(term: Option<Term>) -> bool {
        match term {
            Some(Term::Literal(literal)) => literal.value() == "true",
            other => panic!("expected a boolean, got {other:?}"),
        }
    }
    fn integer(term: Option<Term>) -> i64 {
        match term {
            Some(Term::Literal(literal)) => literal.value().parse().expect("an integer"),
            other => panic!("expected an integer, got {other:?}"),
        }
    }

    const SQUARE: &str = "POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))";
    /// Inside the square, sharing two of its edges.
    const CORNER: &str = "POLYGON((0 0, 0.5 0, 0.5 0.5, 0 0.5, 0 0))";
    /// Inside the square, touching nothing.
    const MIDDLE: &str = "POLYGON((0.25 0.25, 0.75 0.25, 0.75 0.75, 0.25 0.75, 0.25 0.25))";
    /// Through the square, out both sides.
    const ACROSS: &str = "LINESTRING(-1 0.5, 2 0.5)";

    fn eh(function: fn(&[Term]) -> Option<Term>, a: &str, b: &str) -> bool {
        truth(function(&[wkt(a), wkt(b)]))
    }

    #[test]
    fn inside_and_contains_forbid_the_boundaries_to_meet() {
        assert!(eh(geof_eh_inside, MIDDLE, SQUARE));
        assert!(
            !eh(geof_eh_inside, CORNER, SQUARE),
            "the corner shares two edges"
        );
        assert!(eh(geof_eh_contains, SQUARE, MIDDLE));
        assert!(!eh(geof_eh_contains, SQUARE, CORNER));
        assert!(!eh(geof_eh_inside, SQUARE, SQUARE), "equal is not inside");
    }

    #[test]
    fn covers_and_covered_by_require_the_boundaries_to_meet() {
        assert!(eh(geof_eh_covers, SQUARE, CORNER));
        assert!(
            !eh(geof_eh_covers, SQUARE, MIDDLE),
            "the middle touches no edge"
        );
        assert!(eh(geof_eh_covered_by, CORNER, SQUARE));
        assert!(!eh(geof_eh_covered_by, MIDDLE, SQUARE));
    }

    #[test]
    fn overlap_holds_between_geometries_of_different_dimension() {
        assert!(eh(geof_eh_overlap, ACROSS, SQUARE));
        assert!(eh(
            geof_eh_overlap,
            SQUARE,
            "POLYGON((0.5 0, 1.5 0, 1.5 1, 0.5 1, 0.5 0))"
        ));
        assert!(
            !eh(geof_eh_overlap, MIDDLE, SQUARE),
            "inside is not overlap"
        );
    }

    #[test]
    fn a_relation_reads_other_reference_systems() {
        // Central London on the British National Grid, inside a CRS84 box around it.
        let grid = "<http://www.opengis.net/def/crs/EPSG/0/27700> POINT(530000 180000)";
        let near = "POLYGON((-0.2 51.45, 0 51.45, 0 51.55, -0.2 51.55, -0.2 51.45))";
        assert!(eh(geof_eh_inside, grid, near));
        assert_eq!(
            geof_eh_inside(&[wkt("POINT(0 0)"), Term::from(Literal::from(1))]),
            None
        );
    }

    fn simple(text: &str) -> bool {
        truth(geof_is_simple(&[wkt(text)]))
    }

    #[test]
    fn a_self_crossing_line_is_not_simple() {
        assert!(simple("LINESTRING(0 0, 1 1, 2 0)"));
        assert!(
            !simple("LINESTRING(0 0, 1 1, 1 0, 0 1)"),
            "the bow tie crosses itself"
        );
        assert!(
            !simple("LINESTRING(0 0, 2 0, 1 0)"),
            "doubling back runs over itself"
        );
        assert!(
            !simple("LINESTRING(0 0, 2 0, 2 2, 1 0)"),
            "touching itself is tangency"
        );
        assert!(
            simple("LINESTRING(0 0, 1 0, 1 0, 2 0)"),
            "a repeated vertex is no crossing"
        );
    }

    #[test]
    fn a_closed_line_may_end_where_it_began_and_nowhere_else() {
        assert!(simple("LINESTRING(0 0, 1 0, 1 1, 0 1, 0 0)"));
        assert!(!simple("LINESTRING(0 0, 2 0, 2 2, 1 0, 0 1, 0 0)"));
        assert!(
            !simple("LINESTRING(0 0, 1 0, 0 0)"),
            "out and back along one segment"
        );
    }

    #[test]
    fn the_lines_of_a_multiline_may_meet_only_at_their_ends() {
        assert!(
            simple("MULTILINESTRING((0 0, 1 0), (1 0, 1 1))"),
            "end to end"
        );
        assert!(
            !simple("MULTILINESTRING((0 0, 2 0), (1 0, 1 1))"),
            "an end on a middle"
        );
        assert!(
            !simple("MULTILINESTRING((0 0, 2 2), (0 2, 2 0))"),
            "crossing"
        );
        assert!(
            !simple("MULTILINESTRING((0 0, 1 0, 1 1, 0 0), (1 1, 2 2))"),
            "a closed line has no ends to meet at"
        );
    }

    #[test]
    fn a_polygon_is_simple_when_its_rings_are() {
        assert!(simple(SQUARE));
        assert!(simple(
            "POLYGON((0 0, 4 0, 4 4, 0 4, 0 0), (1 1, 2 1, 2 2, 1 2, 1 1))"
        ));
        assert!(
            !simple("POLYGON((0 0, 1 1, 1 0, 0 1, 0 0))"),
            "a bow-tie ring"
        );
    }

    #[test]
    fn points_and_collections() {
        assert!(simple("POINT(1 2)"));
        assert!(simple("POINT EMPTY"));
        assert!(simple("MULTIPOINT((0 0), (1 1))"));
        assert!(!simple("MULTIPOINT((0 0), (1 1), (0 0))"));
        assert!(simple(
            "GEOMETRYCOLLECTION(POINT(0 0), LINESTRING(0 0, 1 1))"
        ));
        assert!(!simple(
            "GEOMETRYCOLLECTION(POINT(0 0), LINESTRING(0 0, 1 1, 1 0, 0 1))"
        ));
    }

    fn dims(term: &Term) -> (i64, i64) {
        (
            integer(geof_coordinate_dimension(std::slice::from_ref(term))),
            integer(geof_spatial_dimension(std::slice::from_ref(term))),
        )
    }

    #[test]
    fn the_dimensions_count_the_values_in_a_position() {
        for (text, expected) in [
            ("POINT(1 2)", (2, 2)),
            ("POINT Z(1 2 3)", (3, 3)),
            // A measure places nothing.
            ("POINT M(1 2 7)", (3, 2)),
            ("LINESTRING ZM(0 0 1 7, 1 1 2 8)", (4, 3)),
            (SQUARE, (2, 2)),
            (
                "<http://www.opengis.net/def/crs/EPSG/0/27700> POINT Z(530000 180000 12)",
                (3, 3),
            ),
        ] {
            let term = wkt(text);
            let got = (
                geof_coordinate_dimension(std::slice::from_ref(&term)),
                geof_spatial_dimension(std::slice::from_ref(&term)),
            );
            assert!(got.0.is_some() && got.1.is_some(), "{text}: no dimension");
            assert_eq!(dims(&term), expected, "{text}");
        }
    }

    #[test]
    fn geojson_counts_an_altitude() {
        assert_eq!(
            dims(&geojson(r#"{"type":"Point","coordinates":[1,2]}"#)),
            (2, 2)
        );
        assert_eq!(
            dims(&geojson(r#"{"type":"Point","coordinates":[1,2,3]}"#)),
            (3, 3)
        );
        assert_eq!(
            dims(&geojson(
                r#"{"type":"LineString","coordinates":[[0,0],[1,1,5]]}"#
            )),
            (3, 3)
        );
    }

    #[test]
    fn what_cannot_be_read_has_no_dimension() {
        let unknown = wkt("<http://www.opengis.net/def/crs/EPSG/0/2154> POINT(650000 6860000)");
        assert_eq!(geof_coordinate_dimension(&[unknown]), None);
        assert_eq!(geof_spatial_dimension(&[wkt("POINT(oops)")]), None);
    }
}
