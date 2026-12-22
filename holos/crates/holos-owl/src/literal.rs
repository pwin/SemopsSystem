//! Literals as OWL 2 reads them: whether one is in its datatype's lexical space, and a key
//! two literals share exactly when they denote the same value.
//!
//! The bounds use these to check data (an ill-typed literal, two values of a functional data
//! property), and so does HOLOS's OWL 2 RL closure, which has to compare literals by value where
//! the OWL 2 RL/RDF rules would write `owl:sameAs` and `owl:differentFrom` between them, which
//! RDF cannot hold.

use crate::vocab::*;
use oxrdf::{Literal, NamedNode};

/// The datatype a literal has in OWL 2: a language-tagged string is an `rdf:PlainLiteral`.
pub(crate) fn literal_datatype(v: &Literal) -> NamedNode {
    match (v.language(), v.direction()) {
        (Some(_), Some(_)) => NamedNode::new_unchecked(RDF_DIR_LANG_STRING),
        (Some(_), None) => NamedNode::new_unchecked(RDF_PLAIN_LITERAL),
        _ => v.datatype().into_owned(),
    }
}

macro_rules! xsd {
    ($local:literal) => {
        concat!("http://www.w3.org/2001/XMLSchema#", $local)
    };
}

/// A datatype's parent in the XSD and OWL 2 datatype hierarchy.
pub(crate) fn datatype_parent(t: &str) -> &'static str {
    match t {
        OWL_RATIONAL => return OWL_REAL,
        RDF_PLAIN_LITERAL | OWL_REAL => return RDFS_LITERAL,
        _ => {}
    }
    let Some(local) = t.strip_prefix(XSD) else {
        return RDFS_LITERAL;
    };
    match local {
        "byte" => xsd!("short"),
        "short" => xsd!("int"),
        "int" => xsd!("long"),
        "long" | "nonNegativeInteger" | "nonPositiveInteger" => xsd!("integer"),
        "integer" => xsd!("decimal"),
        "decimal" => OWL_RATIONAL,
        "unsignedByte" => xsd!("unsignedShort"),
        "unsignedShort" => xsd!("unsignedInt"),
        "unsignedInt" => xsd!("unsignedLong"),
        "unsignedLong" | "positiveInteger" => xsd!("nonNegativeInteger"),
        "negativeInteger" => xsd!("nonPositiveInteger"),
        "NCName" => xsd!("Name"),
        "Name" | "NMTOKEN" | "language" => xsd!("token"),
        "token" => xsd!("normalizedString"),
        "normalizedString" => XSD_STRING,
        "string" => RDF_PLAIN_LITERAL,
        "dateTimeStamp" => xsd!("dateTime"),
        _ => RDFS_LITERAL,
    }
}

/// A datatype's ancestors, `rdfs:Literal` last.
pub(crate) fn datatype_supers(t: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut cur = t;
    while cur != RDFS_LITERAL {
        let next = datatype_parent(cur);
        out.push(next);
        cur = next;
    }
    out
}

/// The value-space family of a datatype, for telling disjoint datatypes apart; `None` for
/// `rdfs:Literal` and for datatypes outside the OWL 2 datatype map.
pub(crate) fn family(t: &str) -> Option<&'static str> {
    match t {
        OWL_REAL | OWL_RATIONAL => return Some("number"),
        RDF_PLAIN_LITERAL | RDF_LANG_STRING => return Some("string"),
        RDF_XML_LITERAL => return Some("XML"),
        _ => {}
    }
    let local = t.strip_prefix(XSD)?;
    Some(match local {
        "decimal" | "integer" | "nonNegativeInteger" | "nonPositiveInteger" | "positiveInteger"
        | "negativeInteger" | "long" | "int" | "short" | "byte" | "unsignedLong"
        | "unsignedInt" | "unsignedShort" | "unsignedByte" => "number",
        "double" => "double",
        "float" => "float",
        "string" | "normalizedString" | "token" | "language" | "Name" | "NCName" | "NMTOKEN" => {
            "string"
        }
        "boolean" => "boolean",
        "dateTime" | "dateTimeStamp" => "dateTime",
        "anyURI" => "anyURI",
        "hexBinary" => "hexBinary",
        "base64Binary" => "base64Binary",
        _ => return None,
    })
}

/// Whether two datatypes have no value in common, by family.
pub(crate) fn disjoint_datatypes(a: &str, b: &str) -> bool {
    matches!((family(a), family(b)), (Some(x), Some(y)) if x != y)
}

pub(crate) fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn decimal_lexical(s: &str) -> bool {
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    match s.split_once('.') {
        Some((a, b)) => {
            (a.is_empty() || digits(a))
                && (b.is_empty() || digits(b))
                && !(a.is_empty() && b.is_empty())
        }
        None => digits(s),
    }
}

/// Why a literal is not in its datatype's lexical space, for the datatypes checked here;
/// `None` when it is, or when its datatype is not checked.
#[must_use]
pub fn ill_typed(v: &Literal) -> Option<&'static str> {
    let local = v.datatype().as_str().strip_prefix(XSD)?;
    let s = v.value().trim();
    match local {
        "integer" | "long" | "int" | "short" | "byte" | "nonNegativeInteger"
        | "nonPositiveInteger" | "positiveInteger" | "negativeInteger" | "unsignedLong"
        | "unsignedInt" | "unsignedShort" | "unsignedByte" => {
            if !digits(s.strip_prefix(['+', '-']).unwrap_or(s)) {
                return Some("not an integer");
            }
            let Ok(n) = s.parse::<i128>() else {
                // Longer than i128 holds: in range only for the unbounded types.
                let unbounded = matches!(
                    local,
                    "integer"
                        | "nonNegativeInteger"
                        | "positiveInteger"
                        | "nonPositiveInteger"
                        | "negativeInteger"
                );
                return (!unbounded).then_some("out of the datatype's range");
            };
            let (lo, hi): (i128, i128) = match local {
                "long" => (i64::MIN.into(), i64::MAX.into()),
                "int" => (i32::MIN.into(), i32::MAX.into()),
                "short" => (i16::MIN.into(), i16::MAX.into()),
                "byte" => (i8::MIN.into(), i8::MAX.into()),
                "nonNegativeInteger" => (0, i128::MAX),
                "positiveInteger" => (1, i128::MAX),
                "nonPositiveInteger" => (i128::MIN, 0),
                "negativeInteger" => (i128::MIN, -1),
                "unsignedLong" => (0, u64::MAX.into()),
                "unsignedInt" => (0, u32::MAX.into()),
                "unsignedShort" => (0, u16::MAX.into()),
                "unsignedByte" => (0, u8::MAX.into()),
                _ => (i128::MIN, i128::MAX),
            };
            (n < lo || n > hi).then_some("out of the datatype's range")
        }
        "decimal" => (!decimal_lexical(s)).then_some("not a decimal"),
        "double" | "float" => {
            let number = || {
                let (mantissa, exponent) = match s.find(['e', 'E']) {
                    Some(i) => (&s[..i], Some(&s[i + 1..])),
                    None => (s, None),
                };
                decimal_lexical(mantissa)
                    && exponent.is_none_or(|e| digits(e.strip_prefix(['+', '-']).unwrap_or(e)))
            };
            let ok = matches!(s, "INF" | "+INF" | "-INF" | "NaN") || number();
            (!ok).then_some("not a floating-point number")
        }
        "boolean" => (!matches!(s, "true" | "false" | "1" | "0")).then_some("not a boolean"),
        "dateTime" | "dateTimeStamp" => {
            let shape = s.len() >= 19 && s.find('T').is_some_and(|t| t >= 10);
            let tail = &s[s.len().saturating_sub(6)..];
            let zoned = s.ends_with('Z') || tail.starts_with(['+', '-']);
            if !shape {
                Some("not a date-time")
            } else if local == "dateTimeStamp" && !zoned {
                Some("a dateTimeStamp needs a time zone")
            } else {
                None
            }
        }
        _ => None,
    }
}

/// A literal's value, as a key two literals share exactly when they are the same value.
#[must_use]
pub fn value_key(v: &Literal) -> String {
    let t = literal_datatype(v);
    let s = v.value().trim();
    match family(t.as_str()) {
        Some("number") => {
            let (neg, rest) = match s.as_bytes().first() {
                Some(b'-') => (true, &s[1..]),
                Some(b'+') => (false, &s[1..]),
                _ => (false, s),
            };
            let (int, frac) = rest.split_once('.').unwrap_or((rest, ""));
            let int = int.trim_start_matches('0');
            let frac = frac.trim_end_matches('0');
            let body = match (int.is_empty(), frac.is_empty()) {
                (true, true) => "0".to_owned(),
                (_, true) => int.to_owned(),
                (true, false) => format!("0.{frac}"),
                (false, false) => format!("{int}.{frac}"),
            };
            if neg && body != "0" {
                format!("number:-{body}")
            } else {
                format!("number:{body}")
            }
        }
        Some(f @ ("double" | "float")) => match s.parse::<f64>() {
            Ok(0.0) => format!("{f}:0"),
            Ok(x) => format!("{f}:{x}"),
            Err(_) => format!("{f}:{s}"),
        },
        Some("boolean") => format!("boolean:{}", matches!(s, "true" | "1")),
        Some("dateTime") => match s.parse::<oxsdatatypes::DateTime>() {
            // With a time zone, the instant: one instant written in two zones is one value.
            Ok(d) if d.timezone_offset().is_some() => {
                match d.adjust(Some(oxsdatatypes::TimezoneOffset::UTC)) {
                    Some(utc) => format!("dateTime:{utc}"),
                    None => format!("dateTime:{s}"),
                }
            }
            // Without one, it is not on the timeline, and is compared as written, canonically.
            Ok(d) => format!("dateTime-local:{d}"),
            Err(_) => format!("dateTime:{s}"),
        },
        Some("string") => format!(
            "string:{}@{}",
            v.value(),
            v.language().unwrap_or("").to_ascii_lowercase()
        ),
        _ => format!("{}|{}", t.as_str(), v.value()),
    }
}

/// Whether a value's datatype is `t` or below it.
pub(crate) fn value_in(v: &Literal, t: &NamedNode) -> bool {
    let d = literal_datatype(v);
    d == *t || datatype_supers(d.as_str()).contains(&t.as_str())
}
