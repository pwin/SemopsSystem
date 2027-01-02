# Checking an ontology {#checking}

`semops check` runs the Ontology Quality Suite's 61 checks over an ontology, its data and
the TARQL queries that map data to it, and exits with a status a build can gate on. The checks are compiled into the command: it
needs no Python, no network and no files beside the ones you give it.

## Running it

```sh
semops check ontology.ttl data.ttl
```

Every file is read into one graph, so declarations in the ontology are checked against
their use in the data and the other way round. A class used as a type in the data and
declared nowhere is a finding (STR-001); so is a property whose domain names a class nobody
declares (STR-005).

Give the data with `--data` instead, and five more checks run, which need to tell the
ontology from the data:

```sh
semops check ontology.ttl --data data.ttl
```

Every check still reads the two together, as above. CNF-001 to CNF-005 also compare the
data with the ontology's declarations: a class or a property the data uses and the ontology
never declares, a subject or value whose type breaks a property's domain or range (including
gist's `domainIncludes` and `rangeIncludes`, and a domain written as a union), and a class
the ontology declares and the data never uses. They report what the suite's data stage
reports, and their findings carry the source `data`.

Give TARQL queries with `--queries`, as files or folders, and the five TARQL checks run too.
They read the queries' text rather than the graph:

```sh
semops check ontology.ttl --queries mappings/
```

A folder is read for its `*.sparql`, `*.rq`, `*.tarql` and `*.tq` files, and a query file
among the files is taken as one. The checks compare the queries' `BIND` statements across
files, and with what their CONSTRUCT templates use:

- **TQL-001** finds a variable minted by structurally different expressions in two files.
  The same template fed from a differently named column is not reported; a different
  template mints a different IRI for the same thing.
- **TQL-002** finds a constructed variable, named `?x_IRI`, that a CONSTRUCT template uses
  and nothing binds, so every triple using it is dropped.
- **TQL-003** finds any other unbound variable. It reports at Info, since TARQL binds each
  CSV column as a variable and only the CSV header can tell a column from a typo.
- **TQL-004** finds an `?x_IRI` bound to a string rather than an IRI.
- **TQL-005** finds an `?x_DT` bound to something other than a typed literal.

Each finding says where it is:

```{.output}
Violation TQL-004  https://semantechs.co.uk/ontology-quality/tarql/data/catalogue_to_rdf.rq/bind/25  ?holder_IRI is built as a string and never converted to an IRI. …
                   at facts/catalogue_to_rdf.rq:25
Warning   TQL-001  ?road_IRI  ?road_IRI is bound in 2 query files by 2 structurally different expressions: tarql:expandPrefixedName(CONCAT("exd:_Road_", ?)) [roads_to_rdf.rq]; tarql:expandPrefixedName(CONCAT("exd:_Road_", REPLACE(?, " ", "_"))) [lanes_to_rdf.rq]
```

What the CONSTRUCT templates build is checked against the ontology too, by CNF-001 to
CNF-005, as `--data` is. Each template is read as Turtle, with each variable an entity named
after it, so the checks find a class or a property the templates use and the ontology does not
declare, a type that breaks a property's domain, and a class no template builds. These
findings carry the source `sketch`, and their messages name the sketch graph:

```{.output}
Violation CNF-003  https://tarqlviz.org/road_IRI  https://tarqlviz.org/road_IRI uses property https://example.org/roads/hasSurface but its type doesn't match (or descend from) any of the property's declared domain classes -- rdfs:domain, or gist-style domainIncludes -- in the sketch graph.
Warning   CNF-002  https://example.org/roads/hasDirection  Property https://example.org/roads/hasDirection is used in the sketch graph but is never declared as a property in the ontology.
```

A variable is an entity in the query's own `:` namespace, or in `https://tarqlviz.org/` when
the query declares none, so `?road_IRI` above is `https://tarqlviz.org/road_IRI`. A variable
the template does not type has nothing to judge it by, and gives no domain or range finding.

All of this is what the suite's sketch stage reports. TQL-001 to TQL-003 are a port of its
`bind_analysis.py`. TQL-004 and TQL-005 are its own queries, run over the same BIND facts
graph: a node per `BIND`, with its target, expression, line and the kind of term it yields.
The sketch is its `tarql_visualiser`'s, read the same way. The queries are checked beside an
ontology, not instead of one, so `semops check` still needs an RDF file.

Each finding is one line: its severity, the check, the term it is about, and what is wrong.
The last line counts them:

```{.output}
Warning   STR-004  https://example.org/bookshop-trail/schema#Work  Class … has no formal definition …
Info      QUA-007  https://example.org/bookshop-trail/schema  Ontology … has no owl:versionIRI …
391 findings: 0 Violation, 389 Warning, 2 Info
```

## The checks

`semops check --list` prints all 61, with their severity, their category and how the
command runs each: as a SPARQL query (`sparql`), as a SHACL shape (`shacl`), as native code
that runs whatever `--engine` says (`native`), when the data or TARQL queries are given
(`with --data/--queries`), only when TARQL queries are given (`with --queries`), or `not run`,
with the reasons at the end. Every check in the registry runs, given what it reads:

```{.output}
STR-001  Violation  structural   sparql+shacl          Undefined class used as rdf:type
STR-005  Violation  structural   sparql                Property domain value has no declared type
…
CNF-003  Violation  conformance  with --data/--queries rdfs:domain violation
VOC-001  Warning    vocabulary   native                Undeclared term referenced by an axiom
TQL-004  Violation  tarql        with --queries        Constructed IRI variable never converted from a string
…
61 checks, from ontology-quality-suite 0.28.0 (d9300e6); 61 run (5 of them only with --data or --queries, 5 only with --queries), 0 do not.
```

| Category | Prefix | What it looks at |
|---|---|---|
| Structural | `STR` | Classes and properties used but not declared, untyped subjects and objects, domains and ranges that name nothing |
| Logical | `LOG` | Contradictions: a class disjoint with its own ancestor, a property with two inverses, a functional property the data breaks |
| Quality | `QUA` | Documentation: labels, definitions, version information |
| Style | `STY` | Naming: class and property name conventions, labels without a language tag |
| Data | `DAT` | Values: literals invalid for their datatype, IRIs nothing describes, duplicated values |
| Efficiency | `EFF` | The shape of the graph: deep class chains, blank node ratios, fan-out from one subject |
| Reasoning | `REA` | Contradictions among individuals: one in two disjoint classes, an asymmetric property both ways, an irreflexive property on itself, (REA-005, REA-006) whatever the OWL 2 RL closure finds contradictory, and (REA-020 to REA-022) an inconsistent ontology or unsatisfiable class, from HOLOS's own OWL 2 reasoning |
| Vocabulary | `VOC` | An axiom naming a term nobody declares: a superclass, domain, range, restriction, shape target or path, in a namespace the graph declares terms in |
| Conformance | `CNF` | With `--data`, the data, and with `--queries`, what the queries' CONSTRUCT templates build, against the ontology's declarations |
| TARQL | `TQL` | With `--queries`: TARQL queries' `BIND` statements, across files and against their CONSTRUCT templates |

The registry and the checks come from the Ontology Quality Suite, the Python tool, and
`semops check` reports what it reports: its findings were compared with the suite's, field
by field, on the suite's own test data and three of its examples. VOC-001 is the exception.
The suite never ran it: it was the VS Code extension's, from the extension's own code, and
the command now runs it natively, under every engine. Unlike the extension, it also reads
the restrictions and property shapes written as blank nodes.

REA-005 and REA-006 are native too. They come from the OWL 2 RL closure, which finds
contradictions no query over the asserted triples can see: a functional property that makes
two individuals declared `owl:differentFrom` the same (REA-005), an individual in a class and
its complement, disjoint properties both holding, a negative property assertion contradicted
(REA-006). The VS Code extension ran them, off its own ruleset; the suite does not.

REA-020 to REA-022 were written for an external OWL 2 DL reasoner, which `semops` does not
have. They now run from HOLOS's own reasoning, under every engine, and the registry's titles,
descriptions and remediation for them describe that reasoning as well as a DL reasoner's (#188):

- **REA-020** reports an inconsistent ontology. It is found by the lower OWL 2 bound, which
  derives only what follows (see [OWL 2 bounds](#bounds)), or by OWL 2 EL classification,
  which also reasons through existentials.
- **REA-021** reports each unsatisfiable class that EL classification finds. The list is sound
  for any ontology and complete for one in OWL 2 EL.
- **REA-022**, an Info finding, says what that reasoning left undecided: consistency the bounds
  could not prove, or unsatisfiability EL classification cannot rule out. A full DL reasoner,
  such as `robot reason --reasoner hermit`, can settle it. An ontology the bounds prove
  consistent, whose classes EL classification decides, has nothing undecided and gets no
  REA-022. Data property ranges and functional data properties count only where a class
  restricts a value of the property (`owl:someValuesFrom xsd:integer`, `owl:hasValue`): on
  their own, as almost every vocabulary has them, they cannot make a class unsatisfiable, and
  the data's values are checked against them by the bounds.

The suite runs these three only with an external DL reasoner, so they are left out of the
comparison with its findings.

`--inference rdfs` or `--inference owl-rl` adds the RDFS or OWL 2 RL closure to the graph
before the checks run. The checks then see what follows as well as what is said, so REA-001
counts an individual that a domain puts in a class disjoint with one it is asserted in. With
`--data`, the closure of the ontology and the data together goes with the data. The default,
`none`, checks the asserted triples, as the suite does.

`--check ID`, repeatable, runs only those checks. The others are not run at all, rather than
run and dropped, so a run made in stages, as the Ontology Quality Suite makes them, pays for
the closure and the OWL 2 reasoning once. They are listed on standard error as not asked for.
An id the registry does not have is an error.

A project's own checks take the place of the embedded ones with `--registry FILE` (a
`registry.json`), `--shapes DIR` (the `*.ttl` directly in it) and `--sparql-dir DIR` (every
`*.rq` under it, repeatable), any of the three alone, as the Ontology Quality Suite's options
of the same names. A query names its check by `sh:sourceConstraintComponent`, a shape by its
name or `oq:checkId`, as the embedded ones do. A check written both ways reports the same
`sh:resultPath` from each, so that under `--engine both` the two results merge into one. The
native checks (the closure, the OWL 2 reasoning, the profiles, the literal and vocabulary
checks) run only when the registry has their ids.

A run without `--data` or `--queries` leaves the checks that need them out. It says so on
its standard error, whatever the format, so a report is not read as all 61 checks':

```text
semops: 51 of the registry's 61 checks ran; `semops check --list` names the 10 that did not:
   5  compares a data graph, or what TARQL queries build, with the ontology, and runs when one is given with --data or --queries
   5  reads TARQL query files, and runs when they are given with --queries
```

In Python, `check()` and `check_text()` return the same as `not_run`, and take
`inference="rdfs"` or `"owl-rl"` and `checks=[...]` as `--inference` and `--check`. They take TARQL queries
too: `check(..., queries=[...])` takes files and folders, and `check_text(..., queries={...})`
takes query texts by file name, as `check()` in the wasm packages does.

## TARQL queries against the ontology {#prefix-alignment}

`semops prefix-alignment` compares a set of TARQL queries with the ontology files they map
into, as the Ontology Quality Suite's `tarql-prefix-alignment` does. It is a report of its
own, not one of the registry's checks:

```sh
semops prefix-alignment --queries mappings/ --ontology ontology/
```

```{.output}
4 prefix/namespace misalignment(s):
  [namespace_mismatch] facts/catalogue_to_rdf.rq: 'ex:' is <https://example.org/catalogue/> here, but the ontology set binds 'ex:' to: <https://example.org/roads/> (in ontology.ttl)
  [undeclared_namespace] facts/catalogue_to_rdf.rq: 'exd:' (<https://example.org/catalogue/data/>) does not appear, under any prefix, in the given ontology set
  [undeclared_namespace] facts/catalogue_to_rdf.rq: 'tarql:' (<http://tarql.github.io/tarql#>) does not appear, under any prefix, in the given ontology set
  [prefix_name_mismatch] alignment/holders_to_rdf.rq: <https://example.org/catalogue/> is abbreviated 'catalogue:' here, but the ontology set uses: 'cat:' (in ontology.ttl)
1 propert(y/ies) used in TARQL but not declared in the ontology set:
  [undeclared_property] https://example.org/catalogue/branch
```

Each `PREFIX` a query declares is compared with the prefixes the ontology files declare:

- **`namespace_mismatch`**: the query binds a prefix the ontology set uses to another
  namespace. No syntax error and no runtime error; the query just builds clean-looking data
  under the wrong vocabulary. This is the one most likely to be a bug: a namespace left
  behind when a module moved, or a typo.
- **`prefix_name_mismatch`**: the namespace is one the ontology set declares, under another
  prefix. Harmless to run, but easy to misread.
- **`undeclared_namespace`**: the ontology set does not mention the namespace under any
  prefix. Expected for an outside vocabulary, such as `tarql:` above; otherwise, check that
  the right ontology files were given.

`rdf`, `rdfs`, `owl`, `xsd` and `xml` are left out, and `--ignore-prefix NAME` (repeatable)
leaves out more. Then come the classes and properties the CONSTRUCT templates build that the
ontology set never declares, as CNF-001 and CNF-002 find them over the sketch. Imports are not
followed, so give every file to be considered: a folder is read for its `*.ttl`, `*.owl`,
`*.rdf`, `*.xml`, `*.n3` and `*.nt` files.

Last come the IRIs the queries' WHERE clauses name that the ontology set does not declare.
The suite's tool does not read WHERE clauses; this applies VOC-001's rule to them:

```{.output}
1 IRI(s) named in a WHERE clause but not declared in the ontology set:
  [undeclared_iri] alignment/holders_to_rdf.rq: <https://example.org/catalogue/Lender>
```

Each query is parsed as SPARQL, and its triple patterns, property paths, `VALUES` tables and
the constants in its expressions are read. A function's name, a literal's datatype and a
graph's name are not terms the query uses, and are left out. Declared means the subject of an
`rdf:type` in the ontology set. Only a namespace the ontology set declares other terms in
counts, so a term from an outside vocabulary, such as `tarql:` or `xsd:`, is left alone. A
query that does not parse is listed as not checked (`[unparsed]`), rather than passed.

The exit status is 0 whatever the report says, unless `--fail-on-mismatch` is given, when
anything reported makes it 1. `--format json` gives the report with the suite's field names, and
`undeclared_iris` and `unparsed_queries` for the WHERE clauses,
and `so.prefix_alignment(queries, ontology)` in Python returns the same as a dict, with the
text under `text`.

## Severity and the exit status

| Exit status | Means |
|---|---|
| 0 | Nothing at or above `--fail-on` was found |
| 1 | Something was |
| 2 | The run could not be made: a file would not load, or a check failed to execute |

`--fail-on` is `Violation` by default. `--fail-on Warning` fails on warnings too, which suits
a vocabulary you publish; `--fail-on never` always exits 0, for a report you read rather
than a gate.

`--severity` changes one check's severity, for this run, over the registry's default. A
modular ontology wants a term used from a dependency, whose pinned version does not declare
it, to stop a release. VOC-001 finds that, but as a Warning, so a gate on Violations lets it
through, and `--fail-on Warning` would fail on every other warning too:

```sh
semops check module.ttl --severity VOC-001=Violation
```

It applies to every format and to `--fail-on`. Repeat it for several checks. `off` drops a
check's findings: "we did not ask", where `Info` is "we looked, and here it is".

For more than a check or two, or a stringency per stage of a project, put them in a policy
file, in the Ontology Quality Suite's format, which `semops check` reads the same way:

```json
{ "stages": {
    "sketch":  { "STR-003": "Info", "QUA-004": "off" },
    "draft":   { "extends": "sketch", "STR-003": "Warning" },
    "release": { "extends": "draft", "STR-003": "Violation", "VOC-001": "Violation" } } }
```

```sh
semops check module.ttl --severity-policy severities.json --stringency release
```

`extends` pulls another stage in and applies the rest on top, the nearest winning. A file
with no `stages` is one stage and needs no `--stringency`: `{ "VOC-001": "Violation" }`. A
list of single-key objects works too. `--severity` goes on top of the policy.

Nothing is relabelled quietly. Every re-mapping is printed on standard error, a finding that
was moved keeps the check's own severity in the CSV's `declared_severity` column (and in
JSON), and a policy that changes nothing says so:

```text
Severity policy 'release' from severities.json: 2 check(s) re-mapped
  QUA-004 Warning -> off (1 finding(s) dropped)
  STR-003 Warning -> Violation (2 finding(s))
```

What stops the run with status 2, so it is never a setting that silently matches nothing: a
check id `--list` does not name (`STR-0003 is not a check in this registry -- did you mean
STR-003?`), a level other than `Violation`, `Warning`, `Info` or `off` (spelt exactly, in a
file), several stages and no `--stringency`, a stage the file does not have, `--stringency`
with no policy, a check listed twice in one stage, and stages that extend each other in a
cycle.

A check that fails to execute finds nothing, and nothing looks like a clean graph. So a
check that did not run fails the command with status 2, whatever `--fail-on` says, and the
command names the check on its standard error.

## Formats

| `--format` | For |
|---|---|
| `text` (default) | Reading at a terminal |
| `json` | Another program: an array of findings with every field |
| `csv` | A spreadsheet: the same columns as the suite's `full_results.csv` |
| `junit` | A test results view, such as Azure DevOps's Tests tab: one test per check |
| `sarif` | Code scanning, such as GitHub's: each finding as a SARIF 2.1.0 result |

`--out <FILE>` writes the report to a file instead of standard output. The exit status is
the same whatever the format.

In JUnit each of the 61 checks is a test. A check fails when it has findings at or above
`--fail-on`, and its findings are the failure's text. Findings below the gate go in the
test's output, and a check whose query failed is an error. A check that does not run under
the chosen `--engine` is skipped, with the reason, rather than shown as passed: the five
conformance checks when there is neither `--data` nor `--queries`, the five TARQL checks when
there are no `--queries`, and with `--engine shacl` the checks that have only a query.

SARIF has no way to point at an RDF node, only at a place in a file. Each result points at
the line where its focus node first appears in the input, by its full IRI or else by its
local name after a prefix, and names the node itself as the result's logical location. A
finding about a blank node points at the first file, with no line. A TARQL finding points at
its query file, and for TQL-004 and TQL-005 at the line of the `BIND`; JSON gives these as
`source_file` and `line`, and the CSV fills its columns of those names. Over a closure, give
the catalogue too, `--catalog catalog-v001.xml`, and a finding whose origin is a module
version points at that module's own file instead ([below](#origins)).

## Where a finding comes from {#origins}

Checked over several files, or over a dataset with named graphs, such as the closure
`semops closure check` writes ([below](#closure)), each finding says where what it rests on
came from. The checks still run over everything together; the origins come after:

```sh
semops check modules.trig
```

```{.output}
Warning   QUA-010  https://example.org/m#Employee  Term must have at least one skos:definition.
                   from https://example.org/hr/1.0 (where its focus node is described)
Info      STY-003  https://example.org/m#Employee  A label on https://example.org/m#Employee has no language tag.
                   from https://example.org/hr/1.0
```

An origin is a named graph, by its IRI, or, for a triple in a file's default graph, the file,
as given on the command line. In a closure each module version is a named graph, so the
origin is the module version. `--format json` gives each finding `origins`, a list, and
`basis`, what they were taken from:

- `premises`: for REA-005 and REA-006, which come from OWL 2 RL contradictions, the triples
  the contradiction rests on (below);
- `axiom`: for REA-010 to REA-012, the triples of the axiom outside the profile, so a union
  in one module's domain names that module, not every module that mentions the property;
- `triple`: the finding's own triple, its focus node, path and value, as for the label with
  no language tag;
- `focus`: otherwise, the triples that describe the focus node, as for the missing
  definition, which no triple holds.

When everything checked comes from one place, a single file, findings have no origins: each
would name it. The CSV keeps the suite's columns, without origins. `so.check` and
`so.check_text` in Python, and `check()` in the wasm packages, give the same keys; text has no
file, so only its named graphs are origins.

A contradiction the OWL 2 RL rules find lists its *premises*, the triples that matched the
rule, each asserted (and in which graphs), entailed by the rules, or implied by the schema
(a disjointness read from `owl:AllDisjointClasses`, say). With the disjointness in one module
and the data in another:

```sh
semops entail --data modules.trig --entail-profile owl-rl
```

```{.output}
    cax-dw: <https://example.org/m#x> is an instance of <https://example.org/m#A> and of <https://example.org/m#B>, which are disjoint
      entailed: <https://example.org/m#x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://example.org/m#A>
      asserted in https://example.org/hr/1.2.0: <https://example.org/m#x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://example.org/m#B>
      asserted in https://example.org/core/2.0.0: <https://example.org/m#A> <http://www.w3.org/2002/07/owl#disjointWith> <https://example.org/m#B>
```

An entailed premise says only that: which rule concluded it, from what, is not followed back
yet. `entail --format json` gives each inconsistency `terms` and `premises` (`triple`,
`status`, `graphs`, where the default graph is `default`), and so does `Store.entail()` in
Python and in the wasm packages, with the terms as term objects.

In SARIF, a finding's origins and basis are among its properties. With `--catalog`, the
catalogue `semops closure catalog` writes, a finding whose origin is a module version points
at that module's file, on the line where its focus node is written there, which is the file
code scanning should annotate:

```sh
semops check build/hr-2026.1/closure.trig --catalog catalog-v001.xml --format sarif
```

Without the catalogue, or when the focus node is not written in the module's file, the result
points at the input, as above.

## Engines

Each check has two formulations, a SHACL shape and a portable SPARQL query, and `--engine`
picks which run:

| `--engine` | Runs |
|---|---|
| `both` (default) | Both, merged; a finding both report is one finding listing both |
| `sparql` | The queries only, on HOLOS. The same findings as `both`, faster |
| `shacl` | The shapes only, on the SHACL engine. Fewer findings: some checks have only a query |

## In a build

A GitHub Actions step that fails the build on a violation, with the command from the
Python wheel:

```yaml
- uses: actions/setup-python@v7
  with:
    python-version: "3.13"
- run: pip install semops-system
- name: Check the ontology
  run: semops check ontology/*.ttl
```

The repository's own action does the same, and also uploads the findings to GitHub's code
scanning, so they appear on the pull request:

```yaml
permissions:
  contents: read
  security-events: write
steps:
- uses: actions/checkout@v7
- uses: pwin/SemopsSystem/actions/check@main
  with:
    files: ontology/*.ttl
```

Its inputs are `files`, `fail-on`, `engine`, `sarif` (the report's path), `upload` (`false`
to keep the report out of code scanning), `version` (a pip version specifier) and
`python-version`. Pin it to a release tag or a commit rather than `main`.

To see the findings in GitHub's code scanning as well, write SARIF and upload it, even when
the check fails:

```yaml
- name: Check the ontology
  run: semops check ontology/*.ttl --format sarif --out semops.sarif
- uses: github/codeql-action/upload-sarif@v4
  if: always()
  with:
    sarif_file: semops.sarif
```

In Azure Pipelines, JUnit puts each check in the run's Tests tab. The template
`deploy/azure/pipelines/semops-check.yml` installs the command, runs the checks and
publishes them; include it from a repository resource, or copy it. By hand:

```yaml
- script: semops check ontology/*.ttl --format junit --out semops-junit.xml
  displayName: Check the ontology
- task: PublishTestResults@2
  condition: always()
  inputs:
    testResultsFormat: JUnit
    testResultsFiles: semops-junit.xml
```

The container image carries the command too, for a pipeline that does not install Rust:

```sh
docker run --rm --entrypoint semops -v "$PWD:/work" -w /work semops:0.39.2 \
  check ontology/*.ttl --format csv --out findings.csv
```

## OWL 2 profiles {#profile}

```sh
semops profile --data ontology.ttl --data data.ttl --require DL
```

`semops profile` reads its files as one graph, as OWL 2 axioms, and says which of the four
OWL 2 profiles it is in: DL, the decidable fragment every DL reasoner takes; EL, whose
reasoners classify ontologies of hundreds of thousands of classes; QL, which rewrites
queries into SQL; and RL, which rule engines such as `semops entail --entail-profile owl-rl`
compute completely. For each profile it is not in, every violation is listed with the rule it
breaks and the axiom it is in. For a property whose domain is a union of two classes:

```text
OWL 2 DL: in profile
OWL 2 EL: not in profile: 1 violation
  class-expression: ObjectUnionOf is not allowed in OWL 2 EL: ObjectUnionOf(<https://example.org/shop#Bookshop> <https://example.org/shop#Publisher>) [ObjectPropertyDomain(<https://example.org/shop#locatedIn> ObjectUnionOf(<https://example.org/shop#Bookshop> <https://example.org/shop#Publisher>))]
OWL 2 QL: not in profile: 1 violation
  superclass: ObjectUnionOf(<https://example.org/shop#Bookshop> <https://example.org/shop#Publisher>) is not a superclass expression in OWL 2 QL [ObjectPropertyDomain(<https://example.org/shop#locatedIn> ObjectUnionOf(<https://example.org/shop#Bookshop> <https://example.org/shop#Publisher>))]
OWL 2 RL: not in profile: 1 violation
  superclass: ObjectUnionOf(<https://example.org/shop#Bookshop> <https://example.org/shop#Publisher>) is not a superclass expression in OWL 2 RL [ObjectPropertyDomain(<https://example.org/shop#locatedIn> ObjectUnionOf(<https://example.org/shop#Bookshop> <https://example.org/shop#Publisher>))]
expressivity: ALU
```

That is what ROBOT's `validate-profile` reports, without Java. EL, QL and RL are
restrictions of DL, so an ontology outside DL is outside all four, and their lists hold only
their own rules' violations. `--require` (repeatable) makes the exit status 1 when the graph
is not in a profile, for a build to gate on; `--format json` gives the report as JSON.
`owl:imports` is not followed: give every file of the imports closure.

Where the RDF is not as the OWL 2 mapping writes it but every OWL tool reads it the same way
(a restriction without `rdf:type owl:Restriction`, a class typed only `rdfs:Class`, a second
ontology header in a merged closure), it is read and listed as a note, which changes no
verdict. In three places the report is stricter than ROBOT, as the OWL 2 specification is:
a datatype outside the OWL 2 datatype map, such as `xsd:date`, takes an ontology outside DL
even when it is declared, as it does for a DL reasoner such as HermiT; so does
`owl:topDataProperty` outside a subproperty axiom, and an anonymous individual in
`owl:sameAs` or in a cycle of property assertions. The same report runs as checks REA-010 to
REA-012 in `semops check`, one finding for each violation, and as `owl_profile()` in Python
and `owlProfile()` in `semops-wasm`.

## OWL 2 EL classification {#classify}

```sh
semops classify --data ontology.ttl --fail-on-unsatisfiable
```

`semops classify` classifies an ontology as OWL 2 EL: the class hierarchy a reasoner infers,
the equivalent and unsatisfiable classes, whether the ontology is consistent, and the types of
its named individuals. It works as ELK does, by consequence-based saturation: each class's
subsumers and links, closed under the EL completion rules. On the Gene Ontology (1.4 million
triples) its taxonomy is ELK's, subsumption for subsumption, and it is computed in under a
second once the file is read.

```text
OWL 2 EL classification: consistent, 4 classes, complete
direct superclasses:
  <https://example.org/Mother> ⊑ <https://example.org/Parent>, <https://example.org/Woman>
  <https://example.org/Parent> ⊑ <https://example.org/Person>
  <https://example.org/Woman> ⊑ <https://example.org/Person>
types:
  <https://example.org/ann>: <https://example.org/Mother>
```

What it reports always follows from the axioms. It is everything that follows when the
ontology is in OWL 2 EL (`semops profile --require EL` says whether it is). For an ontology
outside EL, the axioms or the parts of them outside EL are left out, and the report says
"possibly incomplete" and why. It reads the EL part of an axiom ELK leaves out whole, so on
gist, which is outside EL, it finds all 113 subsumptions HermiT finds, where ELK finds 75;
but outside EL that is not promised. For classification an ontology outside EL needs, use a
DL reasoner (`robot reason --reasoner hermit`).

`--format tsv` writes one direct subsumption per line, `--format ttl` the inferred hierarchy
as RDF (`rdfs:subClassOf`, `owl:equivalentClass`, `rdf:type`) to load into a store, and
`--format json` the whole result. `--fail-on-unsatisfiable` makes the exit status 1 when the
ontology is inconsistent or a class is unsatisfiable. In Python it is `owl_classify()`, and
in `semops-wasm` `owlClassify()`.

## OWL 2 bounds {#bounds}

```sh
semops bounds --data ontology.ttl --data instances.ttl --fail-on-inconsistency
semops bounds --data ontology.ttl --query-file shops.rq
```

`semops bounds` says what an ontology of any OWL 2 DL expressivity entails about its
individuals, as far as two Datalog programs can say it. This is how PAGOdA answers queries
(Zhou, Cuenca Grau, Nenov, Kaminski and Horrocks, JAIR 54, 2015):

- **The lower bound** runs the axioms that are Horn rules. Everything it derives follows from
  the ontology. If it derives a contradiction, the ontology is inconsistent.
- **The upper bound** runs every axiom, strengthened into rules: a disjunction asserts all its
  disjuncts, an existential is met by a fresh individual, and an at-most restriction merges
  everything it counts. If the ontology is consistent, nothing outside the upper bound
  follows. If the upper bound builds a model with no contradiction, the ontology is
  consistent. An assertion that would contradict what the lower bound has is taken out of the
  upper bound, because it cannot hold.

What the two bounds agree on is decided. What only the upper bound has is undecided, and
only an OWL 2 DL reasoner can settle it. In this example, `:x` is located somewhere, the
domain of `:locatedIn` is `Bookshop ⊔ Publisher`, and `:y` is a bookshop:

```text
OWL 2 bounds: consistent: the upper bound built a model
  lower bound, what follows:    1 class and 2 property assertions (3 facts from 1 rule)
  upper bound, what may follow: 3 class and 2 property assertions (6 facts from 2 rules)
  undecided: 2 class and 0 property assertions
undecided assertions:
  <https://example.org/x> a <https://example.org/Bookshop>
  <https://example.org/x> a <https://example.org/Publisher>
certain answers: 1
  ?shop
  <https://example.org/y>
undecided answers: 1
  ?shop
  <https://example.org/x>
```

`:x` is a bookshop or a publisher, so neither is entailed, and HermiT says the same. `:y` is
not a possible publisher, because `Bookshop` is disjoint from `Publisher`.

On an ontology in OWL 2 RL, or close to it, usually nothing is undecided. We compared the
bounds with HermiT's realisation on 245 files from the courses and the modularisation
workbook:

- On all 234 files HermiT finds consistent, the lower bound held nothing HermiT lacks and
  the upper bound lacked nothing HermiT has.
- On 232 of the 234, the lower bound was exactly HermiT's answer.
- The bounds proved 220 of the 234 consistent.
- They found all 9 inconsistent files inconsistent.

The bookshop trail's OWL 2 DL file, 7,700 facts about 940 individuals, is decided in full,
with nothing undecided.

`--query` or `--query-file` answers a SPARQL `SELECT` or `ASK` over both bounds, giving
certain answers and undecided ones. The query has to be monotone, so that an answer over a
smaller model is still an answer over a larger one. `OPTIONAL`, `MINUS`, `EXISTS`, grouping
and aggregates, `LIMIT` and `OFFSET`, `GRAPH` and `SERVICE` are refused. The models hold the
class, object property and data property assertions, and the annotation assertions, so a
query can ask for labels. The answers hold only if the ontology is consistent; an
inconsistent ontology entails every answer, so its query is not answered.

Some value-space reasoning is not modelled: facets, enumerations, unions and complements of
data ranges, and datatype definitions. The lower bound leaves those axioms out, the upper
bound strengthens them, and the report notes them. Two constructs are not modelled at all: a
key on a class expression other than a class, and `owl:topObjectProperty` and
`owl:bottomObjectProperty`. When an ontology uses either, the report says the upper bound may
lack assertions, and consistency is left undecided.

The output formats:

- `--format json` gives both bounds in full.
- `--format ttl` gives what certainly follows, as RDF to load into a store.

`--fail-on-inconsistency` makes the exit status 1 when the ontology is inconsistent, and 2
when the command cannot run. In Python it is `owl_bounds()`, whose query answers are
`QuerySolution`s, as `Store.query()` returns them. In `semops-wasm` it is `owlBounds()`.

## Comparing versions {#diff}

`semops diff` compares two versions of an ontology and says what kind of release the change
is, in semantic-versioning terms:

```sh
semops diff v1.ttl v2.ttl
```

```{.output}
Ontology version diff: v1.ttl -> v2.ttl

Added classes [minor]:
  - https://example.org/shop#CoffeeShop
  - https://example.org/shop#Market

Widened property domains [minor]:
  - https://example.org/shop#sells: {https://example.org/shop#Bookshop} -> {https://example.org/shop#Shop}

Removed (relaxed) disjointness axioms [minor]:
  - https://example.org/shop#Person disjointWith https://example.org/shop#Shop
…
Suggested version bump: MINOR
```

| Bump | When |
|---|---|
| Major | A class or property is removed, a subclass edge is removed, a disjointness axiom is added, a domain or range narrows or changes, an equivalence is removed, or a property becomes functional, inverse functional, asymmetric or irreflexive |
| Minor | Something is added or widened, a disjointness axiom or a characteristic is removed, or another characteristic is added |
| Patch | Only `rdfs:label` and `rdfs:comment` text changed |
| None | Nothing compared changed |

A domain or range is compared by every class that satisfies it, subclasses included, so
moving `sells` from `Bookshop` to its superclass `Shop` widens it. Only named terms are
compared, as in the Ontology Quality Suite, whose rules these are: a change inside an
anonymous class expression, such as a restriction, is not seen. Imports are not followed.

`--format json` writes the same as the suite's `diff.json`. `--fail-on major` (or `minor`,
or `patch`) exits 1 when the bump reaches that level, which makes a build stop a breaking
change to a published ontology. The default is `never`.

The release's own claims are checked against the change too. The ontology header's
`owl:versionIRI`, `owl:versionInfo` and `owl:backwardCompatibleWith` are compared with what
the diff found, and the report flags three things:

- an `owl:backwardCompatibleWith` when the change is major;
- an `owl:versionInfo` that names a different version from the one in `owl:versionIRI`, as
  `1.4.0` against `https://example.org/onto/1.3.0`;
- a version number that moved by less than the change calls for, or went backwards, as
  `1.2.0` to `1.2.1` for a change that adds a class.

A version number is read from the IRI, or else from `owl:versionInfo`, as the last run of two
or three dot-separated numbers: `.../1.3.0/`, `v1.3` and `Version 1.3 (draft)` all say
1.3.0. A failed claim adds a section, `Version claims the change does not bear out`, before
the suggested bump, and `version_claims` in the JSON. With `--fail-on` given, a failed claim
also exits 1, whatever the bump.

## Canonical form and hashes {#canonicalize}

```sh
semops canonicalize --data closure.ttl --hash sha256
```

A lock that records a hash of an ontology closure has to get the same hash every time the
closure is rebuilt. A hash of a Turtle file does not: an OWL restriction is a blank node,
and a blank node's label changes from one parse to the next. `semops canonicalize` writes
the files as one dataset in the W3C's canonical form, RDFC-1.0 (RDF Dataset
Canonicalization). The blank nodes are relabelled by the algorithm, `_:c14n0`, `_:c14n1`
and so on, each statement goes on its own line, and the lines are sorted. The same dataset
gives the same text however it was written, so the text's hash identifies it.

- Without `--hash`, the command writes the canonical N-Quads.
- With `--hash sha256` (or `sha384`), it writes the hash in hexadecimal.
- Each file's blank nodes are its own, as RDF scopes them.
- It is tested against the W3C `rdf-canon` suite: every evaluation test byte for byte, every
  blank-node map, and its poison dataset.

Two limits:

- **A triple term is refused.** RDFC-1.0 is defined for RDF 1.1, and how an RDF 1.2 triple
  term is canonicalised is not yet specified.
- **There is a time limit.** A dataset built to make the algorithm take exponential time,
  a "poison" dataset, is given up on after `--time-limit` seconds (60 by default).

In Python, `Store.serialize(format="nquads", canonical=True)` and `Store.canonical_hash()`
do the same for a store.

## Modular ontologies {#closure}

A modular ontology is released as module versions. Each version is a file whose
`owl:versionIRI` names it, and each imports the versions it builds on. An application uses
one *closure*: the versions its entry module reaches by `owl:imports`. `semops closure`
resolves a closure through a catalogue, checks it against a governance policy, writes it
out, and locks it:

```sh
semops closure catalog --root .
semops closure check --catalog catalog-v001.xml --policy import-policy.toml \
  --entry https://example.org/ontologies/hr/2026.1 \
  --out build/hr-2026.1 --lock locks/hr-2026.1.lock.json
semops closure verify --lock locks/hr-2026.1.lock.json --catalog catalog-v001.xml
```

```{.output}
PASS: https://example.org/ontologies/hr/2026.1 has an acyclic closure of 5 ontologies, one version per series, import depth 3
closure: 74 triples -> build/hr-2026.1/closure.ttl
lock: locks/hr-2026.1.lock.json
```

`catalog` writes an OASIS XML catalogue, `catalog-v001.xml`, the form Protégé, ROBOT and the
OWL API read. It maps each release file's `owl:versionIRI` to the file, for every Turtle
file in the release folders (`--folder`, repeatable; by default `core`, `domains`,
`bridges`, `applications`, `alignments`, `vendor` and `modules`). An entry already in the
catalogue that no release file declares was written by hand, and is kept.

`check` resolves the entry's imports through the catalogue and applies the policy's rules:

| Rule | Fails when |
|---|---|
| `UNRESOLVED` | an import has no catalogue entry (exit 2) |
| `VERSION` | the file an import resolves to declares another `owl:versionIRI` |
| `UNPINNED` | an import names a series IRI, not a version IRI |
| `CYCLE` | the imports form a cycle |
| `LAYER` | a module imports from its own layer or a higher one |
| `CONFLICT` | two versions of one series are in the closure |
| `OWNERSHIP` | a module declares a term in another series' namespace |
| `DIRECT` | a module uses a term without importing its owner directly |
| `UNDECLARED` | a module uses a term that the owner's version in the closure does not declare |
| `FANOUT`, `DEPTH` | warnings: more direct imports, or a longer import path, than the policy allows |

`--format json` gives the report as JSON. Each finding names the module version it is
about, the one to change. A closure that passes is written to `--out` twice:
`closure.trig`, one named graph per module version, as published; and `closure.ttl`, one
merged graph whose single header names the closure (`--closure-iri`, `--closure-version`,
`--closure-label`) and lists the versions it was built from. Reason about it and check it
with the commands that do that already: `semops entail`, `bounds`, `profile` and `check`.

The policy is TOML, or the JSON of the modularisation workbook's `ontology_closure.py`, which
this command ports. The two have the same keys:

```toml
policyVersion = 2

[layers]
external = 0
core = 1
domain = 2

[series."https://example.org/ontologies/core"]
layer = "core"
namespace = "https://example.org/ontologies/core#"

[rules]
allowSameLayer = false     # an import within a layer is a LAYER failure
versionConflicts = "error" # or "warning"

[thresholds]
maxDirectImports = 5
maxDepth = 5
```

A series with `extractOf` is a module cut out of another series, by ROBOT's `extract`: it
may declare its source's terms, owns none of them, and must not share a closure with it.

The lock records the load order, each member's file and SHA-256, and the closure. Its
`lockfileVersion` is 3: the closure also has its RDFC-1.0 canonical hash
([above](#canonicalize)). A closure with OWL restrictions has blank nodes, whose labels
change from build to build, and with them the file's bytes; the canonical hash stays the
same. `verify` checks that each member still resolves to the same file, with the same bytes,
version IRI and imports, and that a built closure has the same canonical hash. A version 2
lock, as the workbook's tool writes it, is verified by its members' file hashes, with a note.

On the workbook's collection, the reports are the tool's, rule for rule and message for
message, and the closures are the same graphs.

In Python, `so.closure.catalog(root)`, `so.closure.check(entry, catalog, policy, out=...,
lock=...)` and `so.closure.verify(lock, catalog)` do the same, each returning a dict: the
report with the tool's keys (`loadOrder`, `dependencies`, `files` and the rest), the
materialised closure, the verification. The policy may be a dict, as the workbook's notebook
holds it. A closure report has no SARIF form yet.

## Repairing {#repair}

Twelve of the 61 checks have a repair: a SPARQL Update that fixes the finding, with the
project's choices filled in. `semops repair` runs the checks, then the repairs, and writes
the repaired document to standard output. The list of repairs goes to standard error:

```sh
semops repair shop.ttl --check QUA-001 --check QUA-002 > shop-repaired.ttl
```

```{.output}
QUA-001  https://example.org/shop#Bookshop  Add a label derived from the local name  +1 -0
QUA-001  https://example.org/shop#openingHours  Add a label derived from the local name  +1 -0
QUA-002  https://example.org/shop  Add owl:versionInfo from project standards  +1 -0
3 repairs: 3 insert, 0 replace
```

A repair that only adds triples is appended to a Turtle file as a new block, and the rest of
the file is kept as you wrote it:

```turtle
ex:Bookshop
  rdfs:label "Bookshop"@en .

ex:openingHours
  rdfs:label "opening Hours"@en .

<https://example.org/shop>
  owl:versionInfo "0.1.0" .
```

A repair that removes a triple, such as tagging an untagged label (STY-003) or dropping a
redundant `owl:equivalentClass` (LOG-003), means the whole document is written out again,
and its comments and layout are lost. `semops repair` says so when it happens.

| Option | What it does |
|---|---|
| `--check <ID>` | Only this check's findings. Repeat it for more |
| `--write`, `--out <FILE>` | Write the repaired document back to the file, or to another |
| `--language <TAG>` | The language tag of labels a repair adds (default `en`) |
| `--version-info <TEXT>` | The `owl:versionInfo` a repair adds (default `0.1.0`) |
| `--ontology-base <IRI>` | The base IRI of an `owl:Ontology` a repair declares |
| `--redundant-equivalence-policy` | `keep-equivalent-class` or `keep-sub-class-of`: which axiom stays when both are asserted |

The repairs are the Ontology Quality Suite's, which the VS Code extension offers one at a
time as quick fixes. Four more repairs in the suite are for checks only the extension makes,
and do not apply here. Check the result before you commit it: a label made from a local name
is a start, not a definition.

