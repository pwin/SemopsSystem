"""The wheel is typed (#39): it ships `py.typed` and stubs for its own functions and for the
three engines' modules, and the stubs agree with the functions the extension really has."""

import ast
import importlib.resources
import inspect
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest

import semops_system as so

STUBS = ["__init__.pyi", "_native.pyi", "holos.pyi", "shacl.pyi", "tarka.pyi"]


def test_the_wheel_ships_py_typed_and_the_stubs():
    package = importlib.resources.files("semops_system")
    assert package.joinpath("py.typed").is_file()
    for name in STUBS:
        stub = package.joinpath(name)
        assert stub.is_file(), name
        assert stub.read_text(encoding="utf-8").strip(), f"{name} is empty"


def stub_parameters(name: str) -> dict[str, list[str]]:
    """Each function in a stub, and its parameters' names in order, `*` before keyword-only."""
    text = importlib.resources.files("semops_system").joinpath(name).read_text(encoding="utf-8")
    out = {}
    for node in ast.parse(text).body:
        if isinstance(node, ast.FunctionDef):
            a = node.args
            names = [p.arg for p in a.posonlyargs + a.args]
            if a.vararg:
                names.append("*" + a.vararg.arg)
            names += [p.arg for p in a.kwonlyargs]
            out[node.name] = names
    return out


def runtime_parameters(function) -> list[str]:
    names = []
    for p in inspect.signature(function).parameters.values():
        names.append("*" + p.name if p.kind is p.VAR_POSITIONAL else p.name)
    return names


@pytest.mark.parametrize("name", ["check", "check_text", "list_checks", "prefix_alignment"])
def test_the_stubs_name_the_parameters_the_functions_take(name):
    assert stub_parameters("_native.pyi")[name] == runtime_parameters(getattr(so, name))


def test_every_name_the_holos_stub_declares_exists():
    text = importlib.resources.files("semops_system").joinpath("holos.pyi").read_text(encoding="utf-8")
    declared = {
        n.name
        for n in ast.parse(text).body
        if isinstance(n, (ast.ClassDef, ast.FunctionDef)) and not n.name.startswith("_")
    }
    missing = sorted(d for d in declared if not hasattr(so.holos, d))
    assert not missing, missing


def test_a_type_checker_sees_the_types(tmp_path: Path):
    pytest.importorskip("mypy")
    program = tmp_path / "use.py"
    program.write_text(
        textwrap.dedent(
            """
            import semops_system as so
            from semops_system.holos import Store

            store: so.holos.Store = Store()
            added: int = store.load_text("<urn:a> <urn:b> <urn:c> .", format="nt")
            run = so.check_text("<urn:a> <urn:b> <urn:c> .", format="nt")
            complete: bool = run["complete"]
            first_id: str | None = run["findings"][0]["check_id"] if run["findings"] else None
            ids: list[str] = [c["id"] for c in so.list_checks()]
            with_queries: bool = so.list_checks()[0]["with_queries"]
            line: int | None = run["findings"][0]["line"] if run["findings"] else None
            aligned: bool = so.prefix_alignment(["q.rq"], ["o.ttl"], ignore_prefixes=["ex"])["is_clean"]
            named: list[str] = [i["iri"] for i in so.prefix_alignment(["q.rq"], ["o.ttl"])["undeclared_iris"]]
            wrong: str = store.load_text("x")  # an int is not a str
            """
        )
    )
    result = subprocess.run(
        [sys.executable, "-m", "mypy", "--no-incremental", "--python-version", "3.11", str(program)],
        capture_output=True,
        text=True,
    )
    lines = [l for l in result.stdout.splitlines() if l.startswith(str(program))]
    # Exactly one error, the deliberate one on the last line: everything else type-checks.
    assert len(lines) == 1, result.stdout
    assert "Incompatible types in assignment" in lines[0], result.stdout
