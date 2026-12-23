# 0016. `semops closure`: modular ontologies, resolved, governed, materialised and locked

Status: **proposed**, 23 December 2026, for
[#56](https://github.com/pwin/SemopsSystem/issues/56). The issue asks for the command's shape
to be agreed here before it is built. Four of the questions at the end are agreed: the
names, the policy format, folding `reason`, `prefixes` and `dl` into existing commands, and
lock compatibility. One, `extract`, is still open.

## Context

A modular ontology is released as module versions. Each version is a file whose
`owl:versionIRI` names it, and each imports the versions it builds on. An application then
uses one *closure*: the versions its entry module reaches by `owl:imports`, resolved through a
catalogue and checked against governance rules. That work is done today by
`ontology_closure.py`, in the modularisation workbook
(`ontology_modularisation/ontology-collection/tools/`, about 1,000 lines of Python). It uses
SemOps for parsing, its graph API, entailment and output, and ROBOT for what SemOps lacked.
It has seven subcommands:

| Subcommand | What it does |
|---|---|
| `catalog` | Writes an OASIS XML catalogue (`catalog-v001.xml`, the form Protégé and ROBOT read) from each release file's `owl:versionIRI`. |
| `check` | Resolves an entry's imports through the catalogue, applies the rules below, and optionally materialises the closure and writes a lock. |
| `verify` | Checks a lock against the catalogue and the files, by hash. |
| `reason` | OWL 2 RL consistency and unsatisfiable classes of a closure, with optional data. |
| `prefixes` | Checks queries' `PREFIX` blocks against a closure's namespaces. |
| `dl` | OWL 2 profiles, and OWL 2 DL consistency, through ROBOT. |
| `extract` | Cuts a module out of an ontology with ROBOT (STAR, BOT, TOP, MIREOT, subset), as a release. |

Its rules are:

- `UNRESOLVED`: no catalogue entry for an import.
- `VERSION`: the resolved file declares a different `owl:versionIRI`.
- `UNPINNED`: an import names a series IRI, not a version IRI.
- `CYCLE`: the imports form a cycle.
- `LAYER`: a module imports from its own layer or a higher one.
- `CONFLICT`: two versions of one series are in the closure.
- `OWNERSHIP`: a module declares a term in another series' namespace.
- `DIRECT`: a module uses a term without importing its owner directly.
- `UNDECLARED`: a module uses a term that the owner's version in the closure does not declare.
- `FANOUT` and `DEPTH`: warnings against thresholds.

The layers, the series and their namespaces, and the rule switches live in
`import-policy.json`. A lock (`locks/<entry>.lock.json`, `lockfileVersion` 2) records:

- the load order;
- each member's series, file, SHA-256 and imports;
- the closure file and its SHA-256.

Two neighbouring issues bear on the design:

- **#55, canonical output (RDFC-1.0).** A closure hash taken over a serialisation is unstable
  when the closure has blank nodes, which every closure with OWL restrictions does. A lock
  that holds needs the canonical N-Quads hash. #134 added it: `semops canonicalize --hash
  sha256`, and `Store.canonical_hash()` in Python.
- **#53, module provenance.** `semops check` and `entail` should say which module a finding or
  a contradiction comes from. They can, if the closure they read is TriG with one named graph
  per module version, which is what `closure` would write.

Since the workbook was written, SemOps has gained `semops profile` (#113), `semops bounds`
(#123) and the OWL 2 RL data contradictions (#118). These cover most of what `dl` used ROBOT
for. `extract` still needs ROBOT.

## Decision (proposed)

**One command, `semops closure`, with the tool's core subcommands, and the rest folded into
the commands that already do the job.**

| `ontology_closure.py` | In SemOps |
|---|---|
| `catalog` | `semops closure catalog --root DIR [--out catalog-v001.xml]` |
| `check` | `semops closure check --catalog FILE --policy FILE --entry IRI [--out DIR] [--lock FILE] [--format text\|json]` |
| `verify` | `semops closure verify --lock FILE --catalog FILE` |
| `reason` | `semops entail --entail-profile owl-rl` and `semops bounds`, over the closure `check --out` writes |
| `prefixes` | `semops check --queries` (#59), over the closure |
| `dl` | `semops profile` and `semops bounds`; ROBOT only for full DL classification |
| `extract` | stays with ROBOT: SemOps has no module extraction |

- **The catalogue stays OASIS XML**, so Protégé, ROBOT and the OWL API keep reading the same
  file. `catalog` generates it from the release headers. A hand-written entry is read, and
  is not rewritten.
- **The policy moves to TOML, and the tool's JSON is still read** (agreed). `--policy` takes
  `import-policy.toml`, or the tool's `import-policy.json` with `policyVersion` 2, chosen by
  extension. Both hold the same thing: layers, series with their layer and namespace, rules
  and thresholds. The TOML keeps the JSON's keys and nesting, so the two convert one to one,
  and existing collections work unchanged. TOML matches `versions.toml`, and it allows
  comments, which a governance policy needs to say why a rule is switched off. One JSON
  Schema ships with the command and covers both forms, since TOML editors such as Taplo
  validate against a JSON Schema. `--severity-policy` stays JSON: it is the Ontology Quality
  Suite's format, shared with the suite.
- **The rules keep their names and meanings.** The findings go out in the shape `semops check`
  gives, `rule`, `severity`, `message`, plus the module version each concerns, with SARIF as
  an option. That way CI can annotate the module file.
- **Materialisation writes TriG**, one named graph per module version, named by its version
  IRI. `closure.trig` is what `check --data`, `entail` and #53 read. A merged `closure.ttl`
  is still written beside it, for tools that want one graph.
- **The lock is `lockfileVersion` 3.** It keeps version 2's fields and adds `canonical`, the
  RDFC-1.0 canonical N-Quads SHA-256 of the closure dataset (#55). `verify` checks members by
  file hash and the closure by canonical hash, so a rebuild that renames blank nodes still
  verifies. A version 2 lock is still verified, by file hash only, with a note (agreed).
- **Python gets the same as `so.closure`**: `catalog()`, `check()` returning the findings and
  the resolved closure, and `verify()`. The notebook can then drop the script.
- **Exit status as the tool's:** 0 pass; 1 a rule failed; 2 an import could not be resolved
  or a file could not be read.

## Order of work

1. #55: RDFC-1.0 canonical N-Quads and its hash, tested on the W3C `rdf-canon` suite. Done
   in #134: `semops canonicalize` (`holos canonicalize`), and `Store.serialize(canonical=True)`
   and `Store.canonical_hash()` in Python.
2. `semops closure catalog`, `check` and `verify`, with lock version 3. The workbook's
   collection is the fixture, and its locks and findings are the expected output.
3. #53: graph names kept through `check` and `entail`, so findings name module versions.
4. `so.closure` in Python, then the workbook moved onto it.

## Questions to agree

Agreed on 23 December 2026:

1. **The names.** `semops closure catalog|check|verify`, rather than `semops modules ...` or
   `semops imports ...`.
2. **The policy format.** TOML, with the tool's `import-policy.json` still read, as set out
   under the decision above.
3. **`reason`, `prefixes` and `dl`.** Folded into `entail`, `bounds`, `profile` and
   `check --queries`, as the table above has them, rather than kept as `closure`
   subcommands. `closure` resolves, governs, materialises and locks; the reasoning and
   checking of the closure it writes is done by the commands that already do it. Checking
   queries' prefixes waits on `check --queries` (#59).
4. **Lock compatibility.** `closure check` writes version 3 locks, with the canonical hash.
   `verify` keeps verifying a version 2 lock by file hash, with a note that it has no
   canonical hash, rather than refusing it. Existing collections' locks keep working, and
   rewriting a lock with `closure check --lock` moves it to version 3.

Still open:

5. **`extract`.** Leave it to ROBOT, as proposed? Or plan native STAR and BOT locality modules?
   Locality-based extraction is what decision note 0015 explores.

## Consequences

- The workbook's tool becomes a thin layer over SemOps, or goes. The rules are tested here,
  against the collection the workbook builds.
- `semops check` and `entail` learn to read named graphs (#53), which other users of TriG
  datasets also get.
- #55 has landed (#134), so a closure with blank nodes can be locked by a stable hash from the
  first version of `closure check`.
- The `semops` binary gains a TOML parser as a dependency, for the policy.
