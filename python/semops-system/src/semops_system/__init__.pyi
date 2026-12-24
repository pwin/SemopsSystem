"""Type stubs for `semops_system`: the pwin RDF toolchain as one Python package.

`holos`, `shacl` and `tarka` are typed as the holosdb, shacl and tarka-rdf wheels type them;
`check`, `check_text`, `list_checks` and `prefix_alignment` as `_native.pyi` gives them, and
`closure` as `closure.pyi` does.
"""

from . import closure as closure
from . import holos as holos
from . import shacl as shacl
from . import tarka as tarka
from ._native import (
    check as check,
    check_text as check_text,
    list_checks as list_checks,
    prefix_alignment as prefix_alignment,
)

__version__: str
ENGINES: dict[str, str]

__all__ = [
    "ENGINES",
    "__version__",
    "check",
    "check_text",
    "closure",
    "holos",
    "list_checks",
    "prefix_alignment",
    "shacl",
    "tarka",
]
