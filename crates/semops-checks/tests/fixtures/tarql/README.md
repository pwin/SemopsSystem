# TARQL fixtures

From the Ontology Quality Suite (pwin/consolidated_ontology_suite_python), for `tests/tarql.rs`:

- `drift/` is the suite's `examples/tarql_drift`: two queries that seed TQL-001, TQL-002 and
  TQL-003 once each.
- `facts/` is its `examples/tarql_facts`: one query that seeds TQL-004 and TQL-005 once each.
- `strip-comments-cases.json` is its `tests/fixtures/strip-comments-cases.json`, which the VS
  Code extension carries too: the comment masker's cases.
- `expected/<set>.json` is the suite's own output over each folder, from `sketch/bind_analysis.py`
  at commit d9300e6: the rows of `bind_report_to_rows`, the `sparql/tarql/` queries' rows over the
  facts graph, and the facts graph's triples, made by running `analyse`,
  `bind_report_to_rows`, `bind_report_to_graph` and `run_sparql_checks` with the folder as the
  working directory, so each path is the file name alone.
- `ontology.ttl` is written here: the ontology both folders' CONSTRUCT templates are checked
  against, seeding CNF-001, CNF-002, CNF-003 and CNF-005 once.
- `expected/sketch-<set>.json` is the suite's sketch stage over each folder with that ontology
  (`pipeline.run_sketch_stage`, with the folder as the working directory): its CNF rows, and
  the sketch graph's triples from `prefix_alignment.build_sketch_graph`.
- `alignment/holders_to_rdf.rq` is written here: a namespace the ontology declares, under
  another prefix name, and a property the ontology does not declare.
- `expected/alignment.json` is the suite's `tarql-prefix-alignment` report
  (`prefix_alignment.check_tarql_ontology_alignment` and `format_alignment_report`) over
  `drift/`, `facts/` and `alignment/` against `ontology.ttl`, run from this folder, with `/` in
  its paths.
