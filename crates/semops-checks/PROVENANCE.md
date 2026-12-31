# Where `resources/` comes from

Copied from [pwin/consolidated-ontology-quality-suite-python](https://github.com/pwin/consolidated-ontology-quality-suite-python)
at commit `d9300e62b8c142367ad14f52d3d2fd7ff6d6021b` (release 0.28.0, 20 November 2026),
`ontology_suite/resources/`:

| Here | There | What it is |
| --- | --- | --- |
| `resources/registry.json` | `resources/registry.json` | The 61-check registry: id, category, severity, title, description, remediation |
| `resources/shapes/*.ttl` | `resources/shapes/*.ttl` | The SHACL formulation of the checks |
| `resources/sparql/**/*.rq` | `resources/sparql/**/*.rq` | The portable formulation: self-contained CONSTRUCT queries producing `sh:ValidationResult`s |
| `resources/repairs/` | `resources/repairs/` | SPARQL Update repair templates and their manifest |

Not copied: `resources/templates/documentation-template.html`, which is the suite's
documentation generator's page, not part of the registry.

Line endings were normalised to LF. Nothing else was changed.

`resources/registry.json` has since been copied once more, on its own. Its eight fields
that named the `owlrl` package -- REA-001's description, REA-004's description and
remediation, REA-012's description and remediation, REA-020's remediation, and REA-022's
title and description -- now describe the OWL 2 RL closure, as the suite's do from
[pwin/consolidated-ontology-quality-suite-python#9](https://github.com/pwin/consolidated-ontology-quality-suite-python/pull/9).
The suite has computed that closure on HOLOS since its 0.30.0. Before that copy the file was
identical to the suite's at 0.30.0. The other three paths, and `SUITE` in `src/lib.rs`, still
describe the 0.28.0 copy.

REA-020 to REA-022's metric, title, description and remediation (REA-021's remediation
excepted) were then rewritten here first (#188). They had described an external DL reasoner,
where `semops check`, and the suite's `--reasoner auto` from its 0.35.0, report them from
SemOps System's own OWL 2 reasoning; they now describe both. The suite's copy and the
extension's follow.

The same files ship inside the VS Code extension
(`consolidated_ontology_suite_webapp/resources/checks-registry/`). This crate is meant to
become the one copy the suite, the extension and the `semops` command all read (proposal,
phase 2), so until the suite and the extension read it, the three copies must be kept equal.
`tests/registry.rs` compares this copy with a checkout of the suite, character for
character apart from line endings, when `ONTOLOGY_SUITE` names one or the checkout sits at
`../upstream/consolidated-ontology-quality-suite-python` beside this workspace; it skips
otherwise.

## Code ported from the suite

Rewritten in Rust at the same commit, with the suite's rules unchanged, and held to its
output by tests:

| Here | There | Held by |
| --- | --- | --- |
| `src/run/merge.rs` | `checks/merge.py`: how the two formulations' findings merge | `tests/parity.rs` |
| `src/diff.rs` | `versioning/diff.py`: version comparison and the suggested bump | `tests/diff.rs`, against `version-diff --exclude-imports --json` output in `tests/fixtures/expected/diff/` |
| `src/repair.rs` | `checks/repair.py`: binding a repair template to a finding and running it | `tests/repair.rs`, against `compute_repair`'s added and removed triples in `tests/fixtures/expected/repair-shop.json` |
| `src/run/conformance.rs` | `dataquality/data_quality.py`, at the later commit `ec5b8d4`: `ontology_declarations`, `check_conformance` and `conformance_to_rows`, the data stage's `CNF-001` to `CNF-005` | `tests/conformance.rs`, against the suite's rows for three fixture pairs in `tests/fixtures/expected/conformance.*.json`, one of them (`conformance/`) seeding every case once |

## Code ported from the VS Code extension

| Here | There | Held by |
| --- | --- | --- |
| `src/run/vocabulary.rs` | [consolidated-ontology-quality-suite-webapp](https://github.com/pwin/consolidated-ontology-quality-suite-webapp) 0.18.2, `src/checks/vocabularyChecks.ts`: `VOC-001`, which the suite lists as the extension's and has no formulation of | its own tests, which carry the extension's `vocabularyChecks.test.ts` cases over, and `vocabulary_fires_on_the_suites_fixtures` in `tests/parity.rs` |

One difference is deliberate. The extension skips a triple whose subject is a blank node,
so it never reads `owl:onProperty`, `owl:someValuesFrom` and the other restriction
predicates, nor `sh:path` in a property shape, though the registry's description of
`VOC-001` lists them. The port reads them, and the finding's focus node is the blank node.

`diff.rs` computes a domain or range's subclass closure by a plain reachability search
where the suite uses a memoised walk with a cycle guard. The two give the same union for
any set of classes, cycles included (the `cycle` fixture). The suite's text report sorts
subclass edges by the text of a Python tuple, and the port reproduces that sort key.

## Updating

Copy the four paths above from the suite at the new commit, normalise line endings, update
the commit and release here and in `SUITE` in `src/lib.rs`, and regenerate
`tests/fixtures/expected/` with the suite at the same commit (see `tests/parity.rs`).
