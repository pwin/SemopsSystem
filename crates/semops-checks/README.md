# semops-checks

The ontology quality suite's check registry, compiled in: 61 checks, their SHACL shapes,
their portable SPARQL queries and the repair templates, from
[ontology-quality-suite](https://github.com/pwin/consolidated-ontology-quality-suite-python)
0.28.0 (see `PROVENANCE.md`). With the default `run` feature it also runs them on HOLOS:

```rust
use std::path::Path;
use semops_checks::run;

let triples = run::load(&[Path::new("ontology.ttl"), Path::new("data.ttl")])?;
let report = run::check(&triples)?;
for f in &report.findings {
    println!("{} {} {}", f.severity, f.check_id.as_deref().unwrap_or("?"), f.message);
}
```

The findings are the ones `ontology-suite check` reports with the same `--engine` (the portable
queries on HOLOS, the shapes on the SHACL engine, or both), held to the suite's
own output by `tests/parity.rs`. `semops check` is the command-line front end.

The registry lists every check the suite and the VS Code extension know, and 8 of the 61
do not run here: they need a DL reasoner, or TARQL queries.
`REA-005` and `REA-006` run from the OWL 2 RL closure HOLOS computes (`run::reasoning`), and
`REA-010` to `REA-012` from the OWL 2 profile report of `holos-owl` (`run::profile`). Five more, `CNF-001` to `CNF-005`,
compare a data graph with an ontology's declarations, and run when the two are given apart
(`run::check_with_data`, `semops check --data`). `run::coverage` says, for each check,
whether it runs as a query, as a shape, as native code (`DAT-001` over literals, and
`VOC-001`, ported from the extension) or with the data, and why not when it does not run
at all.

Without the `run` feature the crate is the embedded files and a typed registry
(`Registry`, `files`, `shapes`, `queries`), for a build that brings its own engine.
