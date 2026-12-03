//! GML and KML geometry literals: reading `geo:gmlLiteral` and `geo:kmlLiteral`, and
//! writing them for `geof:asGML` and `geof:asKML`.
//!
//! # Reading
//!
//! A literal is read into WKT text and the reference system it declares, and from there
//! takes the path every WKT literal does, so each `geof:` function, the topology properties
//! and the spatial index read GML and KML as they read WKT. Going through WKT text keeps Z,
//! which `geof:is3D`, the dimensions and `minZ`/`maxZ` need.
//!
//! - **GML** 3.2, 3.1.1 and 2.1.2 geometries: `Point`, `LineString`, `LinearRing`,
//!   `Polygon`, `MultiPoint`, `MultiCurve`/`MultiLineString`, `MultiSurface`/`MultiPolygon`,
//!   `MultiGeometry`, `Envelope`/`Box`, and `Curve` and `Surface` made of `LineStringSegment`s
//!   and `PolygonPatch`es. Positions as `pos`, `posList` (with `srsDimension`), GML 2's
//!   `coordinates`, or `coord`. The system is the `srsName` on the outermost geometry, or
//!   the first one inside it; GeoSPARQL gives GML no default (§10.8.2.1), and a literal
//!   without one is read as CRS84, as an unprefixed WKT literal is. An `srsName` this
//!   engine does not know is refused, as it is in WKT.
//! - **KML**: `Point`, `LineString`, `LinearRing`, `Polygon` and `MultiGeometry`, with
//!   `coordinates` as `lon,lat[,alt]` tuples, always CRS84, as KML is and GeoSPARQL requires
//!   (Req 31). A `Placemark` or `kml` element around one geometry is looked through.
//! - Elements are matched by local name, so the prefix a literal chose does not matter. An
//!   empty literal is an empty geometry, as GeoSPARQL says (Req 21, Req 32).
//!
//! The XML is read by a deliberately small reader, not the `quick-xml` the RDF/XML parser
//! uses: that version has two denial-of-service defects (see the security chapter), and a
//! literal in data reaches these functions before any policy applies. This reader takes
//! linear time, refuses a DTD, caps nesting at 64 and attributes at 32 per element, and
//! knows the five predefined entities and character references and nothing else.
//!
//! # Writing
//!
//! `geof:asGML(geom, gmlProfile)` writes in the literal's own reference system ("preserving
//! the coordinate reference system", §10.8.2.3), with `srsName`. GeoSPARQL leaves the
//! profiles to the implementation and asks that they be documented (Req 22); these are:
//!
//! | `gmlProfile` | Writes |
//! |---|---|
//! | `"3.2"`, `"3.2.1"`, `"http://www.opengis.net/gml/3.2"` | GML 3.2: `pos`, `posList`, `exterior`/`interior`, `MultiCurve`, `MultiSurface`, `MultiGeometry` |
//! | `"3.1.1"`, `"3.1"` | the same shapes in GML 3.1.1's namespace |
//! | `"2.1.2"`, `"2"` | GML 2: `coordinates`, `outerBoundaryIs`/`innerBoundaryIs`, `MultiLineString`, `MultiPolygon` |
//!
//! `geof:asKML(geom)` writes KML 2.2 in CRS84, the only system KML has (§10.8.4.3). Both
//! write positions in two dimensions, as every geometry this module computes is, and leave
//! out `gml:id`, as GeoSPARQL's own examples do.

use super::{extract_geometry, own_wkt};
use crate::crs::Crs;
use geo::{Coord, Geometry, LineString, Polygon};
use oxrdf::{Literal, NamedNodeRef, Term};
use std::fmt::Write as _;
use wkt::TryFromWkt;

/// `geo:gmlLiteral`.
pub(super) const GML_LITERAL: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/ont/geosparql#gmlLiteral");
/// `geo:kmlLiteral`.
pub(super) const KML_LITERAL: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/ont/geosparql#kmlLiteral");
/// `geof:asGML`.
pub(super) const AS_GML: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/asGML");
/// `geof:asKML`.
pub(super) const AS_KML: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://www.opengis.net/def/function/geosparql/asKML");

const MAX_DEPTH: usize = 64;
const MAX_ATTRIBUTES: usize = 32;

// ---------------------------------------------------------------------------------
// a small XML reader
// ---------------------------------------------------------------------------------

/// One element: its local name, its attributes by local name, and its children.
#[derive(Debug, Default)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Node>,
}

#[derive(Debug)]
enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }
    fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }
    fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|node| match node {
                Node::Text(t) => Some(t.as_str()),
                Node::Element(_) => None,
            })
            .collect()
    }
}

fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

/// Reads one XML document's root element, or `None` for anything malformed or outside the
/// subset this reader takes.
fn parse_xml(text: &str) -> Option<Element> {
    let bytes = text.as_bytes();
    let mut i = 0;
    // Each open element, with the qualified name its end tag must repeat.
    let mut stack: Vec<(String, Element)> = Vec::new();
    let mut root: Option<Element> = None;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            let end = text[i..].find('<').map_or(bytes.len(), |p| i + p);
            let content = &text[i..end];
            match stack.last_mut() {
                Some((_, open)) => open.children.push(Node::Text(decode(content)?)),
                None if content.trim().is_empty() => {}
                None => return None,
            }
            i = end;
            continue;
        }
        let rest = &text[i..];
        if let Some(body) = rest.strip_prefix("<!--") {
            i += 4 + body.find("-->")? + 3;
        } else if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let end = body.find("]]>")?;
            let (_, open) = stack.last_mut()?;
            open.children.push(Node::Text(body[..end].to_owned()));
            i += 9 + end + 3;
        } else if let Some(body) = rest.strip_prefix("<?") {
            i += 2 + body.find("?>")? + 2;
        } else if rest.starts_with("<!") {
            // A DTD, or anything else that is not plain markup.
            return None;
        } else if let Some(body) = rest.strip_prefix("</") {
            let end = body.find('>')?;
            let name = body[..end].trim();
            let (open_name, element) = stack.pop()?;
            if open_name != name {
                return None;
            }
            match stack.last_mut() {
                Some((_, parent)) => parent.children.push(Node::Element(element)),
                None if root.is_none() => root = Some(element),
                None => return None,
            }
            i += 2 + end + 1;
        } else {
            let (element, qualified, empty, used) = start_tag(&rest[1..])?;
            i += 1 + used;
            if empty {
                match stack.last_mut() {
                    Some((_, parent)) => parent.children.push(Node::Element(element)),
                    None if root.is_none() => root = Some(element),
                    None => return None,
                }
            } else {
                if root.is_some() && stack.is_empty() || stack.len() >= MAX_DEPTH {
                    return None;
                }
                stack.push((qualified, element));
            }
        }
    }
    if stack.is_empty() {
        root
    } else {
        None
    }
}

/// A start tag after its `<`: the element, its qualified name, whether it closed itself, and
/// how many bytes it took.
fn start_tag(text: &str) -> Option<(Element, String, bool, usize)> {
    let name_end = text.find(|c: char| c.is_whitespace() || c == '/' || c == '>')?;
    let qualified = &text[..name_end];
    if qualified.is_empty() {
        return None;
    }
    let mut element = Element {
        name: local(qualified).to_owned(),
        ..Element::default()
    };
    let mut i = name_end;
    loop {
        let rest = &text[i..];
        let skipped = rest.len() - rest.trim_start().len();
        i += skipped;
        let rest = &text[i..];
        if let Some(after) = rest.strip_prefix("/>") {
            let _ = after;
            return Some((element, qualified.to_owned(), true, i + 2));
        }
        if rest.starts_with('>') {
            return Some((element, qualified.to_owned(), false, i + 1));
        }
        let eq = rest.find('=')?;
        let name = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let value_end = after[1..].find(quote)?;
        let value = decode(&after[1..=value_end])?;
        if element.attributes.len() >= MAX_ATTRIBUTES || name.is_empty() {
            return None;
        }
        element.attributes.push((local(name).to_owned(), value));
        i += (rest.len() - after.len()) + value_end + 2;
    }
}

/// Text with its entity and character references replaced.
fn decode(text: &str) -> Option<String> {
    if !text.contains('&') {
        return Some(text.to_owned());
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let semi = rest[amp..].find(';')? + amp;
        let entity = &rest[amp + 1..semi];
        let c = match entity {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = entity.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()?
                } else {
                    entity.strip_prefix('#')?.parse().ok()?
                };
                char::from_u32(code)?
            }
        };
        out.push(c);
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    Some(out)
}

// ---------------------------------------------------------------------------------
// shapes, as read
// ---------------------------------------------------------------------------------

type Position = Vec<f64>;

/// A geometry as read from GML or KML, before it is written as WKT.
enum Shape {
    Point(Position),
    Line(Vec<Position>),
    Polygon(Vec<Vec<Position>>),
    MultiPoint(Vec<Position>),
    MultiLine(Vec<Vec<Position>>),
    MultiPolygon(Vec<Vec<Vec<Position>>>),
    Collection(Vec<Shape>),
}

impl Shape {
    fn positions(&self, out: &mut Vec<usize>) {
        match self {
            Self::Point(p) => out.push(p.len()),
            Self::Line(ps) | Self::MultiPoint(ps) => out.extend(ps.iter().map(Vec::len)),
            Self::Polygon(rings) | Self::MultiLine(rings) => {
                out.extend(rings.iter().flatten().map(Vec::len));
            }
            Self::MultiPolygon(polygons) => {
                out.extend(polygons.iter().flatten().flatten().map(Vec::len));
            }
            Self::Collection(members) => {
                for member in members {
                    member.positions(out);
                }
            }
        }
    }

    /// WKT text: with Z when every position has a third value, and in two dimensions
    /// otherwise.
    fn to_wkt(&self) -> String {
        let mut widths = Vec::new();
        self.positions(&mut widths);
        let three = !widths.is_empty() && widths.iter().all(|&w| w >= 3);
        let mut out = String::new();
        self.write(&mut out, if three { 3 } else { 2 });
        out
    }

    fn write(&self, out: &mut String, dim: usize) {
        let z = if dim == 3 { " Z" } else { "" };
        let position = |out: &mut String, p: &Position| {
            let _ = write!(out, "{} {}", p[0], p[1]);
            if dim == 3 {
                let _ = write!(out, " {}", p[2]);
            }
        };
        let list = |out: &mut String, ps: &[Position]| {
            out.push('(');
            for (k, p) in ps.iter().enumerate() {
                if k > 0 {
                    out.push_str(", ");
                }
                position(out, p);
            }
            out.push(')');
        };
        let rings = |out: &mut String, rs: &[Vec<Position>]| {
            out.push('(');
            for (k, r) in rs.iter().enumerate() {
                if k > 0 {
                    out.push_str(", ");
                }
                list(out, r);
            }
            out.push(')');
        };
        match self {
            Self::Point(p) => {
                let _ = write!(out, "POINT{z}(");
                position(out, p);
                out.push(')');
            }
            Self::Line(ps) => {
                let _ = write!(out, "LINESTRING{z}");
                list(out, ps);
            }
            Self::Polygon(rs) => {
                let _ = write!(out, "POLYGON{z}");
                rings(out, rs);
            }
            Self::MultiPoint(ps) if ps.is_empty() => out.push_str("MULTIPOINT EMPTY"),
            Self::MultiPoint(ps) => {
                let _ = write!(out, "MULTIPOINT{z}");
                list(out, ps);
            }
            Self::MultiLine(ls) if ls.is_empty() => out.push_str("MULTILINESTRING EMPTY"),
            Self::MultiLine(ls) => {
                let _ = write!(out, "MULTILINESTRING{z}");
                rings(out, ls);
            }
            Self::MultiPolygon(ps) if ps.is_empty() => out.push_str("MULTIPOLYGON EMPTY"),
            Self::MultiPolygon(ps) => {
                let _ = write!(out, "MULTIPOLYGON{z}(");
                for (k, p) in ps.iter().enumerate() {
                    if k > 0 {
                        out.push_str(", ");
                    }
                    rings(out, p);
                }
                out.push(')');
            }
            Self::Collection(ms) if ms.is_empty() => out.push_str("GEOMETRYCOLLECTION EMPTY"),
            Self::Collection(ms) => {
                let _ = write!(out, "GEOMETRYCOLLECTION{z}(");
                for (k, m) in ms.iter().enumerate() {
                    if k > 0 {
                        out.push_str(", ");
                    }
                    m.write(out, dim);
                }
                out.push(')');
            }
        }
    }
}

/// Numbers separated by whitespace, in groups of `dim`.
fn grouped(text: &str, dim: usize) -> Option<Vec<Position>> {
    let numbers: Vec<f64> = text
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    if dim < 2 || !numbers.len().is_multiple_of(dim) {
        return None;
    }
    Some(numbers.chunks(dim).map(<[f64]>::to_vec).collect())
}

/// Tuples separated by whitespace (or `ts`), values by a comma (or `cs`): GML 2's
/// `coordinates`, and KML's.
fn tuples(text: &str, cs: &str, ts: Option<&str>) -> Option<Vec<Position>> {
    let split: Box<dyn Iterator<Item = &str>> = match ts {
        Some(ts) if !ts.trim().is_empty() => Box::new(text.split(ts)),
        _ => Box::new(text.split_whitespace()),
    };
    split
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| {
            let p: Vec<f64> = t
                .split(cs)
                .map(|v| v.trim().parse())
                .collect::<Result<_, _>>()
                .ok()?;
            (p.len() >= 2).then_some(p)
        })
        .collect()
}

// ---------------------------------------------------------------------------------
// GML
// ---------------------------------------------------------------------------------

/// A GML literal as WKT text and the `srsName` it declares, if any.
pub(super) fn gml_to_wkt(text: &str) -> Option<(Option<String>, String)> {
    if text.trim().is_empty() {
        return Some((None, "GEOMETRYCOLLECTION EMPTY".to_owned()));
    }
    let root = parse_xml(text)?;
    let srs = srs_name(&root);
    let shape = gml_shape(&root, srs_dimension(&root, 2))?;
    Some((srs, shape.to_wkt()))
}

/// The outermost `srsName`, or the first one inside.
fn srs_name(element: &Element) -> Option<String> {
    element
        .attribute("srsName")
        .map(str::to_owned)
        .or_else(|| element.elements().find_map(srs_name))
}

fn srs_dimension(element: &Element, inherited: usize) -> usize {
    element
        .attribute("srsDimension")
        .and_then(|d| d.trim().parse().ok())
        .unwrap_or(inherited)
}

fn gml_shape(element: &Element, dim: usize) -> Option<Shape> {
    let dim = srs_dimension(element, dim);
    let members = |names: &[&str], plural: &str| -> Vec<&Element> {
        let mut out = Vec::new();
        for child in element.elements() {
            if names.contains(&child.name.as_str()) || child.name == plural {
                out.extend(child.elements());
            }
        }
        out
    };
    Some(match element.name.as_str() {
        "Point" => Shape::Point(gml_positions(element, dim)?.into_iter().next()?),
        "LineString" | "LinearRing" => Shape::Line(gml_positions(element, dim)?),
        "Curve" => {
            let mut line = Vec::new();
            for segment in element.child("segments")?.elements() {
                if segment.name != "LineStringSegment" {
                    return None;
                }
                let mut points = gml_positions(segment, srs_dimension(segment, dim))?;
                if line.last() == points.first() {
                    points.remove(0);
                }
                line.extend(points);
            }
            Shape::Line(line)
        }
        "Polygon" | "PolygonPatch" => Shape::Polygon(gml_rings(element, dim)?),
        "Surface" => {
            let patches: Vec<Vec<Vec<Position>>> = element
                .child("patches")?
                .elements()
                .map(|p| gml_rings(p, srs_dimension(p, dim)))
                .collect::<Option<_>>()?;
            match <[_; 1]>::try_from(patches) {
                Ok([one]) => Shape::Polygon(one),
                Err(many) => Shape::MultiPolygon(many),
            }
        }
        "Envelope" | "Box" => {
            let corners = if let (Some(lower), Some(upper)) =
                (element.child("lowerCorner"), element.child("upperCorner"))
            {
                let mut both = grouped(&lower.text(), srs_dimension(lower, dim))?;
                both.extend(grouped(&upper.text(), srs_dimension(upper, dim))?);
                both
            } else {
                gml_positions(element, dim)?
            };
            let [low, high] = <[Position; 2]>::try_from(corners).ok()?;
            let (x0, y0, x1, y1) = (low[0], low[1], high[0], high[1]);
            Shape::Polygon(vec![vec![
                vec![x0, y0],
                vec![x1, y0],
                vec![x1, y1],
                vec![x0, y1],
                vec![x0, y0],
            ]])
        }
        "MultiPoint" => Shape::MultiPoint(
            members(&["pointMember"], "pointMembers")
                .into_iter()
                .map(|p| match gml_shape(p, dim)? {
                    Shape::Point(position) => Some(position),
                    _ => None,
                })
                .collect::<Option<_>>()?,
        ),
        "MultiCurve" | "MultiLineString" => Shape::MultiLine(
            members(&["curveMember", "lineStringMember"], "curveMembers")
                .into_iter()
                .map(|l| match gml_shape(l, dim)? {
                    Shape::Line(line) => Some(line),
                    _ => None,
                })
                .collect::<Option<_>>()?,
        ),
        "MultiSurface" | "MultiPolygon" => Shape::MultiPolygon(
            members(&["surfaceMember", "polygonMember"], "surfaceMembers")
                .into_iter()
                .map(|p| match gml_shape(p, dim)? {
                    Shape::Polygon(rings) => Some(vec![rings]),
                    Shape::MultiPolygon(many) => Some(many),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect(),
        ),
        "MultiGeometry" | "GeometryCollection" => Shape::Collection(
            members(&["geometryMember"], "geometryMembers")
                .into_iter()
                .map(|g| gml_shape(g, dim))
                .collect::<Option<_>>()?,
        ),
        _ => return None,
    })
}

/// A polygon's rings: the exterior first, then each interior.
fn gml_rings(element: &Element, dim: usize) -> Option<Vec<Vec<Position>>> {
    let ring = |boundary: &Element| -> Option<Vec<Position>> {
        let ring = boundary.child("LinearRing")?;
        gml_positions(ring, srs_dimension(ring, dim))
    };
    let mut rings = vec![ring(
        element
            .child("exterior")
            .or_else(|| element.child("outerBoundaryIs"))?,
    )?];
    for child in element.elements() {
        if child.name == "interior" || child.name == "innerBoundaryIs" {
            rings.push(ring(child)?);
        }
    }
    Some(rings)
}

/// The positions directly under an element, however GML spelled them.
fn gml_positions(element: &Element, dim: usize) -> Option<Vec<Position>> {
    if let Some(list) = element.child("posList") {
        return grouped(&list.text(), srs_dimension(list, dim));
    }
    if let Some(coordinates) = element.child("coordinates") {
        return tuples(
            &coordinates.text(),
            coordinates.attribute("cs").unwrap_or(","),
            coordinates.attribute("ts"),
        );
    }
    let mut out = Vec::new();
    for child in element.elements() {
        match child.name.as_str() {
            "pos" => out.extend(grouped(&child.text(), srs_dimension(child, dim))?),
            "coord" => {
                let value =
                    |axis: &str| child.child(axis).and_then(|e| e.text().trim().parse().ok());
                let mut p = vec![value("X")?, value("Y")?];
                p.extend(value("Z"));
                out.push(p);
            }
            "pointProperty" | "pointRep" => match gml_shape(child.elements().next()?, dim)? {
                Shape::Point(p) => out.push(p),
                _ => return None,
            },
            _ => {}
        }
    }
    (!out.is_empty()).then_some(out)
}

// ---------------------------------------------------------------------------------
// KML
// ---------------------------------------------------------------------------------

/// A KML literal as WKT text, which is always in CRS84.
pub(super) fn kml_to_wkt(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return Some("GEOMETRYCOLLECTION EMPTY".to_owned());
    }
    let mut root = parse_xml(text)?;
    // Look through a `kml` or `Placemark` wrapper around one geometry.
    while matches!(root.name.as_str(), "kml" | "Placemark") {
        let mut inner: Vec<Element> = root
            .children
            .into_iter()
            .filter_map(|n| match n {
                Node::Element(e) if kml_geometry(&e.name) || e.name == "Placemark" => Some(e),
                _ => None,
            })
            .collect();
        if inner.len() != 1 {
            return None;
        }
        root = inner.pop()?;
    }
    Some(kml_shape(&root)?.to_wkt())
}

fn kml_geometry(name: &str) -> bool {
    matches!(
        name,
        "Point" | "LineString" | "LinearRing" | "Polygon" | "MultiGeometry"
    )
}

fn kml_coordinates(element: &Element) -> Option<Vec<Position>> {
    tuples(&element.child("coordinates")?.text(), ",", None)
}

fn kml_shape(element: &Element) -> Option<Shape> {
    let ring = |boundary: &Element| kml_coordinates(boundary.child("LinearRing")?);
    Some(match element.name.as_str() {
        "Point" => Shape::Point(kml_coordinates(element)?.into_iter().next()?),
        "LineString" | "LinearRing" => Shape::Line(kml_coordinates(element)?),
        "Polygon" => {
            let mut rings = vec![ring(element.child("outerBoundaryIs")?)?];
            for inner in element.elements().filter(|e| e.name == "innerBoundaryIs") {
                rings.push(ring(inner)?);
            }
            Shape::Polygon(rings)
        }
        "MultiGeometry" => Shape::Collection(
            element
                .elements()
                .filter(|e| kml_geometry(&e.name))
                .map(kml_shape)
                .collect::<Option<_>>()?,
        ),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------
// asGML and asKML
// ---------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Gml32,
    Gml311,
    Gml2,
}

impl Profile {
    fn named(name: &str) -> Option<Self> {
        match name.trim() {
            "3.2" | "3.2.1" | "http://www.opengis.net/gml/3.2" => Some(Self::Gml32),
            "3.1.1" | "3.1" => Some(Self::Gml311),
            "2.1.2" | "2" => Some(Self::Gml2),
            _ => None,
        }
    }
    fn namespace(self) -> &'static str {
        match self {
            Self::Gml32 => "http://www.opengis.net/gml/3.2",
            Self::Gml311 | Self::Gml2 => "http://www.opengis.net/gml",
        }
    }
}

/// `geof:asGML(geom, gmlProfile)`.
pub(super) fn geof_as_gml(args: &[Term]) -> Option<Term> {
    let [term, Term::Literal(profile)] = args else {
        return None;
    };
    let profile = Profile::named(profile.value())?;
    let (geometry, crs) = in_own_system(term)?;
    let mut out = String::new();
    write_gml(&mut out, &geometry, profile, Some(crs));
    Some(Literal::new_typed_literal(out, GML_LITERAL).into())
}

/// `geof:asKML(geom)`.
pub(super) fn geof_as_kml(args: &[Term]) -> Option<Term> {
    let [term] = args else {
        return None;
    };
    let geometry = extract_geometry(term)?;
    let mut out = String::new();
    write_kml(&mut out, &geometry, true);
    Some(Literal::new_typed_literal(out, KML_LITERAL).into())
}

/// A geometry literal in the system it declares, and that system: WKT, GML and KML through
/// their WKT text, GeoJSON as CRS84.
fn in_own_system(term: &Term) -> Option<(Geometry, Crs)> {
    let crs84 = extract_geometry(term)?;
    match own_wkt(term) {
        Some((crs, text)) => Some((Geometry::try_from_wkt_str(&text).ok()?, crs)),
        None => Some((crs84, Crs::Crs84)),
    }
}

fn coords_text(out: &mut String, coords: &[Coord], profile: Profile) {
    for (k, c) in coords.iter().enumerate() {
        if k > 0 {
            out.push(' ');
        }
        if profile == Profile::Gml2 {
            let _ = write!(out, "{},{}", c.x, c.y);
        } else {
            let _ = write!(out, "{} {}", c.x, c.y);
        }
    }
}

/// An element's start tag; the outermost carries the namespace and the system.
fn gml_open(out: &mut String, name: &str, profile: Profile, top: Option<Crs>) {
    let _ = write!(out, "<gml:{name}");
    if let Some(crs) = top {
        let _ = write!(
            out,
            " xmlns:gml=\"{}\" srsName=\"{}\"",
            profile.namespace(),
            crs.uri()
        );
    }
    out.push('>');
}

/// A line's positions: `posList` in GML 3, `coordinates` in GML 2.
fn gml_list(out: &mut String, coords: &[Coord], profile: Profile) {
    let element = if profile == Profile::Gml2 {
        "coordinates"
    } else {
        "posList"
    };
    let _ = write!(out, "<gml:{element}>");
    coords_text(out, coords, profile);
    let _ = write!(out, "</gml:{element}>");
}

/// A polygon's rings, under the boundary names its profile uses.
fn gml_polygon_body(out: &mut String, polygon: &Polygon, profile: Profile) {
    let (outer, inner) = if profile == Profile::Gml2 {
        ("outerBoundaryIs", "innerBoundaryIs")
    } else {
        ("exterior", "interior")
    };
    let ring = |out: &mut String, boundary: &str, ring: &LineString| {
        let _ = write!(out, "<gml:{boundary}><gml:LinearRing>");
        gml_list(out, &ring.0, profile);
        let _ = write!(out, "</gml:LinearRing></gml:{boundary}>");
    };
    ring(out, outer, polygon.exterior());
    for interior in polygon.interiors() {
        ring(out, inner, interior);
    }
}

/// A collection: each member in its own member element.
fn gml_members(
    out: &mut String,
    (name, member): (&str, &str),
    items: Vec<Geometry>,
    profile: Profile,
    top: Option<Crs>,
) {
    gml_open(out, name, profile, top);
    for item in items {
        let _ = write!(out, "<gml:{member}>");
        write_gml(out, &item, profile, None);
        let _ = write!(out, "</gml:{member}>");
    }
    let _ = write!(out, "</gml:{name}>");
}

fn write_gml(out: &mut String, geometry: &Geometry, profile: Profile, top: Option<Crs>) {
    let gml2 = profile == Profile::Gml2;
    match geometry {
        Geometry::Point(p) => {
            gml_open(out, "Point", profile, top);
            if gml2 {
                let _ = write!(
                    out,
                    "<gml:coordinates>{},{}</gml:coordinates>",
                    p.x(),
                    p.y()
                );
            } else {
                let _ = write!(out, "<gml:pos>{} {}</gml:pos>", p.x(), p.y());
            }
            out.push_str("</gml:Point>");
        }
        Geometry::Line(l) => write_gml(out, &LineString::from(*l).into(), profile, top),
        Geometry::LineString(l) => {
            gml_open(out, "LineString", profile, top);
            gml_list(out, &l.0, profile);
            out.push_str("</gml:LineString>");
        }
        Geometry::Polygon(p) => {
            gml_open(out, "Polygon", profile, top);
            gml_polygon_body(out, p, profile);
            out.push_str("</gml:Polygon>");
        }
        Geometry::Rect(r) => write_gml(out, &r.to_polygon().into(), profile, top),
        Geometry::Triangle(t) => write_gml(out, &t.to_polygon().into(), profile, top),
        Geometry::MultiPoint(m) => {
            let items = m.iter().map(|p| (*p).into()).collect();
            gml_members(out, ("MultiPoint", "pointMember"), items, profile, top);
        }
        Geometry::MultiLineString(m) => {
            let names = if gml2 {
                ("MultiLineString", "lineStringMember")
            } else {
                ("MultiCurve", "curveMember")
            };
            let items = m.iter().map(|l| l.clone().into()).collect();
            gml_members(out, names, items, profile, top);
        }
        Geometry::MultiPolygon(m) => {
            let names = if gml2 {
                ("MultiPolygon", "polygonMember")
            } else {
                ("MultiSurface", "surfaceMember")
            };
            let items = m.iter().map(|p| p.clone().into()).collect();
            gml_members(out, names, items, profile, top);
        }
        Geometry::GeometryCollection(c) => {
            let names = ("MultiGeometry", "geometryMember");
            gml_members(out, names, c.0.clone(), profile, top);
        }
    }
}

fn write_kml(out: &mut String, geometry: &Geometry, top: bool) {
    let open = |out: &mut String, name: &str| {
        let _ = write!(out, "<{name}");
        if top {
            out.push_str(" xmlns=\"http://www.opengis.net/kml/2.2\"");
        }
        out.push('>');
    };
    let coordinates = |out: &mut String, coords: &[Coord]| {
        out.push_str("<coordinates>");
        for (k, c) in coords.iter().enumerate() {
            if k > 0 {
                out.push(' ');
            }
            let _ = write!(out, "{},{}", c.x, c.y);
        }
        out.push_str("</coordinates>");
    };
    let collection = |out: &mut String, items: Vec<Geometry>| {
        open(out, "MultiGeometry");
        for item in items {
            write_kml(out, &item, false);
        }
        out.push_str("</MultiGeometry>");
    };
    match geometry {
        Geometry::Point(p) => {
            open(out, "Point");
            coordinates(out, &[p.0]);
            out.push_str("</Point>");
        }
        Geometry::Line(l) => write_kml(out, &LineString::from(*l).into(), top),
        Geometry::LineString(l) => {
            open(out, "LineString");
            coordinates(out, &l.0);
            out.push_str("</LineString>");
        }
        Geometry::Polygon(p) => {
            open(out, "Polygon");
            out.push_str("<outerBoundaryIs><LinearRing>");
            coordinates(out, &p.exterior().0);
            out.push_str("</LinearRing></outerBoundaryIs>");
            for interior in p.interiors() {
                out.push_str("<innerBoundaryIs><LinearRing>");
                coordinates(out, &interior.0);
                out.push_str("</LinearRing></innerBoundaryIs>");
            }
            out.push_str("</Polygon>");
        }
        Geometry::Rect(r) => write_kml(out, &r.to_polygon().into(), top),
        Geometry::Triangle(t) => write_kml(out, &t.to_polygon().into(), top),
        Geometry::MultiPoint(m) => collection(out, m.iter().map(|p| (*p).into()).collect()),
        Geometry::MultiLineString(m) => {
            collection(out, m.iter().map(|l| l.clone().into()).collect());
        }
        Geometry::MultiPolygon(m) => {
            collection(out, m.iter().map(|p| p.clone().into()).collect());
        }
        Geometry::GeometryCollection(c) => collection(out, c.0.clone()),
    }
}

/// The reference system a GML literal's `srsName` names, CRS84 when it names none, and
/// `None` when it names one this engine does not know.
pub(super) fn gml_system(srs: Option<&str>) -> Option<Crs> {
    match srs {
        None => Some(Crs::Crs84),
        Some(name) => Crs::from_uri(name.trim()).or_else(|| {
            // GML's older spelling: http://www.opengis.net/gml/srs/epsg.xml#27700
            let code = name
                .trim()
                .strip_prefix("http://www.opengis.net/gml/srs/epsg.xml#")?;
            Crs::from_uri(&format!("EPSG:{code}"))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reader_takes_the_subset_and_refuses_the_rest() {
        let e = parse_xml(
            r#"<?xml version="1.0"?><!-- a note --><g:A xmlns:g="urn:x" k='v &amp; w'><B>1 &lt; 2</B><![CDATA[<raw>]]><C/></g:A>"#,
        )
        .expect("parses");
        assert_eq!(e.name, "A");
        assert_eq!(e.attribute("k"), Some("v & w"));
        assert_eq!(e.child("B").map(Element::text).as_deref(), Some("1 < 2"));
        assert_eq!(e.text(), "<raw>");
        assert!(e.child("C").is_some());
        assert!(
            parse_xml("<!DOCTYPE a [<!ENTITY x 'y'>]><a>&x;</a>").is_none(),
            "no DTD"
        );
        assert!(parse_xml("<a><b></a></b>").is_none(), "mismatched");
        assert!(parse_xml("<a>&unknown;</a>").is_none());
        assert!(parse_xml("<a></a><b></b>").is_none(), "two roots");
        let deep = format!("{}{}", "<a>".repeat(65), "</a>".repeat(65));
        assert!(parse_xml(&deep).is_none(), "nesting is capped");
        let wide = format!(
            "<a {}/>",
            (0..33)
                .map(|i| format!("x{i}='1'"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        assert!(parse_xml(&wide).is_none(), "attributes are capped");
    }

    #[test]
    fn gml_3_2_geometries_read_as_wkt() {
        let ns = r#"xmlns:gml="http://www.opengis.net/gml/3.2""#;
        let read = |body: &str| gml_to_wkt(body).expect("reads");
        assert_eq!(
            read(&format!(
                r#"<gml:Point {ns} srsName="http://www.opengis.net/def/crs/EPSG/0/27700"><gml:pos>530000 180000</gml:pos></gml:Point>"#
            )),
            (
                Some("http://www.opengis.net/def/crs/EPSG/0/27700".to_owned()),
                "POINT(530000 180000)".to_owned()
            )
        );
        assert_eq!(
            read(&format!(r#"<gml:LineString {ns}><gml:posList srsDimension="3">0 0 1 2 2 3</gml:posList></gml:LineString>"#)).1,
            "LINESTRING Z(0 0 1, 2 2 3)"
        );
        assert_eq!(
            read(&format!(r"<gml:Polygon {ns}><gml:exterior><gml:LinearRing><gml:posList>0 0 4 0 4 4 0 0</gml:posList></gml:LinearRing></gml:exterior><gml:interior><gml:LinearRing><gml:pos>1 1</gml:pos><gml:pos>2 1</gml:pos><gml:pos>2 2</gml:pos><gml:pos>1 1</gml:pos></gml:LinearRing></gml:interior></gml:Polygon>")).1,
            "POLYGON((0 0, 4 0, 4 4, 0 0), (1 1, 2 1, 2 2, 1 1))"
        );
        assert_eq!(
            read(&format!(r"<gml:MultiSurface {ns}><gml:surfaceMember><gml:Polygon><gml:exterior><gml:LinearRing><gml:posList>0 0 1 0 1 1 0 0</gml:posList></gml:LinearRing></gml:exterior></gml:Polygon></gml:surfaceMember></gml:MultiSurface>")).1,
            "MULTIPOLYGON(((0 0, 1 0, 1 1, 0 0)))"
        );
        assert_eq!(
            read(&format!(r"<gml:Envelope {ns}><gml:lowerCorner>0 0</gml:lowerCorner><gml:upperCorner>2 1</gml:upperCorner></gml:Envelope>")).1,
            "POLYGON((0 0, 2 0, 2 1, 0 1, 0 0))"
        );
        assert_eq!(read("").1, "GEOMETRYCOLLECTION EMPTY", "an empty literal");
    }

    #[test]
    fn gml_2_reads_too() {
        let (_, wkt) = gml_to_wkt(
            r#"<gml:Polygon xmlns:gml="http://www.opengis.net/gml"><gml:outerBoundaryIs><gml:LinearRing><gml:coordinates>0,0 3,0 3,3 0,0</gml:coordinates></gml:LinearRing></gml:outerBoundaryIs></gml:Polygon>"#,
        )
        .expect("reads");
        assert_eq!(wkt, "POLYGON((0 0, 3 0, 3 3, 0 0))");
        let (_, wkt) = gml_to_wkt(
            r#"<gml:MultiLineString xmlns:gml="http://www.opengis.net/gml"><gml:lineStringMember><gml:LineString><gml:coordinates>0,0 1,1</gml:coordinates></gml:LineString></gml:lineStringMember></gml:MultiLineString>"#,
        )
        .expect("reads");
        assert_eq!(wkt, "MULTILINESTRING((0 0, 1 1))");
    }

    #[test]
    fn kml_reads_as_crs84_wkt() {
        let ns = r#"xmlns="http://www.opengis.net/kml/2.2""#;
        assert_eq!(
            kml_to_wkt(&format!(
                "<Point {ns}><coordinates>-0.1276,51.5072,35</coordinates></Point>"
            ))
            .as_deref(),
            Some("POINT Z(-0.1276 51.5072 35)")
        );
        assert_eq!(
            kml_to_wkt(&format!("<Polygon {ns}><outerBoundaryIs><LinearRing><coordinates>0,0 1,0 1,1 0,0</coordinates></LinearRing></outerBoundaryIs></Polygon>")).as_deref(),
            Some("POLYGON((0 0, 1 0, 1 1, 0 0))")
        );
        assert_eq!(
            kml_to_wkt(&format!("<Placemark {ns}><name>x</name><MultiGeometry><Point><coordinates>1,2</coordinates></Point><LineString><coordinates>0,0 1,1</coordinates></LineString></MultiGeometry></Placemark>")).as_deref(),
            Some("GEOMETRYCOLLECTION(POINT(1 2), LINESTRING(0 0, 1 1))")
        );
    }

    #[test]
    fn srs_names_in_their_several_spellings() {
        assert_eq!(gml_system(None), Some(Crs::Crs84));
        assert_eq!(
            gml_system(Some("EPSG:27700")),
            Some(Crs::BritishNationalGrid)
        );
        assert_eq!(
            gml_system(Some("http://www.opengis.net/gml/srs/epsg.xml#27700")),
            Some(Crs::BritishNationalGrid)
        );
        assert_eq!(gml_system(Some("urn:ogc:def:crs:EPSG::2154")), None);
    }

    fn wkt_term(text: &str) -> Term {
        Literal::new_typed_literal(text.to_owned(), super::super::WKT_LITERAL).into()
    }

    #[test]
    fn as_gml_writes_each_profile_in_the_literals_own_system() {
        let grid = wkt_term("<http://www.opengis.net/def/crs/EPSG/0/27700> POINT(530000 180000)");
        let gml = |t: &Term, p: &str| match geof_as_gml(&[
            t.clone(),
            Literal::new_simple_literal(p).into(),
        ]) {
            Some(Term::Literal(l)) => l.value().to_owned(),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            gml(&grid, "3.2"),
            r#"<gml:Point xmlns:gml="http://www.opengis.net/gml/3.2" srsName="http://www.opengis.net/def/crs/EPSG/0/27700"><gml:pos>530000 180000</gml:pos></gml:Point>"#
        );
        let square = wkt_term("POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))");
        assert!(gml(&square, "2.1.2").contains("<gml:outerBoundaryIs><gml:LinearRing><gml:coordinates>0,0 1,0 1,1 0,1 0,0</gml:coordinates>"));
        assert!(gml(&square, "3.1.1")
            .starts_with(r#"<gml:Polygon xmlns:gml="http://www.opengis.net/gml" "#));
        assert_eq!(
            geof_as_gml(&[square, Literal::new_simple_literal("4.0").into()]),
            None,
            "an unknown profile"
        );
    }

    #[test]
    fn what_as_gml_writes_reads_back_the_same() {
        for text in [
            "POINT(1 2)",
            "LINESTRING(0 0, 1 1, 2 0)",
            "POLYGON((0 0, 4 0, 4 4, 0 4, 0 0), (1 1, 2 1, 2 2, 1 1))",
            "MULTIPOINT((0 0), (1 1))",
            "MULTILINESTRING((0 0, 1 1), (2 2, 3 3))",
            "MULTIPOLYGON(((0 0, 1 0, 1 1, 0 0)), ((2 2, 3 2, 3 3, 2 2)))",
            "GEOMETRYCOLLECTION(POINT(0 0), LINESTRING(0 0, 1 1))",
        ] {
            let term = wkt_term(text);
            let original = extract_geometry(&term).expect("reads");
            for profile in ["3.2", "3.1.1", "2.1.2"] {
                let Some(Term::Literal(gml)) =
                    geof_as_gml(&[term.clone(), Literal::new_simple_literal(profile).into()])
                else {
                    panic!("{text} {profile}");
                };
                let back = extract_geometry(&gml.into())
                    .unwrap_or_else(|| panic!("{text} {profile} reads back"));
                assert_eq!(back, original, "{text} in {profile}");
            }
            let Some(Term::Literal(kml)) = geof_as_kml(std::slice::from_ref(&term)) else {
                panic!("{text} as KML");
            };
            let back = extract_geometry(&kml.into()).expect("KML reads back");
            // KML has no multi-types, so a multi-geometry comes back as a collection of
            // its members: the same shapes.
            assert_eq!(
                geo::CoordsIter::coords_iter(&back).collect::<Vec<_>>(),
                geo::CoordsIter::coords_iter(&original).collect::<Vec<_>>(),
                "{text} as KML"
            );
        }
    }
}
