"""Type stubs for `semops_system`: the pwin RDF toolchain as one Python package.

`holos`, `shacl` and `tarka` are typed as the holosdb, shacl and tarka-rdf wheels type them;
`check`, `check_text`, `diff`, `list_checks`, `prefix_alignment` and `repair` as `_native.pyi`
gives them, and
`closure` as `closure.pyi` does.
"""

from . import closure as closure
from . import holos as holos
from . import shacl as shacl
from . import tarka as tarka
from ._native import (
    check as check,
    check_text as check_text,
    diff as diff,
    list_checks as list_checks,
    prefix_alignment as prefix_alignment,
    repair as repair,
)

__version__: str
ENGINES: dict[str, str]

__all__ = [
    "ENGINES",
    "__version__",
    "check",
    "check_text",
    "closure",
    "diff",
    "holos",
    "list_checks",
    "prefix_alignment",
    "repair",
    "shacl",
    "tarka",
]
