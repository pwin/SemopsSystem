//! The order a document declares its prefixes in.
//!
//! The parsers keep the prefixes they read in a `HashMap`, so `prefixes()` came back in an
//! order that changed from run to run, and a module written back out with them made a noisy
//! diff. The parser stays the authority on which prefixes there are and what they map to;
//! this only finds where each is first declared, from the bytes the parser reads, as they
//! stream past.
//!
//! For Turtle, TriG and N3 it finds `@prefix p:` and `PREFIX p:` (any case), outside
//! strings, IRIs and comments. A word that only looks like the keyword can only name a
//! prefix the document has already declared, since a prefix must be declared before it is
//! used, so it never moves a first declaration earlier. For RDF/XML it finds `xmlns:p=` and
//! `xmlns=`. Other formats have no order to recover, and the prefixes are sorted by name.

use std::collections::HashMap;
use std::io::Read;

/// Where each prefix was first declared, in order.
#[derive(Default)]
pub(crate) struct Scanner {
    kind: Kind,
    state: State,
    /// The word being read in [`State::Normal`], up to a few bytes past the longest keyword.
    word: Vec<u8>,
    /// The prefix name being read after a keyword.
    name: Vec<u8>,
    order: HashMap<String, usize>,
    /// RDF/XML only: the namespace being read for `name`.
    value: Vec<u8>,
    /// RDF/XML only: each `xmlns:p="…"` (and `xmlns="…"`, as `""`), first declaration
    /// first. The RDF/XML parser reports no prefixes, so these are the prefixes there.
    declared: Vec<(String, String)>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Kind {
    #[default]
    Other,
    Turtle,
    RdfXml,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Normal,
    Comment,
    Iri,
    /// A string: its quote, whether it is long (`"""`), and how many closing quotes a long
    /// one has seen in a row.
    Str {
        quote: u8,
        long: bool,
        run: u8,
    },
    /// The byte after a backslash in a string.
    Escape {
        quote: u8,
        long: bool,
    },
    /// One quote seen: a short string, unless a second follows.
    OneQuote(u8),
    /// Two of a quote seen: an empty short string, or the start of a long one.
    TwoQuotes(u8),
    /// After a keyword, before the name.
    AfterKeyword,
    /// Reading the name up to its `:`.
    Name,
    /// RDF/XML: after an `xmlns` name, waiting for `=`.
    XmlEquals,
    /// RDF/XML: after `=`, waiting for the quote.
    XmlQuote,
    /// RDF/XML: reading the namespace up to its closing quote.
    XmlValue(u8),
}

impl Scanner {
    pub(crate) fn new(format: oxrdfio::RdfFormat) -> Self {
        let kind = match format {
            oxrdfio::RdfFormat::Turtle | oxrdfio::RdfFormat::TriG | oxrdfio::RdfFormat::N3 => {
                Kind::Turtle
            }
            oxrdfio::RdfFormat::RdfXml => Kind::RdfXml,
            _ => Kind::Other,
        };
        Self {
            kind,
            ..Self::default()
        }
    }

    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        match self.kind {
            Kind::Turtle => bytes.iter().for_each(|&b| self.turtle(b)),
            Kind::RdfXml => bytes.iter().for_each(|&b| self.xml(b)),
            Kind::Other => {}
        }
    }

    fn found(&mut self, name: &[u8]) {
        let next = self.order.len();
        self.order
            .entry(String::from_utf8_lossy(name).into_owned())
            .or_insert(next);
    }

    fn turtle(&mut self, b: u8) {
        self.state = match self.state {
            State::Comment => {
                if b == b'\n' || b == b'\r' {
                    State::Normal
                } else {
                    State::Comment
                }
            }
            State::Iri => {
                if b == b'>' {
                    State::Normal
                } else {
                    State::Iri
                }
            }
            State::Escape { quote, long } => State::Str {
                quote,
                long,
                run: 0,
            },
            State::OneQuote(quote) => {
                if b == quote {
                    State::TwoQuotes(quote)
                } else {
                    // A short string's first byte, read as one.
                    self.state = State::Str {
                        quote,
                        long: false,
                        run: 0,
                    };
                    return self.turtle(b);
                }
            }
            State::TwoQuotes(quote) => {
                if b == quote {
                    State::Str {
                        quote,
                        long: true,
                        run: 0,
                    }
                } else {
                    // `""` was an empty string; this byte is read afresh.
                    self.state = State::Normal;
                    return self.turtle(b);
                }
            }
            State::Str { quote, long, run } => {
                if b == b'\\' {
                    State::Escape { quote, long }
                } else if b == quote {
                    if !long || run == 2 {
                        State::Normal
                    } else {
                        State::Str {
                            quote,
                            long,
                            run: run + 1,
                        }
                    }
                } else if !long && (b == b'\n' || b == b'\r') {
                    State::Normal
                } else {
                    State::Str {
                        quote,
                        long,
                        run: 0,
                    }
                }
            }
            State::AfterKeyword => {
                if b.is_ascii_whitespace() {
                    State::AfterKeyword
                } else if b == b':' {
                    // The empty prefix.
                    self.found(b"");
                    State::Normal
                } else {
                    self.name.clear();
                    self.name.push(b);
                    State::Name
                }
            }
            State::Name => {
                if b == b':' {
                    let name = std::mem::take(&mut self.name);
                    self.found(&name);
                    State::Normal
                } else if b.is_ascii_whitespace() || self.name.len() > 1024 {
                    State::Normal
                } else {
                    self.name.push(b);
                    State::Name
                }
            }
            // With RDF/XML's states, which a Turtle scan never enters.
            State::Normal | State::XmlEquals | State::XmlQuote | State::XmlValue(_) => {
                self.normal(b)
            }
        };
    }

    fn normal(&mut self, b: u8) -> State {
        let word_byte = b.is_ascii_alphanumeric() || b == b'@' || b == b'_' || b == b'-';
        if word_byte {
            if self.word.len() < 16 {
                self.word.push(b);
            }
            return State::Normal;
        }
        let keyword = self.word == b"@prefix" || self.word.eq_ignore_ascii_case(b"prefix");
        self.word.clear();
        match b {
            b'#' => State::Comment,
            b'<' => State::Iri,
            b'"' | b'\'' => State::OneQuote(b),
            _ if keyword && b.is_ascii_whitespace() => State::AfterKeyword,
            _ => State::Normal,
        }
    }

    /// `xmlns:p=` and `xmlns=`, wherever they appear: only names the parser reports are
    /// kept, so one inside a comment can at worst order a declared prefix by an earlier
    /// mention.
    fn xml(&mut self, b: u8) {
        match self.state {
            State::Name => {
                if b == b'=' || b.is_ascii_whitespace() {
                    let name = self.name.clone();
                    self.found(&name);
                    self.state = if b == b'=' {
                        State::XmlQuote
                    } else {
                        State::XmlEquals
                    };
                } else if self.name.len() > 1024 {
                    self.state = State::Normal;
                } else {
                    self.name.push(b);
                }
                return;
            }
            State::XmlEquals => {
                self.state = match b {
                    b'=' => State::XmlQuote,
                    _ if b.is_ascii_whitespace() => State::XmlEquals,
                    _ => State::Normal,
                };
                return;
            }
            State::XmlQuote => {
                self.state = match b {
                    b'"' | b'\'' => {
                        self.value.clear();
                        State::XmlValue(b)
                    }
                    _ if b.is_ascii_whitespace() => State::XmlQuote,
                    _ => State::Normal,
                };
                return;
            }
            State::XmlValue(quote) => {
                if b == quote {
                    let name = String::from_utf8_lossy(&self.name).into_owned();
                    if !self.declared.iter().any(|(n, _)| *n == name) {
                        let value = String::from_utf8_lossy(&self.value).into_owned();
                        self.declared.push((name, value));
                    }
                    self.state = State::Normal;
                } else if self.value.len() > 4096 {
                    // Not a namespace anyone writes; and the scan must stay bounded.
                    self.state = State::Normal;
                } else {
                    self.value.push(b);
                }
                return;
            }
            _ => {}
        }
        if self.word.len() == 5 && self.word == b"xmlns" {
            self.word.clear();
            match b {
                b':' => {
                    self.name.clear();
                    self.state = State::Name;
                    return;
                }
                b'=' => {
                    self.found(b"");
                    self.name.clear();
                    self.state = State::XmlQuote;
                    return;
                }
                _ => {}
            }
        }
        if b.is_ascii_alphanumeric() {
            self.word.push(b);
            if self.word.len() > 5 {
                self.word.remove(0);
            }
        } else {
            self.word.clear();
        }
    }

    /// `pairs` in the order their prefixes were first declared; any the scan did not see,
    /// and every one for a format with no order, after them, by name.
    ///
    /// For RDF/XML, whose parser reports no prefixes, the declarations the scan read are
    /// the prefixes when the parser gave none.
    pub(crate) fn order(&self, mut pairs: Vec<(String, String)>) -> Vec<(String, String)> {
        if pairs.is_empty() && self.kind == Kind::RdfXml {
            return self.declared.clone();
        }
        pairs.sort_by(|(a, _), (b, _)| {
            let key = |p: &String| self.order.get(p).copied().unwrap_or(usize::MAX);
            key(a).cmp(&key(b)).then_with(|| a.cmp(b))
        });
        pairs
    }
}

/// A reader that shows the scanner every byte the parser reads.
pub(crate) struct Tee<'a, R> {
    pub(crate) inner: R,
    pub(crate) scanner: &'a mut Scanner,
}

impl<R: Read> Read for Tee<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.scanner.feed(&buf[..n]);
        Ok(n)
    }
}

/// `pairs`, a document's prefixes as its parser reports them, in the order the document
/// first declares them; any the scan did not see, and every one for a format with no order,
/// after them, by name. For a caller that has the whole document in hand.
#[must_use]
pub fn in_document_order(
    format: oxrdfio::RdfFormat,
    document: &[u8],
    pairs: Vec<(String, String)>,
) -> Vec<(String, String)> {
    let mut scanner = Scanner::new(format);
    scanner.feed(document);
    scanner.order(pairs)
}

/// The prefixes a document declares, read through to its end, where they are all known, in
/// the order it first declares them.
///
/// The parser keeps them in a `HashMap`, so its order changed from run to run; the order is
/// recovered from the bytes the parser reads, as they stream past.
///
/// # Errors
///
/// The parser's message, for a document that does not parse or a base that is not an IRI.
pub fn declared(
    format: oxrdfio::RdfFormat,
    reader: impl Read,
    base: Option<&str>,
) -> Result<Vec<(String, String)>, String> {
    let mut scanner = Scanner::new(format);
    let mut parser = oxrdfio::RdfParser::from_format(format);
    if let Some(base) = base {
        parser = parser
            .with_base_iri(base)
            .map_err(|e| format!("base <{base}>: {e}"))?;
    }
    let mut parser = parser.for_reader(Tee {
        inner: reader,
        scanner: &mut scanner,
    });
    for quad in parser.by_ref() {
        quad.map_err(|e| e.to_string())?;
    }
    let pairs = parser
        .prefixes()
        .map(|(prefix, namespace)| (prefix.to_owned(), namespace.to_owned()))
        .collect();
    drop(parser);
    Ok(scanner.order(pairs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(format: oxrdfio::RdfFormat, text: &str, names: &[&str]) -> Vec<String> {
        let mut s = Scanner::new(format);
        // In small pieces, so a keyword or a name split across reads is still found.
        for chunk in text.as_bytes().chunks(3) {
            s.feed(chunk);
        }
        let pairs = names
            .iter()
            .map(|n| ((*n).to_owned(), String::new()))
            .collect();
        s.order(pairs).into_iter().map(|(p, _)| p).collect()
    }

    const TTL: oxrdfio::RdfFormat = oxrdfio::RdfFormat::Turtle;

    #[test]
    fn document_order_both_spellings() {
        let text = "@prefix zz: <http://z/> .\nPREFIX aa: <http://a/>\nprefix : <http://e/>\n@prefix mm: <http://m/> .\n";
        assert_eq!(
            order(TTL, text, &["aa", "", "mm", "zz"]),
            ["zz", "aa", "", "mm"]
        );
    }

    #[test]
    fn strings_iris_and_comments_are_skipped() {
        let text = r#"# @prefix a: <http://not-here/> .
<http://s> <http://p> '@prefix a: <http://not/> .' , '''
@prefix a: <x> .''' , "" , ''.
@prefix b: <http://b/> .
b:x b:says "@prefix a: <http://not/> ." ; b:long """
@prefix a: <x> ." still a string
""" ; b:empty "" ; b:iri <http://h/#@prefix> .
@prefix a: <http://a/> .
"#;
        assert_eq!(order(TTL, text, &["a", "b"]), ["b", "a"]);
    }

    #[test]
    fn a_word_that_looks_like_the_keyword_moves_nothing() {
        // `b:prefix` followed by a name: that name was declared before, so its place holds.
        let text = "@prefix c: <http://c/> .\n@prefix b: <http://b/> .\nb:prefix c:x b:o .\n@prefix a: <http://a/> .\n";
        assert_eq!(order(TTL, text, &["a", "b", "c"]), ["c", "b", "a"]);
    }

    #[test]
    fn a_redeclared_prefix_keeps_its_first_place() {
        let text =
            "@prefix b: <http://b/> .\n@prefix a: <http://a/> .\n@prefix b: <http://b2/> .\n";
        assert_eq!(order(TTL, text, &["a", "b"]), ["b", "a"]);
    }

    #[test]
    fn rdf_xml_declarations_in_order() {
        let text = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:z="http://z/" xmlns="http://d/" xmlns:a="http://a/"/>"#;
        assert_eq!(
            order(oxrdfio::RdfFormat::RdfXml, text, &["a", "", "rdf", "z"]),
            ["rdf", "z", "", "a"]
        );
    }

    #[test]
    fn rdf_xml_prefixes_are_read_from_their_declarations() {
        // The RDF/XML parser reports none, so they come from the scan: names, namespaces,
        // the default namespace as "", single or double quotes, and the first declaration of
        // a name kept when a nested element declares it again.
        let text = "<?xml version='1.0'?>
<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"
  xmlns:ex = 'urn:ex:' xmlns=\"http://d/\">
  <rdf:Description rdf:about=\"urn:ex:a\" xmlns:ex=\"urn:other:\"><ex:p>1</ex:p></rdf:Description>
</rdf:RDF>";
        let parsed =
            crate::document::parse_tolerantly(text.as_bytes(), oxrdfio::RdfFormat::RdfXml, None)
                .expect("parses");
        assert_eq!(
            parsed.prefixes,
            vec![
                (
                    "rdf".to_owned(),
                    "http://www.w3.org/1999/02/22-rdf-syntax-ns#".to_owned()
                ),
                ("ex".to_owned(), "urn:ex:".to_owned()),
                (String::new(), "http://d/".to_owned()),
            ]
        );
        assert_eq!(
            declared(oxrdfio::RdfFormat::RdfXml, text.as_bytes(), None).expect("reads"),
            parsed.prefixes,
            "streamed the same as read whole"
        );
    }

    #[test]
    fn a_format_without_order_is_sorted_by_name() {
        assert_eq!(
            order(
                oxrdfio::RdfFormat::JsonLd {
                    profile: oxrdfio::JsonLdProfileSet::empty()
                },
                "{}",
                &["b", "a"]
            ),
            ["a", "b"]
        );
    }
}
