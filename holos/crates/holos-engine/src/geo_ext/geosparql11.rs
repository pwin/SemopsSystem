//! GeoSPARQL 1.1 functions that `spargeo` does not have.
//!
//! GeoSPARQL 1.1 (OGC 22-047r1) defines 74 `geof:` functions, and `spargeo` supplies 43.
//! These are the eighteen of the rest that need nothing this engine lacks:
//!
//! - **`geof:transform`**, the standard's name for `holos:transform`, which this engine had
//!   before GeoSPARQL 1.1 gave the operation a name of its own (§10.9).
//! - **The five metric functions**, `metricArea`, `metricLength`, `metricPerimeter`,
//!   `metricDistance` and `metricBuffer`: the unit-taking functions with the unit fixed at
//!   metres, or square metres for an area (§10.9).
//! - **`asWKT`** (§10.8.1.3), the WKT form of a geometry: a WKT literal unchanged, and
//!   GeoJSON written as CRS84 WKT.
//! - **`geometryType`, `numGeometries` and `geometryN`**, which describe a geometry's shape
//!   and take a collection apart.
//! - **`is3D` and `isMeasured`**, whether positions carry Z and M.
//! - **`minX` to `maxZ`**, the extent along each axis.
//!
//! The extents and `geometryType` read the literal as it is written, in its own reference
//! system, as `geof:getSRID` does: a geometry on the British National Grid has its extent
//! in metres of easting and northing, not in the degrees this module works in. An EPSG:4326
//! literal is latitude first, so its X is latitude. `geometryN`, like every function here
//! that returns a geometry, answers in its input's reference system (`super::in_first_system`).
//!
//! `boundingCircle` and `concaveHull` are in `hulls`, the six aggregates in `aggregates`,
//! and `asGML` and `asKML` in `xml`. `asDGGS` is refused with "not supported": it needs a
//! discrete global grid system, and this engine implements none.

use super::units::{self, Dimension};
use super::{
    conformance, crs_aware, extract_geometry, geof_buffer, geof_distance, holos_transform, own_wkt,
    pick_output_kind, spargeo_function, to_literal, Kind, GEO_JSON_LITERAL, OGC_UOM_PREFIX,
    WKT_LITERAL,
};
use geo::Geometry;
use geojson::GeoJson;
use oxrdf::vocab::xsd;
use oxrdf::{Literal, NamedNode, NamedNodeRef, Term};
use std::str::FromStr;

macro_rules! geof {
    ($name:ident, $local:literal) => {
        #[doc = concat!("`geof:", $local, "`.")]
        pub(super) const $name: NamedNodeRef<'_> = NamedNodeRef::new_unchecked(concat!(
            "http://www.opengis.net/def/function/geosparql/",
            $local
        ));
    };
}

geof!(TRANSFORM, "transform");
geof!(LENGTH, "length");
geof!(AREA, "area");
geof!(PERIMETER, "perimeter");
geof!(METRIC_AREA, "metricArea");
geof!(METRIC_LENGTH, "metricLength");
geof!(METRIC_PERIMETER, "metricPerimeter");
geof!(METRIC_DISTANCE, "metricDistance");
geof!(METRIC_BUFFER, "metricBuffer");
geof!(AS_WKT, "asWKT");
geof!(GEOMETRY_TYPE, "geometryType");
geof!(NUM_GEOMETRIES, "numGeometries");
geof!(GEOMETRY_N, "geometryN");
geof!(IS_3D, "is3D");
geof!(IS_MEASURED, "isMeasured");
geof!(MIN_X, "minX");
geof!(MAX_X, "maxX");
geof!(MIN_Y, "minY");
geof!(MAX_Y, "maxY");
geof!(MIN_Z, "minZ");
geof!(MAX_Z, "maxZ");

/// The Simple Features vocabulary `geometryType` answers in.
const SF: &str = "http://www.opengis.net/ont/sf#";

// ---------------------------------------------------------------------------------
// transform and the metric functions
// ---------------------------------------------------------------------------------

/// `geof:transform(geom, srsIRI)`: `holos:transform` under the standard's name.
pub(super) fn geof_transform(args: &[Term]) -> Option<Term> {
    holos_transform(args)
}

fn unit(local: &str) -> Term {
    NamedNode::new_unchecked(format!("{OGC_UOM_PREFIX}{local}")).into()
}

/// One geometry argument, then a unit.
fn with_unit(args: &[Term], local: &str) -> Option<Vec<Term>> {
    let [geometry] = args else {
        return None;
    };
    Some(vec![geometry.clone(), unit(local)])
}

/// A `spargeo` function that takes a unit, given one, and taught the other reference
/// systems as its registration is.
fn spargeo_in(local: &str, args: &[Term]) -> Option<Term> {
    crs_aware(spargeo_function(local)?)(args)
}

/// `spargeo`'s measurement in its own unit, the metre or the square metre, given in any unit of
/// the same kind that [`units::UNITS`] lists. `spargeo` reads OGC's spellings alone, so a unit
/// from QUDT, which GeoSPARQL 1.1 recommends, or EPSG left the result unbound.
fn measured(local: &str, base: &str, dimension: Dimension, args: &[Term]) -> Option<Term> {
    let [geometry, unit_term] = args else {
        return None;
    };
    let factor = units::factor(unit_term, dimension)?;
    let Term::Literal(in_base) = spargeo_in(local, &[geometry.clone(), unit(base)])? else {
        return None;
    };
    let value: f64 = in_base.value().parse().ok()?;
    Some(Literal::from(value / factor).into())
}

/// `geof:length(geom, unit)`, in any length unit of [`units::UNITS`].
pub(super) fn geof_length(args: &[Term]) -> Option<Term> {
    measured("length", "metre", Dimension::Length, args)
}

/// `geof:area(geom, unit)`, in any area unit of [`units::UNITS`].
pub(super) fn geof_area(args: &[Term]) -> Option<Term> {
    measured("area", "square_metre", Dimension::Area, args)
}

/// `geof:perimeter(geom, unit)`, in any length unit of [`units::UNITS`].
pub(super) fn geof_perimeter(args: &[Term]) -> Option<Term> {
    measured("perimeter", "metre", Dimension::Length, args)
}

/// `geof:metricArea(geom)`: the area in square metres.
pub(super) fn geof_metric_area(args: &[Term]) -> Option<Term> {
    spargeo_in("area", &with_unit(args, "square_metre")?)
}

/// `geof:metricLength(geom)`: the length in metres.
pub(super) fn geof_metric_length(args: &[Term]) -> Option<Term> {
    spargeo_in("length", &with_unit(args, "metre")?)
}

/// `geof:metricPerimeter(geom)`: the perimeter in metres.
pub(super) fn geof_metric_perimeter(args: &[Term]) -> Option<Term> {
    spargeo_in("perimeter", &with_unit(args, "metre")?)
}

/// `geof:metricDistance(geom1, geom2)`: the shortest distance in metres.
pub(super) fn geof_metric_distance(args: &[Term]) -> Option<Term> {
    let [a, b] = args else {
        return None;
    };
    geof_distance(&[a.clone(), b.clone(), unit("metre")])
}

/// `geof:metricBuffer(geom, radius)`: a buffer with its radius in metres.
pub(super) fn geof_metric_buffer(args: &[Term]) -> Option<Term> {
    let [geometry, radius] = args else {
        return None;
    };
    geof_buffer(&[geometry.clone(), radius.clone(), unit("metre")])
}

// ---------------------------------------------------------------------------------
// asWKT, geometryType, numGeometries, geometryN
// ---------------------------------------------------------------------------------

/// `geof:asWKT(geom)`: a WKT literal as it is, once it is known to be one this engine can
/// read, and a GeoJSON one written as WKT, which for GeoJSON is always CRS84.
pub(super) fn geof_as_wkt(args: &[Term]) -> Option<Term> {
    let [term] = args else {
        return None;
    };
    let geometry = extract_geometry(term)?;
    match term {
        Term::Literal(literal) if literal.datatype() == WKT_LITERAL => Some(term.clone()),
        _ => Some(to_literal(&geometry, Kind::Wkt).into()),
    }
}

/// A geometry literal as written: WKT keeping its Z and M and its own reference system, or
/// GeoJSON. Refused, like everywhere else here, when this engine cannot read it as a
/// geometry at all.
enum Written {
    Wkt(wkt::Wkt<f64>),
    GeoJson(geojson::Value),
}

fn written(term: &Term) -> Option<Written> {
    extract_geometry(term)?;
    let Term::Literal(literal) = term else {
        return None;
    };
    let value = literal.value().trim();
    if let Some((_, text)) = own_wkt(term) {
        Some(Written::Wkt(wkt::Wkt::from_str(&text).ok()?))
    } else if literal.datatype() == GEO_JSON_LITERAL {
        let value = match GeoJson::from_str(value).ok()? {
            GeoJson::Geometry(geometry) => geometry.value,
            GeoJson::Feature(feature) => feature.geometry?.value,
            // As the conversion every other function uses reads one: the features'
            // geometries, collected.
            GeoJson::FeatureCollection(collection) => geojson::Value::GeometryCollection(
                collection
                    .features
                    .into_iter()
                    .filter_map(|feature| feature.geometry)
                    .collect(),
            ),
        };
        Some(Written::GeoJson(value))
    } else {
        None
    }
}

/// `geof:geometryType(geom)`: the Simple Features class of a geometry, as an `xsd:anyURI`
/// literal, the type `geof:getSRID` also answers in. Read as written, so `POINT EMPTY` is
/// a point.
pub(super) fn geof_geometry_type(args: &[Term]) -> Option<Term> {
    let [term] = args else {
        return None;
    };
    let class = match written(term)? {
        Written::Wkt(geometry) => match geometry {
            wkt::Wkt::Point(_) => "Point",
            wkt::Wkt::LineString(_) => "LineString",
            wkt::Wkt::Polygon(_) => "Polygon",
            wkt::Wkt::MultiPoint(_) => "MultiPoint",
            wkt::Wkt::MultiLineString(_) => "MultiLineString",
            wkt::Wkt::MultiPolygon(_) => "MultiPolygon",
            wkt::Wkt::GeometryCollection(_) => "GeometryCollection",
        },
        Written::GeoJson(value) => match value {
            geojson::Value::Point(_) => "Point",
            geojson::Value::LineString(_) => "LineString",
            geojson::Value::Polygon(_) => "Polygon",
            geojson::Value::MultiPoint(_) => "MultiPoint",
            geojson::Value::MultiLineString(_) => "MultiLineString",
            geojson::Value::MultiPolygon(_) => "MultiPolygon",
            geojson::Value::GeometryCollection(_) => "GeometryCollection",
        },
    };
    Some(Literal::new_typed_literal(format!("{SF}{class}"), xsd::ANY_URI).into())
}

/// `geof:numGeometries(geom)`: how many geometries a collection holds, and 1 for a geometry
/// that is not a collection, as Simple Features counts it.
pub(super) fn geof_num_geometries(args: &[Term]) -> Option<Term> {
    let [term] = args else {
        return None;
    };
    let count = match written(term)? {
        Written::Wkt(geometry) => match geometry {
            wkt::Wkt::MultiPoint(m) => m.points().len(),
            wkt::Wkt::MultiLineString(m) => m.line_strings().len(),
            wkt::Wkt::MultiPolygon(m) => m.polygons().len(),
            wkt::Wkt::GeometryCollection(c) => c.geometries().len(),
            wkt::Wkt::Point(_) | wkt::Wkt::LineString(_) | wkt::Wkt::Polygon(_) => 1,
        },
        Written::GeoJson(value) => match value {
            geojson::Value::MultiPoint(m) => m.len(),
            geojson::Value::MultiLineString(m) => m.len(),
            geojson::Value::MultiPolygon(m) => m.len(),
            geojson::Value::GeometryCollection(c) => c.len(),
            geojson::Value::Point(_)
            | geojson::Value::LineString(_)
            | geojson::Value::Polygon(_) => 1,
        },
    };
    Some(Literal::from(i64::try_from(count).ok()?).into())
}

/// `geof:geometryN(geom, n)`: the `n`th geometry of a collection, counting from 1 as Simple
/// Features does. A geometry that is not a collection is its own first and only member.
/// Answered in CRS84, like every geometry this module returns.
pub(super) fn geof_geometry_n(args: &[Term]) -> Option<Term> {
    let [term, Term::Literal(index)] = args else {
        return None;
    };
    let index: usize = index.value().parse().ok()?;
    let position = index.checked_sub(1)?;
    let member: Geometry = match extract_geometry(term)? {
        Geometry::MultiPoint(m) => m.0.into_iter().nth(position)?.into(),
        Geometry::MultiLineString(m) => m.0.into_iter().nth(position)?.into(),
        Geometry::MultiPolygon(m) => m.0.into_iter().nth(position)?.into(),
        Geometry::GeometryCollection(c) => c.0.into_iter().nth(position)?,
        single => (position == 0).then_some(single)?,
    };
    Some(to_literal(&member, pick_output_kind(args)).into())
}

// ---------------------------------------------------------------------------------
// is3D, isMeasured, and the extents
// ---------------------------------------------------------------------------------

/// `geof:is3D(geom)`: whether positions carry Z.
pub(super) fn geof_is_3d(args: &[Term]) -> Option<Term> {
    let (_, spatial) = conformance::dimensions(args)?;
    Some(Literal::from(spatial == 3).into())
}

/// `geof:isMeasured(geom)`: whether positions carry M, which is the difference between the
/// two dimensions.
pub(super) fn geof_is_measured(args: &[Term]) -> Option<Term> {
    let (coordinate, spatial) = conformance::dimensions(args)?;
    Some(Literal::from(coordinate > spatial).into())
}

/// One position, as written.
struct Position {
    x: f64,
    y: f64,
    z: Option<f64>,
}

/// Every position in a geometry literal, as written.
fn positions(term: &Term) -> Option<Vec<Position>> {
    let mut out = Vec::new();
    match written(term)? {
        Written::Wkt(geometry) => wkt_positions(&geometry, &mut out),
        Written::GeoJson(value) => geojson_positions(&value, &mut out),
    }
    Some(out)
}

fn coords<'a>(
    coords: impl IntoIterator<Item = &'a wkt::types::Coord<f64>>,
    out: &mut Vec<Position>,
) {
    out.extend(coords.into_iter().map(|c| Position {
        x: c.x,
        y: c.y,
        z: c.z,
    }));
}

fn wkt_positions(geometry: &wkt::Wkt<f64>, out: &mut Vec<Position>) {
    match geometry {
        wkt::Wkt::Point(point) => coords(point.coord(), out),
        wkt::Wkt::LineString(line) => coords(line.coords(), out),
        wkt::Wkt::Polygon(polygon) => {
            for ring in polygon.rings() {
                coords(ring.coords(), out);
            }
        }
        wkt::Wkt::MultiPoint(points) => {
            for point in points.points() {
                coords(point.coord(), out);
            }
        }
        wkt::Wkt::MultiLineString(lines) => {
            for line in lines.line_strings() {
                coords(line.coords(), out);
            }
        }
        wkt::Wkt::MultiPolygon(polygons) => {
            for ring in polygons
                .polygons()
                .iter()
                .flat_map(wkt::types::Polygon::rings)
            {
                coords(ring.coords(), out);
            }
        }
        wkt::Wkt::GeometryCollection(collection) => {
            for member in collection.geometries() {
                wkt_positions(member, out);
            }
        }
    }
}

fn geojson_positions(value: &geojson::Value, out: &mut Vec<Position>) {
    use geojson::Value;
    let push = |position: &Vec<f64>, out: &mut Vec<Position>| {
        if let [x, y, rest @ ..] = position.as_slice() {
            out.push(Position {
                x: *x,
                y: *y,
                z: rest.first().copied(),
            });
        }
    };
    match value {
        Value::Point(position) => push(position, out),
        Value::MultiPoint(positions) | Value::LineString(positions) => {
            for position in positions {
                push(position, out);
            }
        }
        Value::MultiLineString(lines) | Value::Polygon(lines) => {
            for position in lines.iter().flatten() {
                push(position, out);
            }
        }
        Value::MultiPolygon(polygons) => {
            for position in polygons.iter().flatten().flatten() {
                push(position, out);
            }
        }
        Value::GeometryCollection(members) => {
            for member in members {
                geojson_positions(&member.value, out);
            }
        }
    }
}

/// The least or greatest value of one axis over a geometry's positions; unbound for an
/// empty geometry, and for Z when no position carries one.
fn extent(
    args: &[Term],
    axis: fn(&Position) -> Option<f64>,
    pick: fn(f64, f64) -> f64,
) -> Option<Term> {
    let [term] = args else {
        return None;
    };
    let value = positions(term)?.iter().filter_map(axis).reduce(pick)?;
    Some(Literal::from(value).into())
}

/// `geof:minX(geom)`.
pub(super) fn geof_min_x(args: &[Term]) -> Option<Term> {
    extent(args, |p| Some(p.x), f64::min)
}

/// `geof:maxX(geom)`.
pub(super) fn geof_max_x(args: &[Term]) -> Option<Term> {
    extent(args, |p| Some(p.x), f64::max)
}

/// `geof:minY(geom)`.
pub(super) fn geof_min_y(args: &[Term]) -> Option<Term> {
    extent(args, |p| Some(p.y), f64::min)
}

/// `geof:maxY(geom)`.
pub(super) fn geof_max_y(args: &[Term]) -> Option<Term> {
    extent(args, |p| Some(p.y), f64::max)
}

/// `geof:minZ(geom)`.
pub(super) fn geof_min_z(args: &[Term]) -> Option<Term> {
    extent(args, |p| p.z, f64::min)
}

/// `geof:maxZ(geom)`.
pub(super) fn geof_max_z(args: &[Term]) -> Option<Term> {
    extent(args, |p| p.z, f64::max)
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
    fn number(term: Option<Term>) -> f64 {
        match term {
            Some(Term::Literal(literal)) => literal.value().parse().expect("a number"),
            other => panic!("expected a number, got {other:?}"),
        }
    }
    fn text(term: Option<Term>) -> String {
        match term {
            Some(Term::Literal(literal)) => literal.value().to_owned(),
            other => panic!("expected a literal, got {other:?}"),
        }
    }
    fn integer(value: i64) -> Term {
        Literal::from(value).into()
    }

    const SQUARE: &str = "POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))";
    const LONDON: &str = "POINT(-0.1276 51.5072)";
    const GRID: &str = "<http://www.opengis.net/def/crs/EPSG/0/27700>";

    #[test]
    fn transform_is_holos_transform_under_the_standards_name() {
        let target: Term =
            NamedNode::new_unchecked("http://www.opengis.net/def/crs/EPSG/0/27700").into();
        let args = [wkt(LONDON), target];
        assert_eq!(geof_transform(&args), holos_transform(&args));
        assert!(text(geof_transform(&args)).starts_with(GRID));
    }

    #[test]
    fn the_metric_functions_fix_the_unit_at_metres() {
        let metre = unit("metre");
        let square_metre = unit("square_metre");
        let line = wkt("LINESTRING(-1 0.5, 2 0.5)");
        assert_eq!(
            geof_metric_area(&[wkt(SQUARE)]),
            spargeo_in("area", &[wkt(SQUARE), square_metre])
        );
        assert_eq!(
            geof_metric_length(std::slice::from_ref(&line)),
            spargeo_in("length", &[line, metre.clone()])
        );
        assert_eq!(
            geof_metric_perimeter(&[wkt(SQUARE)]),
            spargeo_in("perimeter", &[wkt(SQUARE), metre.clone()])
        );
        let (a, b) = (wkt("POINT(0 0)"), wkt("POINT(1 0)"));
        assert_eq!(
            geof_metric_distance(&[a.clone(), b.clone()]),
            geof_distance(&[a.clone(), b, metre.clone()])
        );
        let radius: Term = Literal::from(1000.0).into();
        assert_eq!(
            geof_metric_buffer(&[a.clone(), radius.clone()]),
            geof_buffer(&[a, radius, metre])
        );
        // About 111 km for a degree of longitude at the equator.
        let metres = number(geof_metric_distance(&[
            wkt("POINT(0 0)"),
            wkt("POINT(1 0)"),
        ]));
        assert!((metres - 111_195.0).abs() < 500.0, "{metres}");
        // And the other reference systems work, as they do for the functions underneath.
        let grid = wkt(&format!("{GRID} POINT(530000 180000)"));
        assert!(number(geof_metric_distance(&[grid, wkt(LONDON)])) < 500.0);
    }

    #[test]
    fn as_wkt_keeps_a_wkt_literal_and_writes_geojson_as_crs84() {
        let grid = wkt(&format!("{GRID} POINT(530000 180000)"));
        assert_eq!(geof_as_wkt(std::slice::from_ref(&grid)), Some(grid));
        let point = text(geof_as_wkt(&[geojson(
            r#"{"type":"Point","coordinates":[1,2]}"#,
        )]));
        assert!(
            point.ends_with("POINT(1 2)") && point.contains("CRS84"),
            "{point}"
        );
        assert_eq!(geof_as_wkt(&[wkt("POINT(oops)")]), None);
    }

    #[test]
    fn geometry_type_is_the_simple_features_class_as_written() {
        let class = |term: Term| text(geof_geometry_type(&[term])).replace(SF, "");
        assert_eq!(class(wkt("POINT(1 2)")), "Point");
        assert_eq!(class(wkt("POINT EMPTY")), "Point");
        assert_eq!(class(wkt(SQUARE)), "Polygon");
        assert_eq!(
            class(wkt("MULTILINESTRING((0 0, 1 1), (2 2, 3 3))")),
            "MultiLineString"
        );
        assert_eq!(
            class(wkt("GEOMETRYCOLLECTION(POINT(0 0))")),
            "GeometryCollection"
        );
        assert_eq!(
            class(geojson(
                r#"{"type":"LineString","coordinates":[[0,0],[1,1]]}"#
            )),
            "LineString"
        );
        let Some(Term::Literal(literal)) = geof_geometry_type(&[wkt("POINT(1 2)")]) else {
            panic!("a literal");
        };
        assert_eq!(literal.datatype(), xsd::ANY_URI);
    }

    #[test]
    fn a_collection_counts_and_gives_up_its_members_from_one() {
        let points = wkt("MULTIPOINT((0 0), (1 1), (2 2))");
        assert_eq!(
            text(geof_num_geometries(std::slice::from_ref(&points))),
            "3"
        );
        assert_eq!(text(geof_num_geometries(&[wkt(SQUARE)])), "1");
        assert_eq!(
            text(geof_num_geometries(&[wkt("GEOMETRYCOLLECTION EMPTY")])),
            "0"
        );
        assert!(text(geof_geometry_n(&[points.clone(), integer(2)])).ends_with("POINT(1 1)"));
        assert_eq!(
            geof_geometry_n(&[points.clone(), integer(0)]),
            None,
            "counted from 1"
        );
        assert_eq!(geof_geometry_n(&[points, integer(4)]), None);
        assert!(text(geof_geometry_n(&[wkt(SQUARE), integer(1)])).contains("POLYGON"));
        assert_eq!(geof_geometry_n(&[wkt(SQUARE), integer(2)]), None);
    }

    #[test]
    fn is_3d_and_is_measured_read_z_and_m() {
        let truth = |f: fn(&[Term]) -> Option<Term>, t: &str| text(f(&[wkt(t)])) == "true";
        assert!(!truth(geof_is_3d, "POINT(1 2)"));
        assert!(truth(geof_is_3d, "POINT Z(1 2 3)"));
        assert!(!truth(geof_is_3d, "POINT M(1 2 7)"));
        assert!(truth(geof_is_measured, "POINT M(1 2 7)"));
        assert!(truth(geof_is_measured, "POINT ZM(1 2 3 7)"));
        assert!(!truth(geof_is_measured, "POINT Z(1 2 3)"));
    }

    #[test]
    fn the_extents_are_in_the_literals_own_system() {
        let line = wkt("LINESTRING Z(3 -1 10, -2 4 30, 1 1 20)");
        let along = |f: fn(&[Term]) -> Option<Term>| number(f(std::slice::from_ref(&line)));
        assert_eq!(
            [
                along(geof_min_x),
                along(geof_max_x),
                along(geof_min_y),
                along(geof_max_y)
            ],
            [-2.0, 3.0, -1.0, 4.0]
        );
        assert_eq!([along(geof_min_z), along(geof_max_z)], [10.0, 30.0]);
        // Eastings and northings, exactly as written, not degrees.
        let grid = wkt(&format!(
            "{GRID} POLYGON((530000 180000, 531000 180000, 531000 181000, 530000 180000))"
        ));
        assert_eq!(number(geof_max_x(std::slice::from_ref(&grid))), 531_000.0);
        assert_eq!(number(geof_min_y(&[grid])), 180_000.0);
        // GeoJSON's third value is its altitude.
        let high = geojson(r#"{"type":"Point","coordinates":[1,2,300]}"#);
        assert_eq!(number(geof_max_z(&[high])), 300.0);
    }

    #[test]
    fn an_extent_that_does_not_exist_is_unbound() {
        assert_eq!(geof_min_z(&[wkt(SQUARE)]), None, "no position carries Z");
        assert_eq!(geof_min_x(&[wkt("POINT EMPTY")]), None);
        let unknown = wkt("<http://www.opengis.net/def/crs/EPSG/0/2154> POINT(650000 6860000)");
        assert_eq!(
            geof_min_x(&[unknown]),
            None,
            "a system this engine cannot read"
        );
    }

    #[test]
    fn the_macro_writes_geosparqls_iris() {
        assert_eq!(
            TRANSFORM.as_str(),
            "http://www.opengis.net/def/function/geosparql/transform"
        );
        assert_eq!(
            MAX_Z.as_str(),
            "http://www.opengis.net/def/function/geosparql/maxZ"
        );
    }
}
