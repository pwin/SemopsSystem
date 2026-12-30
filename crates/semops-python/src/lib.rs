//! `semops_system._native`: the one extension module of the `semops-system` wheel.
//!
//! It carries the three engines' Python modules as submodules, built from the same commit of
//! the workspace, and the ontology quality checks:
//!
//! | Submodule | Is the module of |
//! | --- | --- |
//! | `_holosdb` | `holosdb`: the store, SPARQL 1.2, policy, GeoSPARQL and two SHACL validators |
//! | `shacl` | `shacl`: the SHACL engine |
//! | `tarka_rdf` | `tarka-rdf`: mapping tables and data frames to RDF |
//!
//! `semops_system/__init__.py` presents them as `semops_system.holos`, `.shacl` and
//! `.tarka`, the names the bridge release used, so code written against it keeps working.

mod closure;

use oxrdf::Triple;
use pyo3::exceptions::{PyIOError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use pyo3::wrap_pymodule;
use semops_checks::run::{self, Engine, Policy, Run, Severities};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

fn engine(name: &str) -> PyResult<Engine> {
    match name {
        "both" => Ok(Engine::Both),
        "sparql" => Ok(Engine::Sparql),
        "shacl" => Ok(Engine::Shacl),
        other => Err(PyValueError::new_err(format!(
            "unknown engine {other:?}: expected 'both', 'sparql' or 'shacl'"
        ))),
    }
}

/// A run as Python sees it: a dict of `findings` (dicts), `failed` (the queries that did
/// not run, as dicts of `check_id` and `error`) and `complete`.
fn to_python<'py>(py: Python<'py>, outcome: Run) -> PyResult<Bound<'py, PyDict>> {
    let complete = outcome.complete();
    let findings = PyList::empty(py);
    for f in outcome.findings {
        let d = PyDict::new(py);
        d.set_item("check_id", f.check_id)?;
        d.set_item("category", f.category)?;
        d.set_item("title", f.title)?;
        d.set_item("severity", f.severity)?;
        d.set_item("declared_severity", f.declared_severity)?;
        d.set_item("focus_node", f.focus_node)?;
        d.set_item("focus_is_blank", f.focus_is_blank)?;
        d.set_item("path", f.path)?;
        d.set_item("value", f.value)?;
        d.set_item("message", f.message)?;
        d.set_item("remediation", f.remediation)?;
        d.set_item("sources", f.sources)?;
        d.set_item("origins", f.origins)?;
        d.set_item("basis", f.basis)?;
        d.set_item("source_file", f.source_file)?;
        d.set_item("line", f.line)?;
        findings.append(d)?;
    }
    let failed = PyList::empty(py);
    for q in outcome.queries {
        if let Some(error) = q.error {
            let d = PyDict::new(py);
            d.set_item("check_id", q.id)?;
            d.set_item("error", error)?;
            failed.append(d)?;
        }
    }
    let result = PyDict::new(py);
    result.set_item("findings", findings)?;
    result.set_item("failed", failed)?;
    result.set_item("complete", complete)?;
    Ok(result)
}

/// The severities a run applies: `severity_policy`'s stage (a path to the Ontology Quality
/// Suite's policy format), with `severity` (`{check_id: "Violation" | "Warning" | "Info" |
/// "off"}`, as exact as a policy file) on top. Checked against the registry before anything
/// runs.
fn severities(
    severity: Option<HashMap<String, String>>,
    severity_policy: Option<&str>,
    stringency: Option<&str>,
    registry: &semops_checks::Registry,
) -> PyResult<Severities> {
    let invalid = |e: run::Error| PyValueError::new_err(e.to_string());
    let from_policy = match severity_policy {
        Some(path) => {
            let policy = Policy::load(Path::new(path)).map_err(invalid)?;
            let (_, resolved) = policy.resolve(stringency).map_err(invalid)?;
            Severities::new(registry, resolved).map_err(invalid)?
        }
        None if stringency.is_some() => {
            return Err(PyValueError::new_err(
                "stringency needs severity_policy; there is no default policy to take a stage from",
            ));
        }
        None => Severities::default(),
    };
    let inline = Severities::new(registry, severity.unwrap_or_default()).map_err(invalid)?;
    Ok(from_policy.layered(inline))
}

/// The registry, queries and shapes a run checks against: the embedded ones, with each of
/// `registry` (a registry.json), `shapes` (a directory) and `sparql` (directories) that is
/// given in place of the embedded one.
fn bundle(
    registry: Option<&str>,
    shapes: Option<&str>,
    sparql: Option<Vec<String>>,
) -> PyResult<semops_checks::Checks> {
    let sparql = sparql.unwrap_or_default();
    let sparql: Vec<&Path> = sparql.iter().map(Path::new).collect();
    semops_checks::Checks::from_paths(registry.map(Path::new), shapes.map(Path::new), &sparql)
        .map_err(PyValueError::new_err)
}

/// The checks over `triples`, `data` against them when there is any, and the TARQL checks
/// over `queries`, as `semops check [--data] [--queries]` runs them, each finding given its
/// origins.
#[allow(
    clippy::too_many_arguments,
    reason = "what the run was given, each named"
)]
fn run_checks<'py>(
    py: Python<'py>,
    triples: &[Triple],
    data: Option<&[Triple]>,
    queries: &[run::tarql::Source],
    origins: &run::Origins,
    engine_name: &str,
    severities: &Severities,
    inference: &str,
    checks: Option<Vec<String>>,
    bundle: &semops_checks::Checks,
) -> PyResult<Bound<'py, PyDict>> {
    let engine = engine(engine_name)?;
    let inference = match inference {
        "none" => run::Inference::None,
        "rdfs" => run::Inference::Rdfs,
        "owl-rl" => run::Inference::OwlRl,
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown inference {other:?}; expected \"none\", \"rdfs\" or \"owl-rl\""
            )));
        }
    };
    let registry = &bundle.registry;
    let selection = match checks {
        None => run::Selection::all(),
        Some(ids) => run::Selection::only(&ids, registry)
            .map_err(|e| PyValueError::new_err(e.to_string()))?,
    };
    // The checks hold no Python objects, so other threads may run while they do.
    let mut outcome = py
        .detach(|| -> Result<Run, run::Error> {
            // The TARQL checks read the asserted graph, as `semops check` runs them.
            let tarql = if queries.is_empty() {
                None
            } else {
                Some(run::tarql::check(
                    queries,
                    triples,
                    registry,
                    &bundle.queries,
                )?)
            };
            // A closure goes with what it is about, as `semops check --inference` adds it: with
            // the graph, or, when data is given apart, with the data, since what the ontology's
            // axioms entail about the data is what CNF-001 to CNF-005 compare.
            let mut outcome = match data {
                None => {
                    let mut closed = triples.to_vec();
                    closed.extend(run::infer(triples, inference)?);
                    run::check_selected(&closed, None, bundle, engine, &selection)
                }
                Some(data) => {
                    let mut closed = data.to_vec();
                    let both: Vec<Triple> = triples.iter().chain(data).cloned().collect();
                    closed.extend(run::infer(&both, inference)?);
                    run::check_selected(triples, Some(&closed), bundle, engine, &selection)
                }
            }?;
            if let Some(mut tarql) = tarql {
                if !selection.is_all() {
                    tarql.findings.retain(|f| {
                        f.check_id
                            .as_deref()
                            .is_some_and(|id| selection.includes(id))
                    });
                }
                outcome.extend(tarql);
            }
            Ok(outcome)
        })
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    run::attribute(&mut outcome.findings, origins);
    let changes = outcome.set_severities(severities);
    let result = to_python(py, outcome)?;
    // Every re-mapping, so nothing is relabelled quietly: what the CLI prints.
    let severity_changes = PyList::empty(py);
    for c in changes {
        let d = PyDict::new(py);
        d.set_item("check_id", c.check_id)?;
        d.set_item("declared", c.declared)?;
        d.set_item("applied", c.applied)?;
        d.set_item("findings", c.findings)?;
        severity_changes.append(d)?;
    }
    result.set_item("severity_changes", severity_changes)?;
    // The checks this run did not run, and why, so its findings are not read as every
    // check's.
    let not_run = PyList::empty(py);
    let given = run::Given {
        data: data.is_some(),
        queries: !queries.is_empty(),
    };
    for (id, why) in run::not_run_selected(bundle, engine, given, &selection)
        .map_err(|e| PyValueError::new_err(e.to_string()))?
    {
        let d = PyDict::new(py);
        d.set_item("check_id", id)?;
        d.set_item("reason", why)?;
        not_run.append(d)?;
    }
    result.set_item("not_run", not_run)?;
    Ok(result)
}

/// RDF text as triples, and their origins: the named graphs of TriG or N-Quads. `format` is a
/// media type or a file extension.
fn parse_text(
    text: &str,
    format: &str,
    base: Option<&str>,
) -> PyResult<(Vec<Triple>, run::Origins)> {
    // The names `holos` takes (`turtle`, `ntriples`, ...) as well as extensions and media
    // types, so `check_text(text, "turtle")` works as `Store.load_text(text, format="turtle")`.
    let named = match format.to_ascii_lowercase().as_str() {
        "turtle" => Some(oxrdfio::RdfFormat::Turtle),
        "ntriples" | "n-triples" => Some(oxrdfio::RdfFormat::NTriples),
        "nquads" | "n-quads" => Some(oxrdfio::RdfFormat::NQuads),
        "rdfxml" => Some(oxrdfio::RdfFormat::RdfXml),
        "json-ld" => Some(oxrdfio::RdfFormat::JsonLd {
            profile: oxrdfio::JsonLdProfileSet::empty(),
        }),
        _ => None,
    };
    let rdf_format = named
        .or_else(|| oxrdfio::RdfFormat::from_extension(format))
        .or_else(|| oxrdfio::RdfFormat::from_media_type(format))
        .ok_or_else(|| {
            PyValueError::new_err(format!(
                "unknown RDF format {format:?}; expected turtle, ntriples, trig, nquads, rdfxml,                  n3 or jsonld, or an extension or media type"
            ))
        })?;
    run::origins::parse_with_origins(text.as_bytes(), rdf_format, base)
        .map_err(|e| PyValueError::new_err(e.to_string()))
}

/// Runs the ontology quality checks over RDF files, read into one graph, as `semops check`
/// does.
///
/// `engine` is `"both"` (the default: the shapes and the queries, merged), `"sparql"` or
/// `"shacl"`. `data`, a list of files, is checked against the ontology `paths` give, as
/// `semops check --data` does: every check reads the two together, and CNF-001 to CNF-005
/// also compare the data with the ontology's declarations. Returns a dict: `findings`, a
/// list of dicts (`check_id`, `category`, `title`, `severity`, `focus_node`,
/// `focus_is_blank`, `path`, `value`, `message`, `remediation`, `sources`, and `origins` and
/// `basis`: the named graphs or files what the finding rests on came from, and whether that is
/// its own `"triple"` or its `"focus"` node's description; and `source_file` and `line`, where
/// the check knows the place in a file, as the TARQL checks do); `failed`, the
/// checks whose query did not run; `complete`, false when there are any; and `not_run`, the
/// registry's checks this run did not run, each a dict of `check_id` and `reason` (without
/// `data`, the five CNF checks among them, and without `queries` the five TQL checks), so the
/// findings are not read as every check's.
///
/// `queries`, a list of TARQL query files or folders (read for their `*.sparql`, `*.rq`,
/// `*.tarql` and `*.tq` files), is reviewed as `semops check --queries` reviews it: TQL-001
/// to TQL-005 compare the queries' BIND statements across files and with their CONSTRUCT
/// templates, and CNF-001 to CNF-005 check what the templates build against the ontology,
/// with the source `sketch`.
///
/// `severity`, a dict such as `{"VOC-001": "Violation"}`, sets a check's severity over the
/// registry's default, as `semops check --severity` does, and `"off"` drops its findings.
/// `severity_policy`, a path, is the Ontology Quality Suite's policy file, and `stringency`
/// the stage to apply when it has several; `severity` goes on top. A moved finding keeps the
/// check's own severity as `declared_severity`, and `severity_changes` lists each re-mapping
/// (`check_id`, `declared`, `applied`, `findings`). An unknown check id or stage, or a level
/// a policy file would not accept, is a `ValueError`.
///
/// `inference`, `"rdfs"` or `"owl-rl"`, adds that closure to the graph before the checks
/// run, as `semops check --inference` does: with the data, when `data` is given. The default,
/// `"none"`, checks what is asserted.
///
/// `checks`, a list of check ids, runs only those, as `semops check --check` does: the others
/// are not run at all (not run and dropped), and are listed in `not_run` as not asked for. A
/// caller that runs the checks in stages pays for each once. An id the registry does not
/// have is a `ValueError`.
///
/// `registry` (a `registry.json`), `shapes` (a directory of `*.ttl`) and `sparql` (a list of
/// directories of `*.rq`) put a project's own checks in place of the embedded ones, any of
/// the three alone, as the Ontology Quality Suite's `--registry`, `--shapes` and
/// `--sparql-dir` do. `severity` and `checks` are then checked against that registry.
#[pyfunction]
#[pyo3(signature = (*paths, engine = "both", data = None, severity = None, severity_policy = None, stringency = None, queries = None, inference = "none", checks = None, registry = None, shapes = None, sparql = None))]
#[allow(clippy::too_many_arguments)]
fn check<'py>(
    py: Python<'py>,
    paths: Vec<String>,
    engine: &str,
    data: Option<Vec<String>>,
    severity: Option<HashMap<String, String>>,
    severity_policy: Option<&str>,
    stringency: Option<&str>,
    queries: Option<Vec<String>>,
    inference: &str,
    checks: Option<Vec<String>>,
    registry: Option<&str>,
    shapes: Option<&str>,
    sparql: Option<Vec<String>>,
) -> PyResult<Bound<'py, PyDict>> {
    if paths.is_empty() {
        return Err(PyValueError::new_err("check() needs at least one file"));
    }
    let bundle = bundle(registry, shapes, sparql)?;
    let severities = severities(severity, severity_policy, stringency, &bundle.registry)?;
    let paths: Vec<&Path> = paths.iter().map(Path::new).collect();
    let (triples, mut origins) =
        run::load_with_origins(&paths).map_err(|e| PyIOError::new_err(e.to_string()))?;
    let data = match data.filter(|d| !d.is_empty()) {
        None => None,
        Some(data) => {
            let data: Vec<&Path> = data.iter().map(Path::new).collect();
            let (data, data_origins) =
                run::load_with_origins(&data).map_err(|e| PyIOError::new_err(e.to_string()))?;
            origins.extend(data_origins);
            Some(data)
        }
    };
    let queries: Vec<&Path> = queries.iter().flatten().map(Path::new).collect();
    let queries = run::tarql::read(&queries).map_err(|e| PyIOError::new_err(e.to_string()))?;
    run_checks(
        py,
        &triples,
        data.as_deref(),
        &queries,
        &origins,
        engine,
        &severities,
        inference,
        checks,
        &bundle,
    )
}

/// The quality checks over RDF text rather than files. `format` is a media type or a file
/// extension (`"text/turtle"`, `"ttl"`, `"nt"`, `"rdf"`, `"jsonld"` and the rest).
///
/// `data`, RDF text too (in `data_format`, or `format` when that is not given), is checked
/// against the ontology `text` gives, as `check(..., data=[...])` checks files, so data held
/// in memory needs no temporary file. `queries`, a dict of TARQL query texts by file name, is
/// reviewed as `check(..., queries=[...])` reviews files. `severity`, `severity_policy`,
/// `stringency`, `inference`, `checks`, `registry`, `shapes` and `sparql` are as for `check`.
#[pyfunction]
#[pyo3(signature = (text, format = "ttl", engine = "both", base = None, data = None, data_format = None, severity = None, severity_policy = None, stringency = None, queries = None, inference = "none", checks = None, registry = None, shapes = None, sparql = None))]
#[allow(clippy::too_many_arguments)]
fn check_text<'py>(
    py: Python<'py>,
    text: &str,
    format: &str,
    engine: &str,
    base: Option<&str>,
    data: Option<&str>,
    data_format: Option<&str>,
    severity: Option<HashMap<String, String>>,
    severity_policy: Option<&str>,
    stringency: Option<&str>,
    queries: Option<std::collections::BTreeMap<String, String>>,
    inference: &str,
    checks: Option<Vec<String>>,
    registry: Option<&str>,
    shapes: Option<&str>,
    sparql: Option<Vec<String>>,
) -> PyResult<Bound<'py, PyDict>> {
    let bundle = bundle(registry, shapes, sparql)?;
    let severities = severities(severity, severity_policy, stringency, &bundle.registry)?;
    let (triples, mut origins) = parse_text(text, format, base)?;
    let data = match data {
        None => None,
        Some(d) => {
            let (data, data_origins) = parse_text(d, data_format.unwrap_or(format), base)?;
            origins.extend(data_origins);
            Some(data)
        }
    };
    let queries: Vec<run::tarql::Source> = queries
        .into_iter()
        .flatten()
        .map(|(path, text)| run::tarql::Source { path, text })
        .collect();
    run_checks(
        py,
        &triples,
        data.as_deref(),
        &queries,
        &origins,
        engine,
        &severities,
        inference,
        checks,
        &bundle,
    )
}

/// The registry's checks, in its order, as dicts: `id`, `category`, `metric`,
/// `default_severity`, `title`, `description`, `remediation`, and how `check` runs it:
/// `sparql` and `shacl` (whether it has that formulation), `native` (the source name of the
/// native code that runs it under every engine, or `None`), `with_data` (it runs only when
/// `check` is given `data`, or TARQL `queries`, whose CONSTRUCT templates it checks as data),
/// `with_queries` (only when it is given TARQL `queries`), `runs`,
/// and `not_run` (why nothing runs it, or `None`). The registry could also list checks that
/// only the Python suite or the VS Code extension runs; `runs` would be `False` for those.
#[pyfunction]
fn list_checks(py: Python<'_>) -> PyResult<Bound<'_, PyList>> {
    let registry = semops_checks::Registry::builtin();
    let coverage = run::coverage(registry).map_err(|e| PyValueError::new_err(e.to_string()))?;
    let list = PyList::empty(py);
    for (c, how) in registry.checks().iter().zip(&coverage) {
        let d = PyDict::new(py);
        d.set_item("id", &c.id)?;
        d.set_item("category", &c.category)?;
        d.set_item("metric", &c.metric)?;
        d.set_item("default_severity", &c.default_severity)?;
        d.set_item("title", &c.title)?;
        d.set_item("description", &c.description)?;
        d.set_item("remediation", &c.remediation)?;
        d.set_item("sparql", how.sparql)?;
        d.set_item("shacl", how.shacl)?;
        d.set_item("native", how.native)?;
        d.set_item("with_data", how.with_data)?;
        d.set_item("with_queries", how.with_queries)?;
        d.set_item("runs", how.runs())?;
        d.set_item("not_run", how.not_run)?;
        list.append(d)?;
    }
    Ok(list)
}

/// TARQL queries against the ontology set they map into, as `semops prefix-alignment` reports
/// them, and the Ontology Quality Suite's `prefix_alignment.check_tarql_ontology_alignment`.
///
/// `queries` and `ontology` are lists of files or folders: query folders are read for their
/// `*.sparql`, `*.rq`, `*.tarql` and `*.tq` files, ontology folders for their `*.ttl`,
/// `*.owl`, `*.rdf`, `*.xml`, `*.n3` and `*.nt` files. Each `PREFIX` a query declares is
/// compared with the ontology files' prefixes, leaving out `rdf`, `rdfs`, `owl`, `xsd`, `xml`
/// and `ignore_prefixes`; then the classes and properties the CONSTRUCT templates build that
/// the ontology set never declares are listed, and the IRIs the WHERE clauses name that it does
/// not declare, in a namespace it declares other terms in.
///
/// Returns a dict with the suite's field names: `prefix_misalignments` (each `tarql_file`,
/// `prefix`, `tarql_namespace`, `kind` and `detail`, the kind `namespace_mismatch`,
/// `prefix_name_mismatch` or `undeclared_namespace`), `undeclared_terms` (each `kind`,
/// `class` or `property`, `term` and `detail`), then `undeclared_iris` (each `tarql_file`,
/// `iri` and `detail`), `unparsed_queries` (each `tarql_file` and `error`: a query not read as
/// SPARQL, whose WHERE clause was not checked), `is_clean`, and `text`, the report as the
/// command prints it. A file that cannot be read is an `OSError`; a template that is not Turtle
/// once its variables are entities, a `ValueError`.
#[pyfunction]
#[pyo3(signature = (queries, ontology, *, ignore_prefixes = None))]
fn prefix_alignment<'py>(
    py: Python<'py>,
    queries: Vec<String>,
    ontology: Vec<String>,
    ignore_prefixes: Option<Vec<String>>,
) -> PyResult<Bound<'py, PyAny>> {
    let queries: Vec<&Path> = queries.iter().map(Path::new).collect();
    let ontology: Vec<&Path> = ontology.iter().map(Path::new).collect();
    let report = py.detach(|| -> PyResult<serde_json::Value> {
        let io = |e: run::Error| PyIOError::new_err(e.to_string());
        let sources = run::tarql::read(&queries).map_err(io)?;
        let ontology = run::alignment::Ontology::read(&ontology).map_err(io)?;
        let ignore = run::alignment::ignored(&ignore_prefixes.unwrap_or_default());
        let report = run::alignment::check(&sources, &ontology, &ignore)
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        let mut value =
            serde_json::to_value(&report).map_err(|e| PyValueError::new_err(e.to_string()))?;
        value["text"] = serde_json::Value::String(report.text());
        Ok(value)
    })?;
    py.import("json")?
        .call_method1("loads", (report.to_string(),))
}

/// Two versions of an ontology compared, as `semops diff` compares them and the Ontology
/// Quality Suite's `version-diff`: classes, properties, subclass edges, disjointness,
/// equivalence, domains, ranges, property characteristics and labels and comments. Removing
/// or narrowing anything is a major change, adding or widening a minor one, and changing only
/// labels and comments a patch. Imports are not followed.
///
/// `old` and `new` are files. Returns the suite's `diff.json` as a dict: `old` and `new`, each
/// kind of change (`added_classes`, `removed_properties`, `narrowed_domain`, ...), and `bump`,
/// the suggested bump (`major`, `minor`, `patch` or `none`). Beside them are
/// `version_claims`, the release's version claims the change does not bear out (each `kind`
/// and `message`: an `owl:backwardCompatibleWith` on a major change, an `owl:versionInfo`
/// that is not the version in `owl:versionIRI`, a version that moved by less than the change
/// calls for), and `text`, the report as the command prints it. A file that cannot be read is
/// an `OSError`.
#[pyfunction]
fn diff<'py>(
    py: Python<'py>,
    old: std::path::PathBuf,
    new: std::path::PathBuf,
) -> PyResult<Bound<'py, PyAny>> {
    let report = py.detach(|| -> PyResult<serde_json::Value> {
        let io = |e: run::Error| PyIOError::new_err(e.to_string());
        let old_triples = run::load(&[old.as_path()]).map_err(io)?;
        let new_triples = run::load(&[new.as_path()]).map_err(io)?;
        let comparison = semops_checks::diff::compare(&old_triples, &new_triples);
        let mut value = comparison.json();
        value["text"] = serde_json::Value::String(
            comparison.text(&old.to_string_lossy(), &new.to_string_lossy()),
        );
        Ok(value)
    })?;
    py.import("json")?
        .call_method1("loads", (report.to_string(),))
}

/// The quality checks' repairs, run on an ontology file, as `semops repair` runs them: the
/// checks, then each finding's quick fix, a SPARQL Update bound to the finding and to the
/// project's standards, one after another. Nothing is written: the repaired document is
/// returned.
///
/// `checks` limits it to those checks' findings; the default is every check with a repair.
/// `language` is the language tag of labels a repair adds, `version_info` the
/// `owl:versionInfo` one adds, `ontology_base` the base IRI of an `owl:Ontology` one declares,
/// and `redundant_equivalence_policy` (`keepEquivalentClass` or `keepSubClassOf`) which axiom
/// LOG-003's repair keeps.
///
/// Returns a dict: `text`, the repaired document; `rewritten`, whether it was written out
/// whole, without the file's comments and layout (a repair removed triples, or the file is
/// not Turtle), rather than the original with the added triples appended; and `repairs`, one
/// dict per repair made, with `check_id`, `title`, `focus_node`, `kind` (`insert` or
/// `replace`), `added` and `removed` (how many triples) and `update`, the SPARQL Update run.
/// A file that cannot be read is an `OSError`; a repair that fails, a `ValueError`.
#[pyfunction]
#[pyo3(signature = (path, *, checks = None, language = "en", version_info = "0.1.0", ontology_base = "https://example.org/ontology/", redundant_equivalence_policy = "keepEquivalentClass"))]
fn repair<'py>(
    py: Python<'py>,
    path: std::path::PathBuf,
    checks: Option<Vec<String>>,
    language: &str,
    version_info: &str,
    ontology_base: &str,
    redundant_equivalence_policy: &str,
) -> PyResult<Bound<'py, PyAny>> {
    if !matches!(
        redundant_equivalence_policy,
        "keepEquivalentClass" | "keepSubClassOf"
    ) {
        return Err(PyValueError::new_err(format!(
            "redundant_equivalence_policy is keepEquivalentClass or keepSubClassOf, not {redundant_equivalence_policy:?}"
        )));
    }
    let standards = semops_checks::repair::Standards {
        default_language_tag: language.to_owned(),
        redundant_equivalence_policy: redundant_equivalence_policy.to_owned(),
        default_ontology_base_iri: ontology_base.to_owned(),
        default_version_info: version_info.to_owned(),
        ..semops_checks::repair::Standards::default()
    };
    let checks = checks.unwrap_or_default();
    let report = py.detach(|| -> PyResult<serde_json::Value> {
        use semops_checks::repair::{self, Kind};
        let (document, prefixes) =
            repair::load_document(&path).map_err(|e| PyIOError::new_err(e.to_string()))?;
        let original = std::fs::read_to_string(&path).unwrap_or_default();
        let turtle = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("ttl"));
        let repaired =
            repair::repair_document(document, &prefixes, &original, turtle, &checks, &standards)
                .map_err(|e| PyValueError::new_err(e.to_string()))?;
        let repairs: Vec<serde_json::Value> = repaired
            .applied
            .iter()
            .map(|a| {
                serde_json::json!({
                    "check_id": a.outcome.check_id,
                    "title": a.outcome.title,
                    "focus_node": a.focus_node,
                    "kind": if a.outcome.kind == Kind::Insert { "insert" } else { "replace" },
                    "added": a.outcome.added.len(),
                    "removed": a.outcome.removed.len(),
                    "update": a.outcome.update,
                })
            })
            .collect();
        Ok(serde_json::json!({
            "text": repaired.text,
            "rewritten": repaired.rewritten,
            "repairs": repairs,
        }))
    })?;
    py.import("json")?
        .call_method1("loads", (report.to_string(),))
}

/// Runs the `semops` command with `argv`, program name first, and returns its exit status:
/// what the wheel's `semops` console script calls.
///
/// The command holds no Python objects, so the GIL is released while it runs.
/// `--max-query-memory` is not enforced here: the extension cannot install the counting
/// allocator the `semops` binary has.
#[pyfunction]
fn main(py: Python<'_>, argv: Vec<String>) -> i32 {
    let code = py.detach(|| semops::main_with(argv.into_iter().map(OsString::from)));
    // The command writes to the process's own stdout, which Python does not flush.
    let _ = std::io::Write::flush(&mut std::io::stdout());
    // ExitCode carries no number to read back, but compares: every status the command
    // returns is one of 0 to 255.
    (0..=255u8)
        .find(|n| ExitCode::from(*n) == code)
        .map_or(1, i32::from)
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_wrapped(wrap_pymodule!(holosdb::_holosdb))?;
    m.add_wrapped(wrap_pymodule!(shacl_py::shacl))?;
    m.add_wrapped(wrap_pymodule!(tarka_py::tarka_py))?;
    m.add_wrapped(wrap_pymodule!(closure::closure))?;
    m.add_function(wrap_pyfunction!(check, m)?)?;
    m.add_function(wrap_pyfunction!(check_text, m)?)?;
    m.add_function(wrap_pyfunction!(list_checks, m)?)?;
    m.add_function(wrap_pyfunction!(prefix_alignment, m)?)?;
    m.add_function(wrap_pyfunction!(diff, m)?)?;
    m.add_function(wrap_pyfunction!(repair, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
