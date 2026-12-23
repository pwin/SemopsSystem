"""Writes the expected reports `semops closure check` is tested against, from the
modularisation workbook's `ontology_closure.py`, the tool the command ports.

    python generate.py PATH/TO/ontology_closure.py

Each report is the tool's `check_closure` output, with `files` made relative to the
catalogue's directory so that it does not depend on where the fixture is checked out.
"""
import importlib.util
import json
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
ONT = "https://example.org/ontologies/"

# (report name, catalogue relative to the fixture root, entry)
CASES = [
    ("hr-2026.1", "catalog-v001.xml", ONT + "hr/2026.1"),
    ("hr-2026.2", "catalog-v001.xml", ONT + "hr/2026.2"),
    ("people-2026.2", "catalog-v001.xml", ONT + "people/2026.2"),
    ("align-gist-2026.1", "catalog-v001.xml", ONT + "align-gist/2026.1"),
    ("align-gist-2026.2", "catalog-v001.xml", ONT + "align-gist/2026.2"),
    ("cycle", "build/sandbox/cycle/catalog-v001.xml", ONT + "hr/2026.1"),
    ("unresolved", "build/sandbox/unresolved/catalog-v001.xml", ONT + "hr/2026.1"),
    ("unpinned", "build/sandbox/unpinned/catalog-v001.xml", ONT + "people/2026.1"),
    ("version", "build/sandbox/version/catalog-v001.xml", ONT + "bridge/people-organisations/2026.1"),
    ("same-layer", "build/sandbox/same-layer/catalog-v001.xml", ONT + "people/2026.1"),
    ("ownership", "build/sandbox/ownership/catalog-v001.xml", ONT + "people/2026.1"),
    ("direct", "build/sandbox/direct/catalog-v001.xml", ONT + "hr/2026.1"),
    ("undeclared", "build/sandbox/undeclared/catalog-v001.xml", ONT + "hr/2026.1"),
    ("module-and-source", "build/sandbox/module-and-source/catalog-v001.xml", ONT + "align-gist/2026.2"),
    ("too-small", "build/sandbox/too-small/catalog-v001.xml", ONT + "align-gist/2026.2"),
    ("blind-replace", "build/sandbox/blind-replace/catalog-v001.xml", ONT + "hr/2026.2"),
    ("mentee", "build/sandbox/mentee/catalog-v001.xml", ONT + "hr/2026.1"),
]


def main(tool: str) -> None:
    spec = importlib.util.spec_from_file_location("ontology_closure", tool)
    oc = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = oc  # its dataclasses look themselves up there
    spec.loader.exec_module(oc)
    policy = json.loads((ROOT / "import-policy.json").read_text(encoding="utf-8"))
    for name, catalog, entry in CASES:
        catalog = ROOT / catalog
        report = oc.check_closure(entry, catalog, policy)
        base = catalog.parent.resolve()
        report["files"] = {
            iri: Path(os.path.relpath(Path(path).resolve(), base)).as_posix()
            for iri, path in report["files"].items()
        }
        report["exit"] = oc.exit_code(report)
        out = HERE / f"{name}.json"
        out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8", newline="\n")
        print(f"{name}: exit {report['exit']}, {sorted({f['rule'] for f in report['findings']})}")


if __name__ == "__main__":
    main(sys.argv[1])
