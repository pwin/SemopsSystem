# holosdb

An RDF 1.2 triplestore with SPARQL 1.2, where **access policy is enforced at the index
scan** rather than by rewriting queries.

```sh
pip install holosdb
```

```python
from holosdb import Store, Principal, Policy

store = Store()                    # in memory
store = Store("./var/db")          # persistent
store.load("data.trig")
store.load("dump.nq.gz")           # gzip: streamed, multi-member safe

for row in store.query("SELECT ?s ?name WHERE { ?s <http://example.com/name> ?name }"):
    print(row["s"], row["name"])
```

`row["name"]` is the nearest Python value: an `int`, `float` or `bool` for the numeric and
boolean XSD types, and a `str` for anything else. `row.node("name")` is the term itself, an
`IRI`, `BlankNode`, `Literal` or `TripleTerm` as the graph methods return them, with the
literal's lexical form (`"1.0E0"`, not `1.0`), datatype and language kept. `row.term("name")`
is its N-Triples form.

## Asking a question *as somebody*

This is the part no other binding in this ecosystem has. A query can carry a principal and
a policy, and the answer comes back filtered to what that principal may see:

```python
policy = (Policy()
          .deny_predicate("http://example.com/salary", except_role="hr")
          .label_graph("http://example.com/reviews", 3))

anyone = Principal.anonymous()
hr     = Principal("urn:user:alice", roles=["hr"], clearance=3)

store.query(q, principal=anyone, policy=policy)   # no salaries, no reviews
store.query(q, principal=hr,     policy=policy)   # both
```

Because the filtering happens at the scan and not above it:

> the answer to *Q* equals the answer *Q* would have over the sub-dataset the principal
> may see.

That holds for **every** query shape without anyone enumerating them. A `COUNT` cannot leak
the existence of hidden rows, and a `FILTER NOT EXISTS` cannot probe for them.

Use `Policy().fail_closed()` when a partial answer would be misread as a complete one — a
compliance report, a reconciliation total — and an error is better than a quiet omission.

## What else is here

```python
store.update("INSERT DATA { ... }")     # SPARQL Update: all or nothing, policy applies
store.validate("shapes.ttl")            # SHACL: conforms, violations, and each result
store.entail(profile="owl-rl")          # RDFS (the default) or OWL 2 RL, into its own graph,
                                        # with the inconsistencies the OWL RL rules find
store.named_graphs()
store.predicate_counts()                # [(iri, quads), ...]: the store owner's view
store.dictionary_size                   # smaller than you expect: see below
holosdb.geosparql_functions()             # 45 of them
holosdb.has_rocksdb()                     # what this wheel actually contains
```

## Walking the graph

`query` answers SPARQL. For code that walks a graph pattern by pattern, as code written
for an in-memory graph library does, the store reads triple by triple and hands back terms
that keep their kind: `IRI`, `BlankNode`, `Literal` (with `datatype`, `language` and
`to_python()`) and `TripleTerm`.

```python
from holosdb import IRI, Literal, DEFAULT_GRAPH

EX = "http://example.com/"
RDF_TYPE = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type"
store.triples(IRI(EX + "alice"), None, None)   # [(IRI, IRI, Term), ...]; None matches anything
store.objects(EX + "alice", EX + "name")       # [Literal('Alice'), Literal('Alicia', language='es')]
store.subjects(RDF_TYPE, IRI(EX + "Person"))   # distinct, in the order first met
store.value(EX + "alice", EX + "age")          # Literal('30', datatype=xsd:integer), or None
store.items(head)                              # the members of an RDF list
store.triples(predicate=EX + "name", graph=DEFAULT_GRAPH)  # or graph=EX + "g"; None is every graph
store.subjects(RDF_TYPE, IRI(EX + "Person"), graph=[DEFAULT_GRAPH, IRI("https://holos.dev/ns#entailed")])
```

An `IRI` compares and hashes equal to its plain string, so either works as a set member or a
dict key; a `Literal` is equal only to the same literal. A subject or predicate given as a
`str` is an IRI; an object given as a `str` is a plain literal, as `add` takes it, so pass an
`IRI` (or `"<...>"`) to match an IRI there. An object `str` that reads as an absolute IRI
(`http:`, `https:` or `urn:`) still is a literal, and gives a `UserWarning` saying so;
`Literal(...)` keeps it a literal without one. `principal` and `policy` apply as they do to
`query`.

`store.load_text(turtle, format="turtle", base=...)` loads RDF held in a `str` or `bytes`, as
`load` loads a file. `holosdb.prefixes("ontology.ttl")` (or `prefixes_text(turtle)`) gives the
prefixes a document declares, which a store does not keep, in the order it first declares
them, and `store.serialize(prefixes={"ex": EX})` (or `dump(..., prefixes=...)`) writes them
back, sorted by name, as the Turtle and TriG writers always write them. With `pretty=True`
Turtle and TriG are laid out for people to read: a blank node used once is written in place
as `[ ... ]`, and a list as `( ... )`. The graph read back is the same.

`holosdb.parse("ontology.ttl")` (or `parse_text(turtle)`) reads a document without a store, as
`{"quads": [...], "prefixes": {...}, "errors": [...]}`. The quads come in the order the
document writes them, which a store does not keep, as `(subject, predicate, object, graph)`
tuples of term objects, `graph` being `DEFAULT_GRAPH` or a graph's name. The prefixes are the
ones `prefixes` gives, and each syntax error comes with its zero-based line and column. It
reads past a mistake where the format allows, as the wasm packages' `parse` does, where `load`
refuses the document. Code that lays a document out in its author's order, a documentation
generator say, reads it here.

`holosdb.sparql_algebra(query)` writes a query's or an update's algebra in SSE, the
S-expression notation Jena introduced: `SELECT ?s WHERE { ?s ?p ?o }` is
`(project (?s) (bgp (triple ?s ?p ?o)))`. That is what the query means; `store.explain(query)`
is how the engine ran it.

`store.entail()` writes its conclusions into a graph of their own. A query sees them with
`default_graph=[DEFAULT_GRAPH, IRI("https://holos.dev/ns#entailed")]`, as the CLI's
`--default-graph` does, so the asserted and the inferred stay apart: no `ADD ... TO DEFAULT`.
The reads (`triples`, `subjects`, `objects`, `value`, `items`, ...) take the same list as
`graph`.

## Memory as the store, a file as the backup

An in-memory `Store()` is the fastest arrangement and needs no directory, and `dump` makes it a
durable one at whatever interval you choose: every graph, as gzipped N-Quads, which `load`
reads back.

```python
store.dump("backup.nq.gz")          # returns the quad count; every named graph kept
store = Store()
store.load("backup.nq.gz")          # the same quads, in the same graphs
```

The file appears complete or not at all: it is written beside its name and renamed when
finished, so a failure part-way leaves an earlier backup at that path as it was. A graph-only
format such as Turtle refuses a store with named graphs rather than flattening them. Pass
`principal=` and `policy=` to write only what that principal may read. Anything written after
the last dump is what a crash loses; use `Store("./var/db")` where that must be nothing.

## Queries a program writes

For a query you did not write yourself — an agent's, a user's, a notebook's — the store can
bound it and explain it:

```python
store.query(q, timeout=5.0)        # QueryTimeoutError past five seconds
store.query(q, limit=100)          # at most 100 rows; the evaluation stops there
store.query(q, reorder=True)       # plan with statistics over the store
store.explain(q)                   # the plan, with each operator's row count and time
```

`reorder=True` is the one to reach for on a large store. It builds statistics once per
write — or loads the snapshot a persistent store keeps — and plans each query by them, which
for a badly ordered pattern is the difference between milliseconds and minutes. It also
lets a `DISTINCT`, `ORDER BY` or `GROUP BY` estimated at over ten million rows be refused at
once with `QueryRefusedError` rather than discovered by the operating system.

Failures come as types you can tell apart without reading the message: `SyntaxError`,
`PolicyError`, `QueryRefusedError`, `QueryTimeoutError` and `CommitLimitError`, all of them
`HolosError`. `CommitLimitError` is a persistent store's limit on one commit, roughly
400,000 quads added or 700,000 removed: nothing was written. Data that large belongs in
`load(..., bulk=True)`, and a graph that large is removed with `store.drop_graph(graph)`,
which deletes it in batches, each its own commit.

`validate()` returns every result, not just a count:

```python
>>> store.validate("shapes.ttl")["results"][0]
{'focus': 'http://example.com/bob', 'path': 'http://example.com/name', 'value': None,
 'severity': 'Violation', 'component': 'http://www.w3.org/ns/shacl#MinCountConstraintComponent',
 'shape': '_:...', 'message': '...'}
```

There is no memory ceiling here, unlike `holos-server`: enforcing one needs a counting
allocator, and a library does not install one in somebody else's process. A timeout and
`reorder=True` cover the runaway cases a ceiling would.

**GeoSPARQL** works through the ordinary query path, so it composes with policy — denying
`geo:asWKT` makes a spatial join find nothing:

```python
store.query("""
  PREFIX geof: <http://www.opengis.net/def/function/geosparql/>
  PREFIX uom:  <http://www.opengis.net/def/uom/OGC/1.0/>
  SELECT ?site WHERE {
    ?site <http://www.opengis.net/ont/geosparql#asWKT> ?g .
    FILTER(geof:sfWithin(?g, geof:buffer(?depot, 5, uom:kilometre)))
  }
""")
```

**`dictionary_size` is reliably smaller than the number of terms** — every integer, float,
dateTime and short string is packed into its own 64-bit id and never reaches the dictionary.
A million triples produced 489,479 dictionary entries.

## Threading

A `Store` is safe to share across threads, and **the GIL is released** around every query
and every load. Concurrent readers genuinely run concurrently rather than taking turns.

## What is not here

Persistence is compiled into the wheel rather than installed beside it, so
`pip install holosdb[rocksdb]` is accepted but installs nothing; the published wheels already
have it. `PACKAGING.md` explains why a Python extra cannot do otherwise, and
`has_rocksdb()` reports what you actually got.

## Licence

MIT or Apache-2.0, at your option.
