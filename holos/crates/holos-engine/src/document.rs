//! A document read whole and tolerantly: every quad that parses, every syntax error with
//! where it is, and the prefixes in the order the document declares them.
//!
//! What an editor needs from a parser, and not what a loader needs. A loader should refuse a
//! malformed document outright, and [`crate::Engine::bulk_load`] does. An editor showing that
//! document needs the opposite: one mistake on line 40 must not blank out the outline,
//! completion and diagnostics for the other 399 lines.
//!
//! How much survives a mistake depends on the mistake and the format, and was measured:
//!
//! - **Every quad before the first mistake** is kept, in every format.
//! - **N-Triples and N-Quads** recover at the next line.
//! - **Turtle and TriG** recover at the next statement from many mistakes (an undeclared
//!   prefix, a bad statement inside a graph), but not all: a statement missing its object
//!   takes the next statement with it, and a string left open runs to the end of the file.
//! - **RDF/XML and JSON-LD** stop at their first mistake.
//!
//! Each mistake is reported with its place.
//!
//! Positions are zero-based lines and columns, as editors and the language server protocol
//! count them; the parser's own messages count from one.

use oxrdf::{BlankNode, GraphName, NamedOrBlankNode, Quad, Term, Triple};
use oxrdfio::{RdfFormat, RdfParser};
use std::collections::{HashMap, HashSet};

/// At most this many syntax errors are kept. A document past it is not a document with
/// mistakes in it, and reporting the thousand-and-first helps nobody.
pub const MAX_ISSUES: usize = 1000;

/// One syntax error, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// The parser's message.
    pub message: String,
    /// Where it starts: zero-based line and column.
    pub start: (u64, u64),
    /// Where it ends: zero-based line and column.
    pub end: (u64, u64),
}

/// A document as read.
#[derive(Debug, Default)]
pub struct Parsed {
    /// Every quad that parsed, in document order.
    pub quads: Vec<Quad>,
    /// The prefixes the document declares, in the order it first declares them.
    pub prefixes: Vec<(String, String)>,
    /// Every syntax error, up to [`MAX_ISSUES`].
    pub issues: Vec<Issue>,
}

/// Reads `text` as `format`, keeping going past syntax errors where the format allows.
///
/// # Errors
///
/// Only for a base that is not an IRI: everything wrong with the document itself is an
/// [`Issue`].
pub fn parse_tolerantly(
    text: &[u8],
    format: RdfFormat,
    base: Option<&str>,
) -> Result<Parsed, String> {
    let mut parser = RdfParser::from_format(format);
    if let Some(base) = base {
        parser = parser
            .with_base_iri(base)
            .map_err(|e| format!("base <{base}>: {e}"))?;
    }
    let mut reader = parser.for_slice(text);
    let mut parsed = Parsed::default();
    for result in reader.by_ref() {
        match result {
            Ok(quad) => parsed.quads.push(quad),
            // A slice has no I/O to fail, so every error is the document's.
            Err(error) => {
                let (start, end) = error.location().map_or(((0, 0), (0, 0)), |range| {
                    (
                        (range.start.line, range.start.column),
                        (range.end.line, range.end.column),
                    )
                });
                parsed.issues.push(Issue {
                    message: error.to_string(),
                    start,
                    end,
                });
                if parsed.issues.len() >= MAX_ISSUES {
                    break;
                }
            }
        }
    }
    let pairs = reader
        .prefixes()
        .map(|(prefix, namespace)| (prefix.to_owned(), namespace.to_owned()))
        .collect();
    drop(reader);
    parsed.prefixes = crate::prefixes::in_document_order(format, text, pairs);
    stable_blank_nodes(&mut parsed.quads);
    Ok(parsed)
}

/// The parser's own blank node ids, renamed `b0`, `b1`, … in order of first appearance, so
/// that the same text parses to the same ids every time.
///
/// A labelled blank node (`_:x`) keeps its label; an anonymous one (`[ … ]`, a collection's
/// cells, a reifier) gets a random 128-bit id from the parser, different on every parse,
/// which made an editor renumber them itself to keep a view steady. A new id skips any
/// label the document uses, so the two never meet.
///
/// Which ids are the parser's is read from their form, lowercase hex of 25 characters or
/// more, because `oxrdf` stores an authored label that happens to be hex the same way. A
/// document label of that form is renamed too: consistently, so the graph is unchanged and
/// only the label differs.
fn stable_blank_nodes(quads: &mut [Quad]) {
    let mut authored = HashSet::new();
    for quad in quads.iter() {
        authored_in(&quad.subject.clone().into(), &mut authored);
        authored_in(&quad.object, &mut authored);
        if let GraphName::BlankNode(b) = &quad.graph_name {
            authored_in(&b.clone().into(), &mut authored);
        }
    }
    let mut renamer = Renamer {
        names: HashMap::new(),
        authored,
        next: 0,
    };
    for quad in quads.iter_mut() {
        quad.subject = renamer.subject(&quad.subject);
        quad.object = renamer.term(&quad.object);
        if let GraphName::BlankNode(b) = &quad.graph_name {
            quad.graph_name = renamer.node(b).into();
        }
    }
}

/// Whether a blank node's id is one the parser made rather than one the document wrote.
fn generated(node: &BlankNode) -> bool {
    let id = node.as_str();
    id.len() >= 25
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// The document's own blank node labels in `term`, into `out`.
fn authored_in(term: &Term, out: &mut HashSet<String>) {
    match term {
        Term::BlankNode(b) if !generated(b) => {
            out.insert(b.as_str().to_owned());
        }
        Term::Triple(t) => {
            authored_in(&t.subject.clone().into(), out);
            authored_in(&t.object, out);
        }
        _ => {}
    }
}

/// The renaming in progress: each parser id's new name, the labels to keep clear of, and the
/// next number to try.
struct Renamer {
    names: HashMap<String, BlankNode>,
    authored: HashSet<String>,
    next: usize,
}

impl Renamer {
    fn node(&mut self, node: &BlankNode) -> BlankNode {
        if !generated(node) {
            return node.clone();
        }
        if let Some(name) = self.names.get(node.as_str()) {
            return name.clone();
        }
        let name = loop {
            let candidate = format!("b{}", self.next);
            self.next += 1;
            if !self.authored.contains(&candidate) {
                break BlankNode::new_unchecked(candidate);
            }
        };
        self.names.insert(node.as_str().to_owned(), name.clone());
        name
    }

    fn subject(&mut self, subject: &NamedOrBlankNode) -> NamedOrBlankNode {
        match subject {
            NamedOrBlankNode::BlankNode(b) => self.node(b).into(),
            named @ NamedOrBlankNode::NamedNode(_) => named.clone(),
        }
    }

    fn term(&mut self, term: &Term) -> Term {
        match term {
            Term::BlankNode(b) => self.node(b).into(),
            Term::Triple(t) => Term::Triple(Box::new(Triple::new(
                self.subject(&t.subject),
                t.predicate.clone(),
                self.term(&t.object),
            ))),
            other => other.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_document_reads_whole_with_its_prefixes_in_order() {
        let parsed = parse_tolerantly(
            b"@prefix z: <urn:z#> .\n@prefix a: <urn:a#> .\nz:s a:p a:o .\n",
            RdfFormat::Turtle,
            None,
        )
        .expect("parses");
        assert_eq!(parsed.quads.len(), 1);
        assert_eq!(parsed.issues, []);
        assert_eq!(
            parsed.prefixes,
            vec![
                ("z".to_owned(), "urn:z#".to_owned()),
                ("a".to_owned(), "urn:a#".to_owned())
            ],
            "the order the document declares them, not by name"
        );
    }

    #[test]
    fn the_quads_before_a_mistake_are_kept() {
        let text = b"<urn:a> <urn:p> <urn:b> .
<urn:c> <urn:p> \"open .
";
        let parsed = parse_tolerantly(text, RdfFormat::Turtle, None).expect("parses");
        assert_eq!(parsed.quads.len(), 1);
        assert_eq!(parsed.issues.len(), 1);
    }

    #[test]
    fn statements_after_a_mistake_are_still_read_where_the_parser_recovers() {
        let subjects = |format, text: &[u8]| {
            let parsed = parse_tolerantly(text, format, None).expect("parses");
            let found: Vec<String> = parsed.quads.iter().map(|q| q.subject.to_string()).collect();
            (found, parsed.issues)
        };
        // An undeclared prefix in Turtle.
        let (found, issues) = subjects(
            RdfFormat::Turtle,
            b"<urn:a> <urn:p> <urn:b> .
ex:c <urn:p> <urn:x> .
<urn:d> <urn:p> <urn:e> .
",
        );
        assert_eq!(found, ["<urn:a>", "<urn:d>"]);
        assert_eq!(
            issues[0].start,
            (1, 0),
            "line 2, column 1, counted from zero"
        );
        // A bad line in N-Triples.
        let (found, issues) = subjects(
            RdfFormat::NTriples,
            b"<urn:a> <urn:p> <urn:b> .
<urn:c> <urn:p> .
<urn:d> <urn:p> <urn:e> .
",
        );
        assert_eq!(found, ["<urn:a>", "<urn:d>"]);
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn anonymous_blank_nodes_get_the_same_ids_on_every_parse() {
        // `_:b0` is the document's own, so the first anonymous node is not given it.
        let text = b"<urn:a> <urn:p> [ <urn:q> _:x ] . _:b0 <urn:r> ( 1 2 ) . <urn:c> <urn:said> <<( _:x <urn:p> [] )>> .";
        let ids = || -> Vec<String> {
            parse_tolerantly(text, RdfFormat::Turtle, None)
                .expect("parses")
                .quads
                .iter()
                .flat_map(|q| [q.subject.to_string(), q.object.to_string()])
                .filter(|t| t.contains("_:"))
                .collect()
        };
        let first = ids();
        assert_eq!(first, ids(), "the same text, the same ids");
        let joined = first.join(" ");
        assert!(
            joined.contains("_:x") && joined.contains("_:b0"),
            "authored labels kept: {joined}"
        );
        assert!(
            joined.contains("_:b1"),
            "the first anonymous node skips b0: {joined}"
        );
        assert!(
            !first.iter().any(|t| t.trim_start_matches("_:").len() >= 25),
            "no random ids left: {joined}"
        );
    }

    #[test]
    fn positions_count_from_zero() {
        let parsed =
            parse_tolerantly(b"VERSION \"9\"\n", RdfFormat::NTriples, None).expect("parses");
        let issue = &parsed.issues[0];
        assert_eq!(
            (issue.start, issue.message.contains("line 1")),
            ((0, 0), true),
            "{issue:?}"
        );
    }

    #[test]
    fn a_bad_base_is_the_only_error() {
        assert!(parse_tolerantly(b"", RdfFormat::Turtle, Some("not an iri")).is_err());
        assert!(parse_tolerantly(b"garbage", RdfFormat::Turtle, None)
            .expect("an issue, not an error")
            .issues
            .len()
            .eq(&1));
    }
}
