//! RDF Dataset Canonicalization, RDFC-1.0 (W3C Recommendation, 21 May 2024): a dataset's
//! canonical N-Quads, and a hash of them, the same for the same dataset however its blank
//! nodes were labelled and in whatever order its statements came (pwin/SemopsSystem#55).
//!
//! A closure with OWL restrictions is full of blank nodes, whose labels change from one parse
//! to the next, so a hash of a serialisation changes too, and a lock built on one cannot hold.
//! The canonical form relabels the blank nodes by the algorithm (`_:c14n0`, `_:c14n1`, …),
//! writes each statement in canonical N-Quads, and sorts the lines; its hash is a hash of the
//! dataset.
//!
//! The relabelling is oxrdf's RDFC-1.0 (`Dataset::canonicalize` with
//! `CanonicalizationAlgorithm::Rdfc10`); the canonical N-Quads are written here, to the
//! canonical form of RDF 1.2 N-Quads, which is what the W3C `rdf-canon` suite expects. The
//! module's tests run that suite.
//!
//! RDFC-1.0 is defined for RDF 1.1. A dataset with an RDF 1.2 triple term is refused, as the
//! specification does not yet say how one is canonicalised.
//!
//! RDFC-1.0 asks an implementation to guard against "poison" datasets, built so that the
//! algorithm takes exponential time. oxrdf has no such guard, so the bound is a time limit
//! instead: [`canonical_nquads_within`] gives up after it, and the command line uses that.

use oxrdf::dataset::{CanonicalizationAlgorithm, CanonicalizationHashAlgorithm};
use oxrdf::{Dataset, GraphNameRef, QuadRef, TermRef};
use sha2::Digest;
use std::fmt::Write as _;
use std::time::Duration;

/// The hash function RDFC-1.0 uses, and that the dataset's hash is taken with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hash {
    /// SHA-256, the specification's default.
    #[default]
    Sha256,
    /// SHA-384.
    Sha384,
}

impl Hash {
    /// The name as the command line takes it: `sha256` or `sha384`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().replace('-', "").as_str() {
            "sha256" => Some(Self::Sha256),
            "sha384" => Some(Self::Sha384),
            _ => None,
        }
    }

    /// `sha256` or `sha384`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Sha256 => "sha256",
            Self::Sha384 => "sha384",
        }
    }

    fn algorithm(self) -> CanonicalizationHashAlgorithm {
        match self {
            Self::Sha256 => CanonicalizationHashAlgorithm::Sha256,
            Self::Sha384 => CanonicalizationHashAlgorithm::Sha384,
        }
    }
}

/// Why a dataset could not be canonicalised.
#[derive(Debug, thiserror::Error)]
pub enum CanonicalError {
    /// The dataset has an RDF 1.2 triple term, which RDFC-1.0 does not define.
    #[error(
        "RDFC-1.0 is defined for RDF 1.1, and this dataset has an RDF 1.2 triple term ({0}): \
         how one is canonicalised is not specified yet"
    )]
    TripleTerm(String),
    /// The algorithm ran past the time limit: a poison dataset, or a very large one.
    #[error(
        "canonicalisation did not finish within {0:?}: the dataset may be one built to make \
         RDFC-1.0 take exponential time (a poison dataset), or it is very large"
    )]
    TimedOut(Duration),
}

/// The canonical N-Quads of `quads`, blank nodes relabelled by RDFC-1.0 with `hash`, one
/// statement per line, sorted, each line ending with a line feed.
///
/// # Errors
///
/// [`CanonicalError::TripleTerm`] for a dataset with an RDF 1.2 triple term.
pub fn canonical_nquads<'a>(
    quads: impl IntoIterator<Item = QuadRef<'a>>,
    hash: Hash,
) -> Result<String, CanonicalError> {
    let mut dataset = Dataset::new();
    for quad in quads {
        if let TermRef::Triple(t) = quad.object {
            return Err(CanonicalError::TripleTerm(format!("<<( {t} )>>")));
        }
        dataset.insert(quad);
    }
    dataset.canonicalize(CanonicalizationAlgorithm::Rdfc10 {
        hash_algorithm: hash.algorithm(),
    });
    let mut lines: Vec<String> = dataset.iter().map(line).collect();
    lines.sort_unstable();
    lines.dedup();
    Ok(lines.concat())
}

/// [`canonical_nquads`], giving up after `limit`. The work runs on a thread of its own, which
/// is left to finish on its own if it runs over: Rust cannot stop a thread, so a caller that
/// gives up should exit soon after, as the command line does.
///
/// # Errors
///
/// As [`canonical_nquads`], and [`CanonicalError::TimedOut`].
pub fn canonical_nquads_within(
    quads: Vec<oxrdf::Quad>,
    hash: Hash,
    limit: Duration,
) -> Result<String, CanonicalError> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(canonical_nquads(
            quads.iter().map(oxrdf::Quad::as_ref),
            hash,
        ));
    });
    receive
        .recv_timeout(limit)
        .unwrap_or(Err(CanonicalError::TimedOut(limit)))
}

/// The hash of a canonical N-Quads document, in lowercase hexadecimal.
#[must_use]
pub fn digest(nquads: &str, hash: Hash) -> String {
    let bytes = match hash {
        Hash::Sha256 => sha2::Sha256::digest(nquads.as_bytes()).to_vec(),
        Hash::Sha384 => sha2::Sha384::digest(nquads.as_bytes()).to_vec(),
    };
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// One statement in canonical N-Quads, with its line feed.
fn line(quad: QuadRef<'_>) -> String {
    let mut out = String::new();
    term(&mut out, quad.subject.into());
    out.push(' ');
    term(&mut out, quad.predicate.into());
    out.push(' ');
    term(&mut out, quad.object);
    match quad.graph_name {
        GraphNameRef::DefaultGraph => {}
        GraphNameRef::NamedNode(n) => {
            out.push(' ');
            term(&mut out, n.into());
        }
        GraphNameRef::BlankNode(b) => {
            out.push(' ');
            term(&mut out, b.into());
        }
    }
    out.push_str(" .\n");
    out
}

fn term(out: &mut String, t: TermRef<'_>) {
    match t {
        TermRef::NamedNode(n) => {
            out.push('<');
            out.push_str(n.as_str());
            out.push('>');
        }
        TermRef::BlankNode(b) => {
            out.push_str("_:");
            out.push_str(b.as_str());
        }
        TermRef::Literal(l) => {
            out.push('"');
            for c in l.value().chars() {
                match c {
                    '\u{8}' => out.push_str("\\b"),
                    '\t' => out.push_str("\\t"),
                    '\n' => out.push_str("\\n"),
                    '\u{c}' => out.push_str("\\f"),
                    '\r' => out.push_str("\\r"),
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\u{0}'..='\u{1f}' | '\u{7f}' => {
                        let _ = write!(out, "\\u{:04X}", u32::from(c));
                    }
                    _ => out.push(c),
                }
            }
            out.push('"');
            if let Some(language) = l.language() {
                out.push('@');
                out.push_str(language);
            } else if l.datatype() != oxrdf::vocab::xsd::STRING {
                out.push_str("^^<");
                out.push_str(l.datatype().as_str());
                out.push('>');
            }
        }
        // Refused before canonicalisation; unreachable here.
        TermRef::Triple(t) => {
            let _ = write!(out, "<<( {t} )>>");
        }
    }
}
