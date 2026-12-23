//! The OASIS XML catalogue (`catalog-v001.xml`, the form Protégé, ROBOT and the OWL API
//! read), generated from each release file's `owl:versionIRI`.

use crate::header::read_header;
use crate::paths::{absolute, display, relative};
use crate::{Error, Header};
use indexmap::IndexMap;
use quick_xml::events::Event;
use quick_xml::name::{Namespace, ResolveResult};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The catalogue namespace.
pub const NAMESPACE: &str = "urn:oasis:names:tc:entity:xmlns:xml:catalog";

/// The release folders `catalog` scans when none are named, those of the workbook's
/// collection.
pub const FOLDERS: [&str; 7] = [
    "core",
    "domains",
    "bridges",
    "applications",
    "alignments",
    "vendor",
    "modules",
];

/// The header of every Turtle file directly in each of `folders` under `root`, a folder
/// that does not exist being skipped, in folder order and then by name.
///
/// # Errors
///
/// A file that does not parse, or has not exactly one `owl:Ontology` header.
pub fn scan(root: &Path, folders: &[String]) -> Result<Vec<Header>, Error> {
    let mut headers = Vec::new();
    for folder in folders {
        let dir = root.join(folder);
        if !dir.is_dir() {
            continue;
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|e| Error(format!("reading {}: {e}", display(&dir))))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "ttl"))
            .collect();
        files.sort();
        for file in files {
            headers.push(read_header(&file)?);
        }
    }
    Ok(headers)
}

/// `{version IRI: file}` from release headers.
///
/// # Errors
///
/// A file with no `owl:versionIRI`, which cannot be pinned, or two files that claim one
/// version.
pub fn entries(headers: &[Header]) -> Result<BTreeMap<String, PathBuf>, Error> {
    let mut entries: BTreeMap<String, PathBuf> = BTreeMap::new();
    for h in headers {
        let Some(version) = &h.version_iri else {
            return Err(Error(format!(
                "{}: no owl:versionIRI, so it cannot be pinned",
                display(&h.path)
            )));
        };
        if let Some(first) = entries.get(version) {
            return Err(Error(format!(
                "{version} is declared by both {} and {}",
                display(first),
                display(&h.path)
            )));
        }
        entries.insert(version.clone(), h.path.clone());
    }
    Ok(entries)
}

/// An attribute value quoted as Python's `xml.sax.saxutils.quoteattr` quotes it, so a
/// catalogue written here is the workbook tool's, byte for byte.
fn quote(value: &str) -> String {
    let escaped = value
        .replace('&', "&amp;")
        .replace('>', "&gt;")
        .replace('<', "&lt;")
        .replace('\n', "&#10;")
        .replace('\r', "&#13;")
        .replace('\t', "&#9;");
    if !escaped.contains('"') {
        format!("\"{escaped}\"")
    } else if escaped.contains('\'') {
        format!("\"{}\"", escaped.replace('"', "&quot;"))
    } else {
        format!("'{escaped}'")
    }
}

/// The `uri` of a catalogue entry for `path`: relative to the catalogue's directory `base`,
/// or a `file:` URL where no relative path leads (another drive).
fn uri_for(path: &Path, base: &Path) -> String {
    let rel = relative(path, base);
    let drive = rel.as_bytes().get(1) == Some(&b':');
    if !(drive || rel.starts_with('/')) {
        return rel;
    }
    let mut url = String::from(if drive { "file:///" } else { "file://" });
    for c in rel.chars() {
        match c {
            ' ' => url.push_str("%20"),
            '%' => url.push_str("%25"),
            '#' => url.push_str("%23"),
            '?' => url.push_str("%3F"),
            c => url.push(c),
        }
    }
    url
}

/// The file a catalogue entry's `uri` names, against the catalogue's directory `base`.
fn path_for(uri: &str, base: &Path) -> PathBuf {
    let Some(rest) = uri.strip_prefix("file://") else {
        return absolute(&base.join(uri));
    };
    let mut bytes = Vec::with_capacity(rest.len());
    let mut it = rest.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hex: Vec<u8> = it.by_ref().take(2).collect();
            if let Some(v) = std::str::from_utf8(&hex)
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                bytes.push(v);
                continue;
            }
            bytes.push(b);
            bytes.extend(hex);
        } else {
            bytes.push(b);
        }
    }
    let decoded = String::from_utf8_lossy(&bytes).into_owned();
    // file:///E:/x is the path E:/x.
    let path = match decoded.as_bytes() {
        [b'/', _, b':', ..] => decoded[1..].to_owned(),
        _ => decoded,
    };
    absolute(Path::new(&path))
}

/// Writes a catalogue mapping each name to a file, sorted by name, with paths relative to
/// the catalogue, and returns `{name: relative path}`.
///
/// # Errors
///
/// A catalogue that cannot be written.
pub fn write(
    entries: &BTreeMap<String, PathBuf>,
    catalog: &Path,
) -> Result<BTreeMap<String, String>, Error> {
    let base = absolute(catalog)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let rows: BTreeMap<String, String> = entries
        .iter()
        .map(|(name, path)| (name.clone(), uri_for(path, &base)))
        .collect();
    let mut text = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!-- Generated from the owl:versionIRI of each release file. Do not edit by hand. -->\n",
    );
    let _ = writeln!(text, "<catalog prefer=\"public\" xmlns=\"{NAMESPACE}\">");
    for (name, rel) in &rows {
        let _ = writeln!(text, "  <uri name={} uri={}/>", quote(name), quote(rel));
    }
    text.push_str("</catalog>\n");
    std::fs::create_dir_all(&base)
        .map_err(|e| Error(format!("creating {}: {e}", display(&base))))?;
    std::fs::write(catalog, text)
        .map_err(|e| Error(format!("writing {}: {e}", display(catalog))))?;
    Ok(rows)
}

/// `{name: file}` from a catalogue, in the order it lists them, each file made absolute
/// against the catalogue's directory.
///
/// # Errors
///
/// A catalogue that will not open or parse, a `uri` entry without both attributes, or a name
/// mapped twice.
pub fn load(catalog: &Path) -> Result<IndexMap<String, PathBuf>, Error> {
    let shown = display(catalog);
    let text =
        std::fs::read_to_string(catalog).map_err(|e| Error(format!("reading {shown}: {e}")))?;
    let base = absolute(catalog)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let mut reader = quick_xml::NsReader::from_str(&text);
    let mut mapping = IndexMap::new();
    loop {
        let (ns, event) = reader
            .read_resolved_event()
            .map_err(|e| Error(format!("{shown}: {e}")))?;
        match event {
            Event::Start(e) | Event::Empty(e)
                if e.local_name().as_ref() == b"uri"
                    && matches!(ns, ResolveResult::Bound(Namespace(n)) if n == NAMESPACE.as_bytes()) =>
            {
                let attribute = |key: &str| -> Result<String, Error> {
                    let value = e
                        .try_get_attribute(key)
                        .map_err(|err| Error(format!("{shown}: {err}")))?
                        .ok_or_else(|| Error(format!("{shown}: a <uri> entry has no {key}")))?;
                    value
                        .decode_and_unescape_value(reader.decoder())
                        .map(std::borrow::Cow::into_owned)
                        .map_err(|err| Error(format!("{shown}: {err}")))
                };
                let name = attribute("name")?;
                let uri = attribute("uri")?;
                if mapping.contains_key(&name) {
                    return Err(Error(format!("{shown} maps {name} twice")));
                }
                mapping.insert(name, path_for(&uri, &base));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(mapping)
}

/// What is wrong with a catalogue: each entry's file must exist and declare, as its
/// `owl:versionIRI`, the name it is mapped from. One line per problem, none when it is valid.
///
/// # Errors
///
/// A catalogue that will not load, or an entry's file that does not parse.
pub fn validate(catalog: &Path) -> Result<Vec<String>, Error> {
    let mut problems = Vec::new();
    for (name, path) in load(catalog)? {
        if !path.exists() {
            problems.push(format!(
                "MISSING  {name} -> {} does not exist",
                display(&path)
            ));
            continue;
        }
        let declared = read_header(&path)?.version_iri;
        if declared.as_deref() != Some(name.as_str()) {
            let file = path
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            problems.push(format!(
                "MISMATCH {name} -> {file} declares owl:versionIRI {}",
                declared.as_deref().unwrap_or("None")
            ));
        }
    }
    Ok(problems)
}

/// What [`generate`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generated {
    /// `{name: path relative to the catalogue}`, every entry written.
    pub entries: BTreeMap<String, String>,
    /// The names kept from the catalogue already there, which no release header declares:
    /// entries written by hand.
    pub kept: Vec<String>,
    /// [`validate`]'s problems with the catalogue written.
    pub problems: Vec<String>,
}

/// Generates the catalogue at `catalog` from the release files in `folders` under `root`,
/// and validates it. An entry of the catalogue already there that no release file declares
/// is kept as it was: it was written by hand.
///
/// # Errors
///
/// As [`scan`], [`entries`], [`write`] and [`validate`].
pub fn generate(root: &Path, folders: &[String], catalog: &Path) -> Result<Generated, Error> {
    let mut mapping = entries(&scan(root, folders)?)?;
    let mut kept = Vec::new();
    if catalog.exists() {
        for (name, path) in load(catalog)? {
            if let std::collections::btree_map::Entry::Vacant(slot) = mapping.entry(name) {
                kept.push(slot.key().clone());
                slot.insert(path);
            }
        }
    }
    let entries = write(&mapping, catalog)?;
    let problems = validate(catalog)?;
    Ok(Generated {
        entries,
        kept,
        problems,
    })
}

#[cfg(test)]
mod tests {
    use super::{path_for, quote};
    use std::path::Path;

    #[test]
    fn a_file_url_is_read_as_its_path() {
        let base = Path::new("anywhere");
        let p = path_for("file:///tmp/a%20b/core.ttl", base);
        assert!(
            p.to_string_lossy()
                .replace('\\', "/")
                .ends_with("/tmp/a b/core.ttl"),
            "{p:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn another_drive_is_a_file_url() {
        let uri = super::uri_for(
            Path::new(r"E:\data\my core.ttl"),
            Path::new(r"C:\catalogues"),
        );
        assert_eq!(uri, "file:///E:/data/my%20core.ttl");
        assert_eq!(
            path_for(&uri, Path::new(r"C:\catalogues")),
            Path::new(r"E:\data\my core.ttl")
        );
    }

    #[test]
    fn attributes_are_quoted_as_python_quotes_them() {
        assert_eq!(quote("a&b<c>"), "\"a&amp;b&lt;c&gt;\"");
        assert_eq!(quote("say \"hi\""), "'say \"hi\"'");
        assert_eq!(quote("it's \"x\""), "\"it's &quot;x&quot;\"");
    }
}
