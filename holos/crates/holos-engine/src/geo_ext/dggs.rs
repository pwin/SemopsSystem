//! `geof:asDGGS`, in AusPIX: the rHEALPix discrete global grid system on WGS84.
//!
//! GeoSPARQL 1.1 §10.8.5 defines the function and the literal, and leaves the grid to be
//! named in the literal: `"<https://w3id.org/dggs/auspix> CELL (R3234)"^^geo:dggsLiteral` is
//! its one example. AusPIX, Geoscience Australia's grid, is rHEALPix (Gibb, Raichev and
//! Speth, "The rHEALPix discrete global grid system", 2016) with these parameters, the
//! defaults of the reference implementation `rhealpixdggs` (`WGS84_003`), which the AusPIX
//! repository points to:
//!
//! - the WGS84 ellipsoid, projected through its authalic latitude onto the authalic sphere
//!   (radius 6 371 007.180 918 476 m), with the central meridian at 0°;
//! - six cells at resolution 0: `N` and `S` over the poles, and `O`, `P`, `Q` and `R` around
//!   the equator from 180° W, a quarter of the globe each;
//! - each cell divided three by three at every resolution, its children numbered 0 to 8 row
//!   by row from the north-west corner, so a cell is its face letter and one digit per
//!   resolution (`R860706270` is resolution 9);
//! - both polar squares above and below `O` (`north_square = 0`, `south_square = 0`).
//!
//! A point on the edge between two cells is in the one to the south or east of it, as in
//! `rhealpixdggs`; `tests/data/auspix_cells.csv`, generated with it, is what holds this
//! implementation to it, cell for cell.
//!
//! **What `asDGGS` answers.** GeoSPARQL's signature takes the geometry and the grid, and no
//! resolution, which every grid needs. Here a third argument gives one (0 to 15; at 15 a cell
//! is about a square metre), and without it the resolution is 10, about 160 m across, the
//! level AusPIX's own examples work at. A single point is a `CELL`; anything else is a
//! `CELLLIST` of the cells it meets at that resolution, found by sampling its area and
//! boundary at a third of a cell's width, so a geometry narrower than a third of a cell
//! between samples can miss a cell it grazes. `CELL` is GeoSPARQL's own example's form;
//! `CELLLIST`, which neither GeoSPARQL nor any AusPIX document found defines, follows it.
//! More than [`MAX_CELLS`] cells is refused: the geometry wants a coarser resolution.

use super::extract_geometry;
use geo::{BoundingRect, Contains, Coord, CoordsIter, Geometry, Line, LineString, Point};
use oxrdf::{Literal, NamedNodeRef, Term};
use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

/// `geof:asDGGS`.
pub(super) const AS_DGGS: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/asDGGS");
/// `geo:dggsLiteral`.
const DGGS_LITERAL: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/ont/geosparql#dggsLiteral");
/// AusPIX, the one grid implemented.
pub const AUSPIX: &str = "https://w3id.org/dggs/auspix";

/// The resolution `asDGGS` uses when it is not given one.
pub const DEFAULT_RESOLUTION: u32 = 10;
/// The finest resolution: about a square metre.
pub const MAX_RESOLUTION: u32 = 15;
/// The most cells one answer may list.
pub const MAX_CELLS: usize = 100_000;

/// WGS84's flattening.
const F: f64 = 1.0 / 298.257_223_563;
/// The radius of the sphere with WGS84's area, onto which the ellipsoid is projected.
const AUTHALIC_RADIUS: f64 = 6_371_007.180_918_476;

/// The six faces, in the order `rhealpixdggs` names them.
const FACES: [char; 6] = ['N', 'O', 'P', 'Q', 'R', 'S'];

/// The face the north polar square sits over: `O`.
const NORTH_SQUARE: u32 = 0;
/// The face the south polar square sits under: `O`.
const SOUTH_SQUARE: u32 = 0;

fn eccentricity_squared() -> f64 {
    F * (2.0 - F)
}

/// Sine of the authalic latitude of geodetic latitude `phi` (radians): the latitude on the
/// sphere of the same area that keeps the ellipsoid's areas.
fn sin_authalic(phi: f64) -> f64 {
    let e2 = eccentricity_squared();
    let e = e2.sqrt();
    let q = |sin: f64| {
        (1.0 - e2)
            * (sin / (1.0 - e2 * sin * sin)
                - (1.0 / (2.0 * e)) * ((1.0 - e * sin) / (1.0 + e * sin)).ln())
    };
    (q(phi.sin()) / q(1.0)).clamp(-1.0, 1.0)
}

/// The rHEALPix plane, in metres: the HEALPix projection of the authalic sphere, with its
/// polar triangles turned into the `N` and `S` squares.
fn project(lon: f64, lat: f64) -> Coord {
    let r = AUTHALIC_RADIUS;
    // Longitude in [-π, π): 180° is -180°.
    let mut lambda = lon.to_radians();
    if lambda >= PI {
        lambda -= 2.0 * PI;
    }
    if lambda < -PI {
        lambda += 2.0 * PI;
    }
    let sin_beta = sin_authalic(lat.to_radians());
    if sin_beta.abs() <= 2.0 / 3.0 {
        return Coord {
            x: r * lambda,
            y: r * (3.0 * PI / 8.0) * sin_beta,
        };
    }
    // A polar cap: the HEALPix triangle over the quarter `column`, apex at the pole.
    let sigma = (3.0 * (1.0 - sin_beta.abs())).sqrt();
    let column = column_of(lambda);
    let centre = -3.0 * FRAC_PI_4 + FRAC_PI_2 * f64::from(column);
    let x = r * (centre + (lambda - centre) * sigma);
    let y = sin_beta.signum() * r * FRAC_PI_4 * (2.0 - sigma);
    combine(Coord { x, y }, column, sin_beta > 0.0)
}

/// The quarter of the globe a longitude in radians is in, 0 to 3 from 180° W.
fn column_of(lambda: f64) -> u32 {
    let quarters = (lambda + PI) / FRAC_PI_2;
    if quarters < 1.0 {
        0
    } else if quarters < 2.0 {
        1
    } else if quarters < 3.0 {
        2
    } else {
        3
    }
}

/// A point of a polar triangle moved into its polar square.
///
/// The square over face `square` is centred on its own triangle's apex. The triangle over
/// the next face east turns a quarter about that centre to become the square's east side,
/// the next its far side and the last its west side: anticlockwise in the north, and, the
/// south square hanging below rather than standing above, clockwise in the south.
fn combine(p: Coord, column: u32, north: bool) -> Coord {
    let r = AUTHALIC_RADIUS;
    let square = if north { NORTH_SQUARE } else { SOUTH_SQUARE };
    let apex_y = if north { r * FRAC_PI_2 } else { -r * FRAC_PI_2 };
    let apex = Coord {
        x: r * (-3.0 * FRAC_PI_4 + FRAC_PI_2 * f64::from(column)),
        y: apex_y,
    };
    let centre = Coord {
        x: r * (-3.0 * FRAC_PI_4 + FRAC_PI_2 * f64::from(square)),
        y: apex_y,
    };
    let (dx, dy) = (p.x - apex.x, p.y - apex.y);
    let quarters = (column + 4 - square) % 4;
    let quarters = if north { quarters } else { (4 - quarters) % 4 };
    let (rx, ry) = match quarters {
        0 => (dx, dy),
        1 => (-dy, dx),
        2 => (-dx, -dy),
        _ => (dy, -dx),
    };
    Coord {
        x: centre.x + rx,
        y: centre.y + ry,
    }
}

/// The AusPIX cell holding the point at `resolution`, as its identifier.
#[must_use]
pub fn cell(lon: f64, lat: f64, resolution: u32) -> String {
    let r = AUTHALIC_RADIUS;
    let side = r * FRAC_PI_2;
    let p = project(lon, lat);
    let (face, left, top) = if p.y > r * FRAC_PI_4 {
        (
            FACES[0],
            r * (-PI + FRAC_PI_2 * f64::from(NORTH_SQUARE)),
            r * 3.0 * FRAC_PI_4,
        )
    } else if p.y <= -r * FRAC_PI_4 {
        (
            FACES[5],
            r * (-PI + FRAC_PI_2 * f64::from(SOUTH_SQUARE)),
            -r * FRAC_PI_4,
        )
    } else {
        let column = column_of(p.x / r);
        let face = match column {
            0 => FACES[1],
            1 => FACES[2],
            2 => FACES[3],
            _ => FACES[4],
        };
        (
            face,
            r * (-PI + FRAC_PI_2 * f64::from(column)),
            r * FRAC_PI_4,
        )
    };
    let mut id = String::new();
    id.push(face);
    // Where the point is in its face, as fractions of the face from its north-west corner.
    let mut u = ((p.x - left) / side).clamp(0.0, 1.0 - f64::EPSILON);
    let mut v = ((top - p.y) / side).clamp(0.0, 1.0 - f64::EPSILON);
    for _ in 0..resolution {
        let (col, row) = (third(u), third(v));
        id.push(char::from(b'0' + row * 3 + col));
        u = u * 3.0 - f64::from(col);
        v = v * 3.0 - f64::from(row);
    }
    id
}

/// Which third of `[0, 1)` a fraction is in: `floor(3x)`, at most 2.
fn third(x: f64) -> u8 {
    let t = x * 3.0;
    if t < 1.0 {
        0
    } else if t < 2.0 {
        1
    } else {
        2
    }
}

/// A cell's width at `resolution`, in degrees of latitude at the equator: the step sampling
/// takes a third of.
fn cell_degrees(resolution: u32) -> f64 {
    90.0 / f64::from(3u32.pow(resolution.min(MAX_RESOLUTION)))
}

/// The cells a geometry meets at `resolution`, or `None` past [`MAX_CELLS`].
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "sample counts, checked against MAX_CELLS before they are used"
)]
fn cells_of(geometry: &Geometry, resolution: u32) -> Option<BTreeSet<String>> {
    let step = cell_degrees(resolution) / 3.0;
    let mut cells = BTreeSet::new();
    let mut add = |c: Coord| -> Option<()> {
        cells.insert(cell(c.x, c.y, resolution));
        (cells.len() <= MAX_CELLS).then_some(())
    };
    // Every vertex, then every edge at the sampling step.
    for c in geometry.coords_iter() {
        add(c)?;
    }
    for line in edges(geometry) {
        sample_line(line, step, &mut add)?;
    }
    // The area, on a grid at the sampling step, narrowed by the cosine of latitude so a
    // longitude step is no wider than a latitude one.
    if let (Some(rect), true) = (geometry.bounding_rect(), has_area(geometry)) {
        let rows = ((rect.max().y - rect.min().y) / step).ceil() as usize;
        if rows.saturating_mul(rows) > MAX_CELLS.saturating_mul(100) {
            return None;
        }
        for i in 0..=rows {
            let lat = (rect.min().y + i as f64 * step).min(rect.max().y);
            let lon_step = step / lat.to_radians().cos().max(1e-6);
            let columns = ((rect.max().x - rect.min().x) / lon_step).ceil() as usize;
            for j in 0..=columns {
                let lon = (rect.min().x + j as f64 * lon_step).min(rect.max().x);
                if geometry.contains(&Point::new(lon, lat)) {
                    add(Coord { x: lon, y: lat })?;
                }
            }
        }
    }
    Some(cells)
}

/// Every edge of a geometry: its lines, and its polygons' rings.
fn edges(geometry: &Geometry) -> Vec<Line> {
    let ring = |ls: &LineString| ls.lines().collect::<Vec<_>>();
    match geometry {
        Geometry::Point(_) | Geometry::MultiPoint(_) => Vec::new(),
        Geometry::Line(l) => vec![*l],
        Geometry::LineString(ls) => ring(ls),
        Geometry::MultiLineString(mls) => mls.iter().flat_map(ring).collect(),
        Geometry::Polygon(p) => std::iter::once(p.exterior())
            .chain(p.interiors())
            .flat_map(ring)
            .collect(),
        Geometry::MultiPolygon(mp) => mp
            .iter()
            .flat_map(|p| {
                std::iter::once(p.exterior())
                    .chain(p.interiors())
                    .flat_map(ring)
                    .collect::<Vec<_>>()
            })
            .collect(),
        Geometry::Rect(r) => ring(r.to_polygon().exterior()),
        Geometry::Triangle(t) => ring(t.to_polygon().exterior()),
        Geometry::GeometryCollection(gc) => gc.iter().flat_map(edges).collect(),
    }
}

fn has_area(geometry: &Geometry) -> bool {
    match geometry {
        Geometry::Polygon(_)
        | Geometry::MultiPolygon(_)
        | Geometry::Rect(_)
        | Geometry::Triangle(_) => true,
        Geometry::GeometryCollection(gc) => gc.iter().any(has_area),
        _ => false,
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a sample count, checked against MAX_CELLS before it is used"
)]
fn sample_line(line: Line, step: f64, add: &mut impl FnMut(Coord) -> Option<()>) -> Option<()> {
    let length = line.dx().hypot(line.dy());
    let n = (length / step).ceil() as usize;
    if n > MAX_CELLS.saturating_mul(10) {
        return None;
    }
    for i in 1..n {
        let t = i as f64 / n as f64;
        add(Coord {
            x: line.start.x + t * line.dx(),
            y: line.start.y + t * line.dy(),
        })?;
    }
    Some(())
}

/// The grid an argument names: AusPIX, as an IRI or an `xsd:anyURI` literal.
fn names_auspix(term: &Term) -> bool {
    match term {
        Term::NamedNode(n) => n.as_str() == AUSPIX,
        Term::Literal(l) => l.value() == AUSPIX,
        _ => false,
    }
}

/// `geof:asDGGS(geom, dggs)` and, a HOLOS extension, `geof:asDGGS(geom, dggs, resolution)`.
pub(super) fn geof_as_dggs(args: &[Term]) -> Option<Term> {
    let (geom, dggs, resolution) = match args {
        [geom, dggs] => (geom, dggs, DEFAULT_RESOLUTION),
        [geom, dggs, Term::Literal(level)] => {
            let level: u32 = level.value().trim().parse().ok()?;
            (geom, dggs, level)
        }
        _ => return None,
    };
    if !names_auspix(dggs) || resolution > MAX_RESOLUTION {
        return None;
    }
    let geometry = extract_geometry(geom)?;
    let data = if let Geometry::Point(p) = geometry {
        format!("CELL ({})", cell(p.x(), p.y(), resolution))
    } else {
        let cells = cells_of(&geometry, resolution)?;
        if cells.is_empty() {
            return None;
        }
        format!(
            "CELLLIST ({})",
            cells.into_iter().collect::<Vec<_>>().join(" ")
        )
    };
    Some(Literal::new_typed_literal(format!("<{AUSPIX}> {data}"), DGGS_LITERAL).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cells from `rhealpixdggs` 1.0.0's `WGS84_003.cell_from_point`, for 432 points: a dozen
    /// chosen, the rest random, a quarter of those in the polar caps.
    const ORACLE: &str = include_str!("../../tests/data/auspix_cells.csv");

    #[test]
    fn every_cell_is_the_reference_implementations() {
        let mut checked = 0;
        for row in ORACLE
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let fields: Vec<&str> = row.split(',').collect();
            let (lon, lat): (f64, f64) = (
                fields[0].parse().expect("lon"),
                fields[1].parse().expect("lat"),
            );
            let resolution: u32 = fields[2].parse().expect("resolution");
            assert_eq!(
                cell(lon, lat, resolution),
                fields[3],
                "{lon}, {lat} at {resolution}"
            );
            checked += 1;
        }
        assert!(checked > 400, "{checked}");
    }

    #[test]
    fn an_area_is_the_cells_the_reference_implementation_finds() {
        // `rhealpixdggs` 1.0.0's `WGS84_003.cells_from_region` over the same rectangles.
        use wkt::TryFromWkt;
        for (resolution, wkt, expected) in [
            (5, "POLYGON((10 5,12 5,12 6.5,10 6.5,10 5))", "Q31603 Q31604 Q31605 Q31606 Q31607 Q31608 Q31613 Q31614 Q31615 Q31616 Q31617 Q31618 Q31630 Q31631 Q31632 Q31633 Q31634 Q31635 Q31636 Q31637 Q31638 Q31640 Q31641 Q31642 Q31643 Q31644 Q31645 Q31646 Q31647 Q31648 Q31660 Q31661 Q31662 Q31670 Q31671 Q31672"),
            (4, "POLYGON((-60.3 14.9,-55.1 14.9,-55.1 20.2,-60.3 20.2,-60.3 14.9))", "P0825 P0828 P0852 P0855 P0858 P0882 P1603 P1604 P1605 P1606 P1607 P1608 P1613 P1614 P1616 P1617 P1630 P1631 P1632 P1633 P1634 P1635 P1636 P1637 P1638 P1640 P1641 P1643 P1644 P1646 P1647 P1660 P1661 P1662 P1670 P1671"),
            (6, "POLYGON((150.9 -34.1,151.4 -34.1,151.4 -33.7,150.9 -33.7,150.9 -34.1))", "R860621 R860622 R860624 R860625 R860627 R860628 R860651 R860652 R860654 R860655 R860700 R860701 R860702 R860703 R860704 R860705 R860706 R860707 R860708 R860730 R860731 R860732 R860733 R860734 R860735"),
        ] {
            let geometry: Geometry = Geometry::try_from_wkt_str(wkt).expect("valid WKT");
            let found: Vec<String> = cells_of(&geometry, resolution).expect("cells").into_iter().collect();
            assert_eq!(found.join(" "), expected, "{wkt} at {resolution}");
        }
    }

    #[test]
    fn a_cell_is_a_face_and_a_digit_per_resolution() {
        assert_eq!(cell(0.5, 0.5, 0), "Q");
        assert_eq!(cell(0.5, 0.5, 3).len(), 4);
        // Sydney, and the poles.
        assert!(cell(151.2093, -33.8688, 4).starts_with('R'));
        assert!(cell(0.0, 89.0, 1).starts_with('N'));
        assert!(cell(0.0, -89.0, 1).starts_with('S'));
    }
}
