"""Type stubs for `semops_system._native`, the one extension module the package is built as.

`check`, `check_text`, `list_checks` and `prefix_alignment` are crates/semops-python's. The
engines' modules are typed by `holos.pyi`, `shacl.pyi` and `tarka.pyi` beside this file, which
are copies of the stubs the holosdb, shacl and tarka-rdf wheels ship (CI checks that they are
the same).
"""

from typing import Literal, TypedDict

from . import holos as _holosdb
from . import shacl as shacl
from . import tarka as tarka_rdf

__version__: str

_Engine = Literal["both", "sparql", "shacl"]
_Severity = Literal["Violation", "Warning", "Info"]

class Finding(TypedDict):
    check_id: str | None
    category: str | None
    title: str | None
    severity: str
    declared_severity: str | None
    focus_node: str
    focus_is_blank: bool
    path: str | None
    value: str | None
    message: str
    remediation: str | None
    sources: list[str]
    origins: list[str]
    basis: Literal["premises", "axiom", "triple", "focus"] | None
    source_file: str | None
    line: int | None

class FailedQuery(TypedDict):
    check_id: str
    error: str

class SeverityChange(TypedDict):
    check_id: str
    declared: str
    applied: str
    findings: int

class NotRun(TypedDict):
    check_id: str
    reason: str

class CheckRun(TypedDict):
    findings: list[Finding]
    failed: list[FailedQuery]
    complete: bool
    severity_changes: list[SeverityChange]
    not_run: list[NotRun]

class CheckInfo(TypedDict):
    id: str
    category: str
    metric: str
    default_severity: str
    title: str
    description: str
    remediation: str
    sparql: bool
    shacl: bool
    native: str | None
    with_data: bool
    with_queries: bool
    runs: bool
    not_run: str | None

def check(
    *paths: str,
    engine: _Engine = "both",
    data: list[str] | None = None,
    severity: dict[str, _Severity] | None = None,
    severity_policy: str | None = None,
    stringency: str | None = None,
    queries: list[str] | None = None,
) -> CheckRun: ...
def check_text(
    text: str,
    format: str = "ttl",
    engine: _Engine = "both",
    base: str | None = None,
    data: str | None = None,
    data_format: str | None = None,
    severity: dict[str, _Severity] | None = None,
    severity_policy: str | None = None,
    stringency: str | None = None,
    queries: dict[str, str] | None = None,
) -> CheckRun: ...
def list_checks() -> list[CheckInfo]: ...

class PrefixMisalignment(TypedDict):
    tarql_file: str
    prefix: str
    tarql_namespace: str
    kind: Literal["namespace_mismatch", "prefix_name_mismatch", "undeclared_namespace"]
    detail: str

class UndeclaredTerm(TypedDict):
    kind: Literal["class", "property"]
    term: str
    detail: str

class UndeclaredIri(TypedDict):
    tarql_file: str
    iri: str
    detail: str

class UnparsedQuery(TypedDict):
    tarql_file: str
    error: str

class AlignmentReport(TypedDict):
    prefix_misalignments: list[PrefixMisalignment]
    undeclared_terms: list[UndeclaredTerm]
    undeclared_iris: list[UndeclaredIri]
    unparsed_queries: list[UnparsedQuery]
    is_clean: bool
    text: str

def prefix_alignment(
    queries: list[str], ontology: list[str], *, ignore_prefixes: list[str] | None = None
) -> AlignmentReport: ...
def main(argv: list[str]) -> int: ...
