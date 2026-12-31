# Provenance

This is **spareval 0.2.9** from the [Oxigraph](https://github.com/oxigraph/oxigraph) project,
as published on [crates.io](https://crates.io/crates/spareval/0.2.9), with the four changes below.
The workspace `Cargo.toml` puts it in place of the registry crate with `[patch.crates-io]`, so
every crate here resolves this copy: HOLOS, its adaptation of the SHACL engine, SHACL_Engine
itself and tarka. Before SemOps System, HOLOS and SHACL_Engine each vendored the same `src/`
and tarka took HOLOS's by git tag; this is that one copy.

| | |
|---|---|
| Upstream | https://github.com/oxigraph/oxigraph/tree/main/lib/spareval |
| Taken from | the crates.io package `spareval-0.2.9`, unpacked |
| Licence | MIT OR Apache-2.0, the same terms as this workspace |
| Copyright | the Oxigraph developers |

The package on crates.io carries no licence files, so `LICENSE-MIT` and `LICENSE-APACHE` here
were taken from the root of the Oxigraph repository. `Cargo.toml` is the normalised manifest
cargo publishes, unchanged but for one line: its `resolver = "2"` is removed, because cargo
ignores a resolver set by a package that is not the workspace root and warns about it on every
command. `Cargo.toml.orig` is the one it was normalised from and is not read
by cargo. One line is added, `exclude = ["Cargo.toml.orig"]`, which leaves that copy out of
packaging: the `semops-system` sdist packages this crate, and `cargo package` refuses a
package that contains a file named `Cargo.toml.orig`.

The ranges for `md-5`, `sha1` and `sha2` are narrowed from `>=0.10,<0.12` to `0.10`.
`src/expression.rs` hashes with all three through `md5::Digest`, so they must share one major
version of `digest`. Upstream's three independent ranges let cargo resolve them apart:
adding OpenTelemetry to `holos-server` re-resolved the lock with `sha1` and `sha2` at 0.11
(`digest` 0.11) and `md-5` at 0.10, and `MD5`, `SHA1` and the `SHA*` functions stopped
compiling. One range for all three keeps them together. `md-5` 0.11 is out, so moving all
three to 0.11 together is the later step.

## The changes

### `+` with the duration on either side

`src/expression.rs`: the evaluator for `Expression::Add`, and one function,
`temporal_operand_first`, placed before `enum NumericBinaryOperands`.

With the `sep-0002` feature, upstream adds a duration to an `xsd:date`, `xsd:time` or
`xsd:dateTime` only when the temporal value comes first: `NumericBinaryOperands::new` has a case
for (dateTime, duration) and none for (duration, dateTime), so the second order is an error and
leaves its variable unbound. XPath's operator mapping defines `A + B` for both orders and computes
both as the temporal value plus the duration (`op:add-yearMonthDuration-to-dateTime(B, A)` when
`A` is the duration, and so on).

That gap is wider than a query written with the duration first. `sparopt`'s optimizer, which
`spareval` runs before evaluating, rebuilds every `+` through `order_pair`
(`sparopt/src/algebra.rs`), and `order_pair` orders the two operands by their `DefaultHasher`
hash, as if `+` commuted for every type. So `?d + "P2Y"^^xsd:yearMonthDuration`, written the
supported way round, reached the evaluator reversed whenever the duration hashed lower, and its
result was unbound. A hash of the same value differs between 64-bit and 32-bit builds: of thirty
pairs of six dateTimes and five durations, HOLOS 0.26.3 bound 7 natively and 24 in WebAssembly.

The change puts the temporal operand first before `NumericBinaryOperands::new` is consulted, for
`+` only. Both orders, and so both outcomes of the hash, now give the sum. Subtraction does not
commute and is untouched: `duration - dateTime` is still an error. Without `sep-0002` the
function returns its arguments as they came.

### A bound `STRDT` keeps the literal as given

`src/expression.rs` adds `build_bound_expression_evaluator` and `literal_as_given`, placed before `build_expression_evaluator`. `src/eval.rs` adds `bound_expression_evaluator` and uses it in `GraphPattern::Extend`'s evaluator (pwin/SemopsSystem#171).

**The problem.** SPARQL 1.1 §17.4.3.10 has `STRDT` make a literal "with lexical form and type as specified by the arguments". Upstream built that literal and turned it straight into an `ExpressionTerm`, which holds a known datatype as its value. So a variable bound to `STRDT("5000.00", xsd:decimal)` came out as `"5000"^^xsd:decimal`, and one bound to `STRDT("5", xsd:int)` as `"5"^^xsd:integer`. The lexical form and the derived datatype were both lost.

Stored literals were not affected. A variable, `IF` and `COALESCE` pass a stored term through untouched, by `try_build_internal_expression_evaluator`. Only a literal an expression makes goes through `ExpressionTerm`.

**The change.** Where `BIND` binds a value, and a projected or grouped expression, which the algebra makes a `BIND`:
- `STRDT`, directly or as the branch `IF` or `COALESCE` returns, gives the parsed value only when writing it out gives back the same literal.
- Otherwise it gives `ExpressionTerm::OtherTypedLiteral` with the lexical form and datatype as given, as it already does for a datatype it does not know.

Everywhere else nothing changes:
- `STRDT` inside another expression still gives its value, so `STRDT("007", xsd:integer) + 1` is 8.
- A variable bound to it is read back from the dataset as its value, as any stored literal is.

### CONSTRUCT deduplicates a ground triple term

`src/eval.rs`: `ConstructIterator::next`, and one function, `holds_blank_node`, placed before
`struct ConstructIterator` (pwin/SemopsSystem#183).

**The problem.** A CONSTRUCT result is a graph, a set of triples, and the iterator keeps the
triples it has emitted so as to emit each once. It skips that set for a triple with a blank node,
since a template's blank nodes are fresh for each solution and such a triple is new anyway. With
`sparql-12`, upstream skipped it for every triple whose object is a triple term as well, blank
node or not. So a template triple with a ground triple term in it came out once per solution:
`<< :a :p :b ~ :r >>`'s `:r rdf:reifies <<( :a :p :b )>>`, or `:r :says <<( :a :p :b )>>`. A
CONSTRUCT that made each cleaning decision of a supply-chain graph the reifier of its statement
wrote each `rdf:reifies` triple once per property of the decision.

**The change.** A triple term counts as holding a blank node only when one is in it, at any
depth. A ground one goes through the set like any other term.

### CONSTRUCT remembers what it emitted past a million triples

`src/eval.rs`: `ConstructIterator`'s set, and three items placed before `holds_blank_node`:
`CONSTRUCT_REMEMBERED`, `construct_fingerprint` and `remember` (pwin/SemopsSystem#156).

**The problem.** Upstream kept the emitted triples whole and, to bound the memory, emptied the
set once it passed 1,048,576 of them. After that, a triple emitted before could come out again.
A CONSTRUCT of 1,170,451 triples over a persistent store returned one of them twice.

**The change.** The set keeps a 128-bit fingerprint of each triple, from two differently seeded
`SipHash` hashes, rather than the triple, and is never emptied. It stops growing at
`CONSTRUCT_REMEMBERED`, 2²⁴ fingerprints, about the memory upstream's million whole triples
took. Past that, a triple already remembered is still never repeated; only one first seen after
the limit could be. Two distinct triples share a fingerprint with a chance of about `n² / 2¹²⁹`.

## Tests

`crates/holos-engine/tests/strdt.rs`, through the whole engine:
- non-canonical lexical forms of nine datatypes;
- derived datatypes (`xsd:int`, `xsd:unsignedByte`, `xsd:dateTimeStamp`);
- canonical and ill-typed forms, unchanged;
- `IF` and `COALESCE`;
- arithmetic, comparison, and a bound variable read back as its value;
- a projected expression.

`crates/holos-engine/tests/construct_dedup.rs`: a constant reifier, a constant triple term and a
triple term built from a variable each come out once over two solutions; a triple term holding a
template blank node still comes out once per solution, as a fresh node each time; and a constant
triple comes out once over 1.21 million solutions, past the million at which upstream emptied its
set.

`crates/holos-engine/tests/date_arithmetic.rs` adds the thirty pairs in both orders through the
whole engine, optimizer included, and compares each sum with `oxsdatatypes` computing it directly;
dates and times in both orders; and checks that `duration - dateTime` stays unbound. Against the
registry crate the pair matrix and the known sums fail. The package's own tests, 14 unit tests
and 18 doctests in `src/`, run in this workspace, where the copy is a member, and pass with the
change.

## Updating

Dropping this copy is right once an upstream release accepts `+` with the duration on either side,
or once `sparopt` stops reordering `+` across types and HOLOS can leave the written order to
users. Before that, moving to a later 0.2.x means taking its package and reapplying the changes:
- in `src/expression.rs`, the `Expression::Add` evaluator's first line and `temporal_operand_first`, then `build_bound_expression_evaluator` and `literal_as_given`;
- in `src/eval.rs`, `bound_expression_evaluator` and its use in `Extend`.

Dropping the second change is right once an upstream release keeps `STRDT`'s literal as given.

`spareval` must stay at the version the other Oxigraph crates in the lock expect, and pins
`oxsdatatypes` to an exact version, which the copy in `vendor/oxsdatatypes` has to match.

## In SemOps System

HOLOS (pwin/triplestore 0.27.0) and SHACL_Engine (0.3.9) each carried this package with the
same `src/`; the only difference was that SHACL_Engine's copy of the new function had been
through rustfmt. This copy takes that formatting, so `cargo fmt --all --check` passes over it.
It is a workspace member, as it was in HOLOS, so its 32 tests run here. CI runs clippy with
`--exclude spareval`: under clippy's defaults Oxigraph's code draws `type_complexity` and
`too_many_arguments`, which are its design choices, not defects. That is why SHACL_Engine had
excluded it from its workspace altogether.

Clippy still reaches it, though: it lints every workspace member a build compiles, selected
or not, so `cargo clippy -p shacl -- -D warnings` failed here on 17 of these (16
`type_complexity`, 1 `too_many_arguments`). The manifest's `[lints.clippy]` table therefore
allows those two, under a comment saying so. That is the only change to `Cargo.toml` besides
the `resolver` line; upstream's other lint settings are kept.
