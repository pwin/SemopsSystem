//! An update larger than one commit is refused as a limit, not reported as damage
//! (pwin/SemopsSystem#155).
//!
//! On the persistent backend an update runs inside a commit scope that buffers every write
//! until the end, so the scope has a ceiling. Reaching it used to come back as "corrupt
//! store", which read as damage to a store that was fine. These run with a low ceiling, set
//! through `RocksStorage::set_max_scope_ops`, so that a few hundred quads reach it.

#![cfg(feature = "rocksdb")]

use holos_engine::{Engine, EngineError};
use holos_security::Session;
use holos_store::{RocksStorage, StorageError, Store};
use std::path::Path;

const EX: &str = "http://example.com/";

/// Buffered operations one commit may hold here: a handful of quads' worth.
const LIMIT: usize = 300;

fn open(path: &Path, limit: Option<usize>) -> Engine {
    let mut storage = RocksStorage::open(path).expect("open the store");
    if let Some(ops) = limit {
        storage.set_max_scope_ops(ops);
    }
    Engine::with_store(Store::with_storage(storage))
}

fn update(engine: &mut Engine, text: &str) -> Result<(), EngineError> {
    let mut session = Session::unrestricted(engine.store()).expect("session");
    holos_engine::update::update(engine, &mut session, text, None).map(|_| ())
}

/// `INSERT DATA` of `n` new quads, numbered from `from`, in `graph` or the default graph.
fn insert(from: usize, n: usize, graph: Option<&str>) -> String {
    let triples: String = (from..from + n)
        .map(|i| format!("<{EX}s{i}> <{EX}p> <{EX}o{i}> . "))
        .collect();
    match graph {
        Some(g) => format!("INSERT DATA {{ GRAPH <{EX}{g}> {{ {triples} }} }}"),
        None => format!("INSERT DATA {{ {triples} }}"),
    }
}

#[test]
fn an_update_past_the_limit_is_a_limit_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut engine = open(dir.path(), Some(LIMIT));
    update(&mut engine, &insert(0, 5, None)).expect("a small update");
    let before = engine.store().len();

    let error = update(&mut engine, &insert(100, 200, None)).expect_err("past the limit");
    assert!(
        matches!(error, EngineError::Storage(StorageError::LimitExceeded(_))),
        "{error:?}"
    );
    assert_eq!(error.kind(), ("commit-limit", 500), "{error}");
    let message = error.to_string();
    assert!(!message.contains("corrupt"), "{message}");
    assert!(message.contains("Nothing was written"), "{message}");
    assert!(message.contains("--bulk"), "{message}");

    // Nothing was written, and the store goes on taking updates.
    assert_eq!(engine.store().len(), before);
    update(&mut engine, &insert(50, 5, None)).expect("a small update after the refusal");
    let after = engine.store().len();
    assert_eq!(after, before + 5);

    // On disk too: the refused update left nothing behind.
    drop(engine);
    assert_eq!(open(dir.path(), None).store().len(), after);
}

/// `CLEAR` and `DROP` remove a graph quad by quad inside the update's commit, so a graph
/// larger than one commit cannot be dropped that way. This records where that stands: the
/// refusal is the limit, said as one, and the graph is left whole.
#[test]
fn dropping_a_graph_larger_than_one_commit_is_refused_as_the_limit() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut engine = open(dir.path(), Some(LIMIT));
    // Built in updates small enough to fit, so the graph outgrows one commit only as a whole.
    for batch in 0..20 {
        update(&mut engine, &insert(batch * 5, 5, Some("g"))).expect("a small update");
    }
    let before = engine.store().len();
    assert_eq!(before, 100);

    let error = update(&mut engine, &format!("DROP GRAPH <{EX}g>")).expect_err("past the limit");
    assert_eq!(error.kind(), ("commit-limit", 500), "{error}");
    assert_eq!(engine.store().len(), before, "the graph is left whole");
}

/// The default limit is not this test's low one: the same drop succeeds on a store opened
/// without it.
#[test]
fn the_same_drop_fits_under_the_default_limit() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut engine = open(dir.path(), None);
    update(&mut engine, &insert(0, 100, Some("g"))).expect("insert");
    update(&mut engine, &format!("DROP GRAPH <{EX}g>")).expect("drop");
    assert_eq!(engine.store().len(), 0);
}
