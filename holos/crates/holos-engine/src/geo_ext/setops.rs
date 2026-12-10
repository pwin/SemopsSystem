//! `geof:union`, `intersection`, `difference` and `symDifference` for every kind of geometry.
//!
//! `spargeo` turns both arguments into multipolygons and gives up otherwise, so the union of
//! two points, or the intersection of a line with a polygon, was unbound (GeoSPARQL backlog
//! item 8). GeoSPARQL applies the four to any geometry. Polygons with polygons still go
//! through `spargeo`, unchanged; everything else is answered here, part by part, the way
//! JTS answers it:
//!
//! - **points** with anything: the points that do or do not lie on the other geometry;
//! - **lines** with polygons: `geo`'s line clipping, which counts a polygon's boundary as
//!   inside it;
//! - **lines** with lines: segment by segment, crossings as points and collinear overlaps
//!   as lines;
//! - a result of **mixed dimensions** keeps every part of the highest dimension, and of the
//!   lower ones only what lies outside the higher (a point on a line is not repeated as a
//!   point), as a `GEOMETRYCOLLECTION` when more than one dimension remains.
//!
//! What is approximate, stated plainly: two polygons that only touch intersect in nothing
//! here (their shared edge or corner is not returned), since that is the polygon path,
//! unchanged; and lines are compared pairwise, segment by segment, so two lines of `n` and `m`
//! segments cost `n × m`, which is nothing for the geometries RDF data carries.

use geo::algorithm::bool_ops::BooleanOps;
use geo::algorithm::line_intersection::{line_intersection, LineIntersection};
use geo::{
    BoundingRect, Coord, Geometry, GeometryCollection, Intersects, Line, LineString,
    MultiLineString, MultiPoint, MultiPolygon, Point, Polygon,
};

/// A geometry split by dimension.
#[derive(Debug, Default, Clone)]
pub(super) struct Parts {
    points: Vec<Point>,
    lines: Vec<LineString>,
    polygons: Vec<Polygon>,
}

impl Parts {
    pub(super) fn of(geometry: &Geometry) -> Self {
        let mut parts = Self::default();
        parts.add(geometry);
        parts
    }

    fn add(&mut self, geometry: &Geometry) {
        match geometry {
            Geometry::Point(p) => self.points.push(*p),
            Geometry::MultiPoint(mp) => self.points.extend(mp.iter().copied()),
            Geometry::Line(l) => self.lines.push(LineString::new(vec![l.start, l.end])),
            Geometry::LineString(ls) => self.lines.push(ls.clone()),
            Geometry::MultiLineString(mls) => self.lines.extend(mls.iter().cloned()),
            Geometry::Polygon(p) => self.polygons.push(p.clone()),
            Geometry::MultiPolygon(mp) => self.polygons.extend(mp.iter().cloned()),
            Geometry::Rect(r) => self.polygons.push(r.to_polygon()),
            Geometry::Triangle(t) => self.polygons.push(t.to_polygon()),
            Geometry::GeometryCollection(gc) => gc.iter().for_each(|g| self.add(g)),
        }
        self.lines.retain(|ls| ls.0.len() >= 2);
        self.polygons.retain(|p| p.exterior().0.len() >= 4);
    }

    /// Whether every part is a polygon, the case `spargeo` already answers.
    pub(super) fn only_polygons(&self) -> bool {
        self.points.is_empty() && self.lines.is_empty() && !self.polygons.is_empty()
    }

    fn area(&self) -> MultiPolygon {
        MultiPolygon::new(self.polygons.clone())
    }

    fn geometry(&self) -> Geometry {
        let mut all: Vec<Geometry> = Vec::new();
        all.extend(self.polygons.iter().cloned().map(Geometry::Polygon));
        all.extend(self.lines.iter().cloned().map(Geometry::LineString));
        all.extend(self.points.iter().copied().map(Geometry::Point));
        Geometry::GeometryCollection(GeometryCollection::new_from(all))
    }

    /// Drops the lower-dimensional parts the higher ones cover, and repeated points.
    fn tidy(mut self) -> Self {
        if !self.polygons.is_empty() && !self.lines.is_empty() {
            let area = self.area();
            self.lines = area.clip(&MultiLineString::new(self.lines), true).0;
            self.lines.retain(|ls| ls.0.len() >= 2 && length(ls) > 0.0);
        }
        let covering = Self {
            points: Vec::new(),
            lines: self.lines.clone(),
            polygons: self.polygons.clone(),
        }
        .geometry();
        let mut seen: Vec<Point> = Vec::new();
        self.points.retain(|p| {
            if covering.intersects(p) || seen.contains(p) {
                false
            } else {
                seen.push(*p);
                true
            }
        });
        self
    }

    /// The parts as one geometry: a single geometry of the one dimension present, or a
    /// collection when more than one is.
    fn into_geometry(self) -> Geometry {
        let dimensions = [
            !self.polygons.is_empty(),
            !self.lines.is_empty(),
            !self.points.is_empty(),
        ];
        match dimensions {
            [true, false, false] => one_or_many(self.polygons, Geometry::Polygon, |v| {
                Geometry::MultiPolygon(MultiPolygon::new(v))
            }),
            [false, true, false] => one_or_many(self.lines, Geometry::LineString, |v| {
                Geometry::MultiLineString(MultiLineString::new(v))
            }),
            [false, false, true] => one_or_many(self.points, Geometry::Point, |v| {
                Geometry::MultiPoint(MultiPoint::new(v))
            }),
            _ => {
                let mut members = Vec::new();
                if !self.polygons.is_empty() {
                    members.push(one_or_many(self.polygons, Geometry::Polygon, |v| {
                        Geometry::MultiPolygon(MultiPolygon::new(v))
                    }));
                }
                if !self.lines.is_empty() {
                    members.push(one_or_many(self.lines, Geometry::LineString, |v| {
                        Geometry::MultiLineString(MultiLineString::new(v))
                    }));
                }
                if !self.points.is_empty() {
                    members.push(one_or_many(self.points, Geometry::Point, |v| {
                        Geometry::MultiPoint(MultiPoint::new(v))
                    }));
                }
                Geometry::GeometryCollection(GeometryCollection::new_from(members))
            }
        }
    }
}

fn one_or_many<T>(
    mut items: Vec<T>,
    one: impl Fn(T) -> Geometry,
    many: impl Fn(Vec<T>) -> Geometry,
) -> Geometry {
    if items.len() == 1 {
        one(items.remove(0))
    } else {
        many(items)
    }
}

fn length(ls: &LineString) -> f64 {
    ls.lines().map(|l| l.dx().hypot(l.dy())).sum()
}

fn segments(lines: &[LineString]) -> Vec<Line> {
    lines
        .iter()
        .flat_map(LineString::lines)
        .filter(|l| l.start != l.end)
        .collect()
}

/// Whether two segments' bounding boxes meet: the cheap test before the exact one.
fn boxes_meet(a: &Line, b: &Line) -> bool {
    let (a, b) = (a.bounding_rect(), b.bounding_rect());
    a.min().x <= b.max().x
        && b.min().x <= a.max().x
        && a.min().y <= b.max().y
        && b.min().y <= a.max().y
}

/// Where two sets of lines meet: the points they cross at, and the stretches they share.
fn line_meetings(a: &[LineString], b: &[LineString]) -> (Vec<Point>, Vec<LineString>) {
    let (mut points, mut shared) = (Vec::new(), Vec::new());
    let b_segments = segments(b);
    for s in segments(a) {
        for t in b_segments.iter().filter(|t| boxes_meet(&s, t)) {
            match line_intersection(s, *t) {
                Some(LineIntersection::SinglePoint { intersection, .. }) => {
                    points.push(Point::from(intersection));
                }
                Some(LineIntersection::Collinear { intersection })
                    if intersection.start != intersection.end =>
                {
                    shared.push(LineString::new(vec![intersection.start, intersection.end]));
                }
                Some(LineIntersection::Collinear { intersection }) => {
                    points.push(Point::from(intersection.start));
                }
                None => {}
            }
        }
    }
    (points, shared)
}

/// `a` with every stretch it shares with `b` taken out, each line kept whole where it can be.
fn lines_minus_lines(a: &[LineString], b: &[LineString]) -> Vec<LineString> {
    let b_segments = segments(b);
    let mut out = Vec::new();
    for line in a {
        let mut current: Vec<Coord> = Vec::new();
        for s in line.lines().filter(|l| l.start != l.end) {
            // The stretches of `s` that `b` covers, as fractions of `s` from its start.
            let mut covered: Vec<(f64, f64)> = b_segments
                .iter()
                .filter(|t| boxes_meet(&s, t))
                .filter_map(|t| match line_intersection(s, *t) {
                    Some(LineIntersection::Collinear { intersection }) => {
                        let (u, v) = (
                            fraction(&s, intersection.start),
                            fraction(&s, intersection.end),
                        );
                        let (u, v) = if u <= v { (u, v) } else { (v, u) };
                        (v > u).then_some((u, v))
                    }
                    _ => None,
                })
                .collect();
            covered.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut kept: Vec<(f64, f64)> = Vec::new();
            let mut from = 0.0;
            for (u, v) in covered {
                if u > from {
                    kept.push((from, u));
                }
                from = from.max(v);
            }
            if from < 1.0 {
                kept.push((from, 1.0));
            }
            for (u, v) in kept {
                let (p, q) = (at(&s, u), at(&s, v));
                if current.last() == Some(&p) {
                    current.push(q);
                } else {
                    if current.len() >= 2 {
                        out.push(LineString::new(std::mem::take(&mut current)));
                    }
                    current = vec![p, q];
                }
            }
        }
        if current.len() >= 2 {
            out.push(LineString::new(current));
        }
    }
    out
}

/// How far along `s` the point `c` lies, as a fraction of its length; `c` is on `s`.
fn fraction(s: &Line, c: Coord) -> f64 {
    let (dx, dy) = (s.dx(), s.dy());
    let t = if dx.abs() >= dy.abs() {
        (c.x - s.start.x) / dx
    } else {
        (c.y - s.start.y) / dy
    };
    t.clamp(0.0, 1.0)
}

/// The point a fraction `t` of the way along `s`, its own endpoints exactly.
fn at(s: &Line, t: f64) -> Coord {
    if t <= 0.0 {
        s.start
    } else if t >= 1.0 {
        s.end
    } else {
        Coord {
            x: s.start.x + t * s.dx(),
            y: s.start.y + t * s.dy(),
        }
    }
}

fn polygon_union(a: &[Polygon], b: &[Polygon]) -> Vec<Polygon> {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Vec::new(),
        (false, true) => {
            MultiPolygon::new(a.to_vec())
                .union(&MultiPolygon::new(Vec::new()))
                .0
        }
        (true, false) => {
            MultiPolygon::new(b.to_vec())
                .union(&MultiPolygon::new(Vec::new()))
                .0
        }
        (false, false) => {
            MultiPolygon::new(a.to_vec())
                .union(&MultiPolygon::new(b.to_vec()))
                .0
        }
    }
}

/// `a ∪ b`.
pub(super) fn union(a: &Geometry, b: &Geometry) -> Geometry {
    union_parts(Parts::of(a), Parts::of(b)).into_geometry()
}

fn union_parts(a: Parts, b: Parts) -> Parts {
    let mut lines = a.lines.clone();
    lines.extend(lines_minus_lines(&b.lines, &a.lines));
    let mut points = a.points;
    points.extend(b.points);
    Parts {
        points,
        lines,
        polygons: polygon_union(&a.polygons, &b.polygons),
    }
    .tidy()
}

/// `a ∩ b`.
pub(super) fn intersection(a: &Geometry, b: &Geometry) -> Geometry {
    let (pa, pb) = (Parts::of(a), Parts::of(b));
    let polygons = if pa.polygons.is_empty() || pb.polygons.is_empty() {
        Vec::new()
    } else {
        pa.area().intersection(&pb.area()).0
    };
    let mut lines = Vec::new();
    if !pb.polygons.is_empty() {
        lines.extend(
            pb.area()
                .clip(&MultiLineString::new(pa.lines.clone()), false)
                .0,
        );
    }
    if !pa.polygons.is_empty() {
        lines.extend(
            pa.area()
                .clip(&MultiLineString::new(pb.lines.clone()), false)
                .0,
        );
    }
    let (mut points, shared) = line_meetings(&pa.lines, &pb.lines);
    lines.extend(shared);
    lines.retain(|ls| ls.0.len() >= 2 && length(ls) > 0.0);
    points.extend(pa.points.iter().copied().filter(|p| b.intersects(p)));
    points.extend(pb.points.iter().copied().filter(|p| a.intersects(p)));
    Parts {
        points,
        lines,
        polygons,
    }
    .tidy()
    .into_geometry()
}

/// `a − b`.
pub(super) fn difference(a: &Geometry, b: &Geometry) -> Geometry {
    difference_parts(&Parts::of(a), &Parts::of(b), b).into_geometry()
}

fn difference_parts(a: &Parts, b: &Parts, b_whole: &Geometry) -> Parts {
    let polygons = if b.polygons.is_empty() {
        a.polygons.clone()
    } else if a.polygons.is_empty() {
        Vec::new()
    } else {
        a.area().difference(&b.area()).0
    };
    let mut lines = if b.polygons.is_empty() {
        a.lines.clone()
    } else {
        b.area()
            .clip(&MultiLineString::new(a.lines.clone()), true)
            .0
    };
    lines = lines_minus_lines(&lines, &b.lines);
    lines.retain(|ls| ls.0.len() >= 2 && length(ls) > 0.0);
    let points = a
        .points
        .iter()
        .copied()
        .filter(|p| !b_whole.intersects(p))
        .collect();
    Parts {
        points,
        lines,
        polygons,
    }
    .tidy()
}

/// `(a − b) ∪ (b − a)`.
pub(super) fn sym_difference(a: &Geometry, b: &Geometry) -> Geometry {
    let (pa, pb) = (Parts::of(a), Parts::of(b));
    union_parts(difference_parts(&pa, &pb, b), difference_parts(&pb, &pa, a)).into_geometry()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wkt::{ToWkt, TryFromWkt};

    fn g(wkt: &str) -> Geometry {
        Geometry::try_from_wkt_str(wkt).expect("valid WKT")
    }

    fn w(geometry: &Geometry) -> String {
        geometry.wkt_string()
    }

    #[test]
    fn points_are_sets_of_coordinates() {
        assert_eq!(
            w(&union(&g("POINT(1 1)"), &g("POINT(2 2)"))),
            "MULTIPOINT((1 1),(2 2))"
        );
        assert_eq!(w(&union(&g("POINT(1 1)"), &g("POINT(1 1)"))), "POINT(1 1)");
        assert_eq!(
            w(&intersection(
                &g("MULTIPOINT((1 1),(2 2))"),
                &g("MULTIPOINT((2 2),(3 3))")
            )),
            "POINT(2 2)"
        );
        assert_eq!(
            w(&difference(&g("MULTIPOINT((1 1),(2 2))"), &g("POINT(2 2)"))),
            "POINT(1 1)"
        );
        assert_eq!(
            w(&sym_difference(
                &g("MULTIPOINT((1 1),(2 2))"),
                &g("MULTIPOINT((2 2),(3 3))")
            )),
            "MULTIPOINT((1 1),(3 3))"
        );
    }

    #[test]
    fn a_line_and_a_polygon_clip() {
        let square = g("POLYGON((0 0,0 2,2 2,2 0,0 0))");
        let line = g("LINESTRING(-1 1,3 1)");
        assert_eq!(w(&intersection(&line, &square)), "LINESTRING(0 1,2 1)");
        assert_eq!(
            w(&difference(&line, &square)),
            "MULTILINESTRING((-1 1,0 1),(2 1,3 1))"
        );
        // The union keeps the square whole and the line where it is outside.
        let joined = union(&square, &line);
        let Geometry::GeometryCollection(parts) = &joined else {
            panic!("a collection: {}", w(&joined));
        };
        assert_eq!(parts.0.len(), 2, "{}", w(&joined));
        // A polygon minus a line is the polygon: a line has no area.
        assert!(matches!(difference(&square, &line), Geometry::Polygon(_)));
    }

    #[test]
    fn lines_cross_at_points_and_share_stretches() {
        assert_eq!(
            w(&intersection(
                &g("LINESTRING(0 0,2 2)"),
                &g("LINESTRING(0 2,2 0)")
            )),
            "POINT(1 1)"
        );
        assert_eq!(
            w(&intersection(
                &g("LINESTRING(0 0,4 0)"),
                &g("LINESTRING(2 0,6 0)")
            )),
            "LINESTRING(2 0,4 0)"
        );
        assert_eq!(
            w(&difference(
                &g("LINESTRING(0 0,4 0)"),
                &g("LINESTRING(1 0,2 0)")
            )),
            "MULTILINESTRING((0 0,1 0),(2 0,4 0))"
        );
        // A union does not repeat the stretch the two share.
        assert_eq!(
            w(&union(&g("LINESTRING(0 0,4 0)"), &g("LINESTRING(2 0,6 0)"))),
            "MULTILINESTRING((0 0,4 0),(4 0,6 0))"
        );
    }

    #[test]
    fn a_point_on_a_line_is_not_repeated() {
        assert_eq!(
            w(&union(&g("LINESTRING(0 0,2 0)"), &g("POINT(1 0)"))),
            "LINESTRING(0 0,2 0)"
        );
        let mixed = union(&g("LINESTRING(0 0,2 0)"), &g("POINT(5 5)"));
        assert_eq!(
            w(&mixed),
            "GEOMETRYCOLLECTION(LINESTRING(0 0,2 0),POINT(5 5))"
        );
        assert_eq!(
            w(&intersection(
                &g("LINESTRING(0 0,2 0)"),
                &g("MULTIPOINT((1 0),(9 9))")
            )),
            "POINT(1 0)"
        );
    }

    #[test]
    fn nothing_in_common_is_an_empty_collection() {
        let empty = intersection(&g("POINT(1 1)"), &g("LINESTRING(5 5,6 6)"));
        assert_eq!(w(&empty), "GEOMETRYCOLLECTION EMPTY");
    }
}
