//! Units of measure: the unit IRIs `geof:distance`, `buffer`, `length`, `area` and
//! `perimeter` accept, from three vocabularies (pwin/SemopsSystem#99).
//!
//! `spargeo` reads OGC's spellings alone (`…/uom/OGC/1.0/metre` and the like), so a unit from
//! QUDT, the vocabulary GeoSPARQL 1.1 recommends (§10.3: "The recommended vocabulary for units
//! of measurement for GeoSPARQL is the Quantities, Units, Dimensions and Types (QUDT)
//! ontology but others may be used, as long as they are well-described"), was an invalid
//! argument: in a `BIND` it left the variable unbound, and in a `FILTER` it removed the row,
//! with nothing to say why. These are OGC's units, QUDT's and EPSG's, each with the number of
//! SI base units (metre, square metre, radian) it holds.
//!
//! A unit not listed here is still an invalid argument, and the function errors (§10.9.1),
//! as does a unit of the wrong kind, such as an area unit for a length. Units may be given as
//! IRIs or as `xsd:anyURI` literals.

use oxrdf::Term;

/// What a unit measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dimension {
    /// Measured in metres.
    Length,
    /// Measured in square metres.
    Area,
    /// Measured in radians.
    Angle,
}

/// OGC's units of measure.
pub const OGC: &str = "http://www.opengis.net/def/uom/OGC/1.0/";
/// QUDT's units (QUDT 2 and later).
pub const QUDT: &str = "http://qudt.org/vocab/unit/";
/// EPSG's units of measure.
pub const EPSG: &str = "http://www.opengis.net/def/uom/EPSG/0/";

const DEGREE: f64 = std::f64::consts::PI / 180.0;

/// Every unit: its namespace, its local name, what it measures, and the SI base units (m,
/// m² or rad) in one of it. QUDT's figures are its `qudt:conversionMultiplier`s; EPSG's
/// codes are its unit-of-measure table's.
pub const UNITS: &[(&str, &str, Dimension, f64)] = &[
    // OGC, in the British spellings and, as Apache Jena accepts, the US ones.
    (OGC, "metre", Dimension::Length, 1.0),
    (OGC, "meter", Dimension::Length, 1.0),
    (OGC, "kilometre", Dimension::Length, 1000.0),
    (OGC, "kilometer", Dimension::Length, 1000.0),
    (OGC, "square_metre", Dimension::Area, 1.0),
    (OGC, "square_meter", Dimension::Area, 1.0),
    (OGC, "square_kilometre", Dimension::Area, 1_000_000.0),
    (OGC, "square_kilometer", Dimension::Area, 1_000_000.0),
    (OGC, "degree", Dimension::Angle, DEGREE),
    (OGC, "radian", Dimension::Angle, 1.0),
    // QUDT.
    (QUDT, "M", Dimension::Length, 1.0),
    (QUDT, "KiloM", Dimension::Length, 1000.0),
    (QUDT, "CentiM", Dimension::Length, 0.01),
    (QUDT, "MilliM", Dimension::Length, 0.001),
    (QUDT, "FT", Dimension::Length, 0.3048),
    (QUDT, "IN", Dimension::Length, 0.0254),
    (QUDT, "YD", Dimension::Length, 0.9144),
    (QUDT, "MI", Dimension::Length, 1609.344),
    (QUDT, "MI_N", Dimension::Length, 1852.0),
    (QUDT, "M2", Dimension::Area, 1.0),
    (QUDT, "CentiM2", Dimension::Area, 0.0001),
    (QUDT, "KiloM2", Dimension::Area, 1_000_000.0),
    (QUDT, "HA", Dimension::Area, 10_000.0),
    (QUDT, "FT2", Dimension::Area, 0.092_903_04),
    (QUDT, "AC", Dimension::Area, 4_046.856_422_4),
    (QUDT, "MI2", Dimension::Area, 2_589_988.110_336),
    (QUDT, "DEG", Dimension::Angle, DEGREE),
    (QUDT, "RAD", Dimension::Angle, 1.0),
    // EPSG.
    (EPSG, "9001", Dimension::Length, 1.0),
    (EPSG, "9036", Dimension::Length, 1000.0),
    (EPSG, "9002", Dimension::Length, 0.3048),
    (EPSG, "9093", Dimension::Length, 1609.344),
    (EPSG, "9030", Dimension::Length, 1852.0),
    (EPSG, "9101", Dimension::Angle, 1.0),
    (EPSG, "9102", Dimension::Angle, DEGREE),
    (EPSG, "9122", Dimension::Angle, DEGREE),
];

/// What the unit `iri` measures, and the SI base units in one of it.
#[must_use]
pub fn unit(iri: &str) -> Option<(Dimension, f64)> {
    UNITS
        .iter()
        .find(|(namespace, local, ..)| iri.strip_prefix(namespace) == Some(local))
        .map(|&(_, _, dimension, factor)| (dimension, factor))
}

/// The SI base units in one of the unit `term` names, if it is a unit of `dimension`.
pub(super) fn factor(term: &Term, dimension: Dimension) -> Option<f64> {
    let (found, factor) = unit(super::extract_units_iri(term)?)?;
    (found == dimension).then_some(factor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxrdf::{Literal, NamedNode};

    #[test]
    fn each_vocabulary_names_the_metre() {
        for iri in [
            "http://www.opengis.net/def/uom/OGC/1.0/metre",
            "http://qudt.org/vocab/unit/M",
            "http://www.opengis.net/def/uom/EPSG/0/9001",
        ] {
            assert_eq!(unit(iri), Some((Dimension::Length, 1.0)), "{iri}");
        }
    }

    #[test]
    fn a_unit_of_the_wrong_kind_or_unknown_is_refused() {
        let m2 = Term::from(NamedNode::new_unchecked("http://qudt.org/vocab/unit/M2"));
        assert_eq!(factor(&m2, Dimension::Area), Some(1.0));
        assert_eq!(factor(&m2, Dimension::Length), None);
        let furlong = Term::from(NamedNode::new_unchecked("http://qudt.org/vocab/unit/FUR"));
        assert_eq!(factor(&furlong, Dimension::Length), None);
        // A prefix of a known name is not that name.
        assert_eq!(unit("http://qudt.org/vocab/unit/"), None);
        assert_eq!(unit("http://qudt.org/vocab/unit/MI_NX"), None);
    }

    #[test]
    fn a_unit_may_be_an_any_uri_literal() {
        let literal = Term::from(Literal::new_typed_literal(
            "http://qudt.org/vocab/unit/KiloM",
            oxrdf::vocab::xsd::ANY_URI,
        ));
        assert_eq!(factor(&literal, Dimension::Length), Some(1000.0));
    }

    #[test]
    fn every_name_is_listed_once() {
        let mut seen = std::collections::HashSet::new();
        for (namespace, local, ..) in UNITS {
            assert!(
                seen.insert(format!("{namespace}{local}")),
                "{namespace}{local}"
            );
        }
    }
}
