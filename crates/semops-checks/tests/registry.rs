//! The embedded registry is whole, consistent with itself, and the same as the suite's.

use oxrdf::{Graph, NamedOrBlankNodeRef, TermRef, Triple};
use oxrdfio::{RdfFormat, RdfParser};
use semops_checks::{Registry, file, files, queries, shapes};
use std::path::PathBuf;

#[test]
fn the_registry_parses_with_its_61_checks() {
    let registry = Registry::builtin();
    assert_eq!(registry.checks().len(), 61);
    assert_eq!(registry.namespace(), semops_checks::NAMESPACE);
    let str001 = registry.get("STR-001").expect("STR-001");
    assert_eq!(str001.category, "structural");
    assert_eq!(str001.default_severity, "Violation");
    assert_eq!(
        registry.categories()[..2],
        ["structural", "logical"],
        "categories in first-seen order"
    );
    assert!(Registry::from_json(r#"{"namespace":"x","checks":[]}"#).is_ok());
}

#[test]
fn a_registry_that_names_a_check_twice_is_refused() {
    let check = r#"{"id":"X-1","category":"c","metric":"m","default_severity":"Info","title":"t",
        "description":"d","remediation":"r","cucumber_feature":"f","cucumber_scenario":"s"}"#;
    let text = format!(r#"{{"namespace":"x","checks":[{check},{check}]}}"#);
    let error = Registry::from_json(&text).expect_err("duplicate id");
    assert!(error.to_string().contains("X-1"), "{error}");
}

#[test]
fn every_query_reports_a_check_the_registry_has() {
    let registry = Registry::builtin();
    let all = queries();
    assert_eq!(all.len(), 44);
    for query in &all {
        assert!(
            registry.get(&query.id).is_some(),
            "{} names no check",
            query.path
        );
        assert!(
            query.text.contains(&format!("oq:{}", query.id)),
            "{} does not tag its results with its own id",
            query.path
        );
    }
    let specific: Vec<&str> = all
        .iter()
        .filter(|q| q.subject_specific)
        .map(|q| q.id.as_str())
        .collect();
    assert_eq!(specific, ["TQL-004", "TQL-005"]);
}

fn shapes_graph() -> Graph {
    let mut graph = Graph::new();
    for shape_file in shapes() {
        for quad in RdfParser::from_format(RdfFormat::Turtle).for_slice(shape_file.text.as_bytes())
        {
            let quad = quad.unwrap_or_else(|e| panic!("{}: {e}", shape_file.path));
            graph.insert(&Triple::from(quad));
        }
    }
    graph
}

#[test]
fn every_shape_resolves_to_a_registered_check() {
    let registry = Registry::builtin();
    let graph = shapes_graph();
    assert_eq!(shapes().count(), 6);
    let node_shape = oxrdf::NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#NodeShape");
    let mut resolved = std::collections::BTreeSet::new();
    for shape in graph.subjects_for_predicate_object(oxrdf::vocab::rdf::TYPE, node_shape) {
        let id = registry
            .resolve_in_shapes(None, Some(shape), &graph)
            .unwrap_or_else(|| panic!("{shape} resolves to no check"));
        resolved.insert(id.to_owned());
    }
    assert!(resolved.len() >= 20, "{resolved:?}");
    // A nested property shape resolves through the node shape that holds it.
    let property = oxrdf::NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#property");
    let nested = graph
        .triples_for_predicate(property)
        .find_map(|t| match t.object {
            TermRef::BlankNode(b) => Some(NamedOrBlankNodeRef::from(b)),
            _ => None,
        })
        .expect("a nested property shape");
    assert!(
        registry
            .resolve_in_shapes(None, Some(nested), &graph)
            .is_some()
    );
}

#[test]
fn check_ids_resolve_from_components_and_shapes() {
    let registry = Registry::builtin();
    let oq = |id: &str| format!("{}{id}", semops_checks::NAMESPACE);
    assert_eq!(
        registry.resolve_check_id(Some(&oq("STR-001")), None),
        Some("STR-001")
    );
    assert_eq!(
        registry.resolve_check_id(
            Some("http://www.w3.org/ns/shacl#MinCountConstraintComponent"),
            Some(&oq("QUA-001"))
        ),
        Some("QUA-001")
    );
    assert_eq!(registry.resolve_check_id(Some(&oq("NOPE-1")), None), None);
}

#[test]
fn the_repair_manifest_names_templates_that_exist() {
    let manifest: serde_json::Value =
        serde_json::from_str(file("repairs/manifest.json").expect("manifest")).expect("JSON");
    let checks = manifest["checks"].as_object().expect("checks");
    let mut templates = 0;
    for (id, entry) in checks {
        let named: Vec<&str> = entry["template"]
            .as_str()
            .into_iter()
            .chain(
                entry["templatesByPolicy"]
                    .as_object()
                    .into_iter()
                    .flat_map(|m| m.values().filter_map(|v| v.as_str())),
            )
            .collect();
        assert!(!named.is_empty(), "{id} names no template");
        for template in named {
            assert!(
                file(&format!("repairs/{template}")).is_some(),
                "{id}: {template} missing"
            );
            templates += 1;
        }
    }
    assert_eq!(templates, 18);
}

/// The suite's checkout, if this machine has one: `ONTOLOGY_SUITE`, or the layout the
/// workspace is developed in, with the upstream clones beside it.
fn suite_resources() -> Option<PathBuf> {
    let candidates = std::env::var_os("ONTOLOGY_SUITE")
        .map(PathBuf::from)
        .into_iter()
        .chain(std::iter::once(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../upstream/consolidated-ontology-quality-suite-python"),
        ));
    candidates
        .map(|root| root.join("ontology_suite/resources"))
        .find(|p| p.join("registry.json").is_file())
}

/// The copy here and the suite's are the same, character for character but for line
/// endings. Skipped where there is no checkout, which is CI: this is a test for whoever
/// edits both, which is who breaks it.
#[test]
fn the_embedded_copy_matches_the_suite_checkout() {
    let Some(root) = suite_resources() else {
        eprintln!("no ontology suite checkout; set ONTOLOGY_SUITE to compare");
        return;
    };
    let normalise = |s: &str| s.replace("\r\n", "\n");
    let mut theirs = Vec::new();
    for sub in ["registry.json", "shapes", "sparql", "repairs"] {
        let path = root.join(sub);
        if path.is_file() {
            theirs.push(sub.to_owned());
            continue;
        }
        let mut stack = vec![path];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("readable") {
                let entry = entry.expect("entry").path();
                if entry.is_dir() {
                    stack.push(entry);
                } else {
                    let relative = entry.strip_prefix(&root).expect("under root");
                    theirs.push(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    theirs.sort();
    let ours: Vec<&str> = files().iter().map(|f| f.path).collect();
    assert_eq!(ours, theirs, "the two copies hold different files");
    for path in theirs {
        let text = std::fs::read_to_string(root.join(&path)).expect("readable");
        assert_eq!(
            normalise(file(&path).expect("embedded")),
            normalise(&text),
            "{path} differs from the suite's"
        );
    }
}

/// Which checks run, and how. The registry lists every check the suite and the extension
/// know; `coverage` is what keeps `semops check --list` from implying it runs them all.
#[test]
fn coverage_says_which_checks_run() {
    let registry = Registry::builtin();
    let all = semops_checks::run::coverage(registry).expect("coverage");
    let ids: Vec<&str> = all.iter().map(|c| c.id.as_str()).collect();
    let order: Vec<&str> = registry.checks().iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, order, "in the registry's order");
    let get = |id: &str| all.iter().find(|c| c.id == id).expect(id);

    // Both formulations; one; native code alongside them; native code alone.
    assert_eq!(get("STR-001").summary(), "sparql+shacl");
    assert_eq!(get("STR-005").summary(), "sparql");
    assert_eq!(get("DAT-001").summary(), "sparql+shacl+native");
    assert_eq!(get("DAT-001").native, Some("literal-typing"));
    assert_eq!(get("VOC-001").summary(), "native");
    assert_eq!(get("VOC-001").native, Some("vocabulary"));

    // Every portable query runs, so every check with one runs.
    let all_queries = queries();
    let portable: Vec<&str> = all_queries
        .iter()
        .filter(|q| !q.subject_specific)
        .map(|q| q.id.as_str())
        .collect();
    assert!(portable.iter().all(|id| get(id).sparql));

    // Every check runs, given what it reads.
    assert!(all.iter().all(|c| c.runs() && c.not_run.is_none()));
    // CNF runs, but only with the data given apart, or TARQL queries, whose CONSTRUCT
    // templates it checks as data.
    use semops_checks::run::{Engine, Given};
    let data = Given {
        data: true,
        queries: false,
    };
    let queries_given = Given {
        data: false,
        queries: true,
    };
    let cnf = get("CNF-003");
    assert!(cnf.with_data && cnf.runs() && cnf.not_run.is_none());
    assert_eq!(cnf.summary(), "with --data/--queries");
    assert!(!cnf.runs_under(Engine::Both, Given::default()));
    assert!(cnf.runs_under(Engine::Shacl, data));
    assert!(cnf.runs_under(Engine::Both, queries_given));
    assert!(
        cnf.not_run_under(Engine::Both, Given::default())
            .unwrap()
            .contains("--data")
    );
    // TQL runs, but only with TARQL query files: TQL-001 to TQL-003 as native code, TQL-004
    // and TQL-005 as queries over the BIND facts graph, under every engine.
    let tql: Vec<&str> = all
        .iter()
        .filter(|c| c.with_queries)
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(tql, ["TQL-001", "TQL-002", "TQL-003", "TQL-004", "TQL-005"]);
    let tql004 = get("TQL-004");
    assert_eq!(tql004.summary(), "with --queries");
    assert!(!tql004.sparql && tql004.native.is_none());
    assert!(tql004.runs_under(Engine::Shacl, queries_given));
    assert!(!tql004.runs_under(Engine::Both, data));
    assert!(
        get("TQL-001")
            .not_run_under(Engine::Both, data)
            .unwrap()
            .contains("--queries")
    );
    // REA-020 to REA-022, from the OWL 2 bounds and EL classification, under every engine.
    assert_eq!(get("REA-020").summary(), "native");
    assert_eq!(get("REA-022").native, Some("owl-reasoning"));
    // REA-010 to REA-012, from the OWL 2 profile report, under every engine.
    assert_eq!(get("REA-010").summary(), "native");
    assert_eq!(get("REA-012").native, Some("owl-profile"));
    // REA-005 and REA-006, from the OWL 2 RL closure, under every engine.
    assert_eq!(get("REA-005").summary(), "native");
    assert_eq!(get("REA-006").native, Some("owl-rl"));
    assert_eq!(all.iter().filter(|c| c.runs()).count(), 61);
    assert_eq!(all.iter().filter(|c| c.with_data).count(), 5);
}

/// What a run did not run, which `semops check` prints and Python's `check()` returns, so a
/// report is not read as every check's.
#[test]
fn not_run_names_what_a_run_leaves_out() {
    use semops_checks::run::{Engine, Given, not_run};
    let registry = Registry::builtin();
    let ids = |engine, data, queries| -> Vec<String> {
        not_run(registry, engine, Given { data, queries })
            .expect("coverage")
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    };
    // Given both, everything runs, and given the queries alone too, since CNF checks what their
    // templates build; given neither, the five CNF checks and the five TQL checks do not.
    assert!(ids(Engine::Both, true, true).is_empty());
    assert!(ids(Engine::Both, false, true).is_empty());
    assert_eq!(ids(Engine::Both, true, false).len(), 5);
    let without = ids(Engine::Both, false, false);
    assert_eq!(without.len(), 10);
    assert!(without.iter().any(|id| id == "CNF-001"));
    assert!(without.iter().any(|id| id == "TQL-004"));
    // Each reason is one sentence, as printed, with no line break or run of spaces left in it.
    for (_, why) in not_run(registry, Engine::Shacl, Given::default()).expect("coverage") {
        assert!(!why.contains("  ") && !why.contains('\n'), "{why:?}");
    }
    // --engine shacl leaves out the checks that have only a query, but not TQL-004: a query
    // over the facts graph, it is the only formulation and runs under every engine.
    let shacl = not_run(
        registry,
        Engine::Shacl,
        Given {
            data: true,
            queries: true,
        },
    )
    .expect("coverage");
    assert!(shacl.iter().all(|(id, _)| !id.starts_with("TQL")));
    assert!(shacl.len() > 10);
    let (_, why) = shacl
        .iter()
        .find(|(id, _)| id == "STR-005")
        .expect("query-only");
    assert!(why.contains("--engine shacl"), "{why}");
}
