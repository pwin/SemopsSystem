//! The ontology quality check registry, compiled in, and a native runner for it.
//!
//! The registry is the Python ontology quality suite's: 61 checks, each with a stable id
//! (`STR-001`), a category, a severity, and two formulations, a SHACL shape and a portable
//! SPARQL `CONSTRUCT` query that produces `sh:ValidationResult`s. This crate embeds those
//! files at build time ([`files`]), parses the registry ([`Registry`]), lists the
//! formulations ([`shapes`], [`queries`]) and resolves a validation result back to the check
//! that produced it ([`Registry::resolve_check_id`]).
//!
//! With the default `run` feature, [`run`] also runs the checks (the portable queries on
//! HOLOS's engine, the shapes on the SHACL engine, or both), checks literals against their
//! datatypes, and merges the findings as the Python suite does, so `semops check` and
//! `ontology-suite check` report the same rows under the same `--engine`.
//! `PROVENANCE.md` records which suite commit the files come from.

use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;

#[cfg(feature = "run")]
pub mod run;

/// Version comparison: the suite's `version-diff`, over triples. Needs no engine.
pub mod diff;

/// Repairs: each check's quick fix, run against a document. Needs the runner's engines.
#[cfg(feature = "run")]
pub mod repair;

/// The release and commit of the Python suite the embedded files come from.
pub const SUITE: &str = "ontology-quality-suite 0.28.0 (d9300e6)";

/// The namespace check ids live in: `oq:STR-001` is `{NAMESPACE}STR-001`.
pub const NAMESPACE: &str = "https://semantechs.co.uk/ontology-quality/";

/// An embedded resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File {
    /// Relative to `resources/`, with `/` separators: `sparql/structural/STR-001.rq`.
    pub path: &'static str,
    pub text: &'static str,
}

static FILES: &[File] = include!(concat!(env!("OUT_DIR"), "/files.rs"));

/// Every embedded file, sorted by path.
#[must_use]
pub fn files() -> &'static [File] {
    FILES
}

/// One embedded file by its path under `resources/`.
#[must_use]
pub fn file(path: &str) -> Option<&'static str> {
    FILES
        .binary_search_by(|f| f.path.cmp(path))
        .ok()
        .map(|i| FILES[i].text)
}

/// The SHACL shapes files, `shapes/*.ttl`. Not recursive, as the suite's loader is not: a
/// shapes graph is one directory.
pub fn shapes() -> impl Iterator<Item = &'static File> {
    FILES.iter().filter(|f| {
        f.path
            .strip_prefix("shapes/")
            .is_some_and(|name| !name.contains('/') && name.ends_with(".ttl"))
    })
}

/// Directories of queries that read a graph only one stage builds, and so are not run
/// against an ontology or its data: `sparql/tarql/` reads the TARQL BIND facts graph.
pub const SUBJECT_SPECIFIC_DIRS: &[&str] = &["tarql"];

/// One portable check query: an embedded one, or one read from a project's own directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    /// The file's stem, which is the check id it reports: `STR-001`.
    pub id: String,
    /// Where it came from: `sparql/structural/STR-001.rq` for an embedded query, the file's
    /// path for one read from disk.
    pub path: String,
    pub text: String,
    /// Under a [`SUBJECT_SPECIFIC_DIRS`] directory.
    pub subject_specific: bool,
}

impl Query {
    /// The query at `path`, a `/`-separated path ending in `ID.rq`.
    fn at(path: &str, text: String) -> Self {
        let name = path.rsplit('/').next().unwrap_or(path);
        let dirs: Vec<&str> = path.split('/').collect();
        Query {
            id: name.strip_suffix(".rq").unwrap_or(name).to_owned(),
            path: path.to_owned(),
            text,
            subject_specific: dirs[..dirs.len() - 1]
                .iter()
                .any(|d| SUBJECT_SPECIFIC_DIRS.contains(d)),
        }
    }
}

/// Every embedded `sparql/**/*.rq`, sorted by path.
#[must_use]
pub fn queries() -> Vec<Query> {
    FILES
        .iter()
        .filter(|f| f.path.starts_with("sparql/") && f.path.ends_with(".rq"))
        .map(|f| Query::at(f.path, f.text.to_owned()))
        .collect()
}

/// Every `*.rq` under each of `dirs`, recursively, as the suite's `--sparql-dir` reads them:
/// a project's own queries in place of the embedded ones. Sorted by path within each
/// directory; a query under a [`SUBJECT_SPECIFIC_DIRS`] directory is marked so.
///
/// # Errors
///
/// If a directory or a file cannot be read.
pub fn queries_in(dirs: &[&std::path::Path]) -> std::io::Result<Vec<Query>> {
    let mut found = Vec::new();
    for dir in dirs {
        let mut files = Vec::new();
        walk(dir, &mut files)?;
        files.sort();
        for file in files {
            if file.extension().is_some_and(|e| e == "rq") {
                let text = std::fs::read_to_string(&file)?;
                // The directories under `dir`, so `tarql/` marks a query as it does embedded.
                let rel = file.strip_prefix(dir).unwrap_or(&file);
                let rel = rel.to_string_lossy().replace('\\', "/");
                let mut query = Query::at(&rel, text);
                query.path = file.to_string_lossy().replace('\\', "/");
                found.push(query);
            }
        }
    }
    Ok(found)
}

fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            walk(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

/// One SHACL shapes file: an embedded one, or one read from a project's own directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapesFile {
    pub path: String,
    pub text: String,
}

/// The embedded shapes files, as [`ShapesFile`]s.
#[must_use]
pub fn builtin_shapes() -> Vec<ShapesFile> {
    shapes()
        .map(|f| ShapesFile {
            path: f.path.to_owned(),
            text: f.text.to_owned(),
        })
        .collect()
}

/// Every `*.ttl` directly in `dir`, sorted by name, as the suite's `--shapes` reads them: not
/// recursively, since a shapes graph is one directory.
///
/// # Errors
///
/// If the directory or a file cannot be read.
pub fn shapes_in(dir: &std::path::Path) -> std::io::Result<Vec<ShapesFile>> {
    let mut paths: Vec<std::path::PathBuf> = std::fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    paths.retain(|p| p.is_file() && p.extension().is_some_and(|e| e == "ttl"));
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            Ok(ShapesFile {
                text: std::fs::read_to_string(&p)?,
                path: p.to_string_lossy().replace('\\', "/"),
            })
        })
        .collect()
}

/// What a run checks against: a registry, its portable queries and its shapes. The embedded
/// ones by default ([`Checks::builtin`]), or a project's own, any of the three in place of the
/// embedded one, as the suite's `--registry`, `--sparql-dir` and `--shapes` give them
/// ([`Checks::from_paths`]).
#[derive(Clone, Debug)]
pub struct Checks {
    pub registry: Registry,
    pub queries: Vec<Query>,
    pub shapes: Vec<ShapesFile>,
}

impl Checks {
    /// The embedded registry, queries and shapes.
    #[must_use]
    pub fn builtin() -> Self {
        Self {
            registry: Registry::builtin().clone(),
            queries: queries(),
            shapes: builtin_shapes(),
        }
    }

    /// The embedded ones, with each of `registry` (a `registry.json`), `shapes` (a directory
    /// of `*.ttl`) and `sparql` (directories of `*.rq`) that is given in place of the
    /// embedded one.
    ///
    /// # Errors
    ///
    /// If a file or directory cannot be read, or the registry is not one.
    pub fn from_paths(
        registry: Option<&std::path::Path>,
        shapes: Option<&std::path::Path>,
        sparql: &[&std::path::Path],
    ) -> Result<Self, String> {
        let mut checks = Self::builtin();
        if let Some(path) = registry {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            checks.registry =
                Registry::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        if let Some(dir) = shapes {
            checks.shapes = shapes_in(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        if !sparql.is_empty() {
            checks.queries = queries_in(sparql).map_err(|e| format!("reading the queries: {e}"))?;
        }
        Ok(checks)
    }
}

/// One check in the registry.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Check {
    pub id: String,
    pub category: String,
    pub metric: String,
    pub default_severity: String,
    pub title: String,
    pub description: String,
    pub remediation: String,
    pub cucumber_feature: String,
    pub cucumber_scenario: String,
}

/// The check registry: every check, in the order `registry.json` lists them.
#[derive(Clone, Debug)]
pub struct Registry {
    namespace: String,
    checks: Vec<Check>,
    index: HashMap<String, usize>,
}

#[derive(Deserialize)]
struct RegistryFile {
    namespace: String,
    checks: Vec<Check>,
}

impl Registry {
    /// The embedded registry.
    ///
    /// # Panics
    ///
    /// Never for a released build: the embedded `registry.json` is parsed by this crate's
    /// tests.
    pub fn builtin() -> &'static Self {
        static BUILTIN: OnceLock<Registry> = OnceLock::new();
        BUILTIN.get_or_init(|| {
            Self::from_json(file("registry.json").expect("registry.json is embedded"))
                .expect("the embedded registry.json parses")
        })
    }

    /// A registry from `registry.json` text: a project's own, or the suite's merged with one.
    ///
    /// # Errors
    ///
    /// If the text is not a registry, or names one check id twice.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        let file: RegistryFile = serde_json::from_str(text)?;
        let mut index = HashMap::new();
        for (i, check) in file.checks.iter().enumerate() {
            if index.insert(check.id.clone(), i).is_some() {
                return Err(serde::de::Error::custom(format!(
                    "check id {} is listed twice",
                    check.id
                )));
            }
        }
        Ok(Self {
            namespace: file.namespace,
            checks: file.checks,
            index,
        })
    }

    #[must_use]
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    #[must_use]
    pub fn checks(&self) -> &[Check] {
        &self.checks
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Check> {
        self.index.get(id).map(|&i| &self.checks[i])
    }

    /// The categories, in the order their first check appears.
    #[must_use]
    pub fn categories(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for check in &self.checks {
            if !out.contains(&check.category.as_str()) {
                out.push(&check.category);
            }
        }
        out
    }

    /// The check a validation result came from, from its `sh:sourceConstraintComponent`
    /// and `sh:sourceShape` IRIs.
    ///
    /// The component's local name first (how the portable queries tag their results: they
    /// write `sh:sourceConstraintComponent oq:STR-001`), then the shape's (how a shape named
    /// after its check is tagged). A shape split into several, or a nested property shape,
    /// needs the shapes graph: see [`Registry::resolve_in_shapes`].
    #[must_use]
    pub fn resolve_check_id(&self, component: Option<&str>, shape: Option<&str>) -> Option<&str> {
        [component, shape]
            .into_iter()
            .flatten()
            .map(local_name)
            .find_map(|local| self.get(local).map(|c| c.id.as_str()))
    }

    /// As [`Registry::resolve_check_id`], following a shape through the shapes graph: its
    /// own local name, then an `oq:checkId` annotation on it, then the same for every node
    /// shape that holds it through `sh:property`, so a finding reported against a nested
    /// property shape resolves to the check its enclosing shape is annotated with.
    #[must_use]
    pub fn resolve_in_shapes(
        &self,
        component: Option<&str>,
        shape: Option<oxrdf::NamedOrBlankNodeRef<'_>>,
        shapes: &oxrdf::Graph,
    ) -> Option<&str> {
        if let Some(id) = component.and_then(|c| self.get(local_name(c))) {
            return Some(&id.id);
        }
        let shape = shape?;
        let mut visited = Vec::new();
        self.resolve_shape(shape, shapes, &mut visited)
    }

    fn resolve_shape<'a>(
        &self,
        shape: oxrdf::NamedOrBlankNodeRef<'a>,
        shapes: &'a oxrdf::Graph,
        visited: &mut Vec<oxrdf::NamedOrBlankNodeRef<'a>>,
    ) -> Option<&str> {
        if visited.contains(&shape) {
            return None;
        }
        visited.push(shape);
        if let oxrdf::NamedOrBlankNodeRef::NamedNode(n) = shape
            && let Some(check) = self.get(local_name(n.as_str()))
        {
            return Some(&check.id);
        }
        let check_id =
            oxrdf::NamedNodeRef::new_unchecked("https://semantechs.co.uk/ontology-quality/checkId");
        for value in shapes.objects_for_subject_predicate(shape, check_id) {
            if let oxrdf::TermRef::Literal(l) = value
                && let Some(check) = self.get(l.value())
            {
                return Some(&check.id);
            }
        }
        let property = oxrdf::NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#property");
        let parents: Vec<_> = shapes
            .subjects_for_predicate_object(property, shape)
            .collect();
        parents
            .into_iter()
            .find_map(|parent| self.resolve_shape(parent, shapes, visited))
    }
}

/// The check a shape names itself by, whether or not a registry has it: its `oq:checkId`,
/// failing that its own local name when it has one, failing that the same for the node
/// shapes that hold it through `sh:property`. What a finding from a shape no registry
/// entry claims is told apart by (#187).
#[must_use]
pub fn shape_check_name(
    shape: oxrdf::NamedOrBlankNodeRef<'_>,
    shapes: &oxrdf::Graph,
) -> Option<String> {
    fn walk<'a>(
        shape: oxrdf::NamedOrBlankNodeRef<'a>,
        shapes: &'a oxrdf::Graph,
        visited: &mut Vec<oxrdf::NamedOrBlankNodeRef<'a>>,
    ) -> Option<String> {
        if visited.contains(&shape) {
            return None;
        }
        visited.push(shape);
        let check_id =
            oxrdf::NamedNodeRef::new_unchecked("https://semantechs.co.uk/ontology-quality/checkId");
        if let Some(oxrdf::TermRef::Literal(l)) =
            shapes.object_for_subject_predicate(shape, check_id)
        {
            return Some(l.value().to_owned());
        }
        if let oxrdf::NamedOrBlankNodeRef::NamedNode(n) = shape {
            return Some(local_name(n.as_str()).to_owned());
        }
        let property = oxrdf::NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#property");
        let parents: Vec<_> = shapes
            .subjects_for_predicate_object(property, shape)
            .collect();
        parents
            .into_iter()
            .find_map(|parent| walk(parent, shapes, visited))
    }
    walk(shape, shapes, &mut Vec::new())
}

/// The part of an IRI after its last `#`, or failing that its last `/`.
#[must_use]
pub fn local_name(iri: &str) -> &str {
    ['#', '/']
        .into_iter()
        .find_map(|sep| iri.rsplit_once(sep).map(|(_, local)| local))
        .unwrap_or(iri)
}
