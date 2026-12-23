"""Type stubs for `semops_system.closure`: modular ontologies, as `semops closure` does them.

`catalog` writes the catalogue from the release headers, `check` resolves an entry's import
closure and applies the governance policy, writing and locking it on request, and `verify`
checks a lock. Crates/semops-python's `closure.rs`.
"""

import os
from typing import Any, Literal, NotRequired, TypedDict

_Path = str | os.PathLike[str]

class Catalogue(TypedDict):
    entries: dict[str, str]
    kept: list[str]
    problems: list[str]
    valid: bool

class Finding(TypedDict):
    rule: str
    severity: Literal["error", "warning"]
    message: str
    module: NotRequired[str]

class Materialised(TypedDict):
    iri: str
    trig: str
    ttl: str
    triples: int
    prefixes: dict[str, str]
    canonical: str

Report = TypedDict(
    "Report",
    {
        "entry": str,
        "valid": bool,
        "resolved": bool,
        "findings": list[Finding],
        "closure": list[str],
        "series": dict[str, str],
        "dependencies": dict[str, list[str]],
        "loadOrder": list[str] | None,
        "depth": int | None,
        "files": dict[str, str],
        "exit": Literal[0, 1, 2],
        "materialised": NotRequired[Materialised],
        "lock": NotRequired[str],
    },
)

class Verification(TypedDict):
    valid: bool
    problems: list[str]
    notes: list[str]

def catalog(
    root: _Path, *, out: _Path | None = None, folders: list[str] | None = None
) -> Catalogue: ...
def check(
    entry: str,
    catalog: _Path,
    policy: _Path | dict[str, Any],
    *,
    out: _Path | None = None,
    closure_iri: str | None = None,
    closure_version: str | None = None,
    closure_label: str | None = None,
    lock: _Path | None = None,
    sources: dict[str, str] | None = None,
) -> Report: ...
def verify(lock: _Path, catalog: _Path) -> Verification: ...
