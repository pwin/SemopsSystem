# 0017. Module provenance: which module a finding or a contradiction comes from

Status: **proposed**, 23 December 2026, for
[#53](https://github.com/pwin/SemopsSystem/issues/53). The questions to settle are listed at
the end. Four are agreed: an origin is a named graph or a file, a finding rests on its own
triple or else its focus node, the CSV stays the suite's, and an entailed premise says only
"entailed" until `--explain` comes. One, the import path, is still open.

## Context

A modular ontology is checked and reasoned over as a closure. `semops closure check --out`
(decision 0016) writes it as `closure.trig`, one named graph per module version, each named
by its version IRI. When a check fails on that closure, or the OWL 2 RL rules find a
contradiction, the questions are which module broke it, at which version, and which import
pulled it in. SemOps cannot answer them yet:

- **`semops check` drops graph names.** `semops_checks::run::load` reads every input into one
  list of triples. A finding names its focus node, path, value and message, and nothing says
  where its triples came from. (A finding's `sources` field is something else: which arms
  reported it, `sparql` or `literal-typing`.)
- **A contradiction names terms, not triples.** `entail --entail-profile owl-rl` reads every
  graph and reports each inconsistency as a `Clash` with its `rule`, `message` and `terms`:
  for `cax-dw`, the individual and the two disjoint classes. The triples that matched the
  rule's body are not reported, so they cannot be traced to a module. `entail --format json`
  writes only `rule` and `message`.
- **SARIF points at the merged file.** A finding's location is the first line its focus node
  appears on in the input files. Over `closure.trig` that is a line of the closure, not of the
  module's own file, which is the file CI should annotate.

Some of what is needed is already there:

- `entail` already reasons over the union of every graph, so a TriG closure is one theory.
- The clash search runs over the closed graph and records each clash as its rule and the terms
  it matched (`entailment/owl_rl.rs`). The rule tables fix each rule's body, so the triples a
  clash rests on can be rebuilt from the rule and its terms after the fixpoint, and looked up
  graph by graph. The fixpoint itself need not change.
- `holos-owl` keeps the triples each axiom was read from (`AxiomRecord::triples`), so a
  profile violation (REA-010 to REA-012) can be traced to the triples of its axiom.

## Decision (proposed)

**Keep where each triple came from through `check` and `entail`, attribute each finding and
each contradiction to the graphs and files its triples are in, and report it in every output
that has room for it. The checks still run over the union, as now.**

### Origins

- `semops check`, `so.check` and semops-wasm's `check()` read TriG and N-Quads keeping the
  graph names. A triple's *origins* are the named graphs that hold it, usually one; a triple
  in a file's default graph has that file as its origin (agreed, question 1). So
  `semops check a.ttl b.ttl` says which file a finding comes from, as well as a closure
  saying which module.
- An origin is written as the graph's IRI, or as the file's path as given on the command
  line, with `/` separators, as SARIF already writes it. A triple in the default graph of a
  TriG or N-Quads file has that file as its origin.
- The checks run over the union of every graph, as they run over the merged triples now. Over
  a TriG closure each member keeps its own `owl:Ontology` header, so the header checks
  (QUA-002 and the rest) check each module's header and are attributed to its graph.
  `closure.ttl`, with the closure's one header, stays the input for checks about the closure
  as a whole.

### A finding's origins

Each finding gains `origins` and `basis`, what they were taken from:

| `basis` | When | The origins of |
|---|---|---|
| `triple` | the result has a simple path and a value, as most property checks and every SHACL property shape have | the triple *focus path value* |
| `premises` | REA-005 and REA-006, which come from OWL 2 RL clashes | the clash's asserted premises (below) |
| `axiom` | REA-010 to REA-012, from the profile report | the triples of the axiom outside the profile |
| `focus` | otherwise | the triples with the focus node as subject: where it is described |

The 61 portable queries are not rewritten to return the patterns they matched: the registry is
the Python suite's, shared with it (agreed, question 2).

### Outputs

- **JSON**, from `check`, `so.check` and `check()`: `origins` and `basis` on each finding.
  These are new keys, so existing readers are not affected.
- **Text**: a `from` line under a finding whose origins are known.
- **CSV**: the suite's columns, unchanged (agreed, question 3).
- **SARIF**: with `--catalog`, a finding's location is the line in the module's own file
  where its focus node first appears, the file the catalogue maps its graph's version IRI to.
  Without `--catalog`, the location is chosen as it is now.

### A contradiction's premises

- `Clash` gains `premises`: the triples that matched the rule's body, rebuilt from the rule
  and its terms after the fixpoint. For `cax-dw` they are *x* `rdf:type` *C1*,
  *x* `rdf:type` *C2*, and *C1* `owl:disjointWith` *C2*.
- Each premise is one of three kinds:
  - **asserted**: in one or more graphs or files, which are its origins;
  - **entailed**: in the entailment graph, `holos:entailed`;
  - **implied**: follows from the schema the rules compute but was never written as a
    triple, such as a disjointness inherited through `owl:equivalentClass`.
- A first version follows no derivation back: an entailed premise says "entailed", and does
  not say from what (agreed, question 4). Derivations come later, behind an opt-in
  `--explain`.
- The premises appear in `entail --format json`, in `Store.entail()`'s inconsistencies in
  Python, in the wasm packages, and through REA-005 and REA-006 in `check`. Take #53's own
  example: "an instance of two disjoint classes" then also says that `ex:p rdfs:domain ex:A`
  came from hr 1.2.0 and `ex:A owl:disjointWith ex:B` from core 2.0.0.

## Order of work

1. Origins kept through `check`; `origins` and `basis` on findings, in JSON and text, from
   `check`, `so.check` and `check()`.
2. Clash premises in `holos-engine`; in `entail --format json`, in Python and in the wasm
   packages; REA-005 and REA-006 attributed by them.
3. REA-010 to REA-012 attributed by their axioms.
4. SARIF locations in the modules' own files, with `--catalog`.
5. Later: `--explain`, which records each derived triple's rule and premises while closing, so
   an entailed premise can be followed back to asserted ones; and the import path to a
   module, as question 5 decides.

`so.closure` (#56) can then be built as decision 0016 orders it, with its findings in the same
shape.

## Questions to agree

Agreed on 23 December 2026:

1. **What an origin is.** A named graph, or the file for a triple in a file's default graph,
   rather than named graphs only, as #53 proposed. So `semops check a.ttl b.ttl` also says
   which file a finding comes from, and the key is `origins`.
2. **What a finding rests on.** The finding's own triple where it has one, and otherwise its
   focus node's description, with `premises` and `axiom` where those are known, as the table
   above sets out. The 61 queries are not rewritten to return the triples they matched,
   which would be exact but would change the registry the Python suite shares.
3. **CSV.** The suite's columns, unchanged, so the CSV stays the suite's. Origins go in
   JSON, text and SARIF, not in a CSV column.
4. **Entailed premises.** An entailed premise says only "entailed" for now. Derivations come
   later, as an opt-in `--explain` that records each derived triple's rule and premises
   while closing, so that the default run pays nothing for them.

Still open:

5. **Which import pulled a module in.** Add it now: `semops check --closure-report FILE` would
   give each finding a `via`, the import path from the entry to the module, taken from the
   `semops closure check` report. Or leave it for later, as proposed?

## Consequences

- A finding over a closure says which module version it comes from, and in the common case
  why: a contradiction names the triples on both sides and the modules they came from.
- `semops check` gains TriG and N-Quads input with graph names kept, which any user of named
  graphs gets, closure or not; and a check over several files says which file each finding
  comes from.
- The JSON of `check` and `entail` gains keys. The CSV stays the suite's.
- `Clash` gains a field, a change to `holos-engine`'s public API. Its users in this workspace
  are updated with it.
- Precision is honest rather than complete: `basis` says when an attribution is the focus
  node's description, the weakest of the four.
