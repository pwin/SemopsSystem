//! What a release file says about itself, and the terms it declares and uses.

use crate::{Error, OWL, RDF_TYPE};
use oxrdf::{NamedOrBlankNode, Term, Triple};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The `owl:Ontology` header of a file: its ontology IRI (the series), version IRI, imports
/// and prior version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// The file it was read from.
    pub path: PathBuf,
    /// The ontology IRI: the series the file is a version of.
    pub ontology_iri: String,
    /// `owl:versionIRI`: the version it is.
    pub version_iri: Option<String>,
    /// `owl:imports`, sorted.
    pub imports: Vec<String>,
    /// `owl:priorVersion`.
    pub prior_version: Option<String>,
}

/// A release file read: its header, the IRIs it declares (as a class, a property or a named
/// individual), and every IRI it mentions other than its own header's.
pub(crate) struct Document {
    pub(crate) header: Header,
    pub(crate) declared: BTreeSet<String>,
    pub(crate) used: BTreeSet<String>,
}

const DECLARATIONS: [&str; 5] = [
    "Class",
    "ObjectProperty",
    "DatatypeProperty",
    "AnnotationProperty",
    "NamedIndividual",
];

/// A term as the workbook's tool writes it with `str()`: an IRI bare, a literal's lexical
/// form, a blank node's label.
fn text(term: &Term) -> String {
    match term {
        Term::NamedNode(n) => n.as_str().to_owned(),
        Term::BlankNode(b) => format!("_:{}", b.as_str()),
        Term::Literal(l) => l.value().to_owned(),
        Term::Triple(t) => t.to_string(),
    }
}

fn subject_text(subject: &NamedOrBlankNode) -> String {
    match subject {
        NamedOrBlankNode::NamedNode(n) => n.as_str().to_owned(),
        NamedOrBlankNode::BlankNode(b) => format!("_:{}", b.as_str()),
    }
}

/// The triples of an RDF file, in the format its name implies.
pub(crate) fn triples(path: &Path) -> Result<Vec<Triple>, Error> {
    let (format, reader) = holos_engine::source::open(path)
        .map_err(|e| Error(format!("{}: {e}", crate::paths::display(path))))?;
    let mut out = Vec::new();
    for quad in oxrdfio::RdfParser::from_format(format).for_reader(reader) {
        let quad = quad.map_err(|e| Error(format!("{}: {e}", crate::paths::display(path))))?;
        out.push(Triple::from(quad));
    }
    Ok(out)
}

/// Reads `path`'s header and terms.
pub(crate) fn read(path: &Path) -> Result<Document, Error> {
    let triples = triples(path)?;
    let header = header_of(path, &triples)?;
    let mut declared = BTreeSet::new();
    let mut used = BTreeSet::new();
    for t in &triples {
        if t.predicate.as_str() == RDF_TYPE
            && let (NamedOrBlankNode::NamedNode(s), Term::NamedNode(o)) = (&t.subject, &t.object)
            && o.as_str()
                .strip_prefix(OWL)
                .is_some_and(|local| DECLARATIONS.contains(&local))
        {
            declared.insert(s.as_str().to_owned());
        }
        if let NamedOrBlankNode::NamedNode(s) = &t.subject {
            used.insert(s.as_str().to_owned());
        }
        used.insert(t.predicate.as_str().to_owned());
        if let Term::NamedNode(o) = &t.object {
            used.insert(o.as_str().to_owned());
        }
    }
    used.remove(&header.ontology_iri);
    for own in header
        .version_iri
        .iter()
        .chain(&header.prior_version)
        .chain(&header.imports)
    {
        used.remove(own);
    }
    Ok(Document {
        header,
        declared,
        used,
    })
}

/// Reads only `path`'s header.
pub(crate) fn read_header(path: &Path) -> Result<Header, Error> {
    header_of(path, &triples(path)?)
}

fn header_of(path: &Path, triples: &[Triple]) -> Result<Header, Error> {
    let ontology = format!("{OWL}Ontology");
    let mut headers: Vec<&NamedOrBlankNode> = Vec::new();
    for t in triples {
        if t.predicate.as_str() == RDF_TYPE
            && matches!(&t.object, Term::NamedNode(o) if o.as_str() == ontology)
            && !headers.contains(&&t.subject)
        {
            headers.push(&t.subject);
        }
    }
    let [ont] = headers.as_slice() else {
        return Err(Error(format!(
            "{}: expected exactly one owl:Ontology header, found {}",
            crate::paths::display(path),
            headers.len()
        )));
    };
    let one = |local: &str| {
        let p = format!("{OWL}{local}");
        triples
            .iter()
            .find(|t| &t.subject == *ont && t.predicate.as_str() == p)
            .map(|t| text(&t.object))
    };
    let imports: BTreeSet<String> = triples
        .iter()
        .filter(|t| &t.subject == *ont && t.predicate.as_str() == format!("{OWL}imports"))
        .map(|t| text(&t.object))
        .collect();
    Ok(Header {
        path: path.to_path_buf(),
        ontology_iri: subject_text(ont),
        version_iri: one("versionIRI"),
        imports: imports.into_iter().collect(),
        prior_version: one("priorVersion"),
    })
}
