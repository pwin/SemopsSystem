"""Type stubs for `semops_system`: the pwin RDF toolchain as one Python package.

`holos`, `shacl` and `tarka` are typed as the holosdb, shacl and tarka-rdf wheels type them;
`check`, `check_text` and `list_checks` as `_native.pyi` gives them.
"""

from . import holos as holos
from . import shacl as shacl
from . import tarka as tarka
from ._native import check as check, check_text as check_text, list_checks as list_checks

__version__: str
ENGINES: dict[str, str]

__all__ = [
    "ENGINES",
    "__version__",
    "check",
    "check_text",
    "holos",
    "list_checks",
    "shacl",
    "tarka",
]
