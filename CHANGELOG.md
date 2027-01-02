# Changes

SemOps System's own releases. The engines keep their own changelogs, in `holos/`, `shacl/`
and `tarka/`, for their history before the workspace.

## 0.39.3, 2 January 2027

A patch release with one fix: `semops check` reports every OWL 2 profile violation, and gives the
same report on every run. REA-010 to REA-012 can report more findings than before, one for each
violation; no other answer changes.

- **Each OWL 2 profile violation is one finding, and the same graph gives the same report on every run (#198).** `semops check` merged findings of one check on one focus node, path and value, so when a property's domain and range were both outside OWL 2 RL as the same construct (`rdfs:domain owl:Thing` and `rdfs:range owl:Thing`), REA-012 reported one of them. Which one depended on the order the results came in, which followed their blank nodes' random labels, so it changed from run to run. A reader who fixed the axiom named would find REA-012 still there for the other. A REA-010 to REA-012 finding is now also told apart by its message, which names the construct and quotes the axiom, as `semops profile` lists them. An arm's findings are merged in a fixed order, so where two still merge, the message kept is the same on every run, and findings that tie in the sort stay in the same order. On the SemOps Manual's Acme ontology with `--inference owl-rl`, `semops check` gave 69 findings, and six runs gave five different reports; it now gives 71, the same on every run. The two new findings are the ranges of `acme:worksIn` and `skos:inScheme`. No other finding changes.

## 0.39.2, 31 December 2026

A patch release of bug fixes: CONSTRUCT writes each triple once, prefix-alignment and VOC-001 stop
reporting what is not wrong, and Python gives every XSD integer type as an `int`. No answer changes
except where it was wrong.

- **Python gives every XSD integer type as an `int` (#154, #163).** `QuerySolution.to_dict()`, a row's values and `Literal.to_python()` turned `xsd:integer`, `xsd:long` and `xsd:int` into `int` but the other integer types into `str`: `xsd:nonNegativeInteger`, `xsd:short`, `xsd:unsignedInt` and the rest. All thirteen built-in integer types now give an `int`, a value beyond 64 bits included. An ill-typed literal, or one past Python's digit limit, keeps its spelling as a `str`. Contributed by KecenLi.
- **VOC-001 counts the built-in datatypes as declared (#186).** RDF's and OWL 2's datatypes (the XSD datatypes RDF 1.2 Concepts lists, `rdf:langString`, `rdf:dirLangString`, `rdf:HTML`, `rdf:XMLLiteral`, `rdf:JSON`, `rdf:PlainLiteral`, `owl:real` and `owl:rational`), and `rdfs:Literal`, `rdfs:Resource`, `owl:Thing` and `owl:Nothing`, need no declaration. A vocabulary that declared one XSD datatype made `xsd:` a namespace the graph knew, and then every `rdfs:range xsd:string` was reported. On gist 14.1, PROV-O, DCAT 3 and their neighbours with a small extension, VOC-001 gave 227 findings, 143 of them on XSD datatypes and 48 on `rdfs:Literal` and `rdfs:Resource`; it now gives 36. A misspelt datatype, `xsd:integr`, is still reported.
- **prefix-alignment reports misalignments, not five kinds of false positive (#184).** On a project's aligned mappings it reported:
  - **a vocabulary's own empty prefix as the ontology set's name for its namespace.** The empty prefix is now left out; where the vocabulary declares a `vann:preferredNamespacePrefix`, as GeoSPARQL does, that name is compared instead;
  - **the sketch's placeholder for a variable as an undeclared term** (`?link a ?class`, `?s ?p ?o`): not reported;
  - **`rdf:reifies`**, from RDF 1.2's `s p o ~ r` in a template: terms in rdf, rdfs, owl, xsd and xml are not reported, as their prefixes are left out of the comparison;
  - **a namespace named in a WHERE clause to build IRIs in it** (`STR(scx:)`): not reported;
  - **an XSD datatype given as an argument** (`STRDT(?n, xsd:nonNegativeInteger)`): not reported.

  On the 24 mappings of a supply-chain knowledge graph, 0.39.0 reported 15 items and this reports none; a misspelt term in a WHERE clause is still reported.
- **CONSTRUCT writes a triple with a triple term once (#183).** A CONSTRUCT result is a graph, a set of triples, and the engine kept a triple it had already written from coming out again, but not one whose object is a triple term: `:r rdf:reifies <<( :a :p :b )>>` from `:a :p :b ~ :r`, or `:r :says <<( :a :p :b )>>`, came out once per solution. Now a triple term is skipped only when it holds a blank node, which a template mints afresh for each solution. The vendored `spareval` carries the change (`vendor/spareval/PROVENANCE.md`).
- **CONSTRUCT writes each triple once past a million (#156).** To bound its memory, the engine emptied its set of the triples it had written once the set passed 1,048,576, so a triple written before could come out again: a CONSTRUCT of 1,170,451 triples returned one twice. The set now keeps a 128-bit fingerprint of each triple and is never emptied. It stops growing at 16,777,216 fingerprints, about the memory the million whole triples took, and past that only a triple first seen after the limit could repeat.

## 0.39.1, 31 December 2026

A patch release with two fixes, both found while measuring the SemOps Manual on the Ontology
Quality Suite's 0.35 line. One finding becomes two where two checks a project's registry does
not list shared a triple, and three checks read differently; no other answer changes.

- **REA-020 to REA-022 describe the reasoning that reports them (#188).** Their titles, descriptions and remediation in the registry were written for an external DL reasoner, so a report from SemOps System's own OWL 2 reasoning, the default in `semops check` and in the Ontology Quality Suite from its 0.35.0, contradicted itself: REA-021 "Found by OWL 2 EL classification" under the title "Class found unsatisfiable by an external DL reasoner", and REA-022's remediation telling a reader to install Java for a run that never needed it. They now hold for both: "Ontology found inconsistent by OWL2 reasoning", "Class found unsatisfiable by OWL2 reasoning" and "OWL2 DL reasoning incomplete -- some questions left undecided", each description saying which reasoning reports it by default, and REA-022's remediation naming `--reasoner hermit` and `robot reason`, with Java only for those. The cucumber scenario names are unchanged, since CI systems key a test's history on them. The suite's and the extension's copies of the registry follow.
- **The findings of two checks a project's registry does not list stay two findings (#187).** A finding with no check id (`UNMAPPED`) was merged with any other on the same focus node, path and value, so two unlisted queries reporting one triple came back as one row with one of their messages. Run on the Acme fixture with a one-entry registry and the embedded queries, `semops check` reported 70 findings where the embedded registry reports 84; it now reports 82, all but the two checks that run only with a registry entry. Such a finding is now told apart by the check it names itself by: its query file's stem, or its shape's `oq:checkId` (or the shape's own name). One unlisted check found by both arms is still one finding. In the engine: `Finding::unmapped_as`, not reported, and `shape_check_name`.

## 0.39.0, 30 December 2026

This release has what the Ontology Quality Suite needs to run its checks through `so.check`
rather than through a runner of its own (#177):
- a run can choose its checks, and the others are not run at all;
- a project's own registry, queries and shapes can take the place of the embedded ones;
- Python gets `inference=`.

Nothing a run gave before changes: every new parameter defaults to what it did.

- **A run of chosen checks, a project's own checks, and inference from Python (#177).** For the Ontology Quality Suite to run its checks through `so.check`, in its stages:
  - `checks=["LOG-001", ...]` on Python's `check` and `check_text`, and `--check ID` (repeatable) on `semops check`, run only those checks. The others are not run at all, not run and dropped: the portable queries are not evaluated, and a native check (the OWL 2 RL closure, the OWL 2 reasoning, the profiles, the literal, vocabulary and conformance checks) runs only when one of its ids is chosen. They are listed in `not_run`, and on standard error, as not asked for. An unknown id is an error.
  - `inference="rdfs"` or `"owl-rl"` on Python's `check` and `check_text` adds the closure before the checks run, as `semops check --inference` already did.
  - A project's own checks in place of the embedded ones: `registry=`, `shapes=` and `sparql=` on Python's `check` and `check_text`, and `--registry`, `--shapes` and `--sparql-dir` on `semops check`, as the suite's options of the same names. Any of the three alone; `severity` and `checks` are checked against that registry. The native checks run only when the registry has their ids.
  - In the engine: `run::Selection`, `run::check_selected` and `run::not_run_selected`; and `Checks` (a registry, its queries and its shapes: `builtin()`, `from_paths()`), `queries_in`, `shapes_in`, `ShapesFile` and `run::coverage_of`. `Query` now owns its strings, so a query read from disk is one.

## 0.38.0, 30 December 2026

One answer changes, which is why this is a minor release: `STRDT` keeps the lexical form and
datatype it is given (#171). A query or TARQL mapping that typed a value with it now gets the value
as written, where it used to get the canonical form. Everything else is new:
- an option to lay Turtle and TriG out for reading (#165);
- `diff`, `repair` and `prefixAlignment` from Python and WebAssembly;
- `Store.remove`, `Store.drop_graph` and `QuerySolution.node` in Python;
- a store that reports its commit limit as a limit (#155) and can remove a graph of any size
  (#164).

- **Turtle and TriG laid out for people to read, as an option (#165).**
  - Where nothing else uses a blank node, it is written in place as `[ … ]`.
  - A well-formed list is written as `( … )`.
  - The graph read back is the same, and every term is written as before.
  - It is off by default, so no existing output changes. Switch it on with:
    - `pretty=True` on Python's `Store.serialize` and `Store.dump`;
    - `{ pretty: true }` as `serialize`'s new last argument in semops-wasm and holos-wasm, on the rdf-js function and the Store's method. Code that passes three arguments still type-checks.
    - `--pretty` on `holos dump` and `semops dump`.
  - It is in the vendored oxttl's `TriGSerializer` and `TurtleSerializer` (`with_pretty`), and `holos_engine::dump::QuadWriter` sets up every document, so each surface lays out alike.
- **`diff`, `repair` and `prefixAlignment` from Python and WebAssembly**, for the Ontology Quality Suite and the VS Code extension, which used to reach them only through the command line:
  - **Python:**
    - `so.diff(old, new)` returns the suite's `diff.json` as a dict, with `version_claims` and `text`.
    - `so.repair(path, checks=None, language=..., version_info=..., ontology_base=..., redundant_equivalence_policy=...)` returns the repaired document, whether it was rewritten, and each repair made. It writes nothing.
  - **semops-wasm:**
    - `diff(oldText, newText, format?)` and `repair(text, format?, options?)` give the same reports for documents held in memory.
    - `prefixAlignment(queries, ontologies, options?)` takes `{name: text}` for each.
    - They are typed as `DiffReport`, `RepairReport` and `AlignmentReport`.
  - **One implementation:**
    - The command, Python and WebAssembly all run the same code: `semops_checks::diff::compare`, and `semops_checks::repair::repair_document`, which moved out of the command.
    - `Ontology::from_texts` reads an ontology set from memory.
    - `semops repair` now says when a document is rewritten because it isn't Turtle, rather than saying a repair removed triples.
- **Python, two gaps the consumers met:**
  - `Store.remove(subject, predicate, object, graph=None)` removes one quad, taking its terms as `add` takes them. A SPARQL update can't do that for a blank node, since it can't name one.
  - `check_text(text, format)` takes the format names `holos` takes (`turtle`, `ntriples`, `nquads`, `rdfxml`, `json-ld`), beside the extensions and media types it took. `"turtle"` used to be refused.
- **`STRDT` keeps the lexical form and the datatype it is given (#171),** as SPARQL 1.1 §17.4.3.10 has it, in HOLOS, tarka and the SHACL engine alike.
  - A variable bound to `STRDT("5000.00", xsd:decimal)` used to hold `"5000"^^xsd:decimal`, and one bound to `STRDT("5", xsd:int)` held `"5"^^xsd:integer`. They now hold the literal as given.
  - A TARQL mapping that types a cell with `STRDT` carries the cell as written.
  - Arithmetic and comparison still use the value: `STRDT("007", xsd:integer) + 1` is 8.
  - oxi-gen kept the form for dates, times and durations only. Where SemOps and oxi-gen differ, SemOps follows the recommendation.
- **The commit limit is reported as a limit, not as a corrupt store (#155).** On a persistent store, an update that buffers more than one commit holds (about 400,000 quads) used to fail with "corrupt store: a commit scope exceeded 4194304 buffered operations". That read as damage, when the store was fine and the limit is a deliberate one.
  - It is now its own error, `StorageError::LimitExceeded`.
  - Its message starts "commit too large", says that nothing was written, and names the bulk path.
  - The engine gives it the kind `commit-limit`, so the server answers with a `commit-limit` problem document rather than `internal`. The status stays 500, like the other deployment limits.
  - Python raises `CommitLimitError`, a `HolosError`.
  - `RocksStorage::set_max_scope_ops` sets the limit.
- **A graph of any size can be removed (#164).**
  - The new `Store.drop_graph(graph, batch=200_000)` in Python, `holos drop --store DIR --graph IRI [--batch N]` and `semops drop` remove a named graph in batches, each its own commit, then the graph itself.
  - It isn't all-or-nothing, as a SPARQL `DROP GRAPH` is. A failure part-way leaves what wasn't yet removed, and running it again removes that.
  - Policy applies as to any update. The engine function is `holos_engine::update::drop_graph_in_batches`.
- **A commit holds more (#164).**
  - Inside a commit, the quad count, the store's generation and each predicate's count are now written once, with their final values, instead of once per quad.
  - Removing a quad from a named graph now buffers six operations, not nine, so one commit holds the removal of about 700,000 quads instead of 466,000, with a third less memory.
  - A SPARQL `DROP GRAPH` stays all-or-nothing, so a graph above that size still needs `drop_graph`. The limit's message says so.
- **A query's bindings as terms, in Python.** `QuerySolution.node(name)`, by variable name or position, returns the binding as the term it is: an `IRI`, `BlankNode`, `Literal` or `TripleTerm`, as the graph methods give them, or `None` where it is unbound.
  - `row[name]` converts to the nearest Python value, so `"1.0E0"^^xsd:double` comes back as `1.0` and `"true"` as `True`. `row.node(name)` keeps the lexical form, datatype and language, and `str()` of it is the value, as rdflib's terms give.
  - The SemOps Manual's evidence scripts need it to print what they printed on rdflib.

## 0.37.2, 29 December 2026

REA-022 only where something is undecided (#159). `semops check` reported it, "left undecided
whether any other class is unsatisfiable", for any ontology with a data property range, a
functional data property or a datatype definition: almost every vocabulary, and every run, for
nothing. On their own these cannot make a class unsatisfiable. They bear on a class only
through a class expression that constrains a value of the property (a data range other than
`rdfs:Literal`, or `owl:hasValue`), or one that asks for any value of a property whose range
may be empty, and only then is the class left undecided. Individuals' data values against them
are the OWL 2 bounds' question, which decide consistency as before. Keys, different
individuals and negative property assertions no longer leave the classes undecided either:
none of them bears on a class.

- `holos_owl::Classification` gains `incomplete_for_individuals`, the reasons in `incomplete`
  that bear on individuals alone, and `classes_complete()`. `semops classify --format json`,
  `owl_classify` in Python and `owlClassify` in the wasm packages give it as
  `classesComplete`. `incomplete` still lists every reason, so `complete` and the text report
  are as before, except where noted next.
- A data range in a class expression that may itself be empty (an intersection, a complement,
  a facet restriction, a datatype the ontology defines) is a reason of its own: "data ranges
  that may be empty are not reasoned about". A class it made unsatisfiable went unreported
  before, with nothing said.
- On the modularisation workbook's HR closure, in all four OWL 2 profiles with two
  `xsd:string` ranges, REA-022 is gone. On a file with a universal restriction, or a class that
  needs an integer name where names are strings, it stays.

## 0.37.1, 29 December 2026

A wrong answer, fixed (#153). Under `FROM <g>`, two of the engine's fast paths read the default
graph and not the dataset the clause makes, and said nothing:

- **An aggregate over a join** (`SUM`, `COUNT(*)`, `MAX`, `SAMPLE`, `GROUP_CONCAT`, any
  `GROUP BY`) was computed over the default graph: 0, or no groups, where the default graph was
  empty, and the default graph's figures where it was not. One triple pattern, a query inside
  `GRAPH <g>`, a `default_graph` given as an option, and a group holding a `FILTER NOT EXISTS`
  were all right, since none of them took the fast path.
- **`SELECT DISTINCT ?p WHERE { ?s ?p ?o }`** named the default graph's predicates instead of
  `<g>`'s.

Both paths now leave a query with a dataset clause of its own (`FROM`, `FROM NAMED`) to the
evaluator, which applies it, as the bind join already did. The query plan's other fast paths,
`ORDER BY … LIMIT` and the spilling `DISTINCT`, carried the dataset already. Found by ukciv,
which aggregates over version graphs named by `FROM`.

## 0.37.0, 29 December 2026

Two things consumers needed from SemOps System rather than from another library, and a release
binary that now does what its documentation says.

One change alters what a release gives you, which is why this is 0.37.0 and not a patch:

- **The standalone `shacl` binary in the release no longer takes `--inference owl-rl`** (#149,
  #150). Its help, its `Cargo.toml` and a source build all said the standalone binary does not
  link HOLOS, which computes the closure. But the release built it in one `cargo build` with
  `semops`, and Cargo's feature unification gave it HOLOS anyway. It is now built on its own,
  and the release checks that it offers `none` and `rdfs` only. `semops validate
  --inference owl-rl`, and `semops` run under the name `shacl`, keep the OWL 2 RL closure.

Each change:

- `holosdb.parse(path)` and `parse_text(data)` (in `semops_system.holos` too) read a document
  without a store, as `{"quads", "prefixes", "errors"}` (#151):
  - its quads in the order the document writes them, as `(subject, predicate, object, graph)`
    tuples of term objects;
  - its prefixes as declared, in order;
  - each syntax error with its zero-based line and column.

  It reads past a mistake where the format allows, as the wasm packages' `parse` already did,
  from the same code. The Ontology Quality Suite's `docgen` reads through it, so its page lists
  the vocabulary in the author's order on every run
  (pwin/consolidated-ontology-quality-suite-python#3).
- `sparql_algebra(text, base=None)` in Python, and `sparqlAlgebra(text, base)` in `holos-wasm`
  and `semops-wasm`, write a query's or an update's algebra in SSE, the S-expression notation
  Jena introduced: `SELECT ?s WHERE { ?s ?p ?o }` is `(project (?s) (bgp (triple ?s ?p ?o)))`
  (#151). It parses with the parser every query goes through, so custom aggregates parse as
  they do in a query. The Turtle Editor Viewer draws it (pwin/turtle-editor-viewer#16).
- `DefaultGraph` compares and hashes by value, so a parsed quad's graph equals `DEFAULT_GRAPH`.

## 0.36.0, 24 December 2026

OWL 2 reasoning of HOLOS's own, in `semops profile`, `classify` and `bounds`. Modular
ontologies, in `semops closure`, with findings that say which module they come from. TARQL
mappings, in `semops check --queries` and `semops prefix-alignment`. With these, every one of
the registry's 61 checks runs in `semops check`, given what it reads.

Some results change for runs that already worked, which is why this is 0.36.0 and not a
patch:

- `semops check` runs six more checks by default, under every engine: REA-010 to REA-012
  (Info) and REA-020 to REA-022. REA-020, an inconsistent ontology, and REA-021, an
  unsatisfiable class, are Violations. So a build gated on `--fail-on Violation` that passed
  under 0.35.0 fails if its ontology is inconsistent or has an unsatisfiable class.
- `entail --entail-profile owl-rl` finds three kinds of data contradiction it missed (#118).
  `--fail-on-inconsistency` can fail where it passed, and `semops check` reports a maximum
  cardinality that data breaks as REA-006.
- A Turtle or TriG document written from a graph with a triple term starts with
  `VERSION "1.2"` (#120).
- JSON findings gain keys where they apply: `origins`, `basis`, `source_file` and `line`. The
  CSV's columns are unchanged.
- macOS builds are Apple Silicon only: no Intel (x86_64) macOS binary, nor `semops-system`,
  `holosdb`, `shacl` or `tarka-rdf` wheel. On an Intel Mac, pip builds from the source
  distribution, and the binary builds from source.

Each change:

- `semops profile` (`holos profile`): which OWL 2 profiles RDF files are in, DL, EL, QL and
  RL, and for each one they are not in, every violation with the rule it breaks and the axiom
  it is in, as ROBOT's `validate-profile` reports it (#113). `--require DL` (repeatable) exits
  1 when a profile is not met, for a build to gate on; `--format json` gives the report as
  JSON. In Python, `owl_profile(paths)` and `owl_profile_text(text)` (in `holosdb` and
  `semops_system.holos`); in `semops-wasm`, `owlProfile(text)`.
  - A new crate, `holos-owl`, reads a graph's OWL 2 axioms by the reverse of the OWL 2 mapping
    to RDF graphs, keeping the triples each axiom came from and setting aside the triples that
    belong to none, which take a graph outside OWL 2 DL. Its axioms print in the
    functional-style syntax. It depends on nothing but `oxrdf`.
  - On the SPARQL course's three files that #113 pins, the verdicts are ROBOT 1.9.10's, and so
    are the violation counts where a file is in OWL 2 DL (EL 22, QL 44, RL 2 for the
    vocabulary). Across 250 files from the courses and the modularisation workbook, 978 of 980
    verdicts are the OWL API's. GO (1.4 million triples) is read and checked in under three
    seconds, with the OWL API's verdicts and counts.
  - Where the RDF is not as the mapping writes it but every OWL tool reads it the same way (a
    restriction without `rdf:type owl:Restriction`, a class typed only `rdfs:Class`, a second
    ontology header in a merged closure, a lone `rdf:Property`), it is read and noted, which
    changes no verdict.
  - Stricter than the OWL API in four places, as the specification is: a datatype outside the
    OWL 2 datatype map takes an ontology outside DL even when declared (gUFO's `xsd:date`; DL
    reasoners refuse it); so does `owl:topDataProperty` outside a subproperty axiom, an
    anonymous individual in `owl:sameAs`, and a cycle of property assertions between
    anonymous individuals. The OWL API's RL check also refuses `xsd:unsignedInt` and
    `xsd:unsignedShort`, and `DisjointClasses` with an existential, which OWL 2 RL allows, and
    its EL check ignores a range a chain's last property inherits from a superproperty. The
    counts differ by those.
  - RDF 1.2: a direction-tagged literal in a data property assertion takes an ontology
    outside DL, since `rdf:dirLangString` is not in the OWL 2 datatype map; as an annotation
    value it is allowed. The OWL API cannot read such files at all.
- `semops classify` (`holos classify`): OWL 2 EL classification, by consequence-based
  saturation as ELK does it (#122). The class hierarchy, the equivalent and unsatisfiable classes,
  whether the ontology is consistent, and the direct types of named individuals; as text,
  JSON, TSV, or the inferred hierarchy as Turtle to load into a store.
  `--fail-on-unsatisfiable` exits 1 on an inconsistency or an unsatisfiable class. In Python,
  `owl_classify(paths)` and `owl_classify_text(text)`; in `semops-wasm`, `owlClassify(text)`.
  - On the Gene Ontology (1.4 million triples) the taxonomy is ELK's, every one of its
    57,456 direct subsumptions, and is computed in 0.7 s once read (ELK: 2.4 s). Across 245
    files from the courses and the modularisation workbook, it finds everything ELK finds,
    the same in 226, and every subsumption it reports is one HermiT finds.
  - Answers are always sound. They are complete for an ontology in OWL 2 EL; outside it, the
    axioms or parts of axioms outside EL are left out, and the report says "possibly
    incomplete" and why. Where ELK leaves an axiom out whole, this reads its EL part: the
    subclass half of an equivalence with a universal restriction, a union on the left, a
    `DisjointUnion`'s subclass and disjointness axioms. So it can find more than ELK, each
    subsumption sound: on gist, outside EL, all 113 that HermiT finds, where ELK finds 75.
  - Ranges are put on the filler an existential reaches, not on a shared context, so a
    range never leaks to other classes; chains rely on OWL 2 EL's restriction on ranges and
    chains, and an ontology that breaks it is reported as possibly incomplete.
- `semops bounds` (`holos bounds`): lower and upper bounds on what an OWL 2 DL ontology
  entails about its individuals, from two Datalog programs, as PAGOdA computes them (#123). The
  lower bound runs the axioms that are Horn rules and certainly follows. The upper bound runs
  every axiom strengthened into rules (every disjunct asserted, existentials met by fresh
  individuals, at-most restrictions merging all they count), and nothing outside it follows
  if the ontology is consistent. What only the upper bound has is reported as undecided.
  Consistency is proved when the upper bound builds a model, and inconsistency found when the
  lower bound derives a contradiction, which names the axiom it contradicts. `--query` answers
  a monotone SPARQL `SELECT` or `ASK` over both bounds, with certain and undecided answers.
  `--format json` gives both bounds, `--format ttl` what certainly follows, and
  `--fail-on-inconsistency` exits 1 on an inconsistency. In Python, `owl_bounds(paths,
  query=None)` and `owl_bounds_text(text)`; in `semops-wasm`, `owlBounds(text)`.
  - Against HermiT's realisation on 245 files from the courses and the modularisation
    workbook: on all 234 consistent files the lower bound holds nothing HermiT lacks and the
    upper bound lacks nothing HermiT has. The lower bound is exactly HermiT's answer on 232.
    The bounds prove 220 consistent, and find all 9 inconsistent files inconsistent. The
    bookshop trail's OWL 2 DL file (7,700 facts) is decided in full in under half a second.
  - Data: an ill-typed literal, a value outside a data property's range, and more values than
    a functional data property or a data maximum cardinality allows are inconsistencies. Values
    are compared by value, so `1` and `"01"^^xsd:integer` are one value (#118's case). Keys
    over object and data properties merge individuals in both bounds.
  - An assertion that would contradict what the lower bound has is taken out of the upper
    bound: with `Bookshop ⊔ Publisher` as a domain and the two disjoint, a known bookshop is not
    a possible publisher.
  - Not modelled: facets, enumerations, unions and complements of data ranges, and datatype
    definitions, which are noted. A key on a class expression and `owl:topObjectProperty` and
    `owl:bottomObjectProperty` are also not modelled; when an ontology uses one, consistency is
    left undecided.
  - `holos-engine` gains `owl_bounds`, which answers a query over the two bounds, and so
    depends on `holos-owl`.
- `semops check` runs REA-010, REA-011 and REA-012 from the profile report: one Info finding
  for each construct that takes the ontology outside OWL 2 EL, QL or RL, in the Python suite's
  shape (#121).
- `versions.toml`: the engines take `[platform] version` and no longer carry their own copy,
  since every engine package is built at the workspace version. Bumping the platform without
  them made a consumer on the new engine packages show as drift, at 0.32.0 (#38).
  `scripts/check_pins.py --self-check` checks that `[platform] version` is `Cargo.toml`'s
  workspace version, and CI's lint job runs it, so a release cannot move one without the other.
- The `semops-system` wheel is typed (#39). It ships `py.typed` and stubs for `check`,
  `check_text` and `list_checks`, whose results are typed down to each finding's keys. It also
  ships the stubs of the `holosdb`, `shacl` and `tarka-rdf` wheels for `semops_system.holos`,
  `.shacl` and `.tarka`, so moving from `import holosdb` to `from semops_system import holos`
  no longer loses the types. CI checks the copies against the engines' own stubs, and
  type-checks a program against the installed wheel.
- `semops serve`: `default-graph-uri` and `named-graph-uri` in the form body of a URL-encoded
  `POST /query` scope the query, as SPARQL 1.1 Protocol 2.1.2 puts them there. They were read
  only from the query string, so a form's dataset was dropped and the query ran over the whole
  store with no error (#37). Updates already read `using-graph-uri` from the body.
- tarka in Python: `Mapping.run_csv(..., normalize=False, test=None)` takes the command's
  `-n/--normalize` (upper-case the column names) and `--test N` (map only the first N rows),
  so a caller no longer needs `semops map run` as a subprocess for them (#40).
- RDFC-1.0, the W3C's RDF Dataset Canonicalization (#55). `semops canonicalize` (`holos
  canonicalize`) writes files as one dataset in canonical N-Quads: blank nodes relabelled
  `_:c14n0`, `_:c14n1` and so on, one statement per line, sorted. `--hash sha256` or `sha384`
  writes the dataset's hash, the same however its blank nodes were labelled, which a lock on
  a closure with OWL restrictions needs. In Python, `Store.serialize(format="nquads",
  canonical=True)` and `Store.canonical_hash()`.
  - Tested against the W3C `rdf-canon` suite, which `scripts/fetch-testsuites.sh` now
    fetches: all 64 evaluation tests byte for byte, the 21 blank-node map tests (one with
    SHA-384), and the poison dataset, given up on at a time limit (`--time-limit`, 60 s by
    default).
  - A dataset with an RDF 1.2 triple term is refused: RDFC-1.0 is defined for RDF 1.1.
  - The relabelling is oxrdf's RDFC-1.0; `holos_engine::canonical` writes the canonical
    N-Quads and the hash.
- `semops check` runs REA-020, REA-021 and REA-022, written for an external OWL 2 DL
  reasoner, from HOLOS's own reasoning, under every engine (#57).
  REA-020 is an inconsistent ontology, found by the lower OWL 2 bound or by OWL 2 EL
  classification; REA-021 each unsatisfiable class EL classification finds (sound always,
  complete in OWL 2 EL); REA-022, Info, says what that reasoning left undecided, so the reader
  knows when a DL reasoner is still worth running.
- `semops check --inference rdfs|owl-rl` adds the RDFS or OWL 2 RL closure before the checks
  run, so REA-001 and the other queries see what follows as well as what is said (#57). With
  `--data`, the closure of the two together goes with the data. The default stays `none`.
- `semops diff` checks a release's version claims against the change (#58):
  - an `owl:backwardCompatibleWith` when the change is major;
  - an `owl:versionInfo` that names a different version from `owl:versionIRI`;
  - a version number that moved by less than the change calls for, or went backwards.

  A failed claim is a section of the text report and `version_claims` in the JSON. With
  `--fail-on` given, it exits 1. The suite's own sections and `diff.json` keys are unchanged.
- Python: the graph reads (`triples`, `subjects`, `predicates`, `objects`, `value`, `items`)
  take a list of graphs as `graph`, read as their union, as `query(default_graph=[...])`
  already did. `graph=[DEFAULT_GRAPH, IRI("https://holos.dev/ns#entailed")]` is what was
  asserted and what `entail()` concluded, without other named graphs. This was the last part
  of #60; `prefixes()` in document order, `query(default_graph=...)` and the warning for an
  object `str` that reads as an IRI came in 0.34.1 (#64).
- The tarka Manual's EPUB and A4 PDF are attached to each release, as its README says and as
  every page of its web edition links (#116). A new workflow, `tarka-manual.yml`, builds the
  site, the EPUB and the PDF whenever the manual changes. The release calls it with the
  version, which the title page then shows in place of the build date, and attaches
  `The-tarka-Manual-vX.Y.Z.epub` and `-A4.pdf`. `build-site.mjs` also builds outside a git
  checkout, from a source archive, by walking `examples/` when git has no answer.
- semops-wasm's TypeScript declarations type what were the last `any`s (#117):
  `Report.results` is `ValidationResult[]`, `check()` returns a `CheckReport` (with `Finding`,
  and its `severity` parameter is `Record<string, Severity>`), and `listChecks()` returns
  `CheckInfo[]`. `owlProfile()`, `owlClassify()` and `owlBounds()` return `ProfileReport`,
  `Classification` and `BoundsReport`. CI's TypeScript host compile uses them all.
- `entail --entail-profile owl-rl` (and `Store.entail("owl-rl")` in Python and the wasm
  packages) reports three data contradictions it missed (#118):
  - two different values for a functional data property (`prp-fp`), such as `1921` and `1923`,
    or `"a"` and `"b"`;
  - more values than a data property's maximum cardinality of 1 allows (`cls-maxc2`);
  - an ill-typed literal such as `"abc"^^xsd:integer` (`dt-not-type`).

  OWL 2 RL's rules would conclude `owl:sameAs` and `owl:differentFrom` between literals, which
  RDF cannot hold, so the values are compared directly, by value: `1` and `"01"^^xsd:integer`
  are one value, and so is one instant written in two time zones. HermiT and JFact find the
  same ontologies inconsistent. `semops check` reports a maximum cardinality broken by data as
  `REA-006`, and leaves the other two to `LOG-002` and `DAT-001`, which already report them.
  `holos-owl` gains a public `literal` module, `ill_typed` and `value_key`, which the bounds
  and the closure share.
- Turtle and TriG (#120):
  - A `.` after a SPARQL-style `PREFIX`, `BASE` or `VERSION` is reported as `PREFIX takes no
    closing dot; @prefix ex: <...> . is the form that has one`, rather than `. is not a valid
    subject or graph name`. The statement after it is read.
  - An error inside one of those directives no longer takes the next line: after `VERSION
    1.2`, unquoted, or a bare `VERSION`, the `@prefix` line below is read, and no spurious
    "prefix not declared" follows.
  - A Turtle or TriG document written from a graph with a triple term starts with `VERSION
    "1.2"`: `holos dump`, `Store.dump()` and `serialize()` in Python, and `serialize()` and
    `dump()` in the wasm packages. A 1.1 parser then fails on the version rather than at the
    first `<<(`. A graph RDF 1.1 can hold is written without it.
- `semops closure catalog | check | verify`: modular ontologies, as decision 0016 sets out
  (#56). The modularisation workbook's `ontology_closure.py`, ported to a new crate,
  `semops-closure`.
  - `catalog` writes the OASIS XML catalogue from each release file's `owl:versionIRI`, and
    keeps an entry written by hand.
  - `check` resolves an entry's imports through it and applies the policy's rules, with the
    tool's names and meanings: UNRESOLVED, VERSION, UNPINNED, CYCLE, LAYER, CONFLICT,
    OWNERSHIP, DIRECT, UNDECLARED, and the FANOUT and DEPTH warnings. Each finding also names
    the module version it is about. `--out` writes the closure as `closure.trig`, one named
    graph per module version, and `closure.ttl`, one merged graph with the closure's own
    header. `--lock` writes a lock.
  - The policy is TOML, or the tool's `import-policy.json`.
  - Locks are `lockfileVersion` 3: the tool's version 2 plus the closure's RDFC-1.0
    canonical hash (#55). `verify` checks a version 3 closure by that hash, so a rebuild that
    relabels blank nodes still verifies. It still verifies version 2 locks, by their members'
    file hashes.
  - On the workbook's collection and its 12 broken variants, the reports are the tool's,
    finding for finding, and the catalogue and the closures without blank nodes are the
    tool's, byte for byte. The closures with gist's restrictions are the same graphs; their
    bytes change from build to build, the tool's own included, which is what the canonical
    hash is for.
  - Not yet: SARIF output for a closure report. The tool's `reason`, `prefixes` and `dl` are
    `semops entail`, `bounds`, `profile` and `check`; its `extract` stays with ROBOT.
- `semops check` says where each finding comes from, the first step of decision 0017
  (#53).
  - TriG and N-Quads keep their graph names. A triple's origins are the named graphs that
    hold it, or, in a file's default graph, the file. The checks still run over everything
    together.
  - Each finding gains `origins` and `basis` in JSON. The basis is `triple`, the finding's
    own triple (focus node, path and value), or else `focus`, where its focus node is
    described. The text report has a `from` line; the CSV keeps the suite's columns.
  - Over a closure from `semops closure check`, one graph per module version, that names the
    module version. Over several files, it names the file.
  - When everything comes from one place, findings have no origins.
  - `so.check` and `so.check_text` in Python, and `check()` in the wasm packages, give the
    same keys. Text has no file, so only its named graphs are origins.
- An OWL 2 RL contradiction names its premises, decision 0017's second step (#53).
  - The premises are the triples that matched the rule, rebuilt from the rule and its terms
    after the closure, so the closure itself costs nothing more.
  - Each premise is asserted (with the graphs it is in), entailed, or implied by the schema,
    such as a disjointness read from `owl:AllDisjointClasses`. An entailed premise is not
    followed back to what entailed it; that is for a later `--explain`.
  - `entail`'s text report lists them under each inconsistency. `entail --format json` gives
    each inconsistency `terms` and `premises`. So does `Store.entail()` in Python and in the
    wasm packages, with the terms as term objects; `holos_engine::entailment::Clash` gains
    `premises`.
  - In `semops check`, REA-005 and REA-006 take their origins from their premises, with
    basis `premises`. A contradiction between two modules then names both.
- REA-010 to REA-012 take their origins from the triples of the axiom outside the profile,
  with basis `axiom`: decision 0017's third step (#53). A union in one module's domain names
  that module, rather than every module that mentions the property.
- `semops check --catalog FILE`, decision 0017's fourth step (#53). In SARIF, a finding whose
  origin is a module version that the catalogue maps to a file points at that file, on the
  line where its focus node is written there, rather than at the merged closure. That is the
  file code scanning should annotate. Each SARIF result also carries `origins` and `basis`
  among its properties.
- `so.closure` in Python (`semops_system.closure`): `catalog(root)`, `check(entry, catalog,
  policy, out=..., lock=...)` and `verify(lock, catalog)`, as `semops closure` does them
  (#56, decision 0016's last step).
  - Each returns a dict. `check`'s is the workbook tool's report, with its keys
    (`loadOrder`, `dependencies`, `files`), plus `exit`, `materialised` and `lock`.
  - The policy may be a TOML or JSON file or a dict, as the workbook's notebook holds it.
  - Typed by `closure.pyi`.
- `semops check --queries PATH` runs the five TARQL checks, TQL-001 to TQL-005, over TARQL
  CONSTRUCT queries (#59). With them, all 61 of the registry's checks run.
  - A path is a file, or a folder read for its `*.sparql`, `*.rq`, `*.tarql` and `*.tq` files.
    A query file among the files is taken as one.
  - TQL-001 to TQL-003 are a port of the suite's `bind_analysis.py`: a variable minted by
    structurally different expressions across files, a constructed `?x_IRI` never bound, any
    other unbound variable (Info).
  - TQL-004 and TQL-005 are the suite's own queries, run over the BIND facts graph built as
    the suite builds it: an `?x_IRI` bound to a string, and an `?x_DT` that is not typed.
  - On the suite's two fixture folders, the findings and the facts graph are the suite's,
    field for field and triple for triple. The comment masker passes the fixture the suite and
    the VS Code extension share.
  - Findings gain `source_file` and `line` where the check knows them. The TARQL checks do, and
    the CSV now fills its `source_file` and `line` columns. SARIF points at the query file and
    line, and the text report adds an `at file:line` line.
  - In Python, `check(..., queries=[...])` takes files and folders, and `check_text(...,
    queries={...})` takes query texts by file name. `check()` in the wasm packages takes the
    same object as an optional last argument. `list_checks()` and `listChecks()` gain
    `with_queries` (`withQueries`).
  - In `semops-checks`, `Coverage::runs_under`, `not_run_under` and `run::not_run` take a
    `Given { data, queries }` in place of the `data` flag.
- With `--queries`, CNF-001 to CNF-005 also check what the CONSTRUCT templates build against
  the ontology, as the suite's sketch stage does (#59).
  - Each template is read as Turtle, with each variable an entity named after it, in the
    query's own `:` namespace or the suite's `https://tarqlviz.org/`. The checks then find a
    class or a property the templates use and the ontology does not declare, a template's
    type that breaks a domain or range, and a class no template builds.
  - Their findings carry the source `sketch`, and their messages name the sketch graph, as
    the suite's do. `run::conformance::check_as` takes that label, and `run::tarql::sketch`
    gives the graph.
  - On the suite's two fixture folders, with an ontology seeding each finding, the sketch and
    the findings are the suite's, triple for triple and field for field.
  - A template that is not Turtle once its variables are entities (a `$variable`, a `GRAPH`
    block) leaves the five checks unrun, reported as a query that failed is, and exit 2.
  - CNF-001 to CNF-005 are `with --data/--queries` in `--list`.
- `semops prefix-alignment --queries PATH --ontology PATH`: the suite's
  `tarql-prefix-alignment`, a report of its own rather than a registry check (#59).
  - Each `PREFIX` a query declares is compared with the prefixes the ontology files declare.
    The report flags a prefix the ontology set binds to another namespace
    (`namespace_mismatch`), a namespace it declares under another prefix
    (`prefix_name_mismatch`), and a namespace it never mentions (`undeclared_namespace`).
  - `rdf`, `rdfs`, `owl`, `xsd` and `xml` are left out, and `--ignore-prefix` leaves out more.
  - Then the classes and properties the CONSTRUCT templates build that the ontology set never
    declares, from the sketch.
  - Then the IRIs the queries' WHERE clauses name that the ontology set does not declare, in a
    namespace it declares other terms in. That is VOC-001's rule, applied to the queries; the
    suite's tool does not read WHERE clauses.
    - Each query is parsed as SPARQL (spargebra). Its triple patterns, property paths,
      `VALUES` tables and expression constants are read. Function names, literal datatypes and
      graph names are not.
    - A query that does not parse is listed as not checked and makes the report not clean.
    - JSON gains `undeclared_iris` and `unparsed_queries`.
  - Exit status 0, or 1 with `--fail-on-mismatch` when anything is reported. `--format json`
    uses the suite's field names. In Python, `prefix_alignment(queries, ontology,
    ignore_prefixes=...)` returns the same as a dict, with the text under `text`.
  - Ontology folders are read for `*.ttl`, `*.owl`, `*.rdf`, `*.xml`, `*.n3` and `*.nt`, gzipped
    or not, and `.xml` as RDF/XML. Imports are not followed, as in the suite.
  - On the suite's fixture folders and one more, against an ontology that seeds each kind,
    the report is the suite tool's, field for field, and its text line for line.
  - The manual's "not finished" chapter no longer lists the TARQL checks.

## 0.35.0, 10 December 2026

GeoSPARQL 1.1 is complete: all 74 functions. One change alters answers, and is why this is
0.35.0 and not a patch: **a function that returns a new geometry now answers in the
reference system of its first geometry argument**, as GeoSPARQL 1.1 recommends, where every
answer was CRS84 before. A query reading coordinates out of `geof:buffer`, `geof:union` or
the like over British National Grid data now gets eastings and northings, not degrees;
`holos:transform(?g, <http://www.opengis.net/def/crs/OGC/1.3/CRS84>)` gives the old answer.
GeoJSON and KML answers, and data in CRS84 already, are unchanged.

- `geof:union`, `intersection`, `difference` and `symDifference` take every kind of geometry,
  and so does `geof:aggUnion`, which folds `geof:union` (#111).
  - `spargeo` read both arguments as polygons and gave up otherwise, so the union of two
    points, or the part of a road inside a park, was unbound. GeoSPARQL applies the four to
    any geometry.
  - Points, lines and mixtures are now answered part by part, as JTS answers them. Points
    are sets of coordinates. Lines are clipped against polygons, and against each other
    give their crossings as points and their shared stretches as lines. A result of mixed
    dimensions keeps the highest dimension whole and the lower ones where they lie outside
    it, as a `GEOMETRYCOLLECTION`.
  - Two polygons still take `spargeo`'s path, so their answers are unchanged.
  - What is approximate: two polygons that only touch still intersect in nothing (the
    shared edge is not returned). GeoSPARQL backlog item 8.
- A new geometry is given back in the reference system of the first geometry it was made from,
  as GeoSPARQL 1.1 §10.9.1 recommends. Before, every answer was CRS84 whatever went in. A
  buffer around a British National Grid point is now in the grid, and a union of a grid
  polygon with a CRS84 one is in the grid, the first.
  - The computation stays in CRS84, since one call may mix systems; only the answer moves.
  - The round trip through CRS84 is 1.2 mm out in the British National Grid (measured; the
    datum shift is an approximation, applied each way). So a coordinate that comes back
    within 5 mm of one of the input's own is snapped to it, and a vertex a union preserved
    is the input's vertex exactly: `sfTouches` still composes with computed geometry.
  - `geof:envelope`, `geof:aggBoundingBox` and the two hulls compute in the literal's own
    system, as `minX` and its kin already did, since a CRS84 box moved into the grid would
    come back skewed. `envelope` is HOLOS's now, not `spargeo`'s.
  - GeoJSON and KML answers stay CRS84, the only system they can carry, and
    `holos:transform` and `geof:transform` answer in the system they are told.
  - GeoSPARQL backlog item 9 (#112).
- `geof:asDGGS` answers, in AusPIX, so all 74 of GeoSPARQL 1.1's functions are here. It was the
  one refused, for want of a discrete global grid system (#114).
  - AusPIX is Geoscience Australia's grid: rHEALPix on WGS84, its six faces divided three by
    three at every resolution. The parameters are the reference implementation's,
    `rhealpixdggs` `WGS84_003`, which the AusPIX repository points to.
  - `asDGGS(?g, <https://w3id.org/dggs/auspix>)` gives `"<https://w3id.org/dggs/auspix> CELL
    (R8607062707)"^^geo:dggsLiteral` for a point. Anything else gives a `CELLLIST` of the
    cells it meets.
  - GeoSPARQL's signature has no resolution, so the default is 10 (cells about 160 m
    across). A third argument chooses one from 0 to 15.
  - Implemented from the papers. Checked cell for cell against `rhealpixdggs` 1.0.0, for 432
    points at every resolution including both polar caps, and for the cells of three areas.
  - GeoSPARQL defines only the `CELL` form. `CELLLIST` follows it; no AusPIX document found
    defines a list form.

## 0.34.2, 10 December 2026

- `parse` ends a short string left open at its line (#101, #103). A `"` or `'` with no closing
  quote, the commonest state of a document mid-edit, lost every statement after it without a
  word. The lexer asked for input to the end of the document, or read on to the next quote,
  after which every quote paired with the wrong partner. Turtle allows no line break in a
  short string, so the mistake now ends at the line break. Recovery resumes on the next line,
  where the statement's own `.`, swallowed by the string, would have ended it. Every other
  statement is kept, with one error, in Turtle, TriG (in its graph) and N-Triples alike.
  - Only a long string (`"""` or `'''`) left open still runs to the end of the file, since it
    may hold line breaks.
  - A statement written over several lines gives a second error, when its next line is read
    as a statement of its own, but loses nothing.
  - This is a second change to `vendor/oxttl`, in its lexer and recovery; see its
    `PROVENANCE.md`.
- `geof:length`, `area`, `perimeter`, `distance` and `buffer` take QUDT and EPSG unit IRIs as
  well as OGC's (#99, #105).
  - spargeo read OGC's spellings alone. A unit from QUDT, the vocabulary GeoSPARQL 1.1
    recommends (§10.3), was an invalid argument: in a `BIND` it left the column empty, and
    in a `FILTER` it removed the row, with nothing to say why.
  - One table, `holos_engine::geo_ext::units`, now serves all five functions. It holds OGC's
    units in both spellings; QUDT's metre, kilometre, centimetre, millimetre, foot, inch,
    yard, mile and nautical mile (`MI_N`), square metre, square centimetre, square
    kilometre, hectare, square foot, acre, square mile, degree and radian; and EPSG's metre,
    kilometre, foot, statute and nautical miles, radian and degrees.
  - `length`, `area` and `perimeter` are now HOLOS's, measuring through spargeo in metres
    and converting.
  - A unit not in the table, or of the wrong kind, is still an invalid argument (§10.9.1).
  - `holos/SPARQL-SURFACE.md` lists every unit, each probed against a live store.
- The wasm packages' TypeScript declarations name their shapes, where every structured value
  was `any` (#100, #106).
  - **Results are exact:** `Term` (`NamedNode`, `BlankNode`, `Literal`, `TripleTerm`),
    `Quad`, `ParseResult` and `ParseError`, `QueryResult` (with `SelectResult`, `SelectRow`
    and its `variables`), `FederatedPass`, `UpdateReport`, and `EntailReport` with its
    `Inconsistency`s. They are plain data, so they are not `@rdfjs/types`' `Term`, which
    promises an `equals` that isn't there.
  - **Inputs are wider:** `TermLike` and `QuadLike` take any object of rdf-js shape, N3.js's
    terms included, and `addAll` and `serialize` take any iterable of them.
  - Each TypeScript host declared these shapes again by hand, and nothing checked its copy:
    a field renamed in a release would have compiled and failed at run time. CI now
    compiles a TypeScript host's use of the API against each package's `.d.ts`.
  - The JavaScript is unchanged; the types are wasm-bindgen's `unchecked_return_type` and
    `unchecked_param_type`, over one `typescript_custom_section` in `holos-wasm/src/rdfjs.rs`.
    `semops-wasm` carries them through its re-exports.

- N-Triples and N-Quads read RDF 1.2's version directive, `VERSION "1.2"` on a line of its
  own. It was refused as a triple without a subject, though both RDF 1.2 grammars define it
  (`statement ::= directive | triple`) and Turtle and TriG already read theirs. As the
  grammar says, it is case-sensitive, takes a quoted string, and stands alone on its line.
  A third change to `vendor/oxttl`, in `src/line_formats.rs` (#107).
- An OWL 2 RL contradiction names the same terms however the data is written (#104, #108).
  - `eq-diff1` chose and ordered its pair of individuals by dictionary id, which follows
    load order. So the same triples written differently named the pair the other way
    round, and with it the focus node `REA-005` reports in `semops check`, the Python
    suite and the VS Code extension. rdflib's N-Triples output varies with Python's hash
    seed, so the suite saw a different focus between runs of the same ontology.
  - The terms a clash names are now chosen and ordered by value: IRIs and literals by
    lexical form, blank nodes last, as the suite already sorts. That covers the pair
    `eq-diff1` and `eq-diff2` keep for an equality class, the two classes of `cax-dw`, the
    two properties of `prp-pdw`, and which end of an asymmetric pair `prp-asyp` names.
  - The clash list itself is ordered by rule and then by value, so which clashes fill the
    report's first thousand no longer depends on load order either.

## 0.34.1, 9 December 2026

Four fixes the turtle viewer reported against 0.34.0 (#94):

- A GeoSPARQL topology property gives each pair of resources once.
  - `?a geo:sfWithin ?b` returned a row for every way the rewrite reached a geometry: both
    `geo:hasGeometry` and `geo:hasDefaultGeometry`, or both WKT and GeoJSON. That was
    eight rows for one feature in a region linked the same way.
  - Each property is now a `DISTINCT` subquery over its two resources, so it is one
    statement, which holds or does not; the rest of the pattern keeps its own
    multiplicity. A blank node joining the property to the rest is kept as a variable.
  - HOLOS's bind-join operator answers the new shape itself, by running the group per
    row, so these queries keep the fast path the spatial index relies on.
- `parse` and the Python `prefixes()` report the prefixes an RDF/XML document declares,
  read from its `xmlns` declarations, since the RDF/XML parser reports none. JSON-LD's
  `@context` prefixes were already reported.
- `parse` gives the parser's anonymous blank nodes the ids `b0`, `b1`, … in order of first
  appearance, so the same text parses to the same ids every time. Labels the document wrote
  are kept, and a new id skips them.
- Writing JSON-LD with an RDF 1.2 triple term is refused with a message that says why
  (JSON-LD has no syntax for one yet) and which formats can carry one. A named graph in a
  format without graphs is refused the same way. Both are `holos_engine::dump::why_not`.

`parse` stops RDF/XML at its first mistake (#91, #95):

- Past a well-formedness error, the RDF/XML parser kept going and could hang a property on
  the wrong subject: in the report, a misspelt end tag gave the next resource's two
  properties to the one before it. On a 614 KB document one changed character gave 425
  errors and as many quads as the valid document, so a caller comparing counts would not
  notice. Now the quads before the mistake are kept and the rest is not read, as the
  documentation already said.
- The mistake is placed on the tag it was found in. Every RDF/XML error was at line 0,
  column 0, so an editor could not underline it.
- A document cut short, with elements still open at its end, was read as whole. It is now a
  mistake placed at the innermost element left open.
- The documentation says what JSON-LD keeps, measured: it stops at a mistake in the JSON,
  keeping only the top-level objects that closed before it, so one object wrapping `@graph`
  keeps nothing.

`parse` keeps the statement after a Turtle or TriG mistake, and TriG's in its graph (#92, #96):

- A mistake found at a statement's `.` cost the statement after it too, without a word: an
  object left out, the commonest mistake while typing, hid the line below it. So did a
  dangling `;`, a `[` left open and a stray `}`. Recovery now resumes straight after that
  `.`.
- After a mistake inside a TriG graph block, the statements after it were read into the
  default graph, or lost along with everything up to the next `.` after the block, and the
  block's `}` was reported as a second mistake. They now stay in the block's graph, and the
  `}` closes it. A mistake found at the `}` itself no longer costs the next block.
- The fix is to the Turtle parser, oxttl 0.2.5, which the workspace now carries in
  `vendor/oxttl` as it does oxsdatatypes and spareval. It changes what anything here that
  reads past a mistake gets, not only `parse`; loading, which refuses a document at its
  first mistake, is unaffected. One case reads worse, measured: a `.` inside a collection,
  `( 1 . 2 )`, gives a second mistake at the `2` before recovering, where upstream gave one;
  no statement is lost to it. See `vendor/oxttl/PROVENANCE.md`.

The wasm graph API and `query` cross the JavaScript boundary once per call, not once per
field (#93, #97):

- Each rdf-js object was built a property at a time, with a new JavaScript string for every
  key, and read back the same way: about fifteen boundary calls a quad each way, which made
  the graph API three to four times slower than passing the same graph as N-Quads text.
- Quads, terms and `query` rows now go out as one JSON text that JavaScript parses, with the
  same fields in the same order. `addAll` and `serialize` read an array as the JSON
  `JSON.stringify` writes for it, which describes plain objects and N3.js's terms. An array
  JSON does not describe completely, such as terms whose fields are prototype getters, is
  read a field at a time as before, so the quads are the same either way.
- On a 4,900-quad ontology, optimised build, before and after:
  - `parse`: 92 to 18 ms.
  - `addAll`: 62 to 22 ms.
  - `match`: 75 to 11 ms.
  - `serialize`: 45 to 21 ms.
  - `query` `SELECT *`: 42 to 15 ms.
- `addAll` now costs about twice `load` of the same graph as N-Quads text, about what a host
  paid to write that text in the first place. Of the rest, 5 ms is `JSON.stringify`, and
  most of the remainder is the IRI and language-tag checks every quad already had.
- One rdf-js shape now serves the graph API, `query` and `entail`, written in one place
  (`holos-wasm/src/rdfjs.rs`). A row's variables are its own fields whatever they are
  called: a variable named `__proto__` used to set the row's prototype instead.

## 0.34.0, 4 December 2026

- The workspace's `v*` release tag publishes `semops-system` to PyPI, as it already built the
  GitHub release: `v0.32.0` reached npm and the release page but not PyPI until a manual run
  nearly two hours later. Before uploading, the job checks that every file it built carries
  the tag's version. `py-v*` still publishes, for a Python-only republish (#65, #78).
- `semops check` runs `REA-005` and `REA-006`, from the inconsistencies the OWL 2 RL closure
  finds: an individual both `owl:sameAs` and `owl:differentFrom` another (`REA-005`, the other
  as the value), and a contradiction no other reasoning check names (`REA-006`): an
  individual in a class and its complement, disjoint properties both holding, a negative
  property assertion contradicted, a maximum cardinality broken, and any rule added later.
  The registry declared both and only the VS Code extension ran them, off its own ruleset.
  A contradiction only inference shows is found, as a functional property making two
  `owl:differentFrom` individuals the same. `REA-001` to `REA-004` still run as queries over
  the asserted triples, as the Python suite's ordinary run does, so no existing finding
  moves; their closure forms are for `--inference owl-rl`. A closure over the entailment
  budget leaves the two unrun, reported as a failed check. `semops check` runs 50 of the
  61 checks. In HOLOS, an OWL 2 RL `Clash` carries the `terms` its rule matched (#57, #77).
- Eight GeoSPARQL functions give GeoSPARQL 1.1's answer, not `spargeo`'s, which answered a
  different question under the right name. `geof:ehInside` and `geof:ehContains` no longer
  hold when the boundaries meet, and `geof:ehCovers` and `geof:ehCoveredBy` hold only when
  they do. `geof:ehOverlap` holds between geometries of different dimension, such as a line
  crossing a polygon. Each is now the intersection pattern of the specification's Table 7.
  `geof:isSimple` is false for a self-crossing or self-touching line, where it reported
  validity. `geof:coordinateDimension` counts Z and M (`POINT Z(1 2 3)` is 3, not 2), and
  `geof:spatialDimension` is that count less a measure (a point is 2, not 0). The topology
  properties, such as `?a geo:ehInside ?b`, give the corrected answers too. The other relations
  agree with the specification for the geometry types it applies them to, and are unchanged (#79).
- 18 GeoSPARQL 1.1 functions that `spargeo` lacks, taking the engine from 45 of the
  specification's 74 `geof:` functions to 63:
  - `geof:transform`, the standard's name for `holos:transform`;
  - the five metric functions (`metricArea`, `metricLength`, `metricPerimeter`,
    `metricDistance`, `metricBuffer`);
  - `asWKT`, `geometryType`, `numGeometries`, `geometryN`, `is3D` and `isMeasured`;
  - `minX` to `maxZ`, which give the extent in the literal's own system: eastings for a
    British National Grid geometry, not degrees.

  `boundingCircle`, `concaveHull`, `asGML`, `asKML`, `asDGGS` and the six aggregates are
  still refused as unsupported (#80).
- A GeoSPARQL topology property, such as `?a geo:sfWithin ?b`, finds geometries serialised as
  `geo:asGeoJSON` as well as `geo:asWKT`. GeoSPARQL 1.1 writes its rewrite rules over any
  property that links a geometry to a literal. Before, a feature whose geometry was only
  GeoJSON was invisible to the property, though every function read it. The spatial index
  already held GeoJSON literals, so routed queries find them too (#82).
- In the wasm packages (`semops-wasm`, `holos-wasm`):
  - `Store` keeps the R-tree over geometries that the server keeps. A topology query
    against a constant region probes it, where before it tested every geometry. It is
    refreshed after each `load` and `update`, and if it ever misses a write the query falls
    back to a full scan, never a missing row.
  - `load`, `queryRdf`, `dump` and `check` read `jsonld`, as the SHACL `Validator` did
    already.
  - HOLOS has `Engine::query_prepared_with_options`, for a caller that parses a query
    itself and still needs options (#83).
- `geof:boundingCircle`, `geof:concaveHull` and GeoSPARQL 1.1's six spatial aggregates
  (`aggBoundingBox`, `aggBoundingCircle`, `aggCentroid`, `aggConcaveHull`, `aggConvexHull`,
  `aggUnion`). This takes the engine to 71 of the specification's 74 `geof:` functions;
  `asGML`, `asKML` and `asDGGS` remain.
  - The two functions calculate in the literal's own system, as the specification says.
  - The bounding circle is the 64-gon around Welzl's minimum enclosing circle, so it
    contains the geometry.
  - The concave hull's concavity is 2. The specification leaves the value to the
    implementation and asks that the default be documented.
  - The aggregates work over a group in CRS84. `aggConcaveHull` takes the geometry alone:
    the specification never defines its `targetPercent`, and the parser gives a custom
    aggregate one argument.
  - `aggUnion` is `geof:union` folded, so like it, it answers for polygons only.

  `Engine::parser()` is the SPARQL parser every entry point now uses. It declares the
  aggregate IRIs, which the parser must know as well as the evaluator (#84).
- GML and KML geometry literals, read and written:
  - Every `geof:` function, the topology properties (through `geo:asGML` and `geo:asKML`)
    and the spatial index read `geo:gmlLiteral` and `geo:kmlLiteral`.
  - GML 3.2, 3.1.1 and 2.1.2 are read with the system their `srsName` names, or CRS84 when
    there is none. KML is always CRS84.
  - `geof:asGML(geom, profile)` writes GML in the literal's own system. The profiles are 3.2,
    3.1.1 and 2.1.2, which GeoSPARQL asks implementations to document. `geof:asKML` writes
    KML 2.2.
  - The XML is read by a small purpose-built reader, not the `quick-xml` with two open
    denial-of-service advisories. It takes linear time, refuses DTDs, and caps nesting and
    attributes.

  The engine now has 73 of GeoSPARQL 1.1's 74 functions. `geof:asDGGS` stays unsupported:
  it needs a discrete global grid system, and none is implemented (#85).
- `Store.entail(profile, graph, budget)` in `semops-wasm` and `holos-wasm`: the RDFS or OWL 2
  RL closure written into a graph of its own, as `holos entail` and the Python `Store.entail`
  do. Each inconsistency the OWL 2 RL rules find comes back with its rule, a message, and the
  terms it matched, in rdf-js shape. With this, a browser or VS Code host gets HOLOS's
  closure and contradiction report in place of a separate reasoner. The Python
  `Store.entail` gains the same `terms`, as term objects (#86).
- A graph API over rdf-js quads in `semops-wasm` and `holos-wasm`, matching the Python
  binding's from 0.32.0. With it a JavaScript host needs no second RDF library beside the
  engine.
  - `parse(text, format, base)` returns every quad that parses, the prefixes in the order
    the document declares them, and each syntax error with its zero-based line and
    column. It keeps going past errors where the format allows, so one mistake does not
    blank an editor's view of the rest of the file.
  - `serialize(quads, format, prefixes)` writes quads back out.
  - On `Store`: `add`, `addAll`, `delete`, `has`, `match`, `subjects`, `predicates`,
    `objects`, `value`, `items`, `serialize(format, prefixes)` and `namedGraphs`.
  - Terms going in may be any rdf-js objects, N3.js's included.

  In HOLOS, the tolerant parse is `holos_engine::document`, and the prefix-order scanner
  moved from the Python binding to `holos_engine::prefixes`, so both bindings share it (#87).
- The SHACL engine validates against the OWL 2 RL closure: `inference="owl-rl"` in
  `semops_system.shacl` and `semops-wasm`'s `Validator`, and `semops validate --inference
  owl-rl`. HOLOS computes the closure, RDFS included, and hands the data graph back closed.
  A shape can then see a type that only OWL entails, for instance through
  `owl:equivalentClass`, `owl:inverseOf` or a property chain. The Ontology Quality Suite
  dropped `--inference owlrl` from its checks path when it left pySHACL, for want of
  this.

  The standalone `shacl` wheel, `shacl-wasm` package and `shacl` binary do not link HOLOS.
  They refuse the mode and say where it is: it sits behind an `owl-rl` feature that the
  SemOps packages turn on. In HOLOS this is `entailment::close_text`; the SHACL crate
  cannot call HOLOS itself, since HOLOS depends on it (#88).

## 0.33.0, 3 December 2026

- `semops check --severity-policy FILE [--stringency STAGE]` reads the Ontology Quality
  Suite's severity policy, ported from its `checks/severity_policy.py` rule for rule, so one
  file means the same in both: named stages with `extends`, a bare `{"ID": "level"}` object
  or a list of them as one stage, and `off` to drop a check's findings. `--severity` goes on
  top, and takes `off` too. Every re-mapping is printed on standard error; a moved finding
  keeps the check's own severity in `declared_severity` (the CSV column, which was always
  empty, and JSON); a policy that changes nothing warns. Refused with status 2, naming every
  problem: an unknown check (with the near misses, as `STR-0003` for `STR-003`), a level that
  is not one of the four, spelt as the registry spells it in a file, several stages and no
  `--stringency`, an unknown stage, `--stringency` without a policy, a check listed twice in
  a stage, and an `extends` cycle. Python's `check()` and `check_text()` take
  `severity_policy=` and `stringency=`, return `severity_changes`, and give each finding
  `declared_severity`; their `severity=` is as exact as a policy file. In the library,
  `run::Policy`, and `Run::set_severities` returns each `Change`. The manual no longer lists
  severity policies as not finished (#74).
- The embedded check registry's wording for REA-001, REA-004, REA-012, REA-020 and REA-022
  describes the OWL 2 RL closure, not the `owlrl` package that the Python suite used to
  compute it with. Eight fields: those checks' descriptions and remediations, and REA-022's
  title. `list_checks()`, `semops check --list` and JUnit carry the new text. Copied from the
  suite, which computes the closure with `Store.entail(profile="owl-rl")` since its 0.30.0
  (pwin/consolidated-ontology-quality-suite-python#9). The suite's
  `test_embedded_registry_parity` needs the next release to pass on that change (#71).
- OWL 2 RL reports one contradiction of equality once. `a owl:sameAs b . a owl:differentFrom b`
  gave three `eq-diff1` clashes, since equality replacement also derives `a differentFrom a`
  and `b differentFrom b`; and three members of an `owl:AllDifferent` that are all one
  individual gave one `eq-diff2` clash per pair. Each is now reported once per pair of
  equality classes, by the asserted pair of distinct terms where there is one (#67).
- `holosdb.prefixes()` and `prefixes_text()` return the prefixes in the order the document
  first declares them. The parsers keep them in a hash map, so the order changed from run to
  run; it is now recovered from the bytes the parser reads, for Turtle, TriG and N3 (outside
  strings, IRIs and comments) and RDF/XML, and other formats are sorted by name. Writing is
  unchanged: the Turtle and TriG writers sort prefixes by name (#64).
- `scripts/check_pins.py --repos DIR` finds a consumer's checkout by its git remote when it is
  not cloned under the repository's name, as `consolidated_ontology_suite_python` for
  `consolidated-ontology-quality-suite-python`. It skipped such a checkout as absent, so a
  local run checked nothing for most consumers. The remote is read from the git config, both
  `https://` and `git@` forms, and a worktree's too (#69).
- `Store.query()` and `Store.explain()` take `default_graph`, a list of `DEFAULT_GRAPH` and
  IRIs that together are the query's default graph, as the CLI's `--default-graph` does:
  `[DEFAULT_GRAPH, IRI("https://holos.dev/ns#entailed")]` reads what `entail()` concluded
  alongside what was asserted, without `ADD ... TO DEFAULT` mixing them for good (#64).
- `semops check` says on standard error which of the registry's checks did not run, and why,
  in every format: `43 of the registry's 61 checks ran`, then a count per reason (the five
  CNF checks without `--data`, the reasoner checks, the TARQL ones, and under `--engine`
  the checks with no formulation for it). A report listed only what was found, so it read
  as all 61 checks', and a guide said as much. Python's `check()` and `check_text()` return
  the same as `not_run`, and the library has `run::not_run`. The last part of #54 (#72).
- An object given as a `str` that reads as an absolute IRI (`http:`, `https:`, `urn:`) is
  still a plain literal, as it always was, and now gives a `UserWarning` naming `IRI(...)`,
  since a lookup with one matched nothing and said nothing. A comment in the code that said
  such a string was taken as an IRI was wrong, and is corrected (#64).
- `holosdb.parse_results(data, format="json")` reads another engine's SPARQL results (JSON,
  XML or TSV, or a media type) into the values `Store.query()` returns: `QuerySolution` rows
  whose terms keep their kind, or a `bool` for `ASK`. A remote endpoint's answer needed
  rdflib's `Result.parse` until now; the Ontology Quality Suite's Fuseki client is the case.
  CSV is refused, since it cannot tell an IRI from a literal. In `semops_system.holos` too (#73).
- `holos entail --fail-on-inconsistency` (and `semops entail`) exits 1 when OWL 2 RL finds
  an inconsistency, and 2 when the command cannot run, so a build can gate on it. It found
  them, printed them and exited 0, so a gate on `entail` passed an inconsistent ontology.
  Without the flag the exit status is still 0, and a note on standard error now says so. The
  flag is refused under RDFS, which has no rules that find an inconsistency, and RDFS's
  report now says the consistency was not checked rather than leaving it to be assumed (#61).
- `holos entail --format json`: the report as JSON, with the keys Python's `Store.entail()`
  returns (`profile`, `graph`, `added`, `rounds`, `inconsistencyCount`, `inconsistencies`)
  and `consistencyChecked`, `quadsBefore` and `quadsAfter`. `inconsistencyCount` is null
  under RDFS. `dump` refuses `--format json`, which is not an RDF format (#61).
- `semops check --severity ID=LEVEL` (repeatable) sets a check's severity over the
  registry's default, in every format and for `--fail-on`: `--severity VOC-001=Violation`
  fails a build on an undeclared term without failing it on every Warning. The level is
  read in any case. A check id the registry does not have, or a level other than
  Violation, Warning or Info, is an error (exit 2), so a misspelling cannot match nothing.
  In Python, `check(..., severity={"VOC-001": "Violation"})` and the same on
  `check_text()`; in WASM, `check(text, format, engine, base, { "VOC-001": "Violation" })`.
  In the library, `run::Severities` and `Run::set_severities` (#63).
- Python's `check_text(text, ..., data=...)` checks RDF text held in memory against the
  ontology `text` gives, as `check(..., data=[...])` does for files (`data_format` when
  it is not in `format`), so data in a store or a string needs no temporary file (#63).

## 0.32.0, 2 December 2026

- A graph API in Python, for code that walks a graph rather than querying it: terms as
  objects that keep their kind (`IRI`, `BlankNode`, `Literal` with `datatype`, `language`,
  `direction` and `to_python()`, `TripleTerm`), and `Store.triples()`, `subjects()`,
  `predicates()`, `objects()`, `value()` and `items()` (an RDF list), over every graph, the
  default one (`DEFAULT_GRAPH`) or a named one, under `principal` and `policy` as `query` is.
  An `IRI` compares and hashes equal to its plain string. `holosdb.prefixes(path)` reads the
  prefixes a document declares, and `Store.serialize()` and `dump(prefixes=...)` write them;
  `Store.add()` takes term objects, a blank node subject included, and `Store.load_text()`
  loads RDF from a `str` or `bytes` (`prefixes_text()` reads its prefixes). In `holosdb`
  and `semops_system.holos` (#50).
- `semops check --list` says how each check runs: `sparql`, `shacl`, `native` (under every
  engine), or `not run`, and ends with the reasons for the 13 it does not run. It listed all
  61 alike, which read as a promise to run checks that only the Python suite or the VS
  Code extension runs. `list_checks()` in Python and `listChecks()` in WASM carry the same
  as `sparql`, `shacl`, `native`, `runs` and `not_run` (`notRun`). The `--list` column sits
  before the title, so a script that splits the old lines by position needs updating (#47).
- JUnit marks a check that does not run under the chosen `--engine` as skipped, with the
  reason, instead of as passed (#47).
- `VOC-001`, "undeclared term referenced by an axiom", runs: native code under every engine,
  ported from the VS Code extension, which was the only place it ran. It flags an IRI that
  nothing declares, in a namespace the graph declares terms in, as the object of a
  subclass, domain, range, restriction, shape target or path. Unlike the extension it also
  reads restrictions and property shapes written as blank nodes (#47).
- OWL 2 RL entailment. `holos entail --entail-profile owl-rl` (and `semops entail`)
  materialises the OWL 2 RL/RDF rules of the OWL 2 Profiles recommendation on top of RDFS,
  into the entailment graph as before: transitive, symmetric, inverse and functional
  properties, property chains, keys, `owl:sameAs`, equivalent classes and properties,
  intersections, unions, enumerations, and `someValuesFrom`, `allValuesFrom`, `hasValue` and
  maximum-cardinality restrictions. The rules that conclude `false` are reported as
  inconsistencies, with the terms involved: an instance of two disjoint classes,
  `owl:sameAs` with `owl:differentFrom`, a property characteristic broken, a negative
  property assertion contradicted. Left out, as RDFS leaves out rdfs4: every term
  `owl:sameAs` itself, and the rules about literals, which RDF cannot write as subjects. In
  the library, `entailment::materialise_profile` with `Profile::OwlRl`; in Python,
  `Store.entail(profile="owl-rl")` in `holosdb` and `semops_system.holos`, which returns
  what was added and the inconsistencies (#48).
- An RDFS closure run twice no longer adds
  `rdfs:subPropertyOf rdfs:subPropertyOf rdfs:subPropertyOf` the second time, on data that
  did not already use `rdfs:subPropertyOf` (#48).
- `scripts/check_pins.py` checks the platform's packages, `semops-system`, `semops-wasm` and
  `semops-wasm-node`, at the workspace version, as well as each engine's. It checked the
  engines' packages only, so the editor and the VS Code extension disappeared from its report
  when they moved to `semops-wasm` 0.31.0: their lockfiles named nothing it looked for. A
  consumer whose lockfiles name no pinned package is now reported as unchecked and fails the
  check, rather than passing by saying nothing. In `versions.toml`, `[platform]` lists its
  packages, and `pypi` is a list, as the engines' is (#42).
- `semops check --data FILE...`: data checked against the ontology the other files give.
  Every check reads the two together, as before, and CNF-001 to CNF-005 now run too: a class
  or property the data uses that the ontology never declares, a domain or range broken
  (`rdfs:domain` and `rdfs:range`, a union as either, and gist's `domainIncludes` and
  `rangeIncludes`), and a declared class the data never uses. A port of the suite's data
  stage, matching its findings on three fixture pairs. In Python, `check(..., data=[...])`;
  `--list`, `list_checks()` and `listChecks()` mark the five `with --data` (`with_data`,
  `withData`), and JUnit skips them, with the reason, when there is no data (#49).
- With VOC-001 and the five CNF checks, `semops check` runs 48 of the registry's 61 checks,
  up from 42 in 0.31.1, five of them only with `--data`.

## 0.31.1, 26 November 2026

- A pre-bound `$this` inside an RDF 1.2 triple term, as in
  `?r rdf:reifies <<( $this ?p ?o )>>`, is the focus node. SHACL-SPARQL substituted the focus
  node everywhere but there, so the pattern matched other focus nodes' reified statements:
  a constraint reported the wrong nodes, and the right ones more than once. In `shacl` and in
  HOLOS, for `sh:select` and `sh:ask` validators alike (#35).
- HOLOS binds the variables inside an RDF 1.2 triple term in a `SERVICE` clause. They were
  left out of the query sent to the service, so in
  `SERVICE <…> { ?r rdf:reifies <<( ?s ?p ?o )>> }` only `?r` came back bound (#43).
- HOLOS refuses a rule whose `CONSTRUCT` template has a blank node inside a triple term, as
  it already refused one outside: the blank node is fresh every round, so the rule would
  never stop deriving (#43).

## 0.31.0, 25 November 2026

- Each engine is published from the workspace on its own, at the workspace version:
  `holosdb`, `shacl` and `tarka-rdf` on PyPI, and `holos-wasm`, `shacl-wasm` and their
  `-node` builds on npm, by `engines.yml`. The engines' old repositories stop releasing
  (#23).
- Each release carries the engines' commands on their own, beside `semops` (#23).
- `semops-system` no longer requires Polars. `pip install "semops-system[polars]"` adds it,
  for mapping data frames (#23).
- A SPARQL constraint's result carries `sh:value` when `?value` is a term the query computed
  (`BIND`, an aggregate, `STR()`) and neither graph holds, as SHACL 5.3.2 requires; it used to
  be left out while the message still showed it. `?path` counts only when it is an IRI. In
  `shacl` and in HOLOS (#24, reported as SHACL_Engine#3).
- One SHACL engine. HOLOS validates SHACL-SPARQL, node expressions and rules with `shacl`,
  the crate published on its own, and its adapted copy, `holos-shacl-engine`, is gone.
  `shacl` gains the incremental-revalidation API HOLOS needs: `Graph::apply` and the shapes'
  dependency index. W3C results are unchanged
  ([ADR 0011](docs/decisions/0011-one-shacl-engine.md), #27).
- Every `semops` subcommand takes an Azure Blob Storage URL wherever it takes an input
  file (`abfss://`, `az://`, `https://<account>.blob.core.windows.net/…`), with credentials
  from the environment, a managed identity included
  ([ADR 0012](docs/decisions/0012-blob-urls-as-inputs.md), #28).
- Checkpoints to Blob Storage. `semops upload` and `semops download` copy a file or a
  directory to and from a blob prefix, and `semops backup --to <URL>` checkpoints a store
  and uploads it. The AKS chart's backup job uploads each checkpoint when `backup.blob.url`
  is set, signing in with workload identity, and `deploy/azure/backup/` has a lifecycle
  rule for retention. An output flag given a blob URL is now refused instead of fetched
  ([ADR 0013](docs/decisions/0013-checkpoints-to-blob-storage.md), #29).
- OpenTelemetry from the server: a span and a duration for each request, by the HTTP
  semantic conventions, over OTLP/HTTP, when `OTEL_EXPORTER_OTLP_ENDPOINT` is set. No query
  text is sent. The AKS chart's `telemetry.otlpEndpoint` points the writer and replicas at
  a collector, and `deploy/azure/telemetry/collector.yaml` forwards to Application Insights
  ([ADR 0014](docs/decisions/0014-telemetry.md), #30).

## 0.30.0, 23 November 2026

- `semops diff OLD NEW` compares two versions of an ontology and suggests a semantic-version
  bump, as the Ontology Quality Suite's `version-diff` does (#14).
- `semops repair FILE` applies the quality checks' repairs to a file, as the suite and the
  VS Code extension do (#15).
- `pip install semops-system` installs the `semops` command, with every subcommand (#17).
- The repository is an `azd` template for the Container Apps option (#16), and a GitHub
  Action and an Azure Pipelines template run `semops check` as a CI gate (#19).
- The first published artifacts: the `semops` binaries and the image `ghcr.io/pwin/semops`
  (#13), `semops-system` on PyPI, and `semops-wasm` and `semops-wasm-node` on npm (#20).

## 0.29.0, 23 November 2026

The first release under the workspace's version. On PyPI, `semops-system` 0.29.0 is the
first native wheel, replacing the 0.29.0.dev1 bridge to the engines' separate wheels.

- One Cargo workspace for HOLOS, SHACL_Engine and tarka, with one version and one CI.
- `semops check`: the 61 ontology quality checks, run natively (#4), with JUnit and SARIF
  reports for CI (#12).
- `semops`, one binary: `serve`, `load`, `query`, `update`, `validate`, `map`, `check` and
  the store commands, with the old command names as aliases of it (#9).
- `semops-wasm` and `semops-wasm-node`: the store, the validator and the quality checks in
  one WebAssembly module (#10).
- `semops-system`, one native Python wheel carrying the three engines and the checks (#11).
- Placetime: the reference.data.gov.uk interval URIs, WGS84 points, and a gist 14.1.0
  vocabulary for them (#3, #7, #8).
- Azure: a Helm chart for AKS, Bicep for Container Apps with NFS storage, an API
  Management identity policy, and NFS-safe storage in the server (#5).
- A release workflow for the binaries and the multi-arch container image (#13), and the
  manual as a website, an EPUB and a PDF (#6).
