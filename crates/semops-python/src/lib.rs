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
) -> PyResult<Severities> {
    let registry = semops_checks::Registry::builtin();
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
) -> PyResult<Bound<'py, PyDict>> {
    let engine = engine(engine_name)?;
    let registry = semops_checks::Registry::builtin();
    // The checks hold no Python objects, so other threads may run while they do.
    let mut outcome = py
        .detach(|| -> Result<Run, run::Error> {
            let mut outcome = match data {
                None => run::check_with(triples, registry, &semops_checks::queries(), engine),
                Some(data) => {
                    run::check_with_data(triples, data, registry, &semops_checks::queries(), engine)
                }
            }?;
            if !queries.is_empty() {
                outcome.extend(run::tarql::check(
                    queries,
                    triples,
                    registry,
                    &semops_checks::queries(),
                )?);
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
    for (id, why) in
        run::not_run(registry, engine, given).map_err(|e| PyValueError::new_err(e.to_string()))?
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
    let rdf_format = oxrdfio::RdfFormat::from_extension(format)
        .or_else(|| oxrdfio::RdfFormat::from_media_type(format))
        .ok_or_else(|| PyValueError::new_err(format!("unknown RDF format {format:?}")))?;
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
#[pyfunction]
#[pyo3(signature = (*paths, engine = "both", data = None, severity = None, severity_policy = None, stringency = None, queries = None))]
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
) -> PyResult<Bound<'py, PyDict>> {
    if paths.is_empty() {
        return Err(PyValueError::new_err("check() needs at least one file"));
    }
    let severities = severities(severity, severity_policy, stringency)?;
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
    )
}

/// The quality checks over RDF text rather than files. `format` is a media type or a file
/// extension (`"text/turtle"`, `"ttl"`, `"nt"`, `"rdf"`, `"jsonld"` and the rest).
///
/// `data`, RDF text too (in `data_format`, or `format` when that is not given), is checked
/// against the ontology `text` gives, as `check(..., data=[...])` checks files, so data held
/// in memory needs no temporary file. `queries`, a dict of TARQL query texts by file name, is
/// reviewed as `check(..., queries=[...])` reviews files. `severity`, `severity_policy` and
/// `stringency` are as for `check`.
#[pyfunction]
#[pyo3(signature = (text, format = "ttl", engine = "both", base = None, data = None, data_format = None, severity = None, severity_policy = None, stringency = None, queries = None))]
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
) -> PyResult<Bound<'py, PyDict>> {
    let severities = severities(severity, severity_policy, stringency)?;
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
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
