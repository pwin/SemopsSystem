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
//! - **Every quad before the first mistake** is kept, in every format but JSON-LD (below).
//! - **N-Triples and N-Quads** recover at the next line.
//! - **Turtle and TriG** recover at the next statement, inside a graph block in the same
//!   graph. A short string left open (`"` or `'`) ends at its line, and recovery resumes on
//!   the next; only a long one (`"""` or `'''`), which may hold line breaks, runs to the end
//!   of the file. The recovery is the workspace's own copy of oxttl (`vendor/oxttl`):
//!   upstream lost the statement after a mistake found at a statement's `.` (an object left
//!   out), read the statements after a mistake inside a graph block into the default graph,
//!   and let a short string left open swallow the rest of the document.
//! - **RDF/XML** stops at its first mistake, because after one the XML structure is no longer
//!   known and what its parser reads past it can hang a property on the wrong subject. The
//!   mistake is placed at the tag it was found in; a document cut short, which the XML reader
//!   would let pass, is placed at the innermost element it leaves open.
//! - **JSON-LD** stops at a mistake in the JSON. Its parser hands over a node only once its
//!   top-level object has closed, so in a document that is one object wrapping `@graph`, a
//!   mistake loses every quad; in a top-level array, the objects before it are kept. A
//!   JSON-LD mistake in well-formed JSON (a `@language` that is not a string) is reported
//!   and the rest is read, but its parser gives it no place, so it is at line 0, column 0.
//!
//! Each mistake is reported with its place, but for that last kind.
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
    if format == RdfFormat::RdfXml {
        let mut parsed = Parsed::default();
        let pairs = rdf_xml(text, base, &mut parsed)?;
        parsed.prefixes = crate::prefixes::in_document_order(format, text, pairs);
        stable_blank_nodes(&mut parsed.quads);
        return Ok(parsed);
    }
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

/// RDF/XML up to its first mistake, with the place of that mistake; the prefixes it declares
/// are returned for [`crate::prefixes::in_document_order`].
///
/// Read with oxrdfxml itself rather than through oxrdfio, for the byte position its parser
/// has reached when it fails: oxrdfio passes the error on without one. That position is just
/// past the tag the parser failed in, so the mistake is placed on the whole tag.
fn rdf_xml(
    text: &[u8],
    base: Option<&str>,
    parsed: &mut Parsed,
) -> Result<Vec<(String, String)>, String> {
    let mut parser = oxrdfxml::RdfXmlParser::new();
    if let Some(base) = base {
        parser = parser
            .with_base_iri(base)
            .map_err(|e| format!("base <{base}>: {e}"))?;
    }
    let mut reader = parser.for_slice(text);
    let mut failed = false;
    while let Some(result) = reader.next() {
        match result {
            Ok(triple) => parsed.quads.push(triple.in_graph(GraphName::DefaultGraph)),
            Err(error) => {
                let end = offset(reader.buffer_position(), text);
                let start = if end > 0 && text[end - 1] == b'>' {
                    text[..end].iter().rposition(|&b| b == b'<').unwrap_or(end)
                } else {
                    end
                };
                parsed.issues.push(Issue {
                    message: error.to_string(),
                    start: position(text, start),
                    end: position(text, end),
                });
                failed = true;
                break;
            }
        }
    }
    if !failed {
        parsed.issues.extend(unclosed(text));
    }
    Ok(reader
        .prefixes()
        .map(|(prefix, namespace)| (prefix.to_owned(), namespace.to_owned()))
        .collect())
}

/// The innermost element a document leaves open at its end, as an issue on its opening tag.
///
/// The XML reader under oxrdfxml reaches the end of the text without complaint while
/// elements are still open, so a document cut short would otherwise read as whole. Only
/// asked of a document the RDF/XML parser found no mistake in.
fn unclosed(text: &[u8]) -> Option<Issue> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_reader(text);
    let mut open: Vec<(String, usize, usize)> = Vec::new();
    loop {
        let start = offset(reader.buffer_position(), text);
        match reader.read_event() {
            Ok(Event::Start(tag)) => open.push((
                String::from_utf8_lossy(tag.name().as_ref()).into_owned(),
                start,
                offset(reader.buffer_position(), text),
            )),
            Ok(Event::End(_)) => {
                open.pop();
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            // Not one the RDF/XML parser let through, but if it is, say nothing rather than
            // guess at its place.
            Err(_) => return None,
        }
    }
    let (name, start, end) = open.pop()?;
    let more = match open.len() {
        0 => String::new(),
        1 => " (nor is the element around it)".to_owned(),
        n => format!(" (nor are the {n} elements around it)"),
    };
    Some(Issue {
        message: format!("<{name}> is never closed: the document ends first{more}"),
        start: position(text, start),
        end: position(text, end),
    })
}

/// A parser's byte position, as an index into `text`.
fn offset(position: u64, text: &[u8]) -> usize {
    usize::try_from(position).map_or(text.len(), |at| at.min(text.len()))
}

/// The zero-based line and column of the byte at `offset`, the column counted in characters,
/// as the Turtle parser counts it.
fn position(text: &[u8], offset: usize) -> (u64, u64) {
    let before = &text[..offset];
    let line_start = before
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |at| at + 1);
    let line = before.split(|&b| b == b'\n').count() - 1;
    let column = String::from_utf8_lossy(&before[line_start..])
        .chars()
        .count();
    (
        u64::try_from(line).unwrap_or(u64::MAX),
        u64::try_from(column).unwrap_or(u64::MAX),
    )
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
        // pwin/SemopsSystem#92: an object left out is found at the `.`, and the statement
        // after it was lost too.
        let (found, issues) = subjects(
            RdfFormat::Turtle,
            b"<urn:a> <urn:p> <urn:b> .
<urn:bad> <urn:p> .
<urn:next> <urn:p> <urn:o> .
<urn:last> <urn:p> <urn:o> .
",
        );
        assert_eq!(found, ["<urn:a>", "<urn:next>", "<urn:last>"]);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].start, (1, 18), "at the `.`");
        // And in TriG, the statement after it stays in its graph, with no second error at
        // the block's `}`.
        let parsed = parse_tolerantly(
            b"<urn:g> {\n  <urn:bad> <urn:p> .\n  <urn:next> <urn:p> <urn:o> .\n}\n",
            RdfFormat::TriG,
            None,
        )
        .expect("parses");
        let found: Vec<String> = parsed
            .quads
            .iter()
            .map(|q| format!("{} {}", q.subject, q.graph_name))
            .collect();
        assert_eq!(found, ["<urn:next> <urn:g>"]);
        assert_eq!(parsed.issues.len(), 1, "{:?}", parsed.issues);
        // pwin/SemopsSystem#101: a short string left open swallowed the rest of the
        // document, every later quote pairing with the wrong partner.
        let (found, issues) = subjects(
            RdfFormat::Turtle,
            b"<urn:a> <urn:p> <urn:o> .
<urn:c> <urn:p> \"oops .
<urn:d> <urn:p> <urn:o> .
<urn:e> <urn:p> \"fine\" .
<urn:f> <urn:p> <urn:o> .
",
        );
        assert_eq!(found, ["<urn:a>", "<urn:d>", "<urn:e>", "<urn:f>"]);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(
            issues[0].start,
            (1, 23),
            "at the end of the open string's line"
        );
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
    fn rdf_xml_stops_at_its_first_mistake_and_places_it_on_the_tag() {
        // The report in pwin/SemopsSystem#91: past the misspelt end tag, the parser hung
        // ex:b's two properties on ex:a.
        let text = br#"<?xml version="1.0"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="http://example.org/t#">
  <rdf:Description rdf:about="http://example.org/t#a">
    <ex:p>one</ex:p>
  </rdf:Descriptio>
  <rdf:Description rdf:about="http://example.org/t#b">
    <ex:p>two</ex:p>
    <ex:q rdf:resource="http://example.org/t#c"/>
  </rdf:Description>
</rdf:RDF>"#;
        let parsed = parse_tolerantly(text, RdfFormat::RdfXml, None).expect("parses");
        let found: Vec<String> = parsed.quads.iter().map(ToString::to_string).collect();
        assert_eq!(
            found,
            ["<http://example.org/t#a> <http://example.org/t#p> \"one\""],
            "only what came before the mistake"
        );
        assert_eq!(parsed.issues.len(), 1, "{:?}", parsed.issues);
        let issue = &parsed.issues[0];
        assert_eq!(
            (issue.start, issue.end),
            ((4, 2), (4, 19)),
            "the whole of `</rdf:Descriptio>`: {issue:?}"
        );
        assert!(issue.message.contains("</rdf:Descriptio>"), "{issue:?}");
        assert_eq!(
            parsed.prefixes.first().map(|(p, _)| p.as_str()),
            Some("rdf"),
            "the prefixes are still read"
        );
    }

    #[test]
    fn an_rdf_xml_mistake_in_a_well_formed_tag_is_placed_on_that_tag() {
        let text = "<?xml version=\"1.0\"?>\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"urn:a\">\n    <zz:value>x</zz:value>\n  </rdf:Description>\n</rdf:RDF>";
        let parsed = parse_tolerantly(text.as_bytes(), RdfFormat::RdfXml, None).expect("parses");
        assert_eq!(parsed.quads, []);
        assert_eq!(
            parsed.issues.len(),
            1,
            "no second, spurious one: {:?}",
            parsed.issues
        );
        assert_eq!(
            (parsed.issues[0].start, parsed.issues[0].end),
            ((3, 4), (3, 14)),
            "`<zz:value>`: {:?}",
            parsed.issues[0]
        );
    }

    #[test]
    fn an_rdf_xml_document_cut_short_is_a_mistake_at_what_it_leaves_open() {
        let text = "<?xml version=\"1.0\"?>\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"urn:a\">\n    <rdf:value>x</rdf:value>\n";
        let parsed = parse_tolerantly(text.as_bytes(), RdfFormat::RdfXml, None).expect("parses");
        assert_eq!(parsed.quads.len(), 1, "what was read is kept");
        assert_eq!(parsed.issues.len(), 1, "{:?}", parsed.issues);
        let issue = &parsed.issues[0];
        assert_eq!(issue.start, (2, 2), "at `<rdf:Description …>`: {issue:?}");
        assert!(
            issue.message.contains("<rdf:Description>") && issue.message.contains("around it"),
            "{issue:?}"
        );
        // And a whole document has no such issue.
        let whole = format!("{text}  </rdf:Description>\n</rdf:RDF>\n");
        assert_eq!(
            parse_tolerantly(whole.as_bytes(), RdfFormat::RdfXml, None)
                .expect("parses")
                .issues,
            []
        );
    }

    #[test]
    fn an_rdf_xml_column_counts_characters() {
        let text = "<?xml version=\"1.0\"?>\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"urn:\u{e9}\u{e9}\"></rdf:Descriptio>";
        let parsed = parse_tolerantly(text.as_bytes(), RdfFormat::RdfXml, None).expect("parses");
        let issue = &parsed.issues[0];
        let line = text.lines().nth(1).expect("two lines");
        let byte = line.find("</rdf:Descriptio>").expect("there");
        assert_eq!(
            issue.start,
            (
                1,
                u64::try_from(line[..byte].chars().count()).expect("small")
            ),
            "two characters fewer than bytes: {issue:?}"
        );
    }

    #[test]
    fn json_ld_stops_at_a_json_mistake_keeping_the_closed_top_level_objects() {
        let json = |text: &str| {
            parse_tolerantly(
                text.as_bytes(),
                RdfFormat::JsonLd {
                    profile: oxrdfio::JsonLdProfileSet::default(),
                },
                None,
            )
            .expect("parses")
        };
        // In a top-level array, the objects before the mistake are kept.
        let parsed = json(
            "[{\"@id\": \"urn:a\", \"urn:p\": \"one\"},
{\"@id\": \"urn:b\" \"urn:p\": \"two\"},
{\"@id\": \"urn:c\", \"urn:p\": \"three\"}]",
        );
        let found: Vec<String> = parsed.quads.iter().map(|q| q.subject.to_string()).collect();
        assert_eq!(found, ["<urn:a>"]);
        assert_eq!(parsed.issues.len(), 1, "{:?}", parsed.issues);
        assert_eq!(
            parsed.issues[0].start,
            (1, 16),
            "at the second key: {:?}",
            parsed.issues[0]
        );
        // In one object wrapping `@graph`, nothing is handed over before it closes.
        let parsed = json(
            "{\"@graph\": [{\"@id\": \"urn:a\", \"urn:p\": \"one\"},
{\"@id\": \"urn:b\" \"urn:p\": \"two\"}]}",
        );
        assert_eq!((parsed.quads.len(), parsed.issues.len()), (0, 1));
    }

    #[test]
    fn positions_count_from_zero() {
        let parsed = parse_tolerantly(b"\"x\" <urn:p> <urn:o> .\n", RdfFormat::NTriples, None)
            .expect("parses");
        let issue = &parsed.issues[0];
        assert_eq!(
            (issue.start, issue.message.contains("line 1")),
            ((0, 0), true),
            "{issue:?}"
        );
    }

    #[test]
    fn n_triples_and_n_quads_read_rdf_1_2s_version_directive() {
        // It was refused as a triple with no subject, though both RDF 1.2 grammars define it.
        for format in [RdfFormat::NTriples, RdfFormat::NQuads] {
            let parsed = parse_tolerantly(
                b"VERSION \"1.2\"\n<urn:a> <urn:p> <urn:o> .\n",
                format,
                None,
            )
            .expect("parses");
            assert_eq!(
                (parsed.quads.len(), parsed.issues.len()),
                (1, 0),
                "{format:?}: {:?}",
                parsed.issues
            );
        }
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
