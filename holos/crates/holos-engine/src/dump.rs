//! Writing a store out as RDF: every quad a view can see, the default graph and every named
//! graph, in one pass.
//!
//! The command line's `dump`, the WebAssembly `dump()`, Python's `Store.dump()` and the
//! server's snapshot of an in-memory store all come through here, so a dump means the same
//! thing on every surface and restores the same way: load the file back with `--data`,
//! `Store.load()` or `load()`.
//!
//! N-Quads is the format to use for a backup. It is the only line-based format that carries
//! the graph name, so a dump of a quad store round-trips through it without loss; `TriG` does
//! too. A graph-only format refuses a store that has named graphs rather than flattening them.
//!
//! A dump reads through a view, so what it writes is what that view's session may see. A
//! backup wants everything, and its caller opens the session that way.

use crate::view::DatasetView;
use crate::{Engine, EngineError};
use flate2::write::GzEncoder;
use oxrdf::{GraphName, NamedOrBlankNode, Quad, Term};
use oxrdfio::{RdfFormat, RdfSerializer};
use spareval::QueryResults;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// The default graph and the named graphs together. A plain `?s ?p ?o` would silently omit
/// every named graph.
const EVERY_QUAD: &str = "SELECT * WHERE { { ?s ?p ?o } UNION { GRAPH ?g { ?s ?p ?o } } }";

/// Whether any statement `view` can see has a triple term as its object, the only place RDF
/// 1.2 puts one.
const ANY_TRIPLE_TERM: &str =
    "ASK { { ?s ?p ?o } UNION { GRAPH ?g { ?s ?p ?o } } FILTER (isTRIPLE(?o)) }";

/// The version announcement RDF 1.2 Turtle and `TriG` define (pwin/SemopsSystem#120).
pub const VERSION_LINE: &str = "VERSION \"1.2\"\n";

/// Whether a document in `format` should start with [`VERSION_LINE`]: a Turtle or `TriG`
/// document that holds a triple term. The line is optional, and a document without one
/// announces nothing; but it exists so that an RDF 1.1 parser meeting RDF 1.2 syntax fails
/// with a clear error, about the version, rather than at the first `<<(`. Only a document
/// that needs RDF 1.2 says so, so a graph without triple terms is still written as RDF 1.1
/// can read it.
#[must_use]
pub fn announces_version(format: RdfFormat, has_triple_term: bool) -> bool {
    has_triple_term && matches!(format, RdfFormat::Turtle | RdfFormat::TriG)
}

/// Writes every quad `view` can see to `writer` in `format`.
///
/// Returns the number of quads written and the writer, finished: whatever the format needs at
/// its end has been written, and nothing has been flushed beyond that.
///
/// # Errors
///
/// [`EngineError::BadRequest`] when the store has a named graph and `format` cannot carry one,
/// naming the formats that can. Otherwise a failure reading the store or writing the output.
pub fn write<W: Write>(
    view: &DatasetView<'_>,
    format: RdfFormat,
    writer: W,
) -> Result<(u64, W), EngineError> {
    write_prefixed(view, format, &[], writer)
}

/// [`write`], declaring `prefixes` (`(prefix, namespace)` pairs) in a format that has them,
/// Turtle and `TriG` among them, and writing names in those namespaces short.
///
/// # Errors
///
/// As [`write`], and [`EngineError::BadRequest`] for a namespace that is not an IRI.
pub fn write_prefixed<W: Write>(
    view: &DatasetView<'_>,
    format: RdfFormat,
    prefixes: &[(String, String)],
    mut writer: W,
) -> Result<(u64, W), EngineError> {
    // A dump streams, so whether it will hold a triple term is asked first. Only for the
    // formats that announce a version, so an N-Quads backup pays nothing.
    if matches!(format, RdfFormat::Turtle | RdfFormat::TriG) {
        let has = matches!(
            Engine::query(view, ANY_TRIPLE_TERM, None)?,
            QueryResults::Boolean(true)
        );
        if announces_version(format, has) {
            writer.write_all(VERSION_LINE.as_bytes())?;
        }
    }
    let QueryResults::Solutions(solutions) = Engine::query(view, EVERY_QUAD, None)? else {
        return Err(EngineError::BadRequest(
            "the dump query did not return solutions".to_owned(),
        ));
    };

    let mut serializer = RdfSerializer::from_format(format);
    for (prefix, namespace) in prefixes {
        serializer = serializer.with_prefix(prefix, namespace).map_err(|e| {
            EngineError::BadRequest(format!("prefix {prefix}: <{namespace}> is not an IRI: {e}"))
        })?;
    }
    let mut serializer = serializer.for_writer(writer);
    let mut written = 0_u64;
    for solution in solutions {
        let solution = solution?;
        let (Some(s), Some(p), Some(o)) = (solution.get("s"), solution.get("p"), solution.get("o"))
        else {
            continue;
        };
        // A literal or a triple term in subject position, or anything but an IRI as a
        // predicate, cannot be written as a quad. Nothing in the store can hold one, so these
        // arms are unreachable rather than a silent drop -- but skipping is the safe reading.
        let subject = match s {
            Term::NamedNode(n) => NamedOrBlankNode::NamedNode(n.clone()),
            Term::BlankNode(b) => NamedOrBlankNode::BlankNode(b.clone()),
            _ => continue,
        };
        let Term::NamedNode(predicate) = p else {
            continue;
        };
        let graph_name = match solution.get("g") {
            Some(Term::NamedNode(n)) => GraphName::NamedNode(n.clone()),
            Some(Term::BlankNode(b)) => GraphName::BlankNode(b.clone()),
            _ => GraphName::DefaultGraph,
        };
        let quad = Quad {
            subject,
            predicate: predicate.clone(),
            object: o.clone(),
            graph_name,
        };
        serializer.serialize_quad(quad.as_ref()).map_err(|e| {
            // oxrdfio's own message says what is wrong but not what to do about it, and these
            // are the failures a caller will actually hit.
            match why_not(format, quad.as_ref()) {
                Some(why) => EngineError::BadRequest(format!("this store holds {why} ({e})")),
                None => EngineError::Io(e),
            }
        })?;
        written += 1;
    }
    Ok((written, serializer.finish()?))
}

/// What `format` cannot carry in `quad`, said so that the reader knows what to use instead,
/// or `None` when it can.
///
/// Two cases: a quad in a named graph in a format with no graphs (Turtle, N-Triples,
/// RDF/XML), and an RDF 1.2 triple term in JSON-LD, which has no syntax for one yet. Both are
/// refused rather than worked round: flattening a graph moves data between graphs, and a
/// JSON-LD encoding of triple terms invented here would be read by nothing else.
#[must_use]
pub fn why_not(format: RdfFormat, quad: oxrdf::QuadRef<'_>) -> Option<String> {
    if !quad.graph_name.is_default_graph() && !format.supports_datasets() {
        return Some(format!(
            "a quad in a named graph, which {} cannot carry; use nquads or trig, which can",
            format.name()
        ));
    }
    if matches!(format, RdfFormat::JsonLd { .. })
        && matches!(quad.object, oxrdf::TermRef::Triple(_))
    {
        return Some(
            "an RDF 1.2 triple term, for which JSON-LD has no syntax yet; use turtle, trig, \
             ntriples, nquads or rdfxml, which can carry one"
                .to_owned(),
        );
    }
    None
}

/// Writes every quad `view` can see to the file at `path`.
///
/// The format is `format`, or the one the file name implies (see
/// [`crate::source::format_for_path`]); a `.gz` suffix compresses the output, so
/// `backup.nq.gz` is what `--data` and `Store.load()` read back.
///
/// The file appears complete or not at all. The dump goes to a temporary file beside `path`
/// and is renamed over it only once it is finished, so a reader -- or the next scheduled
/// restore -- never sees half a dump, and a failure part-way leaves any earlier file at
/// `path` as it was.
///
/// # Errors
///
/// As [`write`], and when the format cannot be inferred or the file cannot be written.
pub fn to_file(
    view: &DatasetView<'_>,
    path: &Path,
    format: Option<RdfFormat>,
) -> Result<u64, EngineError> {
    to_file_prefixed(view, path, format, &[])
}

/// [`to_file`], declaring `prefixes` as [`write_prefixed`] does.
///
/// # Errors
///
/// As [`to_file`] and [`write_prefixed`].
pub fn to_file_prefixed(
    view: &DatasetView<'_>,
    path: &Path,
    format: Option<RdfFormat>,
    prefixes: &[(String, String)],
) -> Result<u64, EngineError> {
    let format = match format {
        Some(format) => format,
        None => crate::source::format_for_path(path).ok_or_else(|| {
            EngineError::BadRequest(format!(
                "cannot infer an RDF format from `{}`; expected .nq .trig .ttl .nt .rdf .n3 \
                 .jsonld, optionally with .gz",
                path.display()
            ))
        })?,
    };
    let partial = partial_path(path);
    let result = write_file(
        view,
        &partial,
        crate::source::is_compressed(path),
        format,
        prefixes,
    )
    .and_then(|written| {
        std::fs::rename(&partial, path)?;
        Ok(written)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

fn write_file(
    view: &DatasetView<'_>,
    partial: &Path,
    compressed: bool,
    format: RdfFormat,
    prefixes: &[(String, String)],
) -> Result<u64, EngineError> {
    let file = BufWriter::new(File::create(partial)?);
    if compressed {
        let (written, encoder) = write_prefixed(
            view,
            format,
            prefixes,
            GzEncoder::new(file, flate2::Compression::default()),
        )?;
        encoder
            .finish()?
            .into_inner()
            .map_err(std::io::IntoInnerError::into_error)?
            .sync_all()?;
        Ok(written)
    } else {
        let (written, file) = write_prefixed(view, format, prefixes, file)?;
        file.into_inner()
            .map_err(std::io::IntoInnerError::into_error)?
            .sync_all()?;
        Ok(written)
    }
}

/// `backup.nq.gz` -> `backup.nq.gz.partial`, in the same directory so the rename is atomic.
fn partial_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".partial");
    path.with_file_name(name)
}

/// Every quad `view` can see, in RDFC-1.0 canonical N-Quads, blank nodes relabelled with
/// `hash` (see [`crate::canonical`]): the same text for the same dataset however it was
/// loaded, so its digest identifies the store's contents.
///
/// # Errors
///
/// [`EngineError::BadRequest`] for a store with an RDF 1.2 triple term, which RDFC-1.0 does
/// not define; otherwise a failure reading the store.
pub fn canonical(
    view: &DatasetView<'_>,
    hash: crate::canonical::Hash,
) -> Result<String, EngineError> {
    let QueryResults::Solutions(solutions) = Engine::query(view, EVERY_QUAD, None)? else {
        return Err(EngineError::BadRequest(
            "the dump query did not return solutions".to_owned(),
        ));
    };
    let mut quads = Vec::new();
    for solution in solutions {
        let solution = solution?;
        let (Some(s), Some(Term::NamedNode(p)), Some(o)) =
            (solution.get("s"), solution.get("p"), solution.get("o"))
        else {
            continue;
        };
        let subject = match s {
            Term::NamedNode(n) => NamedOrBlankNode::NamedNode(n.clone()),
            Term::BlankNode(b) => NamedOrBlankNode::BlankNode(b.clone()),
            _ => continue,
        };
        let graph_name = match solution.get("g") {
            Some(Term::NamedNode(n)) => GraphName::NamedNode(n.clone()),
            Some(Term::BlankNode(b)) => GraphName::BlankNode(b.clone()),
            _ => GraphName::DefaultGraph,
        };
        quads.push(Quad::new(subject, p.clone(), o.clone(), graph_name));
    }
    crate::canonical::canonical_nquads(quads.iter().map(Quad::as_ref), hash)
        .map_err(|e| EngineError::BadRequest(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use holos_security::Session;

    #[test]
    fn json_ld_refuses_a_triple_term_and_says_what_can_carry_one() {
        let mut engine = crate::Engine::new();
        engine
            .bulk_load(
                b"<urn:a> <urn:said> <<( <urn:s> <urn:p> <urn:o> )>> .".as_slice(),
                RdfFormat::NTriples,
                None,
            )
            .expect("load");
        let session = Session::unrestricted(engine.store()).expect("session");
        let view = engine.view(&session);
        let json_ld = RdfFormat::JsonLd {
            profile: oxrdfio::JsonLdProfileSet::empty(),
        };
        let error = write(&view, json_ld, Vec::new())
            .expect_err("refused")
            .to_string();
        assert!(
            error.contains("JSON-LD has no syntax") && error.contains("turtle"),
            "{error}"
        );
        // Every format that can carry one does.
        for format in [RdfFormat::Turtle, RdfFormat::NTriples, RdfFormat::TriG] {
            assert!(write(&view, format, Vec::new()).is_ok(), "{format:?}");
        }
    }

    fn dump(data: &str, format: RdfFormat) -> String {
        let mut engine = crate::Engine::new();
        engine
            .bulk_load(data.as_bytes(), RdfFormat::NTriples, None)
            .expect("load");
        let session = Session::unrestricted(engine.store()).expect("session");
        let view = engine.view(&session);
        let (_, bytes) = write(&view, format, Vec::new()).expect("dump");
        String::from_utf8(bytes).expect("utf-8")
    }

    #[test]
    fn turtle_and_trig_with_a_triple_term_announce_rdf_1_2() {
        let reified = "<urn:a> <urn:said> <<( <urn:s> <urn:p> <urn:o> )>> .\n";
        for format in [RdfFormat::Turtle, RdfFormat::TriG] {
            let text = dump(reified, format);
            assert!(text.starts_with(VERSION_LINE), "{format:?}: {text}");
            // And it reads back.
            let back: Vec<_> = oxrdfio::RdfParser::from_format(format)
                .for_slice(text.as_bytes())
                .collect::<Result<_, _>>()
                .expect("reads back");
            assert_eq!(back.len(), 1);
        }
        // A graph RDF 1.1 can hold announces nothing; nor does a line-based format.
        assert!(!dump("<urn:a> <urn:p> <urn:o> .\n", RdfFormat::Turtle).contains("VERSION"));
        assert!(!dump(reified, RdfFormat::NTriples).contains("VERSION"));
        assert!(!dump(reified, RdfFormat::NQuads).contains("VERSION"));
    }
}
