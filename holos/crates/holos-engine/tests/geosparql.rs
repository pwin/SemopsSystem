//! GeoSPARQL runs through the ordinary query path.
//!
//! The functions come from `spargeo`; what is tested here is that they are registered on
//! the evaluator HOLOS actually uses, that geometry literals survive the term encoding,
//! and that a spatial predicate composes with the rest of SPARQL — including the access
//! policy, since a geometry is data like any other and §14 does not get to make an
//! exception for it.

use holos_engine::Engine;
use holos_security::{Modes, Policy, Principal, PrincipalMatch, Rule, Scope, Session};
use oxrdf::{NamedNode, Term};
use oxrdfio::RdfFormat;
use spareval::QueryResults;

const GEO: &str = r#"
@prefix ex:   <http://example.com/> .
@prefix geo:  <http://www.opengis.net/ont/geosparql#> .

ex:london  a ex:City ; ex:name "London"  ;
    geo:asWKT "POINT(-0.1276 51.5072)"^^geo:wktLiteral .
ex:paris   a ex:City ; ex:name "Paris"   ;
    geo:asWKT "POINT(2.3522 48.8566)"^^geo:wktLiteral .
ex:sydney  a ex:City ; ex:name "Sydney"  ;
    geo:asWKT "POINT(151.2093 -33.8688)"^^geo:wktLiteral .

ex:westernEurope a ex:Region ;
    geo:asWKT "POLYGON((-10 40, 20 40, 20 60, -10 60, -10 40))"^^geo:wktLiteral .
"#;

const PREFIXES: &str = r"
PREFIX ex:   <http://example.com/>
PREFIX geo:  <http://www.opengis.net/ont/geosparql#>
PREFIX geof: <http://www.opengis.net/def/function/geosparql/>
";

fn engine() -> Engine {
    let mut e = Engine::new();
    e.bulk_load(GEO.as_bytes(), RdfFormat::Turtle, None)
        .expect("load");
    e
}

fn rows(query: &str) -> Vec<String> {
    let e = engine();
    let session = Session::unrestricted(e.store()).expect("session");
    let view = e.view(&session);
    // Bound before the match: a match scrutinee temporary outlives the arm, and `view`
    // would be dropped first.
    let results = Engine::query(&view, query, None).expect("query");
    match results {
        QueryResults::Solutions(iter) => {
            let mut out: Vec<String> = iter
                .map(|s| {
                    s.expect("solution")
                        .iter()
                        .map(|(v, t)| format!("{}={t}", v.as_str()))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect();
            out.sort();
            out
        }
        _ => panic!("expected a solutions result"),
    }
}

#[test]
fn a_topological_relation_filters_by_geometry() {
    // The canonical GeoSPARQL query: which points fall inside a polygon.
    let out = rows(&format!(
        "{PREFIXES}
         SELECT ?name WHERE {{
           ?city a ex:City ; ex:name ?name ; geo:asWKT ?point .
           ex:westernEurope geo:asWKT ?region .
           FILTER(geof:sfWithin(?point, ?region))
         }}"
    ));
    assert_eq!(
        out,
        vec![r#"name="London""#, r#"name="Paris""#],
        "Sydney is not in western Europe: {out:?}"
    );
}

#[test]
fn distance_works_for_geometries_that_are_not_points() {
    // `spargeo`'s `geof:distance` reads both operands as points and returns unbound for
    // anything else. Against the OGC example dataset that was every Polygon and every
    // LineString: a perfectly ordinary `geof:distance(?point, ?polygon, uom:metre)` produced
    // no binding at all rather than a distance, which is the quietest kind of wrong.
    let mut engine = Engine::new();
    engine
        .bulk_load(
            br#"@prefix ex:  <http://example.com/> .
@prefix geo: <http://www.opengis.net/ont/geosparql#> .
ex:point   geo:asWKT "POINT(0 0)"^^geo:wktLiteral .
ex:far     geo:asWKT "POINT(1 0)"^^geo:wktLiteral .
ex:square  geo:asWKT "POLYGON((1 -1, 2 -1, 2 1, 1 1, 1 -1))"^^geo:wktLiteral .
ex:through geo:asWKT "POLYGON((-1 -1, 1 -1, 1 1, -1 1, -1 -1))"^^geo:wktLiteral .
ex:line    geo:asWKT "LINESTRING(1 -5, 1 5)"^^geo:wktLiteral .
"#
            .as_ref(),
            RdfFormat::Turtle,
            None,
        )
        .expect("load");
    let session = Session::unrestricted(engine.store()).expect("session");
    let view = engine.view(&session);

    let distance = |a: &str, b: &str| -> Option<f64> {
        let sparql = format!(
            "PREFIX ex: <http://example.com/> \
             PREFIX geo: <http://www.opengis.net/ont/geosparql#> \
             PREFIX geof: <http://www.opengis.net/def/function/geosparql/> \
             PREFIX uom: <http://www.opengis.net/def/uom/OGC/1.0/> \
             SELECT ?d WHERE {{ ex:{a} geo:asWKT ?x . ex:{b} geo:asWKT ?y . \
             BIND(geof:distance(?x, ?y, uom:metre) AS ?d) }}"
        );
        let (results, _) = Engine::query(&view, &sparql, None)
            .map(|r| (r, ()))
            .expect("query");
        match results {
            QueryResults::Solutions(iter) => iter
                .map(|s| s.expect("solution").get("d").cloned())
                .next()
                .flatten()
                .and_then(|t| match t {
                    Term::Literal(l) => l.value().parse::<f64>().ok(),
                    _ => None,
                }),
            _ => panic!("expected solutions"),
        }
    };

    // Point to polygon: the shortest distance is to the polygon's near edge at x = 1, which
    // is the same great-circle distance as the point (1 0) itself.
    let to_square = distance("point", "square").expect("a distance to a polygon");
    let to_far = distance("point", "far").expect("a distance to a point");
    assert!(
        (to_square - to_far).abs() < 1.0,
        "the nearest point of the square lies on x = 1, so this should match the distance to \
         POINT(1 0): {to_square} against {to_far}"
    );

    // Point to line: same edge, same answer.
    let to_line = distance("point", "line").expect("a distance to a linestring");
    assert!(
        (to_line - to_far).abs() < 1.0,
        "the line crosses x = 1: {to_line} against {to_far}"
    );

    // A point inside a polygon is zero away from it, not unbound.
    assert_eq!(
        distance("point", "through"),
        Some(0.0),
        "a point inside a polygon is not at an undefined distance from it"
    );

    // Polygon to polygon, neither of them a point anywhere in the call.
    assert!(
        distance("through", "square").is_some(),
        "two polygons must have a distance"
    );

    // And the case that already worked must return exactly what it returned before, which is
    // why the replacement reuses the same Haversine rather than its own arithmetic.
    assert!(
        (to_far - 111_195.079_734_0).abs() < 0.01,
        "point-to-point changed: {to_far}"
    );
}

#[test]
fn distance_is_computed_and_orderable() {
    let out = rows(&format!(
        "{PREFIXES}
         PREFIX uom: <http://www.opengis.net/def/uom/OGC/1.0/>
         SELECT ?name WHERE {{
           ?city a ex:City ; ex:name ?name ; geo:asWKT ?point .
           ex:london geo:asWKT ?london .
           BIND(geof:distance(?point, ?london, uom:metre) AS ?d)
         }}
         ORDER BY ?d"
    ));
    assert_eq!(out.len(), 3);
    assert!(
        out.iter().any(|r| r.contains("London")),
        "every city should still be returned: {out:?}"
    );
}

#[test]
fn geometry_constructors_work() {
    // A non-topological function that builds a new geometry rather than testing one.
    let out = rows(&format!(
        "{PREFIXES}
         SELECT ?env WHERE {{
           ex:westernEurope geo:asWKT ?region .
           BIND(geof:envelope(?region) AS ?env)
         }}"
    ));
    assert_eq!(out.len(), 1);
    assert!(out[0].contains("POLYGON"), "{out:?}");
}

#[test]
fn a_geometry_literal_survives_the_term_encoding() {
    // WKT literals are typed literals like any other, so they take the dictionary path
    // rather than an inline tag. Round-tripping matters because a mangled lexical form
    // would silently change what a spatial predicate computes.
    let out = rows(&format!(
        "{PREFIXES} SELECT ?wkt WHERE {{ ex:london geo:asWKT ?wkt }}"
    ));
    assert_eq!(out.len(), 1);
    assert!(out[0].contains("POINT(-0.1276 51.5072)"), "{out:?}");
}

#[test]
fn access_policy_still_applies_to_geometry() {
    // A geometry is data. Hiding geo:asWKT must hide it from a spatial filter too —
    // otherwise the §14 property ("the answer over the visible sub-dataset") would have a
    // geospatial hole in it.
    let e = engine();
    let policy = Policy::permit_all().with_rule(Rule::deny(
        Modes::READ,
        Scope::Predicate(NamedNode::new_unchecked(
            "http://www.opengis.net/ont/geosparql#asWKT",
        )),
        PrincipalMatch::Everyone,
    ));
    let session = Session::open(e.store(), Principal::anonymous(), policy).expect("session");
    let view = e.view(&session);
    let results = Engine::query(
        &view,
        &format!(
            "{PREFIXES}
             SELECT ?name WHERE {{
               ?city a ex:City ; ex:name ?name ; geo:asWKT ?point .
               ex:westernEurope geo:asWKT ?region .
               FILTER(geof:sfWithin(?point, ?region))
             }}"
        ),
        None,
    )
    .expect("query");
    match results {
        QueryResults::Solutions(iter) => assert_eq!(
            iter.count(),
            0,
            "the geometry predicate is denied, so the spatial join must find nothing"
        ),
        _ => panic!("expected a solutions result"),
    }
}

// ---------------------------------------------------------------------------------
// coordinate snapping after a set operation
// ---------------------------------------------------------------------------------
//
// `geo`'s boolean operations go through `i_overlay`, which works on an integer grid and
// converts back on the way out. Coordinates that are not exactly representable come back
// shifted by about 1e-10: `-83.2` becomes `-83.20000000009313`.
//
// That is 0.01 mm and harmless for measuring. It is not harmless for the exact topological
// predicates, which turn on whether two boundaries coincide — so `sfTouches` silently
// stopped composing with any computed geometry. `geo_ext` wraps the four set operations to
// snap their output back onto the coordinates that went in.

const WKT: &str = r#"^^<http://www.opengis.net/ont/geosparql#wktLiteral>"#;

/// The single value of a one-row, one-column query.
fn value(expression: &str) -> String {
    let rows = rows(&format!(
        "{PREFIXES} SELECT ({expression} AS ?r) WHERE {{}}"
    ));
    assert_eq!(rows.len(), 1, "expected exactly one row from {expression}");
    rows[0]
        .split_once('=')
        .map(|(_, v)| v.to_owned())
        .unwrap_or_default()
}

#[test]
fn a_set_operation_returns_its_inputs_coordinates_exactly() {
    // -83.2 and 34.1 are in the inputs, so they must be in the output unchanged. Before the
    // snapping wrapper this produced -83.20000000009313.
    let result = value(&format!(
        r#"geof:union("Polygon((-83.6 34.1, -83.2 34.1, -83.2 34.5, -83.6 34.5, -83.6 34.1))"{WKT},
                      "Polygon((-83.3 34.0, -83.1 34.0, -83.1 34.2, -83.3 34.2, -83.3 34.0))"{WKT})"#
    ));
    assert!(
        result.contains("-83.6 34.1"),
        "an input coordinate came back perturbed: {result}"
    );
    assert!(
        !result.contains("34.10000000"),
        "the i_overlay perturbation is still present: {result}"
    );
}

#[test]
fn touching_survives_a_union() {
    // The failure this fixes, stated as the invariant it broke: C shares an edge with A at
    // longitude -83.2, so it touches A, and it must still touch a union that A is part of.
    let a = r#""Polygon((-83.6 34.1, -83.2 34.1, -83.2 34.5, -83.6 34.5, -83.6 34.1))""#;
    let d = r#""Polygon((-83.3 34.0, -83.1 34.0, -83.1 34.2, -83.3 34.2, -83.3 34.0))""#;
    let c = r#""Polygon((-83.2 34.3, -83.0 34.3, -83.0 34.5, -83.2 34.5, -83.2 34.3))""#;

    assert_eq!(
        value(&format!("geof:sfTouches({c}{WKT}, {a}{WKT})")),
        value(&format!(
            "geof:sfTouches({c}{WKT}, geof:union({a}{WKT}, {d}{WKT}))"
        )),
        "touching A but not touching a union containing A is a contradiction"
    );
}

#[test]
fn a_computed_vertex_is_not_snapped() {
    // The reason this is snapping rather than rounding. Rounding every coordinate to the
    // inputs' decimal places would move genuinely new vertices; here the triangle
    // 2x + 3y <= 6 clipped to the 0..2 square produces a vertex at y = 2/3, which matches no
    // input and must survive as computed.
    let result = value(&format!(
        r#"geof:intersection("Polygon((0 0, 3 0, 0 2, 0 0))"{WKT},
                             "Polygon((0 0, 2 0, 2 2, 0 2, 0 0))"{WKT})"#
    ));
    assert!(
        result.contains("2 0.66"),
        "the computed vertex at y = 2/3 was lost or snapped away: {result}"
    );
}

#[test]
fn every_set_operation_is_wrapped() {
    // A wrapper on three of the four would be worse than none: the exception would be found
    // by whoever eventually used it, in production.
    for operation in ["union", "intersection", "difference", "symDifference"] {
        let result = value(&format!(
            r#"geof:{operation}("Polygon((0.1 0.1, 0.4 0.1, 0.4 0.4, 0.1 0.4, 0.1 0.1))"{WKT},
                                "Polygon((0.3 0.3, 0.6 0.3, 0.6 0.6, 0.3 0.6, 0.3 0.3))"{WKT})"#
        ));
        assert!(
            result.contains("0.1 0.1") || result.contains("0.3 0.3") || result.contains("0.4 0.4"),
            "{operation} did not return an input coordinate exactly: {result}"
        );
        assert!(
            !result.contains("0.10000000") && !result.contains("0.30000000"),
            "{operation} still perturbs its inputs: {result}"
        );
    }
}

// ---------------------------------------------------------------------------------
// The functions `spargeo` answers under the wrong definition. Asked through a query, so
// what is tested is the registration as well: HOLOS's version has to win over `spargeo`'s.
// ---------------------------------------------------------------------------------

const BOOLEAN: &str = "^^<http://www.w3.org/2001/XMLSchema#boolean>";
const INTEGER: &str = "^^<http://www.w3.org/2001/XMLSchema#integer>";

#[test]
fn the_egenhofer_relations_are_their_own_patterns() {
    let square = format!(r#""POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))"{WKT}"#);
    let corner = format!(r#""POLYGON((0 0, 0.5 0, 0.5 0.5, 0 0.5, 0 0))"{WKT}"#);
    let middle =
        format!(r#""POLYGON((0.25 0.25, 0.75 0.25, 0.75 0.75, 0.25 0.75, 0.25 0.25))"{WKT}"#);
    let across = format!(r#""LINESTRING(-1 0.5, 2 0.5)"{WKT}"#);
    for (call, expected) in [
        (format!("geof:ehInside({corner}, {square})"), "false"),
        (format!("geof:ehInside({middle}, {square})"), "true"),
        (format!("geof:ehContains({square}, {corner})"), "false"),
        (format!("geof:ehCovers({square}, {middle})"), "false"),
        (format!("geof:ehCovers({square}, {corner})"), "true"),
        (format!("geof:ehCoveredBy({middle}, {square})"), "false"),
        (format!("geof:ehOverlap({across}, {square})"), "true"),
    ] {
        assert_eq!(value(&call), format!("\"{expected}\"{BOOLEAN}"), "{call}");
    }
}

#[test]
fn simplicity_and_the_dimensions_are_geosparqls() {
    for (call, expected) in [
        (
            format!(r#"geof:isSimple("LINESTRING(0 0, 1 1, 1 0, 0 1)"{WKT})"#),
            format!("\"false\"{BOOLEAN}"),
        ),
        (
            format!(r#"geof:isSimple("LINESTRING(0 0, 1 1, 2 0)"{WKT})"#),
            format!("\"true\"{BOOLEAN}"),
        ),
        (
            format!(r#"geof:coordinateDimension("POINT Z(1 2 3)"{WKT})"#),
            format!("\"3\"{INTEGER}"),
        ),
        (
            format!(r#"geof:spatialDimension("POINT(1 2)"{WKT})"#),
            format!("\"2\"{INTEGER}"),
        ),
        (
            format!(r#"geof:spatialDimension("POINT M(1 2 7)"{WKT})"#),
            format!("\"2\"{INTEGER}"),
        ),
    ] {
        assert_eq!(value(&call), expected, "{call}");
    }
}

#[test]
fn the_topology_property_uses_the_corrected_relation() {
    // `?a geo:ehInside ?b` is rewritten into a call of `geof:ehInside`, so it must give the
    // corrected answer too: the corner shares two edges with the square, the middle none.
    let mut e = Engine::new();
    e.bulk_load(
        br#"@prefix ex: <http://example.com/> . @prefix geo: <http://www.opengis.net/ont/geosparql#> .
            ex:square geo:asWKT "POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))"^^geo:wktLiteral .
            ex:corner geo:asWKT "POLYGON((0 0, 0.5 0, 0.5 0.5, 0 0.5, 0 0))"^^geo:wktLiteral .
            ex:middle geo:asWKT "POLYGON((0.25 0.25, 0.75 0.25, 0.75 0.75, 0.25 0.75, 0.25 0.25))"^^geo:wktLiteral ."#
            .as_slice(),
        RdfFormat::Turtle,
        None,
    )
    .expect("load");
    let session = Session::unrestricted(e.store()).expect("session");
    let view = e.view(&session);
    let query = format!("{PREFIXES} SELECT ?a WHERE {{ ?a geo:ehInside ex:square }}");
    let QueryResults::Solutions(solutions) = Engine::query(&view, &query, None).expect("query")
    else {
        panic!("expected solutions");
    };
    let found: Vec<String> = solutions
        .map(|s| {
            s.expect("solution")
                .get("a")
                .map(ToString::to_string)
                .unwrap_or_default()
        })
        .collect();
    assert_eq!(found, vec!["<http://example.com/middle>"], "{found:?}");
}

#[test]
fn the_geosparql_1_1_functions_are_registered() {
    let square = format!(r#""POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))"{WKT}"#);
    let grid = format!(
        r#""<http://www.opengis.net/def/crs/EPSG/0/27700> LINESTRING Z(530000 180000 5, 531000 181000 9)"{WKT}"#
    );
    let double = "^^<http://www.w3.org/2001/XMLSchema#double>";
    for (call, expected) in [
        (
            format!("geof:numGeometries({square})"),
            format!("\"1\"{INTEGER}"),
        ),
        (format!("geof:is3D({grid})"), format!("\"true\"{BOOLEAN}")),
        (
            format!("geof:isMeasured({grid})"),
            format!("\"false\"{BOOLEAN}"),
        ),
        (format!("geof:maxX({grid})"), format!("\"531000\"{double}")),
        (format!("geof:minZ({grid})"), format!("\"5\"{double}")),
        (
            format!("geof:geometryType({square})"),
            "\"http://www.opengis.net/ont/sf#Polygon\"^^<http://www.w3.org/2001/XMLSchema#anyURI>"
                .to_owned(),
        ),
    ] {
        assert_eq!(value(&call), expected, "{call}");
    }
    // The standard's transform is the engine's own.
    let target = "\"http://www.opengis.net/def/crs/EPSG/0/27700\"^^<http://www.w3.org/2001/XMLSchema#anyURI>";
    let london = format!(r#""POINT(-0.1276 51.5072)"{WKT}"#);
    assert_eq!(
        value(&format!("geof:transform({london}, {target})")),
        value(&format!(
            "<https://holos.dev/ns#transform>({london}, {target})"
        ))
    );
    // And a metric function answers in metres: a degree of longitude at the equator.
    let metres: f64 = value(&format!(
        r#"geof:metricDistance("POINT(0 0)"{WKT}, "POINT(1 0)"{WKT})"#
    ))
    .split('"')
    .nth(1)
    .and_then(|v| v.parse().ok())
    .expect("a number");
    assert!((metres - 111_195.0).abs() < 500.0, "{metres}");
}

#[test]
fn the_spatial_aggregates_parse_and_evaluate() {
    // Through the engine's own parser, which has to be told these IRIs are aggregates.
    let out = rows(&format!(
        "{PREFIXES}
         SELECT (geof:aggBoundingBox(?g) AS ?box) (geof:aggCentroid(?g) AS ?centre) WHERE {{
           VALUES ?g {{ \"POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))\"{WKT}
                       \"POLYGON((2 2, 3 2, 3 3, 2 3, 2 2))\"{WKT} }}
         }}"
    ));
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("POINT(1.5 1.5)"),
        "the centroid of the group: {out:?}"
    );
    assert!(
        out[0].contains("POLYGON((3 0,3 3,0 3,0 0,3 0))"),
        "the box around both: {out:?}"
    );

    // And per group, over the store: western Europe's two cities and Sydney apart.
    let grouped = rows(&format!(
        "{PREFIXES}
         SELECT ?far (geof:aggConvexHull(?point) AS ?hull) WHERE {{
           ?city a ex:City ; geo:asWKT ?point .
           BIND(geof:sfWithin(?point, \"POLYGON((100 -50, 160 -50, 160 0, 100 0, 100 -50))\"{WKT}) AS ?far)
         }} GROUP BY ?far"
    ));
    assert_eq!(grouped.len(), 2, "{grouped:?}");
    assert!(grouped
        .iter()
        .any(|row| row.contains("LINESTRING") || row.contains("POLYGON")));
    assert!(
        grouped.iter().any(|row| row.contains("151.2093 -33.8688")),
        "{grouped:?}"
    );

    // `aggUnion` is `geof:union` folded, and like it answers for polygons only.
    let union = rows(&format!(
        "{PREFIXES} SELECT (geof:aggUnion(?g) AS ?r) WHERE {{
           VALUES ?g {{ \"POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))\"{WKT}
                       \"POLYGON((1 0, 2 0, 2 1, 1 1, 1 0))\"{WKT} }} }}"
    ));
    assert!(union[0].contains("POLYGON"), "{union:?}");
    for aggregate in ["aggBoundingCircle", "aggConcaveHull"] {
        let out = rows(&format!(
            "{PREFIXES} SELECT (geof:{aggregate}(?g) AS ?r) WHERE {{
               VALUES ?g {{ \"POINT(0 0)\"{WKT} \"POINT(4 0)\"{WKT} \"POINT(2 3)\"{WKT} }} }}"
        ));
        assert!(
            out[0].starts_with("r=\""),
            "{aggregate} answered nothing: {out:?}"
        );
    }
}

#[test]
fn the_hull_functions_are_registered() {
    let circle = value(&format!(
        r#"geof:boundingCircle("MULTIPOINT((0 0), (2 0))"{WKT})"#
    ));
    assert!(circle.contains("POLYGON"), "{circle}");
    let hull = value(&format!(
        r#"geof:concaveHull("MULTIPOINT((0 0), (3 0), (3 1), (1 1), (1 3), (0 3))"{WKT})"#
    ));
    assert!(hull.contains("POLYGON"), "{hull}");
}

const GML: &str = "^^<http://www.opengis.net/ont/geosparql#gmlLiteral>";
const KML: &str = "^^<http://www.opengis.net/ont/geosparql#kmlLiteral>";

#[test]
fn gml_and_kml_literals_are_read_by_every_function() {
    let square = format!(r#""POLYGON((-1 50, 1 50, 1 53, -1 53, -1 50))"{WKT}"#);
    // A spargeo function, reached through the wrapper that hands it CRS84 WKT.
    let gml = format!(
        r#""<gml:Point xmlns:gml='http://www.opengis.net/gml/3.2' srsName='http://www.opengis.net/def/crs/EPSG/0/27700'><gml:pos>530000 180000</gml:pos></gml:Point>"{GML}"#
    );
    let kml = format!(
        r#""<Point xmlns='http://www.opengis.net/kml/2.2'><coordinates>-0.1276,51.5072</coordinates></Point>"{KML}"#
    );
    for literal in [&gml, &kml] {
        assert_eq!(
            value(&format!("geof:sfWithin({literal}, {square})")),
            format!("\"true\"{BOOLEAN}"),
            "{literal}"
        );
    }
    // HOLOS's own functions, and the system a GML literal declares.
    let metres: f64 = value(&format!(
        "geof:distance({gml}, {kml}, <http://www.opengis.net/def/uom/OGC/1.0/metre>)"
    ))
    .split('"')
    .nth(1)
    .and_then(|v| v.parse().ok())
    .expect("a distance");
    assert!(metres < 500.0, "{metres}");
    assert_eq!(
        value(&format!("geof:getSRID({gml})")),
        "\"http://www.opengis.net/def/crs/EPSG/0/27700\"^^<http://www.w3.org/2001/XMLSchema#anyURI>"
    );
    assert_eq!(
        value(&format!("geof:getSRID({kml})")),
        "\"http://www.opengis.net/def/crs/OGC/1.3/CRS84\"^^<http://www.w3.org/2001/XMLSchema#anyURI>"
    );
}

#[test]
fn as_gml_and_as_kml_are_registered() {
    let grid =
        format!(r#""<http://www.opengis.net/def/crs/EPSG/0/27700> POINT(530000 180000)"{WKT}"#);
    let gml = value(&format!("geof:asGML({grid}, \"3.2\")"));
    assert!(gml.contains("<gml:pos>530000 180000</gml:pos>"), "{gml}");
    assert!(gml.ends_with(GML), "{gml}");
    let kml = value(&format!("geof:asKML({grid})"));
    assert!(kml.contains("<coordinates>-0.12"), "in CRS84: {kml}");
    assert!(kml.ends_with(KML), "{kml}");
}

/// The number in a typed literal's lexical form, or `None` for an unbound result.
fn number(expression: &str) -> Option<f64> {
    let value = value(expression);
    let lexical = value.strip_prefix('"')?.split('"').next()?;
    lexical.parse().ok()
}

#[test]
fn a_measurement_takes_qudt_and_epsg_units_as_well_as_ogc() {
    // pwin/SemopsSystem#99: QUDT, the units GeoSPARQL 1.1 recommends, and EPSG's left the
    // column unbound, because spargeo reads OGC's spellings alone.
    let line = format!(r#""LINESTRING(-3.1 52.0, -3.0 52.1)"{WKT}"#);
    let square = format!(r#""POLYGON((0 0, 0 0.01, 0.01 0.01, 0.01 0, 0 0))"{WKT}"#);
    let ogc = "<http://www.opengis.net/def/uom/OGC/1.0/";
    let qudt = "<http://qudt.org/vocab/unit/";
    let epsg = "<http://www.opengis.net/def/uom/EPSG/0/";

    let metres = number(&format!("geof:length({line}, {ogc}metre>)")).expect("in metres");
    assert!((metres - 13_053.9).abs() < 1.0, "{metres}");
    for unit in [format!("{qudt}M>"), format!("{epsg}9001>")] {
        assert_eq!(
            number(&format!("geof:length({line}, {unit})")),
            Some(metres),
            "{unit}"
        );
    }
    let km = number(&format!("geof:length({line}, {qudt}KiloM>)")).expect("in km");
    assert!((km - metres / 1000.0).abs() < 1e-9, "{km}");
    let feet = number(&format!("geof:length({line}, {qudt}FT>)")).expect("in feet");
    assert!((feet - metres / 0.3048).abs() < 1e-6, "{feet}");

    let m2 = number(&format!("geof:area({square}, {ogc}square_metre>)")).expect("in m²");
    let hectares = number(&format!("geof:area({square}, {qudt}HA>)")).expect("in ha");
    assert!((hectares - m2 / 10_000.0).abs() < 1e-9, "{hectares}");
    let perimeter = number(&format!("geof:perimeter({square}, {qudt}KiloM>)")).expect("km");
    assert!(perimeter > 4.0 && perimeter < 4.5, "{perimeter}");

    let london = r#""POINT(-0.1276 51.5072)"^^<http://www.opengis.net/ont/geosparql#wktLiteral>"#;
    let paris = r#""POINT(2.3522 48.8566)"^^<http://www.opengis.net/ont/geosparql#wktLiteral>"#;
    let miles = number(&format!("geof:distance({london}, {paris}, {qudt}MI>)")).expect("mi");
    assert!(
        miles > 200.0 && miles < 220.0,
        "London to Paris is about 213 miles: {miles}"
    );
    // A buffer in a QUDT unit is the buffer in the OGC one.
    assert_eq!(
        value(&format!("geof:buffer({london}, 2, {qudt}KiloM>)")),
        value(&format!("geof:buffer({london}, 2000, {ogc}metre>)"))
    );
    assert_eq!(
        value(&format!("geof:buffer({london}, 1, {qudt}DEG>)")),
        value(&format!("geof:buffer({london}, 1, {ogc}degree>)"))
    );

    // A unit of the wrong kind, or an unknown one, is still an invalid argument.
    assert_eq!(number(&format!("geof:length({line}, {qudt}M2>)")), None);
    assert_eq!(number(&format!("geof:area({square}, {qudt}FUR>)")), None);
}

#[test]
fn the_set_operations_take_every_kind_of_geometry() {
    // GeoSPARQL backlog item 8: spargeo read both arguments as polygons and left anything
    // else unbound.
    let pt = |x: u32, y: u32| format!(r#""POINT({x} {y})"{WKT}"#);
    let line = format!(r#""LINESTRING(-1 1, 3 1)"{WKT}"#);
    let square = format!(r#""POLYGON((0 0, 0 2, 2 2, 2 0, 0 0))"{WKT}"#);
    let union = value(&format!("geof:union({}, {})", pt(1, 1), pt(2, 2)));
    assert!(union.contains("MULTIPOINT"), "{union}");
    let clipped = value(&format!("geof:intersection({line}, {square})"));
    assert!(clipped.contains("LINESTRING(0 1,2 1)"), "{clipped}");
    let outside = value(&format!("geof:difference({line}, {square})"));
    assert!(outside.contains("MULTILINESTRING"), "{outside}");
    let both = value(&format!("geof:symDifference({}, {})", pt(1, 1), pt(1, 1)));
    assert_eq!(
        value(&format!("geof:isEmpty({both})")),
        "\"true\"^^<http://www.w3.org/2001/XMLSchema#boolean>",
        "a point minus itself is empty: {both}"
    );
    // Polygons with polygons are still spargeo's.
    let squares = value(&format!(
        r#"geof:union({square}, "POLYGON((2 0, 2 2, 4 2, 4 0, 2 0))"{WKT})"#
    ));
    assert!(squares.contains("POLYGON"), "{squares}");
    // And aggUnion, which folds geof:union, gathers points now too.
    let rows = rows(&format!(
        r#"{PREFIXES} SELECT (geof:aggUnion(?g) AS ?r) WHERE {{
             VALUES ?g {{ {} {} {} }} }}"#,
        pt(1, 1),
        pt(2, 2),
        pt(1, 1)
    ));
    assert!(rows[0].contains("MULTIPOINT"), "{rows:?}");
}

#[test]
fn as_dggs_gives_auspix_cells() {
    // GeoSPARQL 1.1's asDGGS, the last of its 74 functions, in AusPIX's rHEALPix grid.
    let auspix = "<https://w3id.org/dggs/auspix>";
    let sydney = format!(r#""POINT(151.2093 -33.8688)"{WKT}"#);
    let dggs = "^^<http://www.opengis.net/ont/geosparql#dggsLiteral>";
    // A point is a CELL, at resolution 10 unless told another.
    assert_eq!(
        value(&format!("geof:asDGGS({sydney}, {auspix})")),
        format!("\"<https://w3id.org/dggs/auspix> CELL (R8607062707)\"{dggs}")
    );
    assert_eq!(
        value(&format!("geof:asDGGS({sydney}, {auspix}, 4)")),
        format!("\"<https://w3id.org/dggs/auspix> CELL (R8607)\"{dggs}")
    );
    // The grid may be an xsd:anyURI literal too.
    assert!(value(&format!(
        r#"geof:asDGGS({sydney}, "https://w3id.org/dggs/auspix"^^<http://www.w3.org/2001/XMLSchema#anyURI>, 2)"#
    ))
    .contains("CELL (R86)"));
    // Anything else is a CELLLIST of the cells it meets.
    let area = format!(r#""POLYGON((10 5,12 5,12 6.5,10 6.5,10 5))"{WKT}"#);
    let cells = value(&format!("geof:asDGGS({area}, {auspix}, 5)"));
    assert!(
        cells.starts_with("\"<https://w3id.org/dggs/auspix> CELLLIST (Q31603 "),
        "{cells}"
    );
    assert_eq!(cells.matches("Q316").count(), 36, "36 cells: {cells}");
    // A grid this engine does not implement, or a resolution past 15, is unbound.
    assert_eq!(
        value(&format!("geof:asDGGS({sydney}, <https://example.org/h3>)")),
        ""
    );
    assert_eq!(value(&format!("geof:asDGGS({sydney}, {auspix}, 16)")), "");
}
