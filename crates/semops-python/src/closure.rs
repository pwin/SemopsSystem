//! `semops_system.closure`: modular ontologies, as `semops closure` does them (decision
//! 0016). `catalog`, `check` and `verify`, each returning a dict.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use semops_closure::{catalog as cat, check as chk, lock, materialise, policy::Policy};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

fn error(e: semops_closure::Error) -> PyErr {
    PyValueError::new_err(e.0)
}

/// JSON as Python objects, through the `json` module.
fn to_python<'py>(py: Python<'py>, value: &serde_json::Value) -> PyResult<Bound<'py, PyAny>> {
    py.import("json")?
        .call_method1("loads", (value.to_string(),))
}

/// Writes the OASIS XML catalogue (`catalog-v001.xml`) from each release file's
/// `owl:versionIRI`, as `semops closure catalog` does, and validates it.
///
/// Every Turtle file directly in the release folders under `root` is read: `folders`, or by
/// default core, domains, bridges, applications, alignments, vendor and modules, those that
/// exist. The catalogue goes to `out`, `root/catalog-v001.xml` by default; an entry already
/// in it that no release file declares was written by hand, and is kept.
///
/// Returns a dict: `entries` (`{version IRI: path relative to the catalogue}`), `kept` (the
/// names kept from the catalogue already there), `problems` (one line for each entry whose
/// file is missing or declares another version) and `valid`. A file that does not parse, or
/// two files that claim one version, is a `ValueError`.
#[pyfunction]
#[pyo3(signature = (root, *, out = None, folders = None))]
fn catalog<'py>(
    py: Python<'py>,
    root: PathBuf,
    out: Option<PathBuf>,
    folders: Option<Vec<String>>,
) -> PyResult<Bound<'py, PyDict>> {
    let out = out.unwrap_or_else(|| root.join("catalog-v001.xml"));
    let folders = folders.unwrap_or_else(|| cat::FOLDERS.iter().map(|f| (*f).to_owned()).collect());
    let generated = py
        .detach(|| cat::generate(&root, &folders, &out))
        .map_err(error)?;
    let dict = PyDict::new(py);
    dict.set_item("entries", generated.entries)?;
    dict.set_item("kept", generated.kept)?;
    dict.set_item("valid", generated.problems.is_empty())?;
    dict.set_item("problems", generated.problems)?;
    Ok(dict)
}

/// A policy given as a path (TOML for a `.toml` name, else the workbook's JSON) or as a dict.
fn read_policy(py: Python<'_>, policy: &Bound<'_, PyAny>) -> PyResult<Policy> {
    if policy.is_instance_of::<PyDict>() {
        let text: String = py
            .import("json")?
            .call_method1("dumps", (policy,))?
            .extract()?;
        return Policy::from_json(&text).map_err(error);
    }
    let path: PathBuf = policy.extract().map_err(|_| {
        PyValueError::new_err("policy is a path to a TOML or JSON policy file, or a dict")
    })?;
    Policy::read(&path).map_err(error)
}

/// Resolves the import closure of `entry` through `catalog` and applies `policy`'s rules, as
/// `semops closure check` does: UNRESOLVED, VERSION, UNPINNED, CYCLE, LAYER, CONFLICT,
/// OWNERSHIP, DIRECT and UNDECLARED, and the FANOUT and DEPTH warnings.
///
/// `policy` is a path, TOML or the workbook's `import-policy.json`, or the same as a dict.
/// Returns the report as a dict with the workbook tool's keys: `entry`, `valid`, `resolved`,
/// `findings` (each `rule`, `severity`, `message` and, where it is about one, `module`),
/// `closure`, `series`, `dependencies`, `loadOrder`, `depth` and `files`, and `exit` (0
/// pass, 1 a rule failed, 2 an import did not resolve).
///
/// With `out`, a closure that passes is written there as `closure.trig` (one named graph per
/// module version) and `closure.ttl` (one merged graph with the closure's own header, named
/// by `closure_iri`, `closure_version` and `closure_label`), and `materialised` gives its
/// `iri`, `trig`, `ttl`, `triples`, `prefixes` and `canonical` hash. With `lock` as well, a
/// lock (`lockfileVersion` 3) is written there, `sources` giving members' `source`, and
/// `lock` gives its path. A file that cannot be read is a `ValueError`.
#[pyfunction]
#[pyo3(signature = (entry, catalog, policy, *, out = None, closure_iri = None, closure_version = None, closure_label = None, lock = None, sources = None))]
#[allow(clippy::too_many_arguments)]
fn check<'py>(
    py: Python<'py>,
    entry: &str,
    catalog: PathBuf,
    policy: &Bound<'py, PyAny>,
    out: Option<PathBuf>,
    closure_iri: Option<String>,
    closure_version: Option<String>,
    closure_label: Option<String>,
    lock: Option<PathBuf>,
    sources: Option<HashMap<String, String>>,
) -> PyResult<Bound<'py, PyAny>> {
    if lock.is_some() && out.is_none() {
        return Err(PyValueError::new_err(
            "lock needs out: a lock records the closure written there",
        ));
    }
    let policy = read_policy(py, policy)?;
    let sources: BTreeMap<String, String> = sources.unwrap_or_default().into_iter().collect();
    let entry = entry.to_owned();
    let value = py
        .detach(|| -> Result<serde_json::Value, semops_closure::Error> {
            let report = chk::check(&entry, &catalog, &policy)?;
            let mut value =
                serde_json::to_value(&report).map_err(|e| semops_closure::Error(e.to_string()))?;
            value["exit"] = report.exit_code().into();
            if let (true, Some(dir)) = (report.valid, &out) {
                let mut naming = materialise::Naming::for_entry(&entry);
                if let Some(iri) = closure_iri {
                    naming.iri = iri;
                }
                naming.version = closure_version;
                if let Some(label) = closure_label {
                    naming.label = label;
                }
                let closure = materialise::materialise(&report, dir, &naming)?;
                let prefixes: serde_json::Map<String, serde_json::Value> = closure
                    .prefixes
                    .iter()
                    .map(|(name, ns)| (name.clone(), ns.clone().into()))
                    .collect();
                value["materialised"] = serde_json::json!({
                    "iri": closure.iri,
                    "trig": closure.trig.to_string_lossy(),
                    "ttl": closure.ttl.to_string_lossy(),
                    "triples": closure.triples,
                    "prefixes": prefixes,
                    "canonical": closure.canonical,
                });
                if let Some(path) = &lock {
                    lock::build(&report, &catalog, Some(&closure), &sources)?.write(path)?;
                    value["lock"] = path.to_string_lossy().into_owned().into();
                }
            }
            Ok(value)
        })
        .map_err(error)?;
    to_python(py, &value)
}

/// Verifies a lock against `catalog` and the files, as `semops closure verify` does: each
/// member must still resolve to the same file, with the same bytes, version IRI and imports,
/// and a version 3 lock's closure, when it is built, the same canonical hash. A version 2
/// lock, which has none, is verified by its members' file hashes, with a note.
///
/// Returns a dict: `valid`, `problems` (one line for each thing that no longer matches) and
/// `notes` (what was not checked, or changed harmlessly). A lock or catalogue that cannot be
/// read is a `ValueError`.
#[pyfunction]
fn verify<'py>(py: Python<'py>, lock: PathBuf, catalog: PathBuf) -> PyResult<Bound<'py, PyDict>> {
    let verification = py
        .detach(|| lock::verify(&lock::Lock::read(&lock)?, &catalog))
        .map_err(error)?;
    let dict = PyDict::new(py);
    dict.set_item("valid", verification.problems.is_empty())?;
    dict.set_item("problems", PyList::new(py, verification.problems)?)?;
    dict.set_item("notes", PyList::new(py, verification.notes)?)?;
    Ok(dict)
}

/// Modular ontologies, as `semops closure` does them: `catalog` writes the catalogue from the
/// release headers, `check` resolves an entry's closure and applies the governance policy,
/// writing and locking it on request, and `verify` checks a lock.
#[pymodule]
pub fn closure(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(catalog, m)?)?;
    m.add_function(wrap_pyfunction!(check, m)?)?;
    m.add_function(wrap_pyfunction!(verify, m)?)?;
    Ok(())
}
