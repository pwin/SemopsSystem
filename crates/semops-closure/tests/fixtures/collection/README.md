# The modularisation workbook's collection

A copy of `ontology_modularisation/ontology-collection` (commit c32c2ad), which
`semops closure` is tested against:

- `core/`, `domains/`, `bridges/`, `applications/`, `alignments/`, `modules/` and `vendor/`:
  the release files;
- `catalog-v001.xml`, `import-policy.json` and `locks/`: as the workbook's
  `ontology_closure.py` wrote them;
- `import-policy.toml`: the same policy in TOML;
- `build/hr-2026.1/` and `build/hr-2026.2/`: the tool's materialised closures;
- `build/sandbox/`: the workbook's broken variants, one per rule, each a catalogue and the
  files it changes;
- `expected/`: the tool's report for each case, written by `expected/generate.py`.

The files are kept byte for byte (`.gitattributes`), since the locks record their SHA-256.

`vendor/gistCore14.1.0.ttl` is gist 14.1.0 by Semantic Arts, under CC BY 4.0
(https://creativecommons.org/licenses/by/4.0/), unchanged. `modules/modules-gist-hr-2026.1.ttl`
is a STAR module of it, cut by ROBOT.
