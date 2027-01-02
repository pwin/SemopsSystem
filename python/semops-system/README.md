# semops-system

SemOps System as one Python package:

- the HOLOS RDF 1.2 store and SPARQL 1.2 engine, with GeoSPARQL, SHACL and the `fn:`,
  `afn:` and `spif:` function libraries;
- the SHACL engine;
- tarka, for mapping tables and data frames to RDF;
- the 61 ontology quality checks.

One native extension holds them all, built from one commit of the
[SemOps System workspace](https://github.com/pwin/SemopsSystem).

The package is typed: it ships `py.typed`, and stubs for its own functions and for
`holos`, `shacl` and `tarka`, the same stubs the separate engine wheels carry.

```sh
pip install semops-system
pip install "semops-system[polars]"     # to map Polars data frames with tarka as well
```

```python
import semops_system as so

store = so.holos.Store()                      # in memory; Store("path") persists to disk
store.update("""
    PREFIX ex: <http://example.org/>
    INSERT DATA { ex:alice ex:age 42 {| ex:source ex:census |} }
""")
store.query("ASK { ?r <http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies> ?t }")   # True

report = so.shacl.Shapes.from_file("shapes.ttl").validate_file("data.ttl")
report.conforms

mapping = so.tarka.Mapping.tarql_file("people.tarql")
mapping.triplify(polars_frame)

run = so.check("ontology.ttl")                # the quality checks, as `semops check` runs them
for finding in run["findings"]:
    print(finding["severity"], finding["check_id"], finding["focus_node"])
```

`so.holos`, `so.shacl` and `so.tarka` are the modules the `holosdb`, `shacl` and
`tarka-rdf` wheels carry, with the same classes and functions, so their documentation
applies as it stands:
[HOLOS](https://github.com/pwin/SemopsSystem/tree/main/holos/crates/holos-python),
[SHACL engine](https://github.com/pwin/SemopsSystem/tree/main/shacl/crates/shacl-python),
[tarka](https://github.com/pwin/SemopsSystem/tree/main/tarka/crates/tarka-python).

`so.check(*paths, engine="both", data=None, severity=None)` reads the files into one graph
and runs each check as a SHACL shape and as a SPARQL query, merging the findings.
`so.check_text(text, format)` does the same for text, and `so.list_checks()` lists the
registry, each check with how `check` runs it (`sparql`, `shacl`, `native`), and `runs` and
`not_run` for the 5 that only the suite or the extension runs. With `data`, a list of
files, the data is also checked against the ontology the paths give (CNF-001 to CNF-005,
`with_data` in the list), as `semops check --data` does; `check_text(text, data=...)` takes
the data as text, so data held in memory needs no file. `severity`, such as
`{"VOC-001": "Violation"}` (or `"off"`), sets a check's severity over the registry's
default, as `semops check --severity` does, and `severity_policy=` with `stringency=` reads
the Ontology Quality Suite's policy file, as `--severity-policy` does. A finding that was
moved keeps the check's own severity as `declared_severity`, and `severity_changes` lists
every re-mapping. `inference="rdfs"` or `"owl-rl"` adds that closure before the checks run,
as `semops check --inference` does, and `checks=["LOG-001", ...]` runs only those checks, as
`semops check --check` does: the rest are not run at all, and `not_run` lists them as not asked
for. `registry=` (a `registry.json`), `shapes=` (a directory) and `sparql=` (a list of
directories) put a project's own checks in place of the embedded ones, as the Ontology Quality
Suite's `--registry`, `--shapes` and `--sparql-dir` do. A run is a dict: `findings`, `failed` (the checks whose
query did not run) and `complete`, which is false when any did not.

`so.holos.owl_profile(paths)` reads RDF files as one graph of OWL 2 axioms and says which of
OWL 2 DL, EL, QL and RL it is in, and for each it is not in, which axiom breaks which rule, as
`semops profile` does and ROBOT's `validate-profile` did; `so.holos.owl_profile_text(text)`
does the same for text. The same report runs as REA-010 to REA-012 in `check()`. `so.holos.owl_classify(paths)` and
`owl_classify_text(text)` classify an ontology as OWL 2 EL, as `semops classify` does: the
class hierarchy, unsatisfiable classes, consistency and the types of individuals.
`so.holos.owl_bounds(paths, query=None)` and `owl_bounds_text(text)` give lower and upper
bounds on what an OWL 2 DL ontology entails about its individuals, as `semops bounds` does,
and answer a monotone SPARQL query over both, with certain and undecided answers.

`so.diff(old, new)` compares two versions of an ontology as `semops diff` does, and the
Ontology Quality Suite's `version-diff`. It returns the suite's `diff.json` as a dict: each
kind of change, the suggested `bump`, the release's `version_claims` the change does not bear
out, and `text`, the report. `so.repair(path, checks=None, ...)` runs the checks' repairs as
`semops repair` does and returns the repaired document (`text`), whether it was written out
whole (`rewritten`), and each repair made (`repairs`). It writes nothing.

`so.closure` is `semops closure`, for modular ontologies. `so.closure.catalog(root)` writes
the OASIS XML catalogue from each release file's `owl:versionIRI`.
`so.closure.check(entry, catalog, policy)` resolves the entry's import closure and applies
the governance policy (a TOML or JSON file, or a dict), returning the report the workbook's
`ontology_closure.py` gave, each finding with the module it is about. With `out=` and
`lock=` it writes the closure (`closure.trig` and `closure.ttl`) and a lock. And
`so.closure.verify(lock, catalog)` checks a lock against the catalogue and the files.

```python
report = so.closure.check(
    "https://example.org/ontologies/hr/2026.1", "catalog-v001.xml", "import-policy.toml",
    out="build/hr-2026.1", lock="locks/hr-2026.1.lock.json",
)
report["valid"], report["loadOrder"], report["materialised"]["canonical"]
so.closure.verify("locks/hr-2026.1.lock.json", "catalog-v001.xml")["valid"]
```

## The `semops` command

The wheel installs the `semops` command, the same command as the binary, with every
subcommand: `serve`, `query`, `load`, `validate`, `map`, `check`, `diff`, `repair` and the
rest. A build that has Python needs nothing else to gate on the quality checks:

```sh
pip install semops-system
semops check ontology/*.ttl --format sarif --out semops.sarif
```

`python -m semops_system` runs it too. Under `semops serve`, `--max-query-memory` is not
enforced: an extension module cannot install the counting allocator the binary has. For a
server, prefer the binary or the container image.

tarka produces RDF 1.1. To get RDF 1.2 from its output, load it into a store and run SPARQL
1.2. For example, this annotates every mapped triple with its source:

```sparql
INSERT { ?s ?p ?o {| ex:source ex:spreadsheet |} } WHERE { ?s ?p ?o }
```

## Releases

- 0.39.3: `check` gives one REA-010 to REA-012 finding for each OWL 2 profile violation. Two on
  one property, its domain and its range, were merged into one, which kept one of the two messages
  at random (#198).
- 0.39.2: every XSD integer type comes back as an `int` from `to_dict()`, a row's values and
  `Literal.to_python()`, not only `xsd:integer`, `xsd:long` and `xsd:int` (#154). A CONSTRUCT
  writes a triple with a triple term in it once (#183), and each triple once past a million (#156).
  `prefix_alignment` and VOC-001 no longer report what is not wrong (#184, #186).
- 0.39.1: with a project's own registry, the findings of two checks it does not list, both
  `UNMAPPED`, are no longer merged into one when they share a focus node, path and value (#187).
  REA-020 to REA-022's titles, descriptions and remediation describe SemOps System's own OWL 2
  reasoning as well as a DL reasoner's (#188).
- 0.39.0: `check` and `check_text` take three new parameters:
  - `checks=[...]`, which runs only those checks; the others are not run, and `not_run` lists
    them as not asked for;
  - `inference="rdfs"` or `"owl-rl"`;
  - `registry=`, `shapes=` and `sparql=`, a project's own checks in place of the embedded ones,
    as the Ontology Quality Suite's `--registry`, `--shapes` and `--sparql-dir`.
- 0.38.0: `STRDT` keeps the lexical form and datatype it is given, as SPARQL 1.1 has it:
  `STRDT("5000.00", xsd:decimal)` used to give `"5000"`. New in this release:
  - `so.diff` and `so.repair`;
  - `Store.remove`, `Store.drop_graph` and `QuerySolution.node`;
  - `pretty=True` on `serialize` and `dump`, which writes Turtle with `[ … ]` and `( … )`;
  - `CommitLimitError`, for an update too large for one commit.
- 0.37.2: `semops check` no longer reports REA-022 ("left undecided whether any other class is
  unsatisfiable") just because an ontology has a data property range or a functional data
  property, which on their own cannot make a class unsatisfiable. It still does where a class
  restricts the property's value, or the ontology is outside OWL 2 EL.
- 0.37.1 fixes a wrong answer: under `FROM <g>`, an aggregate over a join (`SUM`, `COUNT(*)`,
  `GROUP BY`, ...) was computed over the default graph instead of `<g>`, and `SELECT DISTINCT ?p`
  named the default graph's predicates. Queries using `GRAPH`, or `default_graph=[...]`, were
  right before and are unchanged.
- 0.37.0 adds `holos.parse` and `parse_text`, a document's quads in the order it writes them
  with its prefixes as declared, and `holos.sparql_algebra`, a query's algebra in SSE. The
  standalone `shacl` binary in the release no longer takes `--inference owl-rl`, as its help
  always said; `semops validate` keeps it.
- 0.36.0 adds HOLOS's own OWL 2 reasoning (`holos.owl_profile`, `owl_classify` and
  `owl_bounds`), modular ontologies (`semops_system.closure`), TARQL mappings checked against
  their ontology (`check(..., queries=[...])` and `prefix_alignment`), and findings that say
  where they come from (`origins`, `basis`, `source_file`, `line`). **`check` runs REA-010 to
  REA-012 and REA-020 to REA-022 by default**: REA-020, an inconsistent ontology, and REA-021,
  an unsatisfiable class, are Violations, so a check that passed under 0.35.0 can now find one.
- 0.35.0 completes GeoSPARQL 1.1: `geof:asDGGS` answers in AusPIX's rHEALPix grid, and the
  set operations take points, lines and mixtures as well as polygons. **A geometry function
  now answers in its first input's reference system**, as GeoSPARQL 1.1 recommends, where it
  answered in CRS84: a buffer around a British National Grid point comes back in the grid.
  `holos:transform` in a query converts an answer to another system.
- 0.34.2 takes QUDT and EPSG unit IRIs in `geof:length`, `area`, `perimeter`, `distance` and
  `buffer`, where only OGC's were accepted. It reads N-Triples and N-Quads that start with
  RDF 1.2's `VERSION` line. And an OWL 2 RL contradiction (`REA-005` in `check()`,
  `Store.entail()`'s `inconsistencies`) now names the same individuals however the data is
  written. The rest of the patch is for the WebAssembly package's `parse` and its TypeScript
  types.
- 0.34.1 gives each pair once from a GeoSPARQL topology property (`?a geo:sfWithin ?b`
  returned a row for every way it reached a geometry) and reports an RDF/XML document's
  prefixes in `prefixes()`, read from its `xmlns` declarations. The rest of the patch is for
  the WebAssembly package's `parse` and graph API.
- 0.34.0 validates against the OWL 2 RL closure (`semops_system.shacl`, `inference="owl-rl"`),
  gives each `Store.entail()` inconsistency the `terms` its rule matched, runs `REA-005` and
  `REA-006` in `check()`, and brings GeoSPARQL to 73 of 1.1's 74 functions, with GML and KML
  literals and corrected Egenhofer relations. A `v*` release tag now publishes to PyPI.
- 0.33.0 reads the Ontology Quality Suite's severity policies (`severity_policy=`), sets a
  check's severity (`severity=`), says which checks did not run (`not_run`), reads RDF data
  from memory in `check_text()`, and adds `holos.parse_results()` for another engine's
  SPARQL results, `query(default_graph=...)`, and prefixes in document order.
- 0.32.0 adds a graph API to `semops_system.holos` (term objects, `triples()`, `subjects()`,
  `objects()`, `value()`, prefixes, `load_text()`), OWL 2 RL entailment
  (`Store.entail(profile="owl-rl")`), and `check(..., data=[...])` for the CNF checks.
- 0.31.1 fixes SHACL-SPARQL for a `$this` inside an RDF 1.2 triple term, and
  HOLOS's `SERVICE` for the variables inside one.
- 0.31.0 needs Polars only with `[polars]`, adds `upload` and `download` and reads Azure Blob
  Storage URLs as inputs, and carries the SHACL fix for a computed `?value`.
- 0.30.0 installs the `semops` command, which now has `diff` and `repair`.
- 0.29.0 was the first native release.
- 0.29.0.dev1 was a bridge that installed three separately released engines (holosdb
  0.27.0, shacl 0.3.9 and tarka-rdf 0.3.1) under these names. Code written against it keeps
  working.

Wheels are built for Linux (x86_64 and aarch64, glibc 2.28 or later), macOS (Apple Silicon)
and Windows (x64), each for every CPython from 3.11. On other platforms, an Intel Mac among
them since 0.36.0, pip builds from the sdist, which needs a Rust toolchain, a C++ compiler and
libclang.

Licence: MIT OR Apache-2.0.
