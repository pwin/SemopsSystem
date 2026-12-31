//! Where each triple came from, and so where each finding comes from (decision 0017).
//!
//! A triple's *origins* are the named graphs that hold it, or, for a triple in a file's
//! default graph, the file, written as given with `/` separators. The checks still run over
//! the union of every graph; [`attribute`] then gives each finding the origins of what it
//! rests on, and says what that was in its `basis`:
//!
//! - `triple`: the finding's own triple, its focus node, path and value, where the result has
//!   a simple path and the graph holds such a triple;
//! - `focus`: otherwise, the triples with the focus node as subject, where it is described.
//!
//! When everything checked has one origin, a single file, findings are left without origins:
//! each would name the same file.

use super::{Error, Finding};
use oxrdf::{BlankNode, NamedNode, NamedOrBlankNode, Term, Triple};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// Each object of one subject and predicate, by its text, with the origins of that triple.
type Objects = Vec<(String, BTreeSet<String>)>;

/// The origins of the triples a run checks.
#[derive(Debug, Clone, Default)]
pub struct Origins {
    /// `(subject, predicate)` to each object's text and the origins of that triple.
    by_property: HashMap<(NamedOrBlankNode, NamedNode), Objects>,
    /// Each subject's origins: where it is described.
    by_subject: HashMap<NamedOrBlankNode, BTreeSet<String>>,
    /// `(subject, object's text)` to the origins of its triples, whatever the predicate: for a
    /// finding with a value and no path.
    by_value: HashMap<(NamedOrBlankNode, String), BTreeSet<String>>,
    /// Every origin seen.
    all: BTreeSet<String>,
}

/// A term as a finding writes it: an IRI or a blank node's label bare, a literal's lexical
/// form.
fn text(term: &Term) -> String {
    match term {
        Term::NamedNode(n) => n.as_str().to_owned(),
        Term::BlankNode(b) => b.as_str().to_owned(),
        Term::Literal(l) => l.value().to_owned(),
        Term::Triple(t) => t.to_string(),
    }
}

impl Origins {
    /// Records that `triple` came from `origin`.
    pub fn add(&mut self, triple: &Triple, origin: &str) {
        let object = text(&triple.object);
        self.by_value
            .entry((triple.subject.clone(), object.clone()))
            .or_default()
            .insert(origin.to_owned());
        let at = self
            .by_property
            .entry((triple.subject.clone(), triple.predicate.clone()))
            .or_default();
        match at.iter_mut().find(|(o, _)| *o == object) {
            Some((_, origins)) => {
                origins.insert(origin.to_owned());
            }
            None => at.push((object, BTreeSet::from([origin.to_owned()]))),
        }
        self.by_subject
            .entry(triple.subject.clone())
            .or_default()
            .insert(origin.to_owned());
        if !self.all.contains(origin) {
            self.all.insert(origin.to_owned());
        }
    }

    /// Every origin seen, sorted.
    #[must_use]
    pub fn all(&self) -> Vec<String> {
        self.all.iter().cloned().collect()
    }

    /// Adds `other`'s origins to these.
    pub fn extend(&mut self, other: Origins) {
        for ((s, p), objects) in other.by_property {
            let at = self.by_property.entry((s, p)).or_default();
            for (object, origins) in objects {
                match at.iter_mut().find(|(o, _)| *o == object) {
                    Some((_, mine)) => mine.extend(origins),
                    None => at.push((object, origins)),
                }
            }
        }
        for (s, origins) in other.by_subject {
            self.by_subject.entry(s).or_default().extend(origins);
        }
        for (key, origins) in other.by_value {
            self.by_value.entry(key).or_default().extend(origins);
        }
        self.all.extend(other.all);
    }

    /// The origins of the triples `focus ?p v`, for each `v` among `values` and any `?p`.
    fn of_value(&self, focus: &NamedOrBlankNode, values: &[&str]) -> BTreeSet<String> {
        values
            .iter()
            .filter_map(|v| self.by_value.get(&(focus.clone(), (*v).to_owned())))
            .flatten()
            .cloned()
            .collect()
    }

    /// Origins for the triples of one document, in order: each quad's named graph, or
    /// `default` for one in the default graph (none when `default` is `None`). Blank nodes
    /// are relabelled as [`super::load`] relabels them.
    fn add_document(&mut self, quads: Vec<oxrdf::Quad>, default: Option<&str>) -> Vec<Triple> {
        let graphs: Vec<Option<String>> = quads
            .iter()
            .map(|q| match &q.graph_name {
                oxrdf::GraphName::DefaultGraph => None,
                oxrdf::GraphName::NamedNode(n) => Some(n.as_str().to_owned()),
                oxrdf::GraphName::BlankNode(b) => Some(b.to_string()),
            })
            .collect();
        let document = super::relabel(quads.into_iter().map(Triple::from).collect());
        for (triple, graph) in document.iter().zip(&graphs) {
            if let Some(origin) = graph.as_deref().or(default) {
                self.add(triple, origin);
            }
        }
        document
    }

    /// The origins of the triples `focus path v` for each `v` among `values`.
    fn of_triple(&self, focus: &NamedOrBlankNode, path: &str, values: &[&str]) -> BTreeSet<String> {
        let Ok(predicate) = NamedNode::new(path) else {
            return BTreeSet::new();
        };
        let Some(objects) = self.by_property.get(&(focus.clone(), predicate)) else {
            return BTreeSet::new();
        };
        objects
            .iter()
            .filter(|(o, _)| values.contains(&o.as_str()))
            .flat_map(|(_, origins)| origins.iter().cloned())
            .collect()
    }
}

/// An origin for a file, as the command line gave it, with `/` separators.
fn file_origin(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Reads RDF files, as [`super::load`] does, and where each triple came from: a named graph
/// in a TriG or N-Quads file, or else the file.
///
/// # Errors
///
/// As [`super::load`].
pub fn load_with_origins(paths: &[&Path]) -> Result<(Vec<Triple>, Origins), Error> {
    let mut triples = Vec::new();
    let mut origins = Origins::default();
    for path in paths {
        let (format, reader) = holos_engine::source::open(path)
            .map_err(|e| Error(format!("{}: {e}", path.display())))?;
        let base = format!("file:///{}", path.display()).replace('\\', "/");
        let mut parser = oxrdfio::RdfParser::from_format(format);
        if let Ok(with_base) = parser.clone().with_base_iri(&base) {
            parser = with_base;
        }
        let quads = parser
            .for_reader(reader)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| Error(format!("{}: {e}", path.display())))?;
        triples.extend(origins.add_document(quads, Some(&file_origin(path))));
    }
    Ok((triples, origins))
}

/// Parses RDF text, and where each triple came from: its named graph, in TriG or N-Quads.
/// Text has no file, so a triple in the default graph has no origin.
///
/// # Errors
///
/// A base that is not an IRI, or text that does not parse.
pub fn parse_with_origins(
    text: &[u8],
    format: oxrdfio::RdfFormat,
    base: Option<&str>,
) -> Result<(Vec<Triple>, Origins), Error> {
    let mut parser = oxrdfio::RdfParser::from_format(format);
    if let Some(base) = base {
        parser = parser
            .with_base_iri(base)
            .map_err(|e| Error(format!("base <{base}>: {e}")))?;
    }
    let quads = parser
        .for_slice(text)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| Error(e.to_string()))?;
    let mut origins = Origins::default();
    let triples = origins.add_document(quads, None);
    Ok((triples, origins))
}

/// Gives each finding the origins of what it rests on, and its `basis`. Nothing is given
/// when every triple has the same origin.
pub fn attribute(findings: &mut [Finding], origins: &Origins) {
    if origins.all.len() < 2 {
        return;
    }
    for f in findings.iter_mut() {
        // What the check says the finding rests on: an OWL 2 RL clash's premises, or the
        // axiom outside a profile.
        if let Some((basis, triples)) = &f.grounds {
            let found: BTreeSet<String> = triples
                .iter()
                .flat_map(|t| {
                    origins.of_triple(&t.subject, t.predicate.as_str(), &[&text(&t.object)])
                })
                .collect();
            if !found.is_empty() {
                f.origins = found.into_iter().collect();
                f.basis = Some(basis);
                continue;
            }
        }
        let focus: NamedOrBlankNode = if f.focus_is_blank {
            let label = f.focus_node.strip_prefix("_:").unwrap_or(&f.focus_node);
            match BlankNode::new(label) {
                Ok(b) => b.into(),
                Err(_) => continue,
            }
        } else {
            match NamedNode::new(&f.focus_node) {
                Ok(n) => n.into(),
                Err(_) => continue,
            }
        };
        // A value that is the focus node itself is what a result with no `sh:value` gets.
        if let Some(value) = f.value.as_ref().filter(|v| **v != f.focus_node) {
            // One value, or several joined with ", ", which a literal may also contain.
            let mut values: Vec<&str> = vec![value.as_str()];
            values.extend(value.split(", "));
            let found = match &f.path {
                Some(path) => origins.of_triple(&focus, path, &values),
                None => origins.of_value(&focus, &values),
            };
            if !found.is_empty() {
                f.origins = found.into_iter().collect();
                f.basis = Some("triple");
                continue;
            }
        }
        if let Some(described) = origins.by_subject.get(&focus).filter(|o| !o.is_empty()) {
            f.origins = described.iter().cloned().collect();
            f.basis = Some("focus");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(focus: &str, path: Option<&str>, value: Option<&str>) -> Finding {
        Finding {
            check_id: None,
            category: None,
            title: None,
            severity: "Warning".to_owned(),
            declared_severity: None,
            focus_node: focus.to_owned(),
            path: path.map(str::to_owned),
            value: value.map(str::to_owned),
            message: String::new(),
            remediation: None,
            sources: vec![],
            focus_is_blank: false,
            origins: vec![],
            basis: None,
            grounds: None,
            source_file: None,
            line: None,
            unmapped_as: None,
        }
    }

    fn t(s: &str, p: &str, o: Term) -> Triple {
        Triple::new(NamedNode::new_unchecked(s), NamedNode::new_unchecked(p), o)
    }

    #[test]
    fn a_finding_rests_on_its_triple_or_else_its_focus() {
        let mut origins = Origins::default();
        let label = "http://www.w3.org/2000/01/rdf-schema#label";
        let comment = "http://www.w3.org/2000/01/rdf-schema#comment";
        origins.add(
            &t(
                "https://ex/A",
                label,
                oxrdf::Literal::new_simple_literal("A").into(),
            ),
            "core.ttl",
        );
        origins.add(
            &t(
                "https://ex/A",
                comment,
                oxrdf::Literal::new_simple_literal("An A").into(),
            ),
            "hr.ttl",
        );
        let mut findings = vec![
            finding("https://ex/A", Some(comment), Some("An A")),
            finding("https://ex/A", Some(label), Some("missing")),
            finding("https://ex/Z", None, None),
            finding("https://ex/A", None, Some("An A")),
            finding("https://ex/A", Some(label), Some("https://ex/A")),
        ];
        attribute(&mut findings, &origins);
        assert_eq!(findings[0].origins, ["hr.ttl"]);
        assert_eq!(findings[0].basis, Some("triple"));
        assert_eq!(findings[1].origins, ["core.ttl", "hr.ttl"]);
        assert_eq!(findings[1].basis, Some("focus"));
        assert!(findings[2].origins.is_empty());
        assert_eq!(findings[2].basis, None);
        assert_eq!(findings[3].origins, ["hr.ttl"], "a value and no path");
        assert_eq!(findings[3].basis, Some("triple"));
        assert_eq!(
            findings[4].basis,
            Some("focus"),
            "no sh:value: the focus node"
        );
    }

    #[test]
    fn text_has_origins_only_for_named_graphs() {
        let trig = b"<https://ex/g1> { <https://ex/a> <https://ex/p> \"x\" . }
                     <https://ex/b> <https://ex/p> \"y\" .";
        let (triples, origins) =
            parse_with_origins(trig, oxrdfio::RdfFormat::TriG, None).expect("parses");
        assert_eq!(triples.len(), 2);
        assert_eq!(origins.all(), ["https://ex/g1"]);
    }

    #[test]
    fn one_origin_is_not_repeated_on_every_finding() {
        let mut origins = Origins::default();
        let p = "https://ex/p";
        origins.add(
            &t(
                "https://ex/A",
                p,
                NamedNode::new_unchecked("https://ex/B").into(),
            ),
            "o.ttl",
        );
        let mut findings = vec![finding("https://ex/A", Some(p), Some("https://ex/B"))];
        attribute(&mut findings, &origins);
        assert!(findings[0].origins.is_empty());
    }
}
