# Provenance

This is **oxttl 0.2.5** from the [Oxigraph](https://github.com/oxigraph/oxigraph) project, as
published on [crates.io](https://crates.io/crates/oxttl/0.2.5), with the five changes below.
The workspace `Cargo.toml` puts it in place of the registry crate with `[patch.crates-io]`,
so `oxrdfio` and every crate here resolve this copy.

| | |
|---|---|
| Upstream | https://github.com/oxigraph/oxigraph/tree/main/lib/oxttl |
| Taken from | the crates.io package `oxttl-0.2.5`, unpacked (upstream commit `14813bfd1d41926af97875692ca46c3f97ed6d80`) |
| Licence | MIT OR Apache-2.0, the same terms as this workspace |
| Copyright | the Oxigraph developers |

The package on crates.io carries no licence files, so `LICENSE-MIT` and `LICENSE-APACHE` here
are the Oxigraph repository's, as in `vendor/oxsdatatypes`. `Cargo.toml` is the normalised
manifest cargo publishes; `Cargo.toml.orig` is the one it was normalised from and is not read
by cargo. The manifest's `exclude = ["Cargo.toml.orig"]` leaves that copy out of packaging:
the Python sdists package this crate, and `cargo package` refuses a package that contains a
file named `Cargo.toml.orig`.

The manifest has three other changes, each under a comment. Its `resolver = "2"` line is
removed: cargo ignores a resolver set by a package that is not the workspace root, and says
so on every command. Upstream's `[lints.clippy]` table is kept, with `type_complexity`
allowed: under clippy's defaults one type in `src/lexer.rs` draws it, and CI fails on any
clippy warning in a member. And `[lints.rust]` allows `unfulfilled_lint_expectations`: four
`#[expect(clippy::unused_self)]` on public methods in `src/nquads.rs` and `src/ntriples.rs`
expect a warning the clippy this workspace uses no longer gives on public methods.

It is a workspace member, as `vendor/oxsdatatypes` and `vendor/spareval` are, so that its own
tests, upstream's and the ones added here, run here.

## The changes

### Recovery at a statement's `.`, and in a graph block

`src/terse.rs`: how the Turtle and TriG parser recovers from a syntax error.

On an error, upstream forgot the statement it was in (cleared its state stack) and then
skipped tokens until the next `.` or `}`, where it started again at the top of the
document. Two cases went wrong, and were measured
([pwin/SemopsSystem#92](https://github.com/pwin/SemopsSystem/issues/92)):

- **An error found at a statement's own `.`.** The rule that fails has consumed that `.`, so
  the skip ran to the end of the *next* statement, which was lost without an error. An
  object left out (`ex:s ex:p .`), the commonest mistake while typing, is found at the `.`;
  so is a dangling `;`, a `[` left open, and a stray `}`.
- **An error inside a TriG graph block.** Recovery started again at the top of the document,
  outside the block, so the statements after the error were read into the default graph,
  or lost up to the next `.` after the block; the block's `}` was then reported as a second
  error. An error found at the `}` itself cost the whole of the next block.

Now:

- `recognize_next`, the trait method, is a wrapper around upstream's body, which is moved
  unchanged into `recognize_token`. When a `.` or `}` raises an error that leaves the state
  stack empty, the wrapper resumes straight after it. An error that leaves the stack in
  place, and a rule that hands the token on to recovery itself (the one that ends an
  annotation, `{| … |}`), are left as they were.
- `error` and `error_recovery_state` (a rule's error and a lexer's) share
  `forget_statement`, which also notes, in the new field `recovering_in_graph`, whether the
  error was inside a graph block, and if so keeps the block's graph.
- `resume_after`, used by the wrapper and by the empty stack's skip in place of upstream's
  `// TODO: be smarter depending if we are in '{' or not`, resumes after a `.` inside a
  graph block at the block's next statement, in its graph; after the `}` closing the block,
  or outside one, at the document's next block.

Measured on the same inputs before and after, through `holos_engine::document`:

| the mistake | upstream | this copy |
|---|---|---|
| Turtle, an object left out, a dangling `;`, a `[` left open, a stray `}` | the next statement lost | kept |
| Turtle, a term too many | the next statement lost | kept (two errors, as upstream) |
| Turtle, a bad IRI, an undeclared prefix (found before the `.`) | the next statement kept | the same |
| TriG, an object left out inside a block | everything to the `.` after the block lost; a second error at `}` | the next statement kept, in the block's graph; one error |
| TriG, a lexer error inside a block | the next statement read into the default graph; a second error at `}` | kept, in the block's graph; one error |
| TriG, an object left out at the block's `}` | the next block lost | kept |
| Turtle, a `.` inside a collection, `( 1 . 2 ) .` | one error | **two errors**: `2 )` is read as the start of a statement; no statement lost |

The last row is the one case found where resuming after the `.` reads worse than skipping
to the next one. A `.` is only ever a terminator in Turtle and TriG, so it is rare that one
is not where the author meant a statement to end.

The tests are the module `semops_recovery_tests` at the end of `src/terse.rs`, which covers
the rows above but the term too many, and the cases in `holos-engine`'s `document` tests and
the `holos-wasm` smoke test. Every upstream test passes unchanged. N3 (`src/n3.rs`) has its
own recognizer and is not changed: nothing here reads N3 past a mistake.

### A short string left open

`src/lexer.rs` and `src/terse.rs`
([pwin/SemopsSystem#101](https://github.com/pwin/SemopsSystem/issues/101)): a `"` or `'` with
no closing quote, the commonest state of a document mid-edit, lost every statement after it,
and the statements lost were never reported. The lexer's `recognize_string` went wrong in two
ways:

- With no quote or backslash later in the input, it asked for more input until the document
  ended, and the whole tail became one bad token.
- With a quote later on, it found the line break, and reported it in the right place, but
  then made the bad token end at the next quote, which opens the next literal. From there
  every quote paired with the wrong partner to the end of the document.

A short string cannot hold a line break (`STRING_LITERAL_QUOTE` excludes `#xA` and `#xD`), so
one still open at the end of its line is a mistake there:

- `recognize_string` now ends the bad token at the line break, in both cases, unless the
  lexer is lenient. A bad escape in a string also left open ends there too. The message is
  upstream's own, from the new `line_jump_in_string`.
- The string has swallowed its statement's `.`, so skipping to the next `.` would cost the
  statement after it. The recognizer therefore notes a lexer error (`after_lexer_error`, set
  in `error_recovery_state`). If a line jump comes straight after it, as it does when the bad
  token ran to the end of its line, that ends the statement, through `resume_after`, as a
  `.` would. After any other lexer error a token comes first, and recovery skips to the next
  `.` as before.

Measured through `holos_engine::document`, on the issue's documents: Turtle, TriG (inside a
graph block) and N-Triples each kept only the statements before the open quote. Now they keep
every other statement, with one error. N-Triples needed only the lexer change, because its
recognizer already recovers at the next line. Two cases are as they were, or close to it:

- A long string (`"""` or `'''`) left open still runs to the end of the file. It may hold line
  breaks, so nothing short of the end tells where it should have closed.
- A statement written over several lines, with the open string on a line before its last,
  gives a second error, when its next line is read as a statement of its own. No statement
  is lost.

The lexer is shared with N3, so an N3 short string left open also ends at its line. The tests
are the five after the first group in `semops_recovery_tests`, the case added to
`holos-engine`'s `document` tests, and a `holos-wasm` smoke check.

### SPARQL-style directives: a dot after one, and recovery from one

`src/terse.rs` ([pwin/SemopsSystem#120](https://github.com/pwin/SemopsSystem/issues/120)).
Written without `@`, `PREFIX`, `BASE` and `VERSION` take no closing `.`, and RDF 1.2 Turtle
and TriG refuse one. Since most documents start with `@prefix ... .` lines, the dot is an
easy slip, but upstream reported it as `. is not a valid subject or graph name`, which says
nothing about the directive. And after an error inside such a directive, recovery skipped to
the next `.`, which a directive of that form does not have, so the statement after it was
lost too: after `VERSION 1.2`, unquoted, the `@prefix` line below was skipped, and its prefix
then reported undeclared.

- A SPARQL-style directive now pushes a state, `SparqlDirectiveEnd`, below its own. A `.`
  there is reported as `PREFIX takes no closing dot; @prefix ex: <...> . is the form that has
  one` (and likewise for `BASE` and `VERSION`), and consumed, so the next statement is read
  with no second error.
- An error in a directive's terms goes through `directive_error`. In a SPARQL-style
  directive, recovery ends at the line's end, through the field `after_directive_error`, as
  after a lexer error that ran to its line. When the token that failed is on a new line (the
  field `line_jumped`, kept by the wrapper), the directive was left incomplete at its line's
  end, and the token is read again as the start of the next statement: a bare `VERSION`
  followed by an `@prefix` line keeps the prefix.
- A SPARQL-style directive written over several lines, which the grammar allows, is read as
  before: the line ends only matter after an error.

The tests are the four at the end of `semops_recovery_tests`, the `VERSION` cases under the
`rdf-12` feature.

### RDF 1.2's version directive in N-Triples and N-Quads

`src/line_formats.rs`. RDF 1.2 N-Triples and N-Quads both define `statement ::= directive |
triple` and `versionDirective ::= 'VERSION' versionSpecifier` (§5.3), but upstream's
line-format recognizer had no handling for it: `VERSION "1.2"` at the start of a file was
refused as "The subject of a triple must be an IRI or a blank node". Turtle and TriG already
read theirs (`terse.rs`).

The recognizer now takes the keyword where a statement starts, never inside a triple term,
followed by a quoted string and the end of the line. It does this only with the `rdf-12`
feature, as Turtle's version directive is. The lexer already produced `VERSION` as a plain
keyword, so the lexer is unchanged. Following the grammar, the keyword is case-sensitive,
unlike Turtle's; any specifier is accepted, as Turtle's recognizer accepts any; and a triple
written after it on the same line is reported, then read, as upstream already treats two
triples on one line.

The tests are `semops_version_tests` at the end of `src/line_formats.rs` (which need the
`rdf-12` feature: `cargo test -p oxttl --features rdf-12`) and a case in `holos-engine`'s
`document` tests.

### Turtle and TriG nested for reading

New: `src/pretty.rs`, declared in `src/lib.rs`. The changes are in `src/trig.rs` and `src/turtle.rs` (pwin/SemopsSystem#165).

The problem: upstream's serializers stream, so every blank node gets a label, and a list comes out as its `rdf:first` and `rdf:rest` triples. A SHACL shape or an OWL restriction came out as labelled fragments. People read these files, and ottr_tooling's `shapes` command, the case that raised it, needed nesting to leave rdflib's writer.

The change: `TriGSerializer::with_pretty` and `TurtleSerializer::with_pretty` lay the document out with nesting, as an option, so that nothing written without it changes.
- **Buffering.** The low-level serializer holds the quads (`pretty`, `held`), and `finish` writes them through `pretty::write`.
- **Nesting:**
  - A blank node used once is written in place as `[ … ]`.
  - A well-formed list is written as `( … )`, and `rdf:nil` as an object as `()`.
- **Labels kept** for a blank node that:
  - is used twice;
  - names a graph;
  - is inside a triple term;
  - is described in another graph;
  - is on a cycle.
- **Same terms.** Terms are written by upstream's own `TurtleTerm` and `TurtlePredicate`, through constructors added for the module, so IRIs, prefixes and lexical forms are as without it.
- **Prelude.** Upstream's prelude (`@base`, `@prefix`) moved into `write_prelude`, which both modes call.

The tests are in `src/pretty.rs`: the layout, labels kept, a cycle, lists (well formed, malformed and empty), `TriG`, triple terms and lexical forms. Each also reads the output back and compares it with the input, canonicalised. `TriGSerializer::with_pretty`'s doc example is one more. `holos-engine`'s dump tests and the Python and wasm smoke tests cover the option through each surface.

## Updating

Dropping this copy is right once an upstream release recovers this way. Before that, moving
to a later 0.2.x means taking its package and reapplying the changes, each marked "SemOps
System" at each place. In `src/terse.rs`: the two fields and their initialisers, the wrapper
and the move of upstream's body (with `recognize_end` and `lexer_options` moved up into the
trait implementation), the line-jump check at the wrapper's start and the flag set in
`error_recovery_state`, `forget_statement` and `resume_after` beside `error`, the empty
stack's branch, and the test module. In `src/lexer.rs`: the three places in
`recognize_string` and `line_jump_in_string`. In `src/line_formats.rs`: the
`ExpectVersionSpecifier` state, its arm, the `VERSION` arm in `ExpectSubject`, and the test
module. In `src/trig.rs`:
- the `pretty` field, its initialiser and `with_pretty` on `TriGSerializer`;
- `pretty` and `held` on `LowLevelTriGSerializer`, and their initialisers in `low_level`;
- the branches at the top of `serialize_quad` and of `finish`;
- `write_prelude`, which upstream's prelude moved into;
- the constructors of `TurtleTerm` and `TurtlePredicate`, which became `pub(crate)`.

In `src/turtle.rs`: `with_pretty`. Then copy `src/pretty.rs` over and declare it in `src/lib.rs`. And the manifest's changes above.

`oxrdfio` pins `oxttl` to an exact version, so this copy's version has to be the one the
locked `oxrdfio` asks for: `oxrdfio` 0.2.7 asks for `=0.2.5`. Otherwise cargo ignores the
patch with a warning and builds the registry crate, and the tests above fail.
