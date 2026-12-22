#!/usr/bin/env python3
"""Check that every consumer of the toolchain runs the releases in versions.toml.

    python scripts/check_pins.py --repos DIR
    python scripts/check_pins.py --self-check

DIR holds a checkout of each consumer repository: DIR/NAME, NAME as in versions.toml, or else
any directory directly under DIR whose git remote is that repository, so a checkout cloned
under another name is found too. A consumer whose checkout is absent is reported and skipped. The packages checked are the platform's
(semops-system, semops-wasm, semops-wasm-node) and each engine's. A consumer whose lockfiles
name none of them is reported as unchecked, since it cannot be said to be in line. The exit
status is 1 if any locked version differs from versions.toml or a consumer is unchecked, 2 if
nothing could be checked, and 0 otherwise.

Each engine is pinned at [platform] version unless it names a version of its own, since every
engine package is built from the workspace at its version. --self-check reads no consumer: it
checks that [platform] version is the workspace version in Cargo.toml, so a release cannot move
one and not the other, and exits 1 if they differ.

Standard library only, so it runs anywhere Python 3.11+ does.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def remote_names(checkout: Path) -> set[str]:
    """The repository names a checkout's git remotes point at: `turtle-editor-viewer` for
    `https://github.com/pwin/turtle-editor-viewer.git` or `git@github.com:pwin/...`.

    Read from the git config directly, so no git is needed. A worktree's `.git` is a file
    naming its git directory, whose `commondir` holds the shared config.
    """
    git = checkout / ".git"
    if git.is_file():
        line = git.read_text(encoding="utf-8", errors="replace").strip()
        if not line.startswith("gitdir:"):
            return set()
        git = (checkout / line.removeprefix("gitdir:").strip()).resolve()
        common = git / "commondir"
        if common.is_file():
            git = (git / common.read_text(encoding="utf-8").strip()).resolve()
    config = git / "config"
    if not config.is_file():
        return set()
    names = set()
    for url in re.findall(r"^\s*url\s*=\s*(\S+)", config.read_text(encoding="utf-8", errors="replace"), re.M):
        last = re.split(r"[/:]", url.rstrip("/"))[-1]
        names.add(last.removesuffix(".git"))
    return names


def find_checkout(repos: Path, consumer: str) -> tuple[Path | None, bool]:
    """The consumer's checkout, and whether it was found by its remote rather than its name.
    Several checkouts of one repository: the first by name, so the choice is the same on every
    run."""
    named = repos / consumer
    if named.is_dir():
        return named, False
    for child in sorted(p for p in repos.iterdir() if p.is_dir()):
        if consumer in remote_names(child):
            return child, True
    return None, False


def expected_versions(pins: dict) -> dict[tuple[str, str], str]:
    """(ecosystem, package name) -> the version versions.toml says it must be.

    The platform's packages and each engine's. Leaving out the platform's made a consumer that
    had moved to semops-wasm invisible: its lockfile named no package this looked for, so it
    was neither in line nor out of it, and the report said nothing about it.
    """
    platform = pins["platform"]["version"]
    out: dict[tuple[str, str], str] = {}
    for component in [pins["platform"], *pins["engines"].values()]:
        for ecosystem in ("pypi", "npm"):
            names = component.get(ecosystem, [])
            for name in [names] if isinstance(names, str) else names:
                out[(ecosystem, name)] = component.get("version", platform)
    return out


def workspace_version(cargo: Path) -> str:
    """The `version` of Cargo.toml's [workspace.package]."""
    return tomllib.loads(cargo.read_text(encoding="utf-8"))["workspace"]["package"]["version"]


def self_check(pins: dict, cargo: Path) -> int:
    """0 when versions.toml pins the workspace version: [platform], and every engine that names
    one of its own. 1, with each difference printed, when not."""
    want = workspace_version(cargo)
    stale = []
    platform = pins["platform"]["version"]
    if platform != want:
        stale.append(f"[platform] version is {platform}")
    for name, engine in pins["engines"].items():
        if "version" in engine and engine["version"] != want:
            stale.append(f"[engines.{name}] version is {engine['version']}")
    for line in stale:
        print(f"STALE versions.toml: {line}, Cargo.toml's workspace version is {want}")
    if not stale:
        print(f"ok    versions.toml pins the workspace version, {want}")
    return 1 if stale else 0


def locked_npm(path: Path) -> dict[str, str]:
    """Package name -> version, from a package-lock.json (lockfile v2 or v3)."""
    data = json.loads(path.read_text(encoding="utf-8"))
    found: dict[str, str] = {}
    for key, entry in data.get("packages", {}).items():
        if not key:
            continue  # the root project itself
        name = key.rsplit("node_modules/", 1)[-1]
        # A nested copy (node_modules/a/node_modules/b) is still something that runs.
        if "version" in entry:
            found.setdefault(name, entry["version"])
            if found[name] != entry["version"]:
                found[name] = f"{found[name]}, {entry['version']}"
    return found


def locked_uv(path: Path) -> dict[str, str]:
    """Package name -> version, from a uv.lock."""
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    return {p["name"]: p["version"] for p in data.get("package", []) if "version" in p}


READERS = {"package-lock.json": ("npm", locked_npm), "uv.lock": ("pypi", locked_uv)}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--repos", type=Path, help="directory of consumer checkouts")
    mode.add_argument(
        "--self-check",
        action="store_true",
        help="check versions.toml against Cargo.toml's workspace version, and no consumer",
    )
    parser.add_argument("--pins", type=Path, default=ROOT / "versions.toml")
    parser.add_argument("--cargo", type=Path, default=ROOT / "Cargo.toml")
    args = parser.parse_args()

    pins = tomllib.loads(args.pins.read_text(encoding="utf-8"))
    if args.self_check:
        return self_check(pins, args.cargo)
    want = expected_versions(pins)
    checked = 0
    mismatches = 0
    unchecked = 0

    for consumer, spec in pins["consumers"].items():
        repo, by_remote = find_checkout(args.repos, consumer)
        if repo is None:
            print(f"skip  {consumer}: no checkout at {args.repos / consumer}, nor one under {args.repos} whose remote is it")
            continue
        if by_remote:
            print(f"found {consumer} at {repo}, by its git remote")
        checked_before = checked
        read_any = False
        for lockfile in spec["lockfiles"]:
            path = repo / lockfile
            if not path.is_file():
                print(f"skip  {consumer}/{lockfile}: not present")
                continue
            ecosystem, read = READERS[Path(lockfile).name]
            locked = read(path)
            read_any = True
            for (eco, name), version in sorted(want.items()):
                if eco != ecosystem or name not in locked:
                    continue
                checked += 1
                if locked[name] == version:
                    print(f"ok    {consumer}: {name} {version}")
                else:
                    mismatches += 1
                    print(f"DRIFT {consumer}: {name} is {locked[name]}, versions.toml says {version}")
        if read_any and checked == checked_before:
            unchecked += 1
            print(f"NONE  {consumer}: its lockfiles name no package versions.toml pins")

    if checked == 0:
        print("nothing checked: no consumer lockfile names a pinned package")
        return 2
    print(f"\n{checked} pins checked, {mismatches} out of line, {unchecked} consumers unchecked")
    return 1 if mismatches or unchecked else 0


if __name__ == "__main__":
    sys.exit(main())
