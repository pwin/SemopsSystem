//! The modularisation workbook's collection, checked, materialised and locked as the
//! workbook's `ontology_closure.py` does it. `fixtures/collection` is a copy of the
//! collection, its sandbox's broken variants and its locks; `expected/` holds the tool's
//! reports, written by `expected/generate.py`.

use semops_closure::check::{Report, check};
use semops_closure::lock::{self, Lock};
use semops_closure::materialise::{Naming, materialise};
use semops_closure::policy::Policy;
use semops_closure::{catalog, check::Severity};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const ONT: &str = "https://example.org/ontologies/";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/collection")
}

fn policy() -> Policy {
    Policy::read(&fixture().join("import-policy.json")).expect("the policy")
}

/// The cases `expected/generate.py` writes: report name, catalogue, entry.
fn cases() -> Vec<(&'static str, String, String)> {
    let main = |name: &'static str, entry: &str| {
        (name, "catalog-v001.xml".to_owned(), format!("{ONT}{entry}"))
    };
    let sandbox = |name: &'static str, entry: &str| {
        (
            name,
            format!("build/sandbox/{name}/catalog-v001.xml"),
            format!("{ONT}{entry}"),
        )
    };
    vec![
        main("hr-2026.1", "hr/2026.1"),
        main("hr-2026.2", "hr/2026.2"),
        main("people-2026.2", "people/2026.2"),
        main("align-gist-2026.1", "align-gist/2026.1"),
        main("align-gist-2026.2", "align-gist/2026.2"),
        sandbox("cycle", "hr/2026.1"),
        sandbox("unresolved", "hr/2026.1"),
        sandbox("unpinned", "people/2026.1"),
        sandbox("version", "bridge/people-organisations/2026.1"),
        sandbox("same-layer", "people/2026.1"),
        sandbox("ownership", "people/2026.1"),
        sandbox("direct", "hr/2026.1"),
        sandbox("undeclared", "hr/2026.1"),
        sandbox("module-and-source", "align-gist/2026.2"),
        sandbox("too-small", "align-gist/2026.2"),
        sandbox("blind-replace", "hr/2026.2"),
        sandbox("mentee", "hr/2026.1"),
    ]
}

/// A report as the tool's JSON has it: `files` relative to the catalogue, findings without
/// the `module` this adds, and the exit status.
fn as_the_tool_writes_it(report: &Report, catalog: &Path) -> Value {
    let mut v = serde_json::to_value(report).expect("serialises");
    let base = catalog.parent().expect("a directory");
    let files: BTreeMap<String, String> = report
        .paths
        .iter()
        .map(|(iri, p)| (iri.clone(), relative(p, base)))
        .collect();
    v["files"] = serde_json::to_value(files).expect("files");
    for f in v["findings"].as_array_mut().expect("findings") {
        f.as_object_mut().expect("a finding").remove("module");
    }
    v["exit"] = report.exit_code().into();
    v
}

/// `path` relative to `base`, for two paths under the fixture.
fn relative(path: &Path, base: &Path) -> String {
    let (path, base) = (
        std::path::absolute(path).unwrap(),
        std::path::absolute(base).unwrap(),
    );
    let ours: Vec<_> = path.components().collect();
    let theirs: Vec<_> = base.components().collect();
    let shared = ours.iter().zip(&theirs).take_while(|(a, b)| a == b).count();
    let mut parts = vec!["..".to_owned(); theirs.len() - shared];
    parts.extend(
        ours[shared..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

fn normalise(mut v: Value) -> Value {
    // `..` segments, which absolute() keeps and the tool's resolve() takes out.
    if let Some(files) = v.get_mut("files").and_then(Value::as_object_mut) {
        for path in files.values_mut() {
            let text = path.as_str().unwrap_or_default();
            let mut out: Vec<&str> = Vec::new();
            for part in text.split('/') {
                if part == ".." && out.last().is_some_and(|p| *p != "..") {
                    out.pop();
                } else {
                    out.push(part);
                }
            }
            *path = out.join("/").into();
        }
    }
    v
}

#[test]
fn every_case_is_reported_as_the_workbook_tool_reports_it() {
    let policy = policy();
    for (name, catalog, entry) in cases() {
        let catalog = fixture().join(catalog);
        let report = check(&entry, &catalog, &policy).unwrap_or_else(|e| panic!("{name}: {e}"));
        let ours = normalise(as_the_tool_writes_it(&report, &catalog));
        let text = std::fs::read_to_string(fixture().join(format!("expected/{name}.json")))
            .expect("the expected report");
        let theirs = normalise(serde_json::from_str(&text).expect("json"));
        assert_eq!(ours, theirs, "{name}");
    }
}

#[test]
fn the_toml_policy_is_the_json_policy() {
    let toml = Policy::read(&fixture().join("import-policy.toml")).expect("toml");
    assert_eq!(toml, policy());
}

#[test]
fn each_finding_names_the_module_to_change() {
    let catalog = fixture().join("build/sandbox/direct/catalog-v001.xml");
    let report = check(&format!("{ONT}hr/2026.1"), &catalog, &policy()).expect("checks");
    let direct: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.rule == "DIRECT")
        .collect();
    assert!(!direct.is_empty());
    for f in direct {
        assert_eq!(f.module.as_deref(), Some(&*format!("{ONT}hr/2026.1")));
        assert_eq!(f.severity, Severity::Error);
    }
    let unresolved = check(
        &format!("{ONT}hr/2026.1"),
        &fixture().join("build/sandbox/unresolved/catalog-v001.xml"),
        &policy(),
    )
    .expect("checks");
    let f = &unresolved.findings[0];
    assert_eq!(f.rule, "UNRESOLVED");
    assert_eq!(
        f.module.as_deref(),
        Some(&*format!("{ONT}hr/2026.1")),
        "the importer"
    );
}

/// A copy of the collection to write into.
fn copy_of_the_collection() -> tempfile::TempDir {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).expect("mkdir");
        for entry in std::fs::read_dir(from).expect("read_dir") {
            let entry = entry.expect("entry");
            let target = to.join(entry.file_name());
            if entry.file_type().expect("type").is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), &target).expect("copy");
            }
        }
    }
    let dir = tempfile::tempdir().expect("tempdir");
    copy(&fixture(), dir.path());
    dir
}

/// (entry, closure series, closure version, build folder and lock, canonical hash of the
/// workbook's built closure.ttl). The workbook's labels shorten the entry to the part after
/// `ONT`, which is the version folder's name with a `/`.
const RELEASED: [(&str, &str, &str, &str, &str); 4] = [
    (
        "hr/2026.1",
        "hr",
        "2026.1",
        "hr-2026.1",
        "bf998088a85a93bab85da940ff903deed2be521b0d9b574d3d7021b3adacd247",
    ),
    (
        "hr/2026.2",
        "hr",
        "2026.2",
        "hr-2026.2",
        "b0ef20a2b77c5099de4abee779dd39f9100f1359dbea3b4f86ffeb25fd47a969",
    ),
    (
        "align-gist/2026.1",
        "align-gist",
        "2026.1",
        "align-gist-2026.1",
        "9e4a3224a728fcf61ea2bbd01ddff05add13e5d73d7c44a1de814f9f2a61e3be",
    ),
    (
        "align-gist/2026.2",
        "align-gist",
        "2026.2",
        "align-gist-2026.2",
        "9d32942693815593625f7cdd3384b61e5f179e0e73d5cb9cff76a9474970e474",
    ),
];

#[test]
fn the_closures_and_locks_are_the_workbook_tools() {
    let copy = copy_of_the_collection();
    let root = copy.path();
    let catalog = root.join("catalog-v001.xml");
    for (entry, series, version, folder, canonical) in RELEASED {
        let report = check(&format!("{ONT}{entry}"), &catalog, &policy()).expect("checks");
        assert!(report.valid, "{entry}");
        let naming = Naming {
            iri: format!("https://example.org/closures/{series}"),
            version: Some(version.to_owned()),
            label: format!("Import closure of {entry}"),
        };
        let closure =
            materialise(&report, &root.join("build").join(folder), &naming).expect("materialises");
        let theirs =
            Lock::read(&fixture().join(format!("locks/{folder}.lock.json"))).expect("lock");
        let sources: BTreeMap<String, String> = theirs
            .members
            .iter()
            .map(|(iri, m)| (iri.clone(), m.source.clone()))
            .collect();
        let ours = lock::build(&report, &catalog, Some(&closure), &sources).expect("locks");

        // The tool's version 2 lock, field for field, and one field more.
        assert_eq!(ours.lockfile_version, 3);
        assert_eq!(ours.entry, theirs.entry);
        assert_eq!(ours.catalog, theirs.catalog);
        assert_eq!(ours.load_order, theirs.load_order, "{entry}");
        assert_eq!(ours.members, theirs.members, "{entry}");
        let (oc, tc) = (
            ours.closure.as_ref().unwrap(),
            theirs.closure.as_ref().unwrap(),
        );
        assert_eq!(
            (&oc.iri, oc.triples, &oc.file),
            (&tc.iri, tc.triples, &tc.file),
            "{entry}"
        );
        // The same graph as the tool's closure.ttl. Gist's restrictions are blank nodes,
        // labelled afresh on every load, so its closures' bytes, and file hashes, differ
        // from build to build, the workbook tool's own included: only the HR closures,
        // which have none, can be compared byte for byte.
        assert_eq!(oc.canonical.as_deref(), Some(canonical), "{entry}");
        if entry.starts_with("hr/") {
            assert_eq!(oc.sha256, tc.sha256, "{entry}: closure.ttl, byte for byte");
            let built = fixture().join("build").join(folder);
            for file in ["closure.ttl", "closure.trig"] {
                assert_eq!(
                    std::fs::read(root.join("build").join(folder).join(file)).expect("ours"),
                    std::fs::read(built.join(file)).expect("theirs"),
                    "{entry}: {file}"
                );
            }
        }

        // Written and read back, it verifies, with nothing to note.
        let path = root.join(format!("locks/{folder}.v3.lock.json"));
        ours.write(&path).expect("writes");
        let check = lock::verify(&Lock::read(&path).expect("reads"), &catalog).expect("verifies");
        assert_eq!(check, lock::Verification::default(), "{entry}");
    }
}

#[test]
fn the_tools_version_2_locks_verify_with_a_note() {
    let catalog = fixture().join("catalog-v001.xml");
    for (_, _, _, folder, _) in RELEASED {
        let lock = Lock::read(&fixture().join(format!("locks/{folder}.lock.json"))).expect("lock");
        assert_eq!(lock.lockfile_version, 2);
        let v = lock::verify(&lock, &catalog).expect("verifies");
        assert!(v.problems.is_empty(), "{folder}: {:?}", v.problems);
        assert_eq!(v.notes.len(), 1, "{folder}");
        assert!(v.notes[0].contains("no canonical hash"), "{:?}", v.notes);
    }
}

#[test]
fn verify_finds_what_changed() {
    let copy = copy_of_the_collection();
    let root = copy.path();
    let catalog = root.join("catalog-v001.xml");
    let report = check(&format!("{ONT}hr/2026.1"), &catalog, &policy()).expect("checks");
    let closure = materialise(
        &report,
        &root.join("build/hr-2026.1"),
        &Naming::for_entry(&report.entry),
    )
    .expect("materialises");
    let lock = lock::build(&report, &catalog, Some(&closure), &BTreeMap::new()).expect("locks");

    // The same graph written again, with a comment: the bytes change, the graph does not.
    let mut text = std::fs::read_to_string(&closure.ttl).expect("read");
    text.push_str("# rebuilt\n");
    std::fs::write(&closure.ttl, &text).expect("write");
    let v = lock::verify(&lock, &catalog).expect("verifies");
    assert!(v.problems.is_empty(), "{:?}", v.problems);
    assert!(v.notes[0].contains("same graph"), "{:?}", v.notes);

    // Another graph: a problem.
    text.push_str("<https://example.org/x> <https://example.org/y> <https://example.org/z> .\n");
    std::fs::write(&closure.ttl, &text).expect("write");
    let v = lock::verify(&lock, &catalog).expect("verifies");
    assert!(v.problems[0].starts_with("CLOSURE"), "{:?}", v.problems);

    // A member's bytes changed under the same version IRI: never legitimate.
    let core = root.join("core/core-2026.1.ttl");
    let mut bytes = std::fs::read(&core).expect("read");
    bytes.extend_from_slice(b"\n# edited\n");
    std::fs::write(&core, bytes).expect("write");
    let v = lock::verify(&lock, &catalog).expect("verifies");
    assert!(
        v.problems
            .iter()
            .any(|p| p.starts_with("HASH") && p.contains("core/2026.1")),
        "{:?}",
        v.problems
    );
}

#[test]
fn the_catalogue_is_the_tools_and_keeps_entries_written_by_hand() {
    let copy = copy_of_the_collection();
    let root = copy.path();
    let catalog = root.join("catalog-v001.xml");
    let original = std::fs::read(&catalog).expect("read");
    std::fs::remove_file(&catalog).expect("remove");
    let folders: Vec<String> = catalog::FOLDERS.iter().map(|f| (*f).to_owned()).collect();
    let generated = catalog::generate(root, &folders, &catalog).expect("generates");
    assert_eq!(generated.entries.len(), 12);
    assert!(generated.kept.is_empty());
    assert!(generated.problems.is_empty(), "{:?}", generated.problems);
    assert_eq!(
        std::fs::read(&catalog).expect("read"),
        original,
        "byte for byte"
    );

    // An entry written by hand, mapping a series IRI to its latest release, is kept, and
    // validation says what it is.
    let text = String::from_utf8(original).expect("utf-8").replace(
        "</catalog>",
        "  <uri name=\"https://example.org/ontologies/core\" uri=\"core/core-2026.1.ttl\"/>\n</catalog>",
    );
    std::fs::write(&catalog, text).expect("write");
    let generated = catalog::generate(root, &folders, &catalog).expect("generates");
    assert_eq!(generated.kept, [format!("{ONT}core")]);
    assert_eq!(generated.problems.len(), 1);
    assert!(
        generated.problems[0].starts_with("MISMATCH"),
        "{:?}",
        generated.problems
    );
}
