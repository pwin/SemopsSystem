//! Lock files: exactly what a closure was built from, with no timestamps, so the same inputs
//! give the same lock byte for byte.
//!
//! `lockfileVersion` 3 is the workbook tool's version 2 with one field more: the closure's
//! `canonical`, the RDFC-1.0 canonical N-Quads SHA-256 of `closure.ttl`'s graph. A file hash
//! changes when a rebuild labels the blank nodes of an OWL restriction differently; the
//! canonical hash does not. [`verify`] checks the members of either version by file hash,
//! and a version 3 closure by its canonical hash. A version 2 lock is still verified, with a
//! note that it has no canonical hash.

use crate::check::Report;
use crate::materialise::{Closure, canonical_hash_of};
use crate::paths::{absolute, display, relative};
use crate::{Error, catalog, header::read_header};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The lock format this writes.
pub const VERSION: u32 = 3;

/// A lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lock {
    /// 3, or 2 for a lock the workbook's tool wrote.
    pub lockfile_version: u32,
    /// The entry the closure was resolved from.
    pub entry: String,
    /// The catalogue's file name; the paths below are relative to its directory.
    pub catalog: String,
    /// What wrote the lock.
    pub tool: String,
    /// Dependencies first.
    pub load_order: Option<Vec<String>>,
    /// Each member, by version IRI.
    pub members: IndexMap<String, Member>,
    /// The materialised closure, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure: Option<ClosureRecord>,
}

/// A locked member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// Its series.
    pub series: String,
    /// Its file, relative to the catalogue.
    pub file: String,
    /// The SHA-256 of the file's bytes.
    pub sha256: String,
    /// Its imports, sorted.
    pub imports: Vec<String>,
    /// Where it came from: `local release` unless said otherwise.
    pub source: String,
}

/// The locked closure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosureRecord {
    /// Its version IRI.
    pub iri: String,
    /// How many triples it holds.
    pub triples: u64,
    /// `closure.ttl`, relative to the catalogue.
    pub file: String,
    /// The SHA-256 of the file's bytes.
    pub sha256: String,
    /// The RDFC-1.0 canonical N-Quads SHA-256 of its graph. Not in a version 2 lock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical: Option<String>,
}

/// The SHA-256 of a file's bytes, in hexadecimal.
///
/// # Errors
///
/// A file that will not open.
pub fn sha256(path: &Path) -> Result<String, Error> {
    let mut file =
        std::fs::File::open(path).map_err(|e| Error(format!("opening {}: {e}", display(path))))?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)
        .map_err(|e| Error(format!("reading {}: {e}", display(path))))?;
    Ok(hasher.finalize().iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    }))
}

fn catalogue_dir(catalog: &Path) -> PathBuf {
    absolute(catalog)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// The lock for a checked closure, and its materialised files when there are some.
/// `sources` gives a member's `source`; the rest are `local release`.
///
/// # Errors
///
/// A member file that will not open.
pub fn build(
    report: &Report,
    catalog: &Path,
    closure: Option<&Closure>,
    sources: &BTreeMap<String, String>,
) -> Result<Lock, Error> {
    let base = catalogue_dir(catalog);
    let mut members = IndexMap::new();
    for iri in &report.closure {
        let path = &report.paths[iri];
        members.insert(
            iri.clone(),
            Member {
                series: report.series[iri].clone(),
                file: relative(path, &base),
                sha256: sha256(path)?,
                imports: report.dependencies[iri].clone(),
                source: sources
                    .get(iri)
                    .cloned()
                    .unwrap_or_else(|| "local release".to_owned()),
            },
        );
    }
    let closure = closure
        .map(|c| -> Result<ClosureRecord, Error> {
            Ok(ClosureRecord {
                iri: c.iri.clone(),
                triples: c.triples,
                file: relative(&c.ttl, &base),
                sha256: sha256(&c.ttl)?,
                canonical: Some(c.canonical.clone()),
            })
        })
        .transpose()?;
    Ok(Lock {
        lockfile_version: VERSION,
        entry: report.entry.clone(),
        catalog: catalog
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default(),
        tool: format!("semops closure {}", env!("CARGO_PKG_VERSION")),
        load_order: report.load_order.clone(),
        members,
        closure,
    })
}

impl Lock {
    /// Reads a lock file.
    ///
    /// # Errors
    ///
    /// A file that will not open or parse.
    pub fn read(path: &Path) -> Result<Self, Error> {
        let shown = display(path);
        let text =
            std::fs::read_to_string(path).map_err(|e| Error(format!("reading {shown}: {e}")))?;
        serde_json::from_str(&text).map_err(|e| Error(format!("{shown}: {e}")))
    }

    /// The lock as its file holds it: JSON indented by two, ending with a newline.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Writes the lock to `path`, creating its directory.
    ///
    /// # Errors
    ///
    /// A file that cannot be written.
    pub fn write(&self, path: &Path) -> Result<(), Error> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)
                .map_err(|e| Error(format!("creating {}: {e}", display(dir))))?;
        }
        std::fs::write(path, self.to_json())
            .map_err(|e| Error(format!("writing {}: {e}", display(path))))
    }
}

/// What [`verify`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verification {
    /// What no longer matches the lock: one line each. None when it holds.
    pub problems: Vec<String>,
    /// What was not checked, or changed harmlessly.
    pub notes: Vec<String>,
}

/// Whether every locked member is still resolved to the same bytes, declaring the same
/// version and imports, and for a version 3 lock whether the closure still has the same
/// graph.
///
/// # Errors
///
/// A catalogue that will not load, a member that will not parse, or a lock version this
/// does not read.
pub fn verify(lock: &Lock, catalog: &Path) -> Result<Verification, Error> {
    if !matches!(lock.lockfile_version, 2 | 3) {
        return Err(Error(format!(
            "lockfileVersion {} is not one this reads (2 or 3)",
            lock.lockfile_version
        )));
    }
    let base = catalogue_dir(catalog);
    let mapping = catalog::load(catalog)?;
    let mut out = Verification::default();
    for (iri, rec) in &lock.members {
        let locked = absolute(&base.join(&rec.file));
        match mapping.get(iri) {
            Some(path) if *path == locked => {}
            other => {
                out.problems.push(format!(
                    "CATALOGUE {iri} now resolves to {}",
                    other.map_or_else(|| "None".to_owned(), |p| display(p))
                ));
                continue;
            }
        }
        if !locked.exists() {
            out.problems
                .push(format!("MISSING   {iri}: {} does not exist", rec.file));
            continue;
        }
        let actual = sha256(&locked)?;
        if actual != rec.sha256 {
            out.problems.push(format!(
                "HASH      {iri}: locked {}..., found {}...",
                &rec.sha256[..rec.sha256.len().min(12)],
                &actual[..12]
            ));
        }
        let h = read_header(&locked)?;
        if h.version_iri.as_deref() != Some(iri.as_str()) {
            out.problems.push(format!(
                "VERSION   {iri}: file now declares {}",
                h.version_iri.as_deref().unwrap_or("None")
            ));
        }
        if h.imports != rec.imports {
            out.problems
                .push(format!("IMPORTS   {iri}: imports changed"));
        }
    }
    match (&lock.closure, lock.lockfile_version) {
        (_, 2) => out.notes.push(
            "lockfileVersion 2 has no canonical hash: the members were verified by file hash, \
             the closure was not"
                .to_owned(),
        ),
        (Some(c), _) => verify_closure(c, &base, &mut out)?,
        (None, _) => {}
    }
    Ok(out)
}

fn verify_closure(c: &ClosureRecord, base: &Path, out: &mut Verification) -> Result<(), Error> {
    let Some(locked) = &c.canonical else {
        out.notes.push(format!(
            "the closure, {}, has no canonical hash in the lock",
            c.file
        ));
        return Ok(());
    };
    let path = base.join(&c.file);
    if !path.exists() {
        out.notes.push(format!(
            "the closure, {}, is not built here, so its canonical hash was not checked",
            c.file
        ));
        return Ok(());
    }
    let actual = canonical_hash_of(&path)?;
    if &actual != locked {
        out.problems.push(format!(
            "CLOSURE   {}: canonical hash locked {}..., found {}...",
            c.file,
            &locked[..locked.len().min(12)],
            &actual[..12]
        ));
    } else if sha256(&path)? != c.sha256 {
        out.notes.push(format!(
            "the closure, {}, was rewritten with the same graph: its canonical hash holds",
            c.file
        ));
    }
    Ok(())
}
