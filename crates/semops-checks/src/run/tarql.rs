//! The TARQL checks, `TQL-001` to `TQL-005`: a review of the `BIND` statements across a
//! folder of TARQL CONSTRUCT queries. A port of the Ontology Quality Suite's
//! `sketch/bind_analysis.py`, rule for rule, so the two report the same rows.
//!
//! A folder of TARQL queries is a program, and like any program it drifts. The same
//! conceptual IRI gets minted in six files, five of them the same way, and nothing errors:
//! each query is valid and produces triples, and the two IRIs simply never join. These checks
//! read the query text, since there is no graph to pattern-match until something is built
//! from it:
//!
//! - `TQL-001`: one target variable bound by structurally different expressions across
//!   files, compared as [`skeleton`]s, so feeding the same template from a differently named
//!   column is not reported and a different template is.
//! - `TQL-002`: a variable named as constructed (`?x_IRI`) used in a CONSTRUCT template and
//!   never bound, so every triple using it is dropped.
//! - `TQL-003`: the same for any other variable, at Info: TARQL binds each CSV column as a
//!   variable, so this is ordinarily a column, and only the CSV header can say.
//! - `TQL-004` and `TQL-005`, the queries in `sparql/tarql/`, which read the BIND facts graph
//!   [`facts`] builds: an `?x_IRI` bound to something other than an IRI, and an `?x_DT` bound
//!   to something other than a typed literal.
//! - `CNF-001` to `CNF-005` over the [`sketch`], what the CONSTRUCT templates build, against the
//!   ontology's declarations: a class or a property the templates use and the ontology never
//!   declares, a domain or range the templates' types break, and a class no template builds.
//!   The suite's sketch stage, and its `prefix_alignment.check_undeclared_terms`.
//!
//! The first three are native code here as in the suite. The facts graph is what lets the
//! other two be query files: the parse (a skeleton, the kind of term an expression yields)
//! is done here and published, and relating the facts is a query. Python parses, SPARQL
//! asks, as the suite puts it.

use super::merge::{self, Finding};
use super::{Error, QueryOutcome, Run};
use oxrdf::vocab::{rdf, xsd};
use oxrdf::{Literal, NamedNode, Triple};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

/// The vocabulary the BIND facts are written in.
pub const TQ: &str = "https://semantechs.co.uk/ontology-quality/tarql/";

/// The namespace the facts' nodes are named in: a query's file name, then the place in it.
pub const TQD: &str = "https://semantechs.co.uk/ontology-quality/tarql/data/";

/// The suffixes that say a variable is built, not read from a column: the convention
/// `TQL-002` and `TQL-003` are told apart by.
pub const CONSTRUCTED_SUFFIXES: [&str; 4] = ["_IRI", "_iri", "_URI", "_uri"];

/// The extensions of the query files a folder is read for: the suite's `*.sparql`, `*.rq`,
/// `*.tarql` and `*.tq`.
pub const EXTENSIONS: [&str; 4] = ["sparql", "rq", "tarql", "tq"];

/// The source the native checks' findings carry.
pub const SOURCE: &str = "tarql";

/// The checks that are native code here.
pub const NATIVE: [&str; 3] = ["TQL-001", "TQL-002", "TQL-003"];

#[allow(
    clippy::unwrap_used,
    reason = "constant patterns, compiled by the tests"
)]
fn pattern(source: &str) -> Regex {
    Regex::new(source).unwrap()
}

static VARIABLE: LazyLock<Regex> = LazyLock::new(|| pattern(r"[?$]([A-Za-z_][A-Za-z0-9_]*)"));
static CONSTRUCT_KEYWORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\bCONSTRUCT\b"));
static WHERE_KEYWORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\bWHERE\b"));
static BIND: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\bBIND\s*\("));
static AS_TOKEN: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\(|\)|\bAS\b"));
static CALL_HEAD: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^([A-Za-z_][A-Za-z0-9_.-]*(?::[A-Za-z_][A-Za-z0-9_.-]*)?)\s*\("));
static PREFIX_LINE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?mi)^\s*PREFIX\s+(\w*):\s*<([^>]*)>"));

/// Each `PREFIX name: <namespace>` line in `text`, in order, as the suite's `extract_prefixes`
/// matches them.
pub(crate) fn prefix_lines(text: &str) -> impl Iterator<Item = (String, String)> + '_ {
    PREFIX_LINE
        .captures_iter(text)
        .map(|c| (c[1].to_owned(), c[2].to_owned()))
}

/// The quotes a literal opens with, longest first.
const QUOTES: [&str; 4] = ["\"\"\"", "'''", "\"", "'"];

/// One query file: its path, as given, and its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub path: String,
    pub text: String,
}

/// The query files at `paths`: a file as given, a folder for its `*.sparql`, `*.rq`,
/// `*.tarql` and `*.tq` files (not recursively), in name order. A file given twice is read
/// once.
///
/// # Errors
///
/// If a file cannot be read or is not UTF-8, or a folder holds no query files.
pub fn read(paths: &[&Path]) -> Result<Vec<Source>, Error> {
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for path in paths {
        if path.is_dir() {
            let entries = std::fs::read_dir(path)
                .map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
            let mut found: Vec<std::path::PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_file() && is_query_file(p))
                .collect();
            if found.is_empty() {
                return Err(Error::new(format!(
                    "{}: no query files (*.sparql, *.rq, *.tarql, *.tq) in it",
                    path.display()
                )));
            }
            found.sort();
            files.extend(found);
        } else {
            files.push(path.to_path_buf());
        }
    }
    let mut seen = BTreeSet::new();
    let mut sources = Vec::new();
    for file in files {
        let shown = file.display().to_string().replace('\\', "/");
        if !seen.insert(shown.clone()) {
            continue;
        }
        let bytes = std::fs::read(&file).map_err(|e| Error::new(format!("{shown}: {e}")))?;
        let text =
            String::from_utf8(bytes).map_err(|_| Error::new(format!("{shown}: not UTF-8 text")))?;
        sources.push(Source {
            path: shown,
            text: text
                .strip_prefix('\u{feff}')
                .map(str::to_owned)
                .unwrap_or(text),
        });
    }
    Ok(sources)
}

/// Whether a file name is a query file's, by its extension: what `semops check` routes to
/// the TARQL checks rather than reading as RDF.
#[must_use]
pub fn is_query_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Whitespace as Python's `re` reads `\s` in a text pattern.
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Whether an IRI in angle brackets starts at `chars[at]`, which is `<`.
fn iri_at(chars: &[char], at: usize) -> bool {
    for &c in &chars[at + 1..] {
        match c {
            '>' => return true,
            '<' | '{' | '}' | '|' | '\\' | '^' | '`' | '"' => return false,
            c if is_space(c) => return false,
            _ => {}
        }
    }
    false
}

/// `text` with every `#` comment blanked to spaces, character for character, so every
/// position found in the result is the same position in `text` and line numbers stay true.
///
/// `#` is a comment only outside IRIs and string literals: it is the fragment separator in
/// most namespaces, and TARQL queries build IRIs out of literals that hold one. The suite's
/// `strip_comments`, and the VS Code extension's `stripComments`, against the fixture all
/// three carry (`tests/fixtures/tarql/strip-comments-cases.json`).
#[must_use]
pub fn strip_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let quotes: Vec<Vec<char>> = QUOTES.iter().map(|q| q.chars().collect()).collect();
    let starts = |i: usize, q: &[char]| chars[i..].starts_with(q);
    let n = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<&[char]> = None;
    let mut in_iri = false;
    let mut i = 0;
    while i < n {
        let ch = chars[i];
        if let Some(q) = quote {
            out.push(ch);
            if ch == '\\' && i + 1 < n {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if starts(i, q) {
                out.extend(&chars[i + 1..i + q.len()]);
                i += q.len();
                quote = None;
                continue;
            }
            i += 1;
            continue;
        }
        if in_iri {
            out.push(ch);
            if ch == '>' {
                in_iri = false;
            }
            i += 1;
            continue;
        }
        if ch == '<' && iri_at(&chars, i) {
            in_iri = true;
            out.push(ch);
            i += 1;
            continue;
        }
        if let Some(q) = quotes.iter().find(|q| starts(i, q)) {
            out.extend(q.iter());
            i += q.len();
            quote = Some(q);
            continue;
        }
        if ch == '#' {
            let end = chars[i..]
                .iter()
                .position(|&c| c == '\n')
                .map_or(n, |p| i + p);
            out.extend(std::iter::repeat_n(' ', end - i));
            i = end;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// The position of the bracket closing the one at `start`, ignoring brackets in string
/// literals; `None` when it is never closed.
fn matching(text: &str, start: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i64;
    let mut quote: Option<&[u8]> = None;
    let mut i = start;
    while i < bytes.len() {
        let ch = bytes[i];
        if let Some(q) = quote {
            if ch == b'\\' {
                i += 2;
            } else if bytes[i..].starts_with(q) {
                i += q.len();
                quote = None;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = QUOTES.iter().find(|q| bytes[i..].starts_with(q.as_bytes())) {
            quote = Some(q.as_bytes());
            i += q.len();
            continue;
        }
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// The text inside the braces after each match of `keyword`.
fn blocks<'a>(text: &'a str, keyword: &Regex) -> Vec<&'a str> {
    keyword
        .find_iter(text)
        .filter_map(|m| {
            let brace = m.end() + text[m.end()..].find('{')?;
            let end = matching(text, brace, b'{', b'}')?;
            Some(&text[brace + 1..end])
        })
        .collect()
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The expression with every variable reduced to a bare `?`, and whitespace collapsed: what
/// makes two BINDs the same pattern. Which column feeds a template is an ordinary difference
/// between files; a different template mints a different IRI.
#[must_use]
pub fn skeleton(expression: &str) -> String {
    collapse(&VARIABLE.replace_all(expression, "?"))
}

/// The function whose result is the expression, prefixed or not; `None` for a bare variable
/// or literal, or anything that is not one call wrapping the whole (`f(a) + g(b)`).
#[must_use]
pub fn outermost_call(expression: &str) -> Option<String> {
    let text = expression.trim();
    let head = CALL_HEAD.captures(text)?;
    let open = head.get(0)?.end() - 1;
    let close = matching(text, open, b'(', b')')?;
    (close == text.len() - 1).then(|| head[1].to_owned())
}

/// What kind of term the expression yields, keyed on its outermost call's local name:
/// `IRI`, `TypedLiteral`, `LangLiteral` or `String`, or `None` for "cannot tell from the
/// text". A bare variable may hold anything an earlier BIND gave it, and an unknown function
/// may do anything, so a check reading this never fires on what was not recognised.
#[must_use]
pub fn value_kind(expression: &str) -> Option<&'static str> {
    let text = expression.trim();
    if let Some(call) = outermost_call(text) {
        let local = call.rsplit(':').next().unwrap_or(&call).to_lowercase();
        return match local.as_str() {
            "iri" | "uri" | "expandprefixedname" => Some("IRI"),
            "strdt" => Some("TypedLiteral"),
            "strlang" => Some("LangLiteral"),
            "concat" | "str" | "substr" | "replace" | "ucase" | "lcase" | "strafter"
            | "strbefore" | "encode_for_uri" => Some("String"),
            _ => None,
        };
    }
    if text.starts_with(['"', '\'']) {
        if text.contains("^^") {
            return Some("TypedLiteral");
        }
        let tagged = |quote: char| {
            text.match_indices(quote).any(|(i, _)| {
                text[i + 1..].starts_with('@')
                    && text[i + 2..].starts_with(|c: char| c.is_ascii_alphabetic())
            })
        };
        if tagged('"') || tagged('\'') {
            return Some("LangLiteral");
        }
        return Some("String");
    }
    None
}

/// One `BIND(expression AS ?target)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bind {
    /// The query file's path.
    pub source: String,
    /// The variable, without its `?`.
    pub target: String,
    /// The expression, whitespace collapsed.
    pub expression: String,
    /// The line the `BIND` is on, from 1.
    pub line: usize,
}

impl Bind {
    #[must_use]
    pub fn skeleton(&self) -> String {
        skeleton(&self.expression)
    }
}

/// Every `BIND(expression AS ?target)` in `text`, brackets matched: the expressions nest
/// several calls deep, and a pattern stopping at the first `)` truncates them.
#[must_use]
pub fn binds(text: &str, source: &str) -> Vec<Bind> {
    let mut out = Vec::new();
    for m in BIND.find_iter(text) {
        let open = m.end() - 1;
        let Some(close) = matching(text, open, b'(', b')') else {
            continue;
        };
        let inner = &text[open + 1..close];
        // The last `AS` outside any call.
        let mut split = None;
        let mut depth = 0i64;
        for token in AS_TOKEN.find_iter(inner) {
            match token.as_str() {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ if depth == 0 => split = Some(token),
                _ => {}
            }
        }
        let Some(split) = split else { continue };
        let Some(target) = VARIABLE.captures(&inner[split.end()..]) else {
            continue;
        };
        out.push(Bind {
            source: source.to_owned(),
            target: target[1].to_owned(),
            expression: collapse(&inner[..split.start()]),
            line: text[..m.start()].matches('\n').count() + 1,
        });
    }
    out
}

/// What one query file says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub source: String,
    pub binds: Vec<Bind>,
    /// The variables in its CONSTRUCT templates.
    pub construct_vars: BTreeSet<String>,
    /// The variables in its WHERE clauses.
    pub where_vars: BTreeSet<String>,
    /// Its PREFIX declarations: prefix, without the colon, to namespace.
    pub prefixes: BTreeMap<String, String>,
}

impl Query {
    /// Reads one query's text, comments blanked first.
    #[must_use]
    pub fn parse(source: &Source) -> Self {
        let text = strip_comments(&source.text);
        let vars = |keyword: &Regex| -> BTreeSet<String> {
            blocks(&text, keyword)
                .into_iter()
                .flat_map(|block| VARIABLE.captures_iter(block).map(|c| c[1].to_owned()))
                .collect()
        };
        Self {
            source: source.path.clone(),
            binds: binds(&text, &source.path),
            construct_vars: vars(&CONSTRUCT_KEYWORD),
            where_vars: vars(&WHERE_KEYWORD),
            prefixes: PREFIX_LINE
                .captures_iter(&text)
                .map(|c| (c[1].to_owned(), c[2].to_owned()))
                .collect(),
        }
    }

    /// The variables something binds: a BIND, or a pattern in the WHERE clause.
    #[must_use]
    pub fn bound(&self) -> BTreeSet<&str> {
        self.binds
            .iter()
            .map(|b| b.target.as_str())
            .chain(self.where_vars.iter().map(String::as_str))
            .collect()
    }
}

/// One target variable bound by structurally different expressions across files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drift {
    pub target: String,
    /// Each skeleton, in order, with the BINDs that have it.
    pub variants: Vec<(String, Vec<Bind>)>,
}

impl Drift {
    /// How many files bind the target.
    #[must_use]
    pub fn file_count(&self) -> usize {
        self.variants
            .iter()
            .flat_map(|(_, binds)| binds.iter().map(|b| &b.source))
            .collect::<BTreeSet<_>>()
            .len()
    }
}

/// A CONSTRUCT variable its query never binds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unbound {
    pub source: String,
    pub variable: String,
    /// Whether its name says it is built rather than read from a column.
    pub looks_constructed: bool,
}

/// The review of a set of query files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub queries: Vec<Query>,
    pub drift: Vec<Drift>,
    pub unbound: Vec<Unbound>,
    /// The targets bound in several files, always the same way, with how many files.
    pub consistent: Vec<(String, usize)>,
}

/// Reviews the BINDs across `sources`.
#[must_use]
pub fn analyse(sources: &[Source]) -> Report {
    let mut report = Report {
        queries: sources.iter().map(Query::parse).collect(),
        ..Report::default()
    };
    let mut by_target: BTreeMap<&str, Vec<&Bind>> = BTreeMap::new();
    for bind in report.queries.iter().flat_map(|q| &q.binds) {
        by_target.entry(&bind.target).or_default().push(bind);
    }
    let mut drift = Vec::new();
    let mut consistent = Vec::new();
    for (target, binds) in by_target {
        let files = binds
            .iter()
            .map(|b| &b.source)
            .collect::<BTreeSet<_>>()
            .len();
        if files < 2 {
            continue;
        }
        let mut by_skeleton: BTreeMap<String, Vec<Bind>> = BTreeMap::new();
        for bind in binds {
            by_skeleton
                .entry(bind.skeleton())
                .or_default()
                .push(bind.clone());
        }
        if by_skeleton.len() > 1 {
            drift.push(Drift {
                target: target.to_owned(),
                variants: by_skeleton.into_iter().collect(),
            });
        } else {
            consistent.push((target.to_owned(), files));
        }
    }
    let unbound = report
        .queries
        .iter()
        .flat_map(|q| {
            let bound = q.bound();
            q.construct_vars
                .iter()
                .filter(move |v| !bound.contains(v.as_str()))
                .map(|v| Unbound {
                    source: q.source.clone(),
                    variable: v.clone(),
                    looks_constructed: constructed(v),
                })
        })
        .collect();
    report.drift = drift;
    report.consistent = consistent;
    report.unbound = unbound;
    report
}

fn constructed(variable: &str) -> bool {
    CONSTRUCTED_SUFFIXES.iter().any(|s| variable.ends_with(s))
}

/// A path's file name.
fn name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// A file name as Python's `urllib.parse.quote(name, safe="")` gives it.
fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for &b in text.as_bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn tq(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{TQ}{local}"))
}

/// The review as RDF, so a TARQL check can be a query file: a `tq:Query` per file, a
/// `tq:PrefixBinding` per PREFIX, a `tq:Bind` per BIND (target, expression, skeleton, line,
/// file, and the outermost call and the kind of term it yields where the text settles them),
/// and a `tq:ConstructVariable` per CONSTRUCT variable, bound or not. Nodes are named from
/// the file name and the place in it, so they are the same on every run and read as where
/// to look. The suite's `bind_report_to_graph`.
#[must_use]
pub fn facts(report: &Report) -> Vec<Triple> {
    let plain = |text: &str| -> oxrdf::Term { Literal::new_simple_literal(text).into() };
    let boolean =
        |b: bool| -> oxrdf::Term { Literal::new_typed_literal(b.to_string(), xsd::BOOLEAN).into() };
    let mut out = Vec::new();
    for query in &report.queries {
        let mut add = |s: &NamedNode, p: NamedNode, o: oxrdf::Term| {
            out.push(Triple::new(s.clone(), p, o));
        };
        let a = || rdf::TYPE.into_owned();
        let file = name(&query.source);
        let node = NamedNode::new_unchecked(format!("{TQD}{}", quote(file)));
        add(&node, a(), tq("Query").into());
        add(&node, tq("source"), plain(file));
        add(&node, tq("path"), plain(&query.source));
        // A node per declaration, so which files bind a prefix, and to what, is a GROUP BY.
        for (prefix, namespace) in &query.prefixes {
            let label = if prefix.is_empty() { "_empty" } else { prefix };
            let binding =
                NamedNode::new_unchecked(format!("{}/prefix/{}", node.as_str(), quote(label)));
            add(&binding, a(), tq("PrefixBinding").into());
            add(&binding, tq("inQuery"), node.clone().into());
            add(&binding, tq("prefix"), plain(prefix));
            add(&binding, tq("namespace"), plain(namespace));
            add(&binding, tq("source"), plain(file));
        }
        for bind in &query.binds {
            let b = NamedNode::new_unchecked(format!("{}/bind/{}", node.as_str(), bind.line));
            add(&b, a(), tq("Bind").into());
            add(&b, tq("inQuery"), node.clone().into());
            add(&b, tq("target"), plain(&bind.target));
            add(&b, tq("expression"), plain(&bind.expression));
            add(&b, tq("skeleton"), plain(&bind.skeleton()));
            add(
                &b,
                tq("line"),
                Literal::new_typed_literal(bind.line.to_string(), xsd::INTEGER).into(),
            );
            add(&b, tq("source"), plain(file));
            add(&b, tq("path"), plain(&bind.source));
            // Absent, never guessed, where the text does not settle them.
            if let Some(call) = outermost_call(&bind.expression) {
                add(&b, tq("outermostCall"), plain(&call));
            }
            if let Some(kind) = value_kind(&bind.expression) {
                add(&b, tq("producesKind"), plain(kind));
            }
        }
        // The bound as well as the unbound, so a check about what a query does bind can be
        // written too.
        let bound = query.bound();
        for variable in &query.construct_vars {
            let v = NamedNode::new_unchecked(format!("{}/var/{}", node.as_str(), quote(variable)));
            add(&v, a(), tq("ConstructVariable").into());
            add(&v, tq("inQuery"), node.clone().into());
            add(&v, tq("variable"), plain(variable));
            add(&v, tq("source"), plain(file));
            add(&v, tq("bound"), boolean(bound.contains(variable.as_str())));
            add(&v, tq("constructed"), boolean(constructed(variable)));
        }
    }
    out
}

/// A native check's finding, as the suite's `bind_report_to_rows` makes it: the focus is the
/// variable, since there is no node to point at, and the path names the files.
#[allow(clippy::too_many_arguments, reason = "the row's fields, each named")]
fn row(
    id: &str,
    title: &str,
    severity: &str,
    variable: &str,
    path: String,
    message: String,
    remediation: &str,
    source_file: Option<String>,
) -> Finding {
    Finding {
        check_id: Some(id.to_owned()),
        category: Some("tarql".to_owned()),
        title: Some(title.to_owned()),
        severity: severity.to_owned(),
        declared_severity: None,
        focus_node: format!("?{variable}"),
        path: Some(path),
        value: None,
        message,
        remediation: Some(remediation.to_owned()),
        sources: vec![SOURCE.to_owned()],
        focus_is_blank: false,
        origins: Vec::new(),
        basis: None,
        grounds: None,
        source_file,
        line: None,
        unmapped_as: None,
    }
}

/// `TQL-001` to `TQL-003` from a review, worded as the suite words them.
#[must_use]
pub fn findings(report: &Report) -> Vec<Finding> {
    let names = |binds: &mut dyn Iterator<Item = &Bind>| -> String {
        binds
            .map(|b| name(&b.source))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut out = Vec::new();
    for group in &report.drift {
        let detail = group
            .variants
            .iter()
            .map(|(skeleton, binds)| format!("{skeleton} [{}]", names(&mut binds.iter())))
            .collect::<Vec<_>>()
            .join("; ");
        out.push(row(
            "TQL-001",
            "Variable bound by structurally different expressions across queries",
            "Warning",
            &group.target,
            names(&mut group.variants.iter().flat_map(|(_, binds)| binds)),
            format!(
                "?{} is bound in {} query files by {} structurally different expressions: {detail}",
                group.target,
                group.file_count(),
                group.variants.len()
            ),
            "Decide which expression is correct and use it in every file, or rename the \
             variables so the two are not mistaken for one another. Differing only in which \
             variable feeds the template is fine and is not reported; differing in the template \
             itself means the same conceptual node gets two different IRIs.",
            None,
        ));
    }
    for entry in &report.unbound {
        let file = name(&entry.source);
        out.push(if entry.looks_constructed {
            row(
                "TQL-002",
                "Constructed-IRI variable used in CONSTRUCT but never bound",
                "Violation",
                &entry.variable,
                file.to_owned(),
                format!(
                    "?{} is used in the CONSTRUCT template of {file} but is never bound by a \
                     BIND or matched in the WHERE clause. Its naming convention says it is \
                     constructed rather than read from a CSV column, so nothing will bind it \
                     and every triple using it is dropped.",
                    entry.variable
                ),
                "Add the missing BIND, or correct the variable name if it should be reading a \
                 column directly.",
                Some(entry.source.clone()),
            )
        } else {
            row(
                "TQL-003",
                "CONSTRUCT variable not bound in the query",
                "Info",
                &entry.variable,
                file.to_owned(),
                format!(
                    "?{} is used in the CONSTRUCT template of {file} but is not bound in the \
                     query. This is ordinarily correct -- TARQL binds each CSV header as a \
                     variable of that name -- so it is reported only so a reviewer can confirm \
                     the column exists.",
                    entry.variable
                ),
                "Check the variable against the CSV header. If there is no such column, this \
                 is a typo and the triple is silently dropped for every row.",
                Some(entry.source.clone()),
            )
        });
    }
    out
}

/// The source the sketch's conformance findings carry, and the graph their messages name.
pub const SKETCH: &str = "sketch";

/// The namespace a template's variables become entities in, when its query declares no `:`
/// of its own: the suite's `tarql_visualiser` scratch namespace.
pub const SCRATCH: &str = "https://tarqlviz.org/";

static TEMPLATE_VARIABLE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\?(\w+)"));

/// The text inside each `CONSTRUCT { … }`, braces counted as the suite's `tarql_visualiser`
/// counts them, without regard to literals or comments.
fn construct_blocks(text: &str) -> Result<Vec<&str>, Error> {
    let mut out = Vec::new();
    for m in CONSTRUCT_KEYWORD.find_iter(text) {
        let Some(open) = text[m.end()..].find('{').map(|p| m.end() + p) else {
            continue;
        };
        let mut depth = 0i64;
        let mut close = None;
        for (i, b) in text.bytes().enumerate().skip(open) {
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close.ok_or_else(|| Error::new("unbalanced braces in a CONSTRUCT clause"))?;
        out.push(&text[open + 1..close]);
    }
    Ok(out)
}

/// One block's Turtle, ended with a `.`: a template may end its last triple without one, or on
/// a dangling `;`, which SPARQL allows and Turtle does not. Comments are masked to find the last
/// character that counts. The suite's `terminate_block`.
fn terminate(turtle: &str) -> String {
    let masked: Vec<char> = strip_comments(turtle).chars().collect();
    let Some(last) = masked.iter().rposition(|c| !c.is_whitespace()) else {
        return turtle.trim_end().to_owned();
    };
    match masked[last] {
        '.' => turtle.trim_end().to_owned(),
        ';' | ',' => turtle
            .chars()
            .enumerate()
            .map(|(i, c)| if i == last { '.' } else { c })
            .collect::<String>()
            .trim_end()
            .to_owned(),
        _ => format!("{}\n.", turtle.trim_end()),
    }
}

/// What the queries' CONSTRUCT templates build, as the suite's sketch stage reads it: each
/// variable an entity named after it (in the query's own `:` namespace, or [`SCRATCH`]), each
/// file's triples read with that file's prefixes. The graph `CNF-001` to `CNF-005` check
/// against the ontology, labelled [`SKETCH`].
///
/// # Errors
///
/// If a template's braces do not balance, or a template is not Turtle once its variables are
/// entities: a `$variable`, or a `GRAPH` block.
pub fn sketch(sources: &[Source]) -> Result<Vec<Triple>, Error> {
    use std::fmt::Write as _;
    let prefixes = |text: &str| -> BTreeMap<String, String> {
        PREFIX_LINE
            .captures_iter(text)
            .map(|c| (c[1].to_owned(), c[2].to_owned()))
            .collect()
    };
    let mut merged: BTreeMap<String, String> = BTreeMap::new();
    let mut files = Vec::new();
    for source in sources {
        let declared = prefixes(&source.text);
        for (name, iri) in &declared {
            merged.entry(name.clone()).or_insert_with(|| iri.clone());
        }
        let blocks = construct_blocks(&source.text)
            .map_err(|e| Error::new(format!("{}: {e}", source.path)))?;
        let triples: Vec<String> = blocks
            .into_iter()
            .filter(|b| !b.trim().is_empty())
            .map(|b| terminate(TEMPLATE_VARIABLE.replace_all(b, ":${1}").trim()))
            .collect();
        files.push((declared, triples.join("\n")));
    }
    let declare = |document: &mut String, prefixes: &BTreeMap<String, String>| {
        for (name, iri) in prefixes {
            let _ = writeln!(document, "@prefix {name}: <{iri}> .");
        }
    };
    // As `write_turtle` writes it, less the namespace legend, which the stage then drops.
    let mut document = String::new();
    declare(&mut document, &merged);
    let _ = writeln!(document, "@base <{SCRATCH}> .");
    if !merged.contains_key("") {
        let _ = writeln!(document, "@prefix : <{SCRATCH}> .");
    }
    for (declared, triples) in files.iter().filter(|(_, t)| !t.is_empty()) {
        // Each file's own prefixes ahead of its own triples, so none is read with another's.
        declare(&mut document, declared);
        if !declared.contains_key("") {
            let _ = writeln!(document, "@prefix : <{SCRATCH}> .");
        }
        let _ = writeln!(document, "{triples}\n");
    }
    oxrdfio::RdfParser::from_format(oxrdfio::RdfFormat::Turtle)
        .for_slice(document.as_bytes())
        .map(|quad| {
            quad.map(Triple::from).map_err(|e| {
                Error::new(format!(
                    "the CONSTRUCT templates are not Turtle once their variables are entities: {e}"
                ))
            })
        })
        .collect()
}

/// The TARQL checks over `sources`: `TQL-001` to `TQL-003` natively, each of `queries` under
/// `sparql/tarql/` (`TQL-004`, `TQL-005`) over the facts graph, on HOLOS, and `CNF-001` to
/// `CNF-005` over the [`sketch`] against `ontology`'s declarations, as the suite's sketch stage
/// runs them. A query that fails is reported in [`Run::queries`], as in any run, and so is a
/// sketch that cannot be read, for the five CNF checks.
///
/// # Errors
///
/// If the facts graph cannot be put in a store.
pub fn check(
    sources: &[Source],
    ontology: &[Triple],
    registry: &crate::Registry,
    queries: &[crate::Query],
) -> Result<Run, Error> {
    let report = analyse(sources);
    let selected: Vec<&crate::Query> = queries.iter().filter(|q| q.subject_specific).collect();
    let (from_queries, mut outcomes) = super::construct_all(&facts(&report), registry, &selected)?;
    let conformance = match sketch(sources) {
        Ok(sketch) => super::conformance::check_as(ontology, &sketch, SKETCH),
        Err(error) => {
            for id in super::conformance::IDS {
                outcomes.push(QueryOutcome {
                    id: id.to_owned(),
                    path: format!("native:{SKETCH}"),
                    error: Some(error.to_string()),
                    triples: 0,
                });
            }
            Vec::new()
        }
    };
    Ok(Run {
        findings: merge::unify(vec![findings(&report), from_queries, conformance]),
        queries: outcomes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(path: &str, text: &str) -> Source {
        Source {
            path: path.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn the_skeleton_keeps_literals_and_structure() {
        let same = skeleton(r#"CONCAT("exd:_Road_", ?a)"#);
        assert_eq!(same, skeleton(r#"CONCAT("exd:_Road_",   ?b)"#));
        assert_ne!(same, skeleton(r#"CONCAT("exd:_Rodd_", ?a)"#));
        assert_ne!(
            same,
            skeleton(r#"CONCAT("exd:_Road_", REPLACE(?a, " ", "_"))"#)
        );
    }

    #[test]
    fn a_hash_inside_an_iri_or_a_literal_is_not_a_comment() {
        let text = "prefix geo: <http://www.opengis.net/ont/geosparql#>\nWHERE { BIND(CONCAT(\"a#b\", ?x) AS ?y) }\n";
        let stripped = strip_comments(text);
        assert!(stripped.contains("geosparql#") && stripped.contains("a#b"));
        let found: Vec<String> = binds(&stripped, "t.rq")
            .into_iter()
            .map(|b| b.target)
            .collect();
        assert_eq!(found, ["y"]);
    }

    #[test]
    fn a_comment_is_blanked_without_moving_the_lines() {
        let stripped =
            strip_comments("line one\n# BIND(1 AS ?ghost)\nWHERE { BIND(2 AS ?real) }\n");
        let found = binds(&stripped, "t.rq");
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].target.as_str(), found[0].line), ("real", 3));
    }

    #[test]
    fn nested_calls_parse_to_the_outer_bracket() {
        let found = binds(
            r#"BIND(tarql:expandPrefixedName(CONCAT("x:_A_", REPLACE(?a, ?b, "_"))) as ?out)"#,
            "t.rq",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].target, "out");
        assert!(found[0].expression.starts_with("tarql:expandPrefixedName"));
        assert!(found[0].expression.ends_with(r#""_")))"#));
    }

    #[test]
    fn braces_in_literals_do_not_break_the_blocks() {
        let found = binds(
            r#"CONSTRUCT { ?s ?p "a { brace" } WHERE { BIND(1 AS ?s) }"#,
            "t.rq",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].target, "s");
    }

    #[test]
    fn the_outermost_call_wraps_the_whole_expression() {
        assert_eq!(
            outermost_call(r#"tarql:expandPrefixedName(CONCAT("x", ?a))"#).as_deref(),
            Some("tarql:expandPrefixedName")
        );
        assert_eq!(
            outermost_call(r#"CONCAT("x", IRI(?a))"#).as_deref(),
            Some("CONCAT")
        );
        assert_eq!(outermost_call("?a"), None);
        assert_eq!(outermost_call("CONCAT(?a) + CONCAT(?b)"), None);
    }

    #[test]
    fn the_kind_of_term_is_a_parse_not_a_text_search() {
        for (expression, kind) in [
            (
                r#"tarql:expandPrefixedName(CONCAT("ex:_A_", ?a))"#,
                Some("IRI"),
            ),
            (r#"IRI(CONCAT("http://x/", ?a))"#, Some("IRI")),
            ("URI(?a)", Some("IRI")),
            (r#"CONCAT("ex:_A_", ?a)"#, Some("String")),
            (r#""ex:_A_""#, Some("String")),
            ("STR(?v)", Some("String")),
            ("STRDT(?v, xsd:date)", Some("TypedLiteral")),
            (r#"STRLANG(?v, "en")"#, Some("LangLiteral")),
            (r#""2020-01-01"^^xsd:date"#, Some("TypedLiteral")),
            (r#""hello"@en"#, Some("LangLiteral")),
            ("?passthrough", None),
            ("MYIRI(?a)", None),
            ("CONCAT(?a, ?b) + CONCAT(?c, ?d)", None),
        ] {
            assert_eq!(value_kind(expression), kind, "{expression}");
        }
    }

    #[test]
    fn one_query_cannot_drift_against_itself() {
        let report = analyse(&[source(
            "only.rq",
            "prefix ex: <https://example.org/>\nCONSTRUCT { ?a_IRI a ex:Thing }\nWHERE { BIND(IRI(CONCAT(\"https://example.org/\", ?id)) AS ?a_IRI) }\n",
        )]);
        assert!(report.drift.is_empty() && report.unbound.is_empty());
    }

    #[test]
    fn node_names_are_quoted_as_python_quotes_them() {
        assert_eq!(quote("road to rdf.rq"), "road%20to%20rdf.rq");
        assert_eq!(quote("a~b_c-d.e"), "a~b_c-d.e");
        assert_eq!(quote("é/x"), "%C3%A9%2Fx");
        assert_eq!(name("dir\\sub/x.rq"), "x.rq");
    }
}
