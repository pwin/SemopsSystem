"""`semops_system.closure` on the modularisation workbook's collection, the fixture the
Rust crate semops-closure is tested against: the same reports as the workbook's
`ontology_closure.py`, as the crate's tests check finding for finding."""

from __future__ import annotations

import json
import shutil
from pathlib import Path

import pytest

import semops_system as so

COLLECTION = Path(__file__).resolve().parents[3] / "crates/semops-closure/tests/fixtures/collection"
ONT = "https://example.org/ontologies/"


@pytest.fixture
def collection(tmp_path):
    """A copy of the collection, to write into."""
    copy = tmp_path / "collection"
    shutil.copytree(COLLECTION, copy)
    return copy


def test_check_reports_as_the_workbook_tool_does():
    report = so.closure.check(f"{ONT}hr/2026.1", COLLECTION / "catalog-v001.xml", COLLECTION / "import-policy.toml")
    expected = json.loads((COLLECTION / "expected/hr-2026.1.json").read_text(encoding="utf-8"))
    for key in ("entry", "valid", "resolved", "closure", "series", "dependencies", "loadOrder", "depth", "exit"):
        assert report[key] == expected[key], key
    assert report["findings"] == []


def test_a_broken_variant_fails_with_the_tools_rules_and_the_module_to_change():
    policy = json.loads((COLLECTION / "import-policy.json").read_text(encoding="utf-8"))
    report = so.closure.check(f"{ONT}hr/2026.1", COLLECTION / "build/sandbox/cycle/catalog-v001.xml", policy)
    assert report["exit"] == 1 and not report["valid"]
    assert {f["rule"] for f in report["findings"]} == {"CYCLE", "LAYER"}
    assert all(f["severity"] == "error" for f in report["findings"])
    assert all("module" in f for f in report["findings"])
    unresolved = so.closure.check(f"{ONT}hr/2026.1", COLLECTION / "build/sandbox/unresolved/catalog-v001.xml", policy)
    assert unresolved["exit"] == 2 and unresolved["findings"][0]["module"] == f"{ONT}hr/2026.1"


def test_check_writes_and_locks_a_closure_that_verify_accepts(collection):
    report = so.closure.check(
        f"{ONT}hr/2026.1",
        collection / "catalog-v001.xml",
        collection / "import-policy.toml",
        out=collection / "build/hr-2026.1",
        closure_iri="https://example.org/closures/hr",
        closure_version="2026.1",
        closure_label="Import closure of hr/2026.1",
        lock=collection / "locks/hr-2026.1.v3.lock.json",
    )
    closure = report["materialised"]
    assert closure["triples"] == 74 and len(closure["canonical"]) == 64
    # The workbook's closure, byte for byte: it has no blank nodes.
    assert Path(closure["ttl"]).read_bytes() == (COLLECTION / "build/hr-2026.1/closure.ttl").read_bytes()
    lock = json.loads(Path(report["lock"]).read_text(encoding="utf-8"))
    assert lock["lockfileVersion"] == 3 and lock["closure"]["canonical"] == closure["canonical"]
    verified = so.closure.verify(report["lock"], collection / "catalog-v001.xml")
    assert verified == {"valid": True, "problems": [], "notes": []}
    # The workbook's own version 2 locks still verify, with a note.
    old = so.closure.verify(collection / "locks/hr-2026.1.lock.json", collection / "catalog-v001.xml")
    assert old["valid"] and "no canonical hash" in old["notes"][0]


def test_catalog_writes_the_workbook_catalogue(collection):
    original = (collection / "catalog-v001.xml").read_bytes()
    (collection / "catalog-v001.xml").unlink()
    result = so.closure.catalog(collection)
    assert result["valid"] and len(result["entries"]) == 12 and result["kept"] == []
    assert (collection / "catalog-v001.xml").read_bytes() == original


def test_errors_are_value_errors():
    with pytest.raises(ValueError, match="lock needs out"):
        so.closure.check("x", COLLECTION / "catalog-v001.xml", COLLECTION / "import-policy.toml", lock="a.json")
    with pytest.raises(ValueError, match="kernel"):
        so.closure.check(
            "x",
            COLLECTION / "catalog-v001.xml",
            {"layers": {"core": 1}, "series": {"x": {"layer": "kernel", "namespace": "x#"}}},
        )
