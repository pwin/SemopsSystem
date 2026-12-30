#!/usr/bin/env node
//
// What the wasm build has to get right, asserted against a built module.
//
//   wasm-pack build --release --target nodejs --out-dir pkg-node
//   node tests/smoke.cjs
//
// Why a node script rather than `cargo test`: the things most likely to break here do not
// fail at compile time. `std::thread::spawn`, `Instant::now` and `SystemTime::now` all
// *compile* for wasm32-unknown-unknown and then panic when called, so a green
// `cargo check --target wasm32-unknown-unknown` says almost nothing. Only running the
// module in a real host exercises the paths that were cfg-ed for it, and each assertion
// below corresponds to one of them.
//
// Why not wasm-bindgen-test: it needs its own runner and a headless browser for the parts
// that matter. This is the host the extension actually uses.
'use strict';

const path = require('node:path');
const assert = require('node:assert');

const PKG = path.join(__dirname, '..', 'pkg-node', 'holos_wasm.js');
let holos;
try {
  holos = require(PKG);
} catch (err) {
  console.error(`could not load ${PKG}`);
  console.error('build it first: wasm-pack build --release --target nodejs --out-dir pkg-node');
  console.error(String(err).split('\n')[0]);
  process.exit(2);
}

const TTL = `
@prefix owl:  <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix ex:   <https://example.org/w#> .

ex:A a owl:Class ; rdfs:label "A"@en .
ex:B rdfs:subClassOf ex:A .
ex:C rdfs:subClassOf ex:B .
ex:Chassis a owl:Class ; rdfs:label "Chassis" .
ex:Car a owl:Class ; rdfs:subClassOf [ a owl:Restriction ; rdfs:label "has a wheel" ] .
`;

let failures = 0;
function check(what, fn) {
  try {
    fn();
    console.log(`  ok   ${what}`);
  } catch (err) {
    failures += 1;
    console.error(`  FAIL ${what}`);
    console.error(`       ${String(err).split('\n')[0]}`);
  }
}

const store = new holos.Store();

// A load is a serial parse-then-intern loop on wasm32 -- the scoped parse thread the native
// build uses would compile and then panic here. Same quads, same order, less throughput.
check('loads Turtle from a string', () => {
  // Ten: three rdf:type, three rdfs:label, two rdfs:subClassOf naming a class, plus the
  // anonymous restriction's own type and label.
  const n = store.loadTurtle(TTL, undefined);
  assert.strictEqual(n, 10, `expected 10 quads, got ${n}`);
  assert.strictEqual(store.size, 10);
  assert.ok(store.dictionarySize > 0);
});

check('answers ASK', () => {
  assert.strictEqual(
    store.query('ASK { ?s a <http://www.w3.org/2002/07/owl#Class> }', undefined), true);
  assert.strictEqual(store.query('ASK { <urn:nothing> ?p ?o }', undefined), false);
});

check('answers SELECT, and leaves an unbound variable off the row', () => {
  const rows = store.query(
    'SELECT ?s ?missing WHERE { ?s a <http://www.w3.org/2002/07/owl#Class> }', undefined);
  assert.ok(Array.isArray(rows) && rows.length === 3, `got ${rows.length} rows`);
  // RDF has no null, so "no value here" is an absent key rather than a null one.
  assert.ok(rows.every((row) => !('missing' in row)));
});

// The reason this crate exists: the extension reads CONSTRUCT results, and it reads them as
// N-Triples strings. A trailing separator is deliberately absent, matching the Python
// bindings, so a caller reassembling a document adds one.
check('answers CONSTRUCT as N-Triples strings with no trailing separator', () => {
  const out = store.query(
    'CONSTRUCT { ?s <urn:is> ?o } WHERE { ?s a ?o }', undefined);
  // Four typed subjects: three named classes and the anonymous restriction.
  assert.ok(Array.isArray(out) && out.length === 4, `got ${out.length}`);
  for (const line of out) {
    assert.strictEqual(typeof line, 'string');
    assert.ok(!line.trimEnd().endsWith('.'), `unexpected separator: ${line}`);
  }
});

// STR() of a blank node is a type error (SPARQL 1.1 17.4.2.5), which is exactly why the
// checks guard it with isBlank(). A conformant engine has to drop the unguarded message and
// keep the guarded one -- if this ever passes both, the guard in 29 shipped checks has
// quietly stopped being load-bearing.
check('treats STR() of a blank node as a type error', () => {
  const build = (bind) => `
    PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
    CONSTRUCT { ?e <urn:msg> ?msg } WHERE {
      ?e rdfs:label ?l . FILTER(LANG(?l) = "")
      ${bind}
      BIND(CONCAT("on ", ?f) AS ?msg)
    }`;
  const unguarded = store.query(build('BIND(STR(?e) AS ?f)'), undefined);
  const guarded = store.query(
    build('BIND(IF(isBlank(?e), "[a blank node]", STR(?e)) AS ?f)'), undefined);
  assert.strictEqual(unguarded.length, 1, 'the blank node message should have been dropped');
  assert.strictEqual(guarded.length, 2, 'the guard should keep both');
  assert.ok(guarded.some((t) => t.includes('[a blank node]')));
});

check('walks a transitive property path', () => {
  const rows = store.query(
    'PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>\n'
    + 'SELECT ?x WHERE { ?x rdfs:subClassOf+ <https://example.org/w#A> }', undefined);
  assert.strictEqual(rows.length, 2, `expected B and C, got ${rows.length}`);
});

// Natively this seeds from the wall clock and the process id, neither of which exists on
// wasm32. It asks the host for entropy instead, so two calls differing is the evidence that
// the getrandom backend is wired up rather than silently returning a constant.
check('STRUUID() varies, so the wasm entropy source is live', () => {
  const one = store.query('SELECT (STRUUID() AS ?u) WHERE {}', undefined)[0].u.value;
  const two = store.query('SELECT (STRUUID() AS ?u) WHERE {}', undefined)[0].u.value;
  assert.notStrictEqual(one, two, 'the same UUID twice means the seed is constant');
});

// NOW() reaches oxsdatatypes' clock, which is SystemTime by default and unimplemented on
// this target -- the `js` feature routes it to Date.now(). Without it this panics rather
// than returning a wrong answer, so any real year proves the feature is on.
check('NOW() returns a real time, so the wasm clock is wired up', () => {
  const t = store.query('SELECT (NOW() AS ?t) WHERE {}', undefined)[0].t;
  assert.strictEqual(t.termType, 'Literal');
  assert.strictEqual(t.datatype.value, 'http://www.w3.org/2001/XMLSchema#dateTime');
  assert.ok(/^20\d\d-/.test(t.value), `not a plausible dateTime: ${t.value}`);
});

check('reports a bad query as an Error rather than panicking', () => {
  assert.throws(() => store.query('SELECT ?s WHERE { bad', undefined), /syntax error/i);
  // And the store is still usable afterwards.
  assert.strictEqual(store.size, 10);
});

check('refuses an unknown format by name', () => {
  assert.throws(() => store.load('<a> <b> <c> .', 'jsonl', undefined), /unknown RDF format/);
});

// ---------------------------------------------------------------------------------
// The surface added in 0.17.0, and what each piece exists for.
//
// Each was added because a consumer needed it, not to round the API out: the VS Code
// extension's repair engine applies a SPARQL Update and then enumerates the store to diff
// it, and its Query Workbench preview wants a Turtle document rather than terms.
// ---------------------------------------------------------------------------------

check('SELECT returns terms in rdf-js shape, not strings', () => {
  const rows = store.query(
    'SELECT ?s ?l WHERE { ?s <http://www.w3.org/2000/01/rdf-schema#label> ?l }', undefined);
  const iri = rows.find((r) => r.s.termType === 'NamedNode');
  assert.ok(iri, 'expected at least one IRI subject');
  assert.ok(iri.s.value.startsWith('https://'), iri.s.value);

  // A language-tagged literal carries both fields rdf-js specifies.
  const tagged = rows.map((r) => r.l).find((l) => l.language === 'en');
  assert.ok(tagged, 'expected a language-tagged label');
  assert.strictEqual(tagged.termType, 'Literal');
  assert.strictEqual(
    tagged.datatype.value, 'http://www.w3.org/1999/02/22-rdf-syntax-ns#langString');

  // An untagged one reports language "" rather than omitting the field, also per rdf-js.
  const plain = rows.map((r) => r.l).find((l) => l.value === 'Chassis');
  assert.strictEqual(plain.language, '');
  assert.strictEqual(plain.datatype.value, 'http://www.w3.org/2001/XMLSchema#string');
});

check('a blank node term carries its bare label, without the _: prefix', () => {
  const rows = store.query(
    'SELECT ?x WHERE { ?x a <http://www.w3.org/2002/07/owl#Restriction> }', undefined);
  assert.strictEqual(rows.length, 1);
  assert.strictEqual(rows[0].x.termType, 'BlankNode');
  assert.ok(!rows[0].x.value.startsWith('_:'), rows[0].x.value);
});

check('queryRdf serialises a CONSTRUCT as a document', () => {
  const turtle = store.queryRdf(
    'CONSTRUCT { ?s ?p ?o } WHERE { ?s ?p ?o }', 'turtle', undefined);
  assert.strictEqual(typeof turtle, 'string');
  assert.ok(turtle.includes('label') || turtle.includes('Class'), turtle.slice(0, 200));
  const nt = store.queryRdf('CONSTRUCT { ?s ?p ?o } WHERE { ?s ?p ?o }', 'ntriples', undefined);
  const lines = nt.split('\n').filter((l) => l.trim());
  assert.ok(lines.length > 0 && lines.every((l) => l.trim().endsWith('.')), 'not N-Triples');
});

check('queryRdf refuses a SELECT rather than returning an empty document', () => {
  assert.throws(
    () => store.queryRdf('SELECT ?s WHERE { ?s ?p ?o }', 'turtle', undefined),
    /CONSTRUCT or DESCRIBE/);
});

check('dump round-trips through a second store', () => {
  const nq = store.dump('nquads');
  const copy = new holos.Store();
  try {
    assert.strictEqual(copy.load(nq, 'nquads', undefined), store.size);
    assert.strictEqual(copy.size, store.size);
  } finally {
    copy.free?.();
  }
});

check('dump keeps a named graph, and refuses a format that cannot carry one', () => {
  const s2 = new holos.Store();
  try {
    s2.load('<urn:g> { <urn:a> <urn:p> <urn:b> }', 'trig', undefined);
    assert.ok(s2.dump('nquads').includes('<urn:g>'), 'N-Quads dropped the graph name');
    // Turtle has nowhere to put a graph name, and the serialiser refuses rather than
    // writing the quad into the default graph. That is the right choice -- flattening would
    // move data between graphs and report success -- so the test pins the refusal, and that
    // the message says which formats do work.
    assert.throws(() => s2.dump('turtle'), /nquads or trig/);
  } finally {
    s2.free?.();
  }
});

check('update inserts and deletes, and reports what changed', () => {
  const s2 = new holos.Store();
  try {
    const out = s2.update('INSERT DATA { <urn:a> <urn:p> "x" . <urn:b> <urn:p> "y" }', undefined);
    assert.strictEqual(out.inserted, 2);
    assert.strictEqual(out.deleted, 0);
    assert.strictEqual(s2.size, 2);
    const back = s2.update('DELETE WHERE { <urn:a> ?p ?o }', undefined);
    assert.strictEqual(back.deleted, 1);
    assert.strictEqual(s2.size, 1);
  } finally {
    s2.free?.();
  }
});

check('a refused update leaves the store exactly as it was', () => {
  const s2 = new holos.Store();
  try {
    s2.update('INSERT DATA { <urn:a> <urn:p> "x" }', undefined);
    assert.throws(() => s2.update('INSERT DATA { not valid sparql', undefined));
    assert.strictEqual(s2.size, 1, 'a failed update changed the store');
  } finally {
    s2.free?.();
  }
});

// ---------------------------------------------------------------------------------
// SERVICE, answered from the host rather than from the network.
//
// The module has no network client, so these assertions need no endpoint and reach nothing.
// That is the design rather than a convenience of the test: a SERVICE IRI the host has not
// answered is simply unanswered, so there is no request for anyone to point anywhere.
// ---------------------------------------------------------------------------------

/** A SPARQL Results JSON document, as an endpoint would return one. */
function resultsJson(vars, rows) {
  return JSON.stringify({
    head: { vars },
    results: { bindings: rows },
  });
}

check('a SERVICE nobody has answered is reported, not fetched and not failed', () => {
  const s2 = new holos.Store();
  try {
    s2.update('INSERT DATA { <urn:a> <urn:p> "x" }', undefined);
    const pass = s2.queryFederated(
      'SELECT * WHERE { <urn:a> <urn:p> ?o SERVICE <https://endpoint.invalid/sparql> { ?s ?p2 ?o2 } }',
      undefined);
    assert.strictEqual(pass.pending.length, 1, JSON.stringify(pass.pending));
    assert.strictEqual(pass.pending[0].endpoint, 'https://endpoint.invalid/sparql');
    // The pending entry carries a query the host can POST as it stands -- not a pattern.
    assert.match(pass.pending[0].query, /SELECT/i);
    assert.match(pass.pending[0].query, /WHERE/i);
  } finally {
    s2.free?.();
  }
});

check('an answered SERVICE joins with the local data', () => {
  const s2 = new holos.Store();
  try {
    s2.load('<urn:a> <urn:name> "Hay" .', 'ntriples', undefined);
    const query =
      'SELECT ?name ?pop WHERE { <urn:a> <urn:name> ?name '
      + 'SERVICE <https://remote.example/sparql> { ?town <urn:pop> ?pop } }';

    const first = s2.queryFederated(query, undefined);
    assert.strictEqual(first.pending.length, 1);
    // The unanswered SERVICE contributed nothing, so the join lost its rows -- which is why a
    // pass with anything pending must be discarded rather than shown.
    assert.strictEqual(first.result.length, 0);

    s2.cacheService(
      first.pending[0].endpoint,
      first.pending[0].query,
      resultsJson(['town', 'pop'], [
        { town: { type: 'uri', value: 'urn:hay' }, pop: { type: 'literal', value: '1500' } },
      ]),
    );

    const second = s2.queryFederated(query, undefined);
    assert.strictEqual(second.pending.length, 0, 'asked again for something it was given');
    assert.strictEqual(second.result.length, 1);
    assert.strictEqual(second.result[0].name.value, 'Hay');
    assert.strictEqual(second.result[0].pop.value, '1500');
  } finally {
    s2.free?.();
  }
});

check('the cache key is the exact query string the pending entry carried', () => {
  const s2 = new holos.Store();
  try {
    const query = 'SELECT * WHERE { SERVICE <https://remote.example/sparql> { ?s <urn:p> ?o } }';
    const first = s2.queryFederated(query, undefined);
    assert.strictEqual(first.pending.length, 1);

    // A reformatted query is a different question. Caching under one must not answer the other,
    // because silently matching a near-miss would serve one endpoint's answer for another.
    s2.cacheService(first.pending[0].endpoint, `${first.pending[0].query} `,
      resultsJson(['s', 'o'], []));
    assert.strictEqual(s2.queryFederated(query, undefined).pending.length, 1,
      'a whitespace-different key was treated as a hit');

    s2.cacheService(first.pending[0].endpoint, first.pending[0].query,
      resultsJson(['s', 'o'], []));
    assert.strictEqual(s2.queryFederated(query, undefined).pending.length, 0);
  } finally {
    s2.free?.();
  }
});

check('a query with no SERVICE reports nothing pending', () => {
  const pass = store.queryFederated(
    'SELECT ?s WHERE { ?s a <http://www.w3.org/2002/07/owl#Class> }', undefined);
  assert.strictEqual(pass.pending.length, 0);
  assert.strictEqual(pass.result.length, 3);
});

check('queryFederated and query agree on result shape', () => {
  const q = 'SELECT ?s WHERE { ?s a <http://www.w3.org/2002/07/owl#Class> }';
  assert.deepStrictEqual(store.queryFederated(q, undefined).result, store.query(q, undefined));
});

check('a federated query asks the endpoint about the keys it is joined against', () => {
  // The bound join, from the host's side: what `pending` reports is what the page will POST, so
  // if the keys are not in there the endpoint is being asked the unrestricted question.
  const t = new holos.Store();
  t.load([
    '<urn:town:hay> <urn:sameAs> <urn:remote:hay> .',
    '<urn:town:sedbergh> <urn:sameAs> <urn:remote:sedbergh> .',
  ].join(String.fromCharCode(10)), 'nquads', undefined);

  const query = 'SELECT ?town ?population WHERE {'
    + ' ?town <urn:sameAs> ?dbp .'
    + ' SERVICE <https://endpoint.example/sparql> { ?dbp <urn:population> ?population } }';
  const pass = t.queryFederated(query, undefined);
  assert.strictEqual(pass.pending.length, 1, JSON.stringify(pass.pending));
  const asked = pass.pending[0].query;
  assert.ok(asked.includes('VALUES'), asked);
  assert.ok(asked.includes('urn:remote:hay'), asked);
  assert.ok(asked.includes('urn:remote:sedbergh'), asked);
  t.free();
});

check('a federated query with nothing to push asks as written', () => {
  // No shared variable, so there are no keys. The clause has to go out unrestricted rather than
  // with an empty block in it, which an endpoint would answer with nothing.
  const t = new holos.Store();
  t.load('<urn:town:hay> <urn:sameAs> <urn:remote:hay> .', 'nquads', undefined);
  const pass = t.queryFederated(
    'SELECT * WHERE { ?town <urn:sameAs> ?dbp .'
    + ' SERVICE <https://endpoint.example/sparql> { ?other <urn:population> ?population } }',
    undefined);
  assert.strictEqual(pass.pending.length, 1, JSON.stringify(pass.pending));
  assert.ok(!pass.pending[0].query.includes('VALUES'), pass.pending[0].query);
  t.free();
});

// ---------------------------------------------------------------------------------
// The three gaps 0.19.0 closed. Each was found by a consumer needing it, not by reading
// the API over.
// ---------------------------------------------------------------------------------

check('a literal carries its RDF 1.2 base direction', () => {
  const s2 = new holos.Store();
  try {
    s2.load('<urn:a> <urn:p> "hello"@ar--rtl .', 'ntriples', undefined);
    const [row] = s2.query('SELECT ?o WHERE { ?s <urn:p> ?o }', undefined);
    assert.strictEqual(row.o.direction, 'rtl');
    assert.strictEqual(row.o.language, 'ar');
    assert.strictEqual(
      row.o.datatype.value, 'http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString');
  } finally {
    s2.free?.();
  }
});

check('a literal with no direction reports "" rather than omitting the field', () => {
  // The same convention as `language`: a field that is sometimes absent makes every reader
  // check before it can compare.
  const [row] = store.query(
    'SELECT ?l WHERE { <https://example.org/w#Chassis> ' +
    '<http://www.w3.org/2000/01/rdf-schema#label> ?l }', undefined);
  assert.strictEqual(row.l.direction, '');
});

check('a SELECT result names its projected variables, in order', () => {
  const rows = store.query('SELECT ?s ?l WHERE { ?s <http://www.w3.org/2000/01/rdf-schema#label> ?l }', undefined);
  assert.deepStrictEqual(rows.variables, ['s', 'l']);
});

check('a variable unbound in every row is still named', () => {
  // The case the rows cannot show, and the reason this exists: `head.vars` must list every
  // projected variable, and a caller reading only the rows would never see this one.
  const rows = store.query(
    'SELECT ?s ?nothing WHERE { ?s <http://www.w3.org/2000/01/rdf-schema#label> ?l }', undefined);
  assert.ok(rows.length > 0);
  assert.deepStrictEqual(rows.variables, ['s', 'nothing']);
  assert.ok(rows.every((r) => !('nothing' in r)), 'an unbound variable should be absent from a row');
});

check('an empty SELECT still has columns', () => {
  const rows = store.query('SELECT ?a ?b WHERE { ?a <urn:nothing> ?b }', undefined);
  assert.strictEqual(rows.length, 0);
  assert.deepStrictEqual(rows.variables, ['a', 'b']);
});

check('a row is a plain object of its bound variables, whatever they are called', () => {
  const [row] = store.query('SELECT ?x ?__proto__ ?none WHERE { BIND("a\\"b\\n" AS ?x) BIND(1 AS ?__proto__) }', undefined);
  assert.deepStrictEqual(Object.keys(row), ['x', '__proto__'], 'an own field, not the prototype');
  assert.strictEqual(row.x.value, 'a"b\n');
  assert.strictEqual(Object.getPrototypeOf(row), Object.prototype);
  assert.deepStrictEqual(row.__proto__, {
    termType: 'Literal', value: '1', language: '', direction: '',
    datatype: { termType: 'NamedNode', value: 'http://www.w3.org/2001/XMLSchema#integer' },
  });
});

check('SELECT * names its variables alphabetically, not in the order the query mentions them', () => {
  // Pinned because it is a divergence worth knowing rather than a bug here: spargebra collects
  // the in-scope variables in pattern order and then sorts them, and does not record that the
  // projection was `*`, so this binding cannot restore the author's order without guessing.
  // An explicit projection keeps the order you wrote, which is the comparison that makes the
  // point.
  const star = store.query('SELECT * WHERE { ?zebra <urn:holos-test:p> ?apple }', undefined);
  assert.deepStrictEqual(star.variables, ['apple', 'zebra']);
  const explicit = store.query(
    'SELECT ?zebra ?apple WHERE { ?zebra <urn:holos-test:p> ?apple }', undefined);
  assert.deepStrictEqual(explicit.variables, ['zebra', 'apple']);
});

check('a triple term comes back decomposed, in the rdf-js shape', () => {
  // The shape two consumers already assumed and did not get: the browser editor's results
  // pane and the SPARQL_Course checking harness both read `.subject`, and both threw a
  // TypeError on a query the course documents as running in the editor.
  const t = new holos.Store();
  // Object position: RDF 1.2 allows a triple term there and nowhere else.
  t.load('<urn:who> <urn:said> <<( <urn:s> <urn:p> "x"@ar--rtl )>> .', 'nquads', undefined);
  const [row] = t.query('SELECT ?st WHERE { ?who <urn:said> ?st }', undefined);
  assert.strictEqual(row.st.termType, 'Quad');
  // rdf-js gives a quad the empty string for its own value; the parts carry the content.
  assert.strictEqual(row.st.value, '');
  assert.deepStrictEqual(
    { termType: row.st.subject.termType, value: row.st.subject.value },
    { termType: 'NamedNode', value: 'urn:s' });
  assert.strictEqual(row.st.predicate.value, 'urn:p');
  assert.strictEqual(row.st.object.termType, 'Literal');
  // Recursive, so a nested term keeps every field it would have on its own.
  assert.strictEqual(row.st.object.direction, 'rtl');
  assert.strictEqual(row.st.object.language, 'ar');
  assert.strictEqual(row.st.graph.termType, 'DefaultGraph');
  t.free();
});

check('explain returns a plan carrying the statistics from the run', () => {
  const query = 'SELECT ?s WHERE { ?s a <http://www.w3.org/2002/07/owl#Class> }';
  const rows = store.query(query, undefined);
  const plan = JSON.parse(store.explain(query, undefined));
  const root = plan.plan;
  assert.ok(root && typeof root.name === 'string', JSON.stringify(plan).slice(0, 200));

  // The claim this check exists for: `explain` drains the results before writing the plan,
  // because the statistics are gathered as rows flow through the operators. What it used to
  // assert was that the JSON came to more than 20 characters -- true of a plan with no
  // statistics in it at all, which is what this returned until the evaluator was told to
  // compute them. The root's count has to equal what the query actually returns.
  assert.strictEqual(root['number of results'], rows.length);
  assert.ok(typeof root['duration in seconds'] === 'number', JSON.stringify(root));

  // Every operator, not only the root: the funnel from the bottom of the tree upwards is the
  // reason to look at a plan at all.
  (function walk(node) {
    assert.ok(typeof node['number of results'] === 'number', `no count on ${node.name}`);
    for (const child of node.children ?? []) walk(child);
  })(root);
});

// The browser editor sends every query through queryFederated, SERVICE or not. That entry point
// used to be its own pipeline -- the topology rewrite and the bound join, then the evaluator --
// so the editor ran none of the engine's rewrites and not even its index join. It is the same
// pipeline as query() now. W3C property-path/values_and_path is the case that showed the
// difference: `1` is no node of the graph, so a zero-length path from it is no row.
check('queryFederated answers as query does, through the same pipeline', () => {
  const s2 = new holos.Store();
  try {
    s2.loadTurtle('<urn:a> <urn:p> <urn:b> .', undefined);
    for (const q of [
      'SELECT * WHERE { VALUES ?v { 1 } ?v <urn:p>? ?v }',
      'SELECT * WHERE { VALUES ?v { <urn:a> 1 } ?v <urn:p>* ?v }',
      'SELECT ?s WHERE { ?s <urn:p> ?o FILTER(?o = <urn:b>) }',
    ]) {
      const federated = s2.queryFederated(q, undefined);
      assert.strictEqual(federated.pending.length, 0, q);
      assert.strictEqual(federated.result.length, s2.query(q, undefined).length, q);
    }
    const none = s2.queryFederated('SELECT * WHERE { VALUES ?v { 1 } ?v <urn:p>? ?v }', undefined);
    assert.strictEqual(none.result.length, 0, JSON.stringify(none.result));
  } finally {
    s2.free?.();
  }
});

// Decimal arithmetic comes from the patched oxsdatatypes in vendor/, which the wasm build has
// to resolve as the native one does. The registry crate left this product unbound, because
// it needs more than 18 fractional digits.
check('a decimal product is rounded to 18 digits rather than left unbound', () => {
  const row = store.query('SELECT ((1.3 * 31.583333333333333333) AS ?x) WHERE {}', undefined)[0];
  assert.ok(row.x, JSON.stringify(row));
  assert.strictEqual(row.x.value, '41.058333333333333333');
});

// xsd:date values come from spareval's sep-0002 feature, which the wasm build has to resolve
// as the native one does. Without it `<` between two dates is a type error and the FILTER
// drops every row: the Turtle Editor Viewer's SPARQL panel answered "closed" for a place in
// season. Equality, sorting and dateTime worked either way, so they are not what this tests.
check('xsd:date values compare in a FILTER, and subtract to a duration', () => {
  const s3 = new holos.Store();
  try {
    s3.load(`@prefix ex: <http://example.com/> . @prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
      ex:centre ex:from "2026-03-06"^^xsd:date ; ex:to "2026-11-08"^^xsd:date .
      ex:skellig ex:from "2026-05-12"^^xsd:date ; ex:to "2026-09-21"^^xsd:date .`, 'turtle');
    const open = (day) => s3.query(`PREFIX ex: <http://example.com/> PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>
      SELECT ?p WHERE { VALUES ?day { "${day}"^^xsd:date } ?p ex:from ?f ; ex:to ?t FILTER(?f <= ?day && ?day <= ?t) }`, undefined).length;
    assert.strictEqual(open('2026-07-15'), 2);
    assert.strictEqual(open('2026-10-01'), 1);
    assert.strictEqual(open('2026-11-21'), 0);
    const gap = s3.query('PREFIX xsd: <http://www.w3.org/2001/XMLSchema#> SELECT ("2026-11-04"^^xsd:date - "2024-11-04"^^xsd:date AS ?g) WHERE {}', undefined)[0];
    assert.ok(gap.g, JSON.stringify(gap));
    assert.strictEqual(gap.g.value, 'P730D');
  } finally {
    s3.free?.();
  }
});

// The optimizer orders the operands of `+` by hash, and before 0.26.4 the evaluator took a duration
// only after the dateTime, so a sum was unbound whenever the duration hashed lower. In this build
// that was every `+ "P2Y"^^xsd:yearMonthDuration`.
check('a duration adds to a dateTime with the duration on either side', () => {
  const s4 = new holos.Store();
  try {
    const sum = (e) => {
      const row = s4.query(`PREFIX xsd: <http://www.w3.org/2001/XMLSchema#> SELECT ?v WHERE { BIND(${e} AS ?v) }`, undefined)[0];
      return row && row.v ? row.v.value : undefined;
    };
    for (const dt of ['2025-03-08T00:00:00Z', '2026-11-18T09:30:00', '1999-12-31T23:59:59Z']) {
      for (const dur of ['"P2Y"^^xsd:yearMonthDuration', '"P1M"^^xsd:yearMonthDuration', '"P1D"^^xsd:dayTimeDuration']) {
        const lit = `"${dt}"^^xsd:dateTime`;
        const a = sum(`${lit} + ${dur}`);
        assert.ok(a, `${lit} + ${dur} is unbound`);
        assert.strictEqual(sum(`${dur} + ${lit}`), a);
      }
    }
    assert.strictEqual(sum('"2025-03-08T00:00:00Z"^^xsd:dateTime + "P2Y"^^xsd:yearMonthDuration'), '2027-03-08T00:00:00Z');
  } finally {
    s4.free?.();
  }
});

// The store keeps an R-tree over its geometries, as the server does. A query against a
// constant region shows the index's candidates in its plan (StaticBindings, pinned by
// holos-engine's tests/spatial.rs), and stays right across a write.
check('a topology query routes through the spatial index and stays right across writes', () => {
  const s = new holos.Store();
  try {
    const GEO = 'PREFIX geo: <http://www.opengis.net/ont/geosparql#> ';
    // Twelve geometries, one in the window: the rewrite routes only when the candidates are
    // at most a quarter of what is indexed (topology.rs), since a VALUES naming most of the
    // store costs more than it saves. With two geometries it would not route at all.
    s.loadTurtle(GEO.replace('PREFIX', '@prefix') + '. '
      + '<urn:ex:in> geo:asWKT "POINT(1 1)"^^geo:wktLiteral . '
      + '<urn:ex:out> geo:asWKT "POINT(50 50)"^^geo:wktLiteral . '
      + Array.from({ length: 10 }, (_, i) => `<urn:ex:far${i}> geo:asWKT "POINT(${60 + i} 60)"^^geo:wktLiteral . `).join(''),
      undefined);
    const q = GEO + 'SELECT ?s WHERE { ?s geo:sfWithin "POLYGON((0 0, 10 0, 10 10, 0 10, 0 0))"^^geo:wktLiteral }';
    const names = (rows) => rows.map((r) => r.s.value).sort();
    assert.deepStrictEqual(names(s.query(q, undefined)), ['urn:ex:in']);
    const plan = s.explain(q, undefined);
    assert.ok(plan.includes('StaticBindings') && !plan.includes('POINT(50 50)'), plan);
    s.update(GEO + 'INSERT DATA { <urn:ex:new> geo:asWKT "POINT(2 2)"^^geo:wktLiteral }', undefined);
    assert.deepStrictEqual(names(s.query(q, undefined)), ['urn:ex:in', 'urn:ex:new']);
    assert.deepStrictEqual(names(s.queryFederated(q, undefined).result), ['urn:ex:in', 'urn:ex:new']);
  } finally {
    s.free?.();
  }
});

check('entail writes the OWL 2 RL closure to its own graph and reports contradictions with their terms', () => {
  const s = new holos.Store();
  try {
    s.loadTurtle(`@prefix ex: <urn:ex:> . @prefix owl: <http://www.w3.org/2002/07/owl#> .
      @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
      ex:Cat owl:disjointWith ex:Dog . ex:Kitten rdfs:subClassOf ex:Cat .
      ex:felix a ex:Kitten , ex:Dog .
      ex:ann owl:sameAs ex:bea . ex:ann owl:differentFrom ex:bea .`, undefined);
    const before = s.size;
    const report = s.entail('owl-rl', undefined, undefined);
    assert.strictEqual(report.profile, 'owl-rl');
    assert.strictEqual(report.graph, 'https://holos.dev/ns#entailed');
    assert.ok(report.added > 0 && s.size === before + report.added, JSON.stringify(report));
    // Only through the subclass: felix is a Cat by entailment, and so in two disjoint classes.
    const rules = report.inconsistencies.map((c) => c.rule).sort();
    assert.ok(rules.includes('cax-dw') && rules.some((r) => r.startsWith('eq-diff')), rules.join(' '));
    assert.strictEqual(report.inconsistencyCount, report.inconsistencies.length);
    const disjoint = report.inconsistencies.find((c) => c.rule === 'cax-dw');
    assert.deepStrictEqual(disjoint.terms.map((t) => t.value), ['urn:ex:felix', 'urn:ex:Cat', 'urn:ex:Dog']);
    assert.strictEqual(disjoint.terms[0].termType, 'NamedNode');
    assert.ok(s.query('ASK { GRAPH <https://holos.dev/ns#entailed> { <urn:ex:felix> a <urn:ex:Cat> } }', undefined));
    // Idempotent, and dropped again exactly.
    assert.strictEqual(s.entail('owl-rl', undefined, undefined).added, 0);
    s.update('DROP GRAPH <https://holos.dev/ns#entailed>', undefined);
    assert.strictEqual(s.size, before);
    // RDFS is the default and knows no OWL.
    const rdfs = s.entail(undefined, 'urn:ex:closure', undefined);
    assert.strictEqual(rdfs.profile, 'rdfs');
    assert.strictEqual(rdfs.inconsistencies.length, 0);
    assert.throws(() => s.entail('owl-dl', undefined, undefined), /unknown profile/);
  } finally {
    s.free?.();
  }
});

// The graph API: what a host used N3.js for -- parsing to quads, writing quads with
// prefixes, holding a graph -- on the same engine as everything else.
const nn = (value) => ({ termType: 'NamedNode', value });
const lit = (value, language = '', direction = '') => ({
  termType: 'Literal', value, language, direction,
  datatype: nn(language ? 'http://www.w3.org/1999/02/22-rdf-syntax-ns#langString' : 'http://www.w3.org/2001/XMLSchema#string'),
});
const dg = { termType: 'DefaultGraph', value: '' };
const q = (s, p, o, g = dg) => ({ termType: 'Quad', value: '', subject: s, predicate: p, object: o, graph: g });

check('parse reads every quad it can, the prefixes in order, and each error with its place', () => {
  const doc = '@prefix z: <urn:z#> .\n@prefix a: <urn:a#> .\nz:s a:p "x" .\nex:bad a:p a:o .\nz:t a:p a:o .\n';
  const { quads, prefixes, errors } = holos.parse(doc, 'turtle', undefined);
  assert.deepStrictEqual(Object.keys(prefixes), ['z', 'a'], 'document order, not by name');
  assert.deepStrictEqual(quads.map((x) => x.subject.value), ['urn:z#s', 'urn:z#t'], 'past the mistake');
  assert.strictEqual(quads[0].termType, 'Quad');
  assert.strictEqual(quads[0].graph.termType, 'DefaultGraph');
  assert.strictEqual(errors.length, 1);
  assert.strictEqual(errors[0].line, 3, 'zero-based: the fourth line');
  assert.strictEqual(errors[0].column, 0);
  assert.match(errors[0].message, /ex:/);
  assert.throws(() => holos.parse(doc, 'yaml', undefined), /unknown RDF format/);
});

check('serialize writes quads with prefixes, and they read back the same', () => {
  const quads = [
    q(nn('urn:ex:a'), nn('urn:ex:p'), lit('hello', 'ar', 'rtl')),
    q(nn('urn:ex:a'), nn('urn:ex:q'), { termType: 'Quad', value: '', subject: nn('urn:ex:s'), predicate: nn('urn:ex:p'), object: nn('urn:ex:o'), graph: dg }),
  ];
  const text = holos.serialize(quads, 'turtle', { ex: 'urn:ex:' });
  assert.ok(text.includes('@prefix ex: <urn:ex:>') && text.includes('ex:a'), text);
  const back = holos.parse(text, 'turtle', undefined);
  assert.strictEqual(back.errors.length, 0, JSON.stringify(back.errors));
  assert.strictEqual(back.quads.length, 2);
  const literal = back.quads.find((x) => x.object.termType === 'Literal').object;
  assert.strictEqual(literal.direction, 'rtl');
  assert.ok(back.quads.some((x) => x.object.termType === 'Quad' && x.object.subject.value === 'urn:ex:s'));
  // A quad in a named graph has nowhere to go in Turtle, and is refused rather than moved.
  assert.throws(() => holos.serialize([q(nn('urn:ex:a'), nn('urn:ex:p'), nn('urn:ex:b'), nn('urn:ex:g'))], 'turtle', undefined));
  assert.ok(holos.serialize([q(nn('urn:ex:a'), nn('urn:ex:p'), nn('urn:ex:b'), nn('urn:ex:g'))], 'trig', undefined).includes('urn:ex:g'));
  // Nested for reading (#165), and the graph reads back the same.
  const nested = holos.parse('@prefix ex: <urn:ex:> . ex:s ex:p [ ex:q ( 1 2 ) ] .', 'turtle', undefined);
  const pretty = holos.serialize(nested.quads, 'turtle', { ex: 'urn:ex:' }, { pretty: true });
  assert.ok(pretty.includes('ex:s ex:p [ ex:q ( 1 2 ) ] .'), pretty);
  assert.strictEqual(holos.parse(pretty, 'turtle', undefined).quads.length, nested.quads.length);
});

check('the Store holds rdf-js quads: add, has, match, subjects, objects, value, items, delete', () => {
  const s = new holos.Store();
  try {
    const RDF = 'http://www.w3.org/1999/02/22-rdf-syntax-ns#';
    assert.strictEqual(s.add(q(nn('urn:ex:cat'), nn('urn:ex:label'), lit('Cat', 'en'))), true);
    assert.strictEqual(s.add(q(nn('urn:ex:cat'), nn('urn:ex:label'), lit('Cat', 'en'))), false, 'already there');
    const added = s.addAll([
      q(nn('urn:ex:cat'), nn('urn:ex:label'), lit('Chat', 'fr')),
      q(nn('urn:ex:dog'), nn('urn:ex:label'), lit('Dog', 'en')),
      q(nn('urn:ex:cat'), nn('urn:ex:in'), nn('urn:ex:mammals'), nn('urn:ex:g')),
    ]);
    assert.strictEqual(added, 3);
    assert.strictEqual(s.size, 4);
    assert.ok(s.has(q(nn('urn:ex:dog'), nn('urn:ex:label'), lit('Dog', 'en'))));
    assert.strictEqual(s.match(nn('urn:ex:cat'), undefined, undefined, undefined).length, 3, 'every graph');
    assert.strictEqual(s.match(nn('urn:ex:cat'), undefined, undefined, dg).length, 2, 'the default graph');
    const inG = s.match(undefined, undefined, undefined, nn('urn:ex:g'));
    assert.strictEqual(inG.length, 1);
    assert.strictEqual(inG[0].graph.value, 'urn:ex:g');
    assert.deepStrictEqual(s.subjects(nn('urn:ex:label'), undefined, undefined).map((t) => t.value).sort(), ['urn:ex:cat', 'urn:ex:dog']);
    assert.deepStrictEqual(s.objects(nn('urn:ex:cat'), nn('urn:ex:label'), undefined).map((t) => t.language).sort(), ['en', 'fr']);
    assert.strictEqual(s.value(nn('urn:ex:dog'), nn('urn:ex:label'), undefined, undefined).value, 'Dog');
    assert.strictEqual(s.value(nn('urn:ex:nobody'), nn('urn:ex:label'), undefined, undefined), undefined);
    assert.throws(() => s.value(nn('urn:ex:dog'), undefined, undefined, undefined), /exactly two/);
    assert.deepStrictEqual(s.namedGraphs().map((t) => t.value), ['urn:ex:g']);
    // An RDF list, followed in order.
    s.loadTurtle('<urn:ex:x> <urn:ex:has> ( <urn:ex:one> <urn:ex:two> <urn:ex:three> ) .', undefined);
    const head = s.value(nn('urn:ex:x'), nn('urn:ex:has'), undefined, undefined);
    assert.deepStrictEqual(s.items(head, undefined).map((t) => t.value), ['urn:ex:one', 'urn:ex:two', 'urn:ex:three']);
    assert.strictEqual(s.objects(head, nn(`${RDF}first`), undefined)[0].value, 'urn:ex:one');
    // Prefixed output of the whole store, and removal.
    assert.ok(s.serialize('trig', { ex: 'urn:ex:' }).includes('ex:cat'));
    assert.strictEqual(s.delete(q(nn('urn:ex:dog'), nn('urn:ex:label'), lit('Dog', 'en'))), true);
    assert.strictEqual(s.delete(q(nn('urn:ex:dog'), nn('urn:ex:label'), lit('Dog', 'en'))), false);
    assert.throws(() => s.add({ termType: 'Quad', subject: lit('x'), predicate: nn('urn:ex:p'), object: nn('urn:ex:o') }), /subject/);
  } finally {
    s.free?.();
  }
});

check('addAll and serialize read any rdf-js terms, in one crossing where JSON describes them', () => {
  // pwin/SemopsSystem#93: an array goes across as the JSON JavaScript writes for it. These
  // are the terms JSON does not describe, which are read property by property instead.
  class Named { constructor(value) { this.value = value; } }
  Named.prototype.termType = 'NamedNode';
  class Lit {
    constructor(value, language) { this.value = value; this._language = language; }
    get language() { return this._language; }
    get datatype() { return nn(this._language ? 'http://www.w3.org/1999/02/22-rdf-syntax-ns#langString' : 'http://www.w3.org/2001/XMLSchema#integer'); }
  }
  Lit.prototype.termType = 'Literal';
  // And N3.js's shape: getters, with a toJSON that gives every field.
  class N3Like {
    constructor(value) { this._v = value; }
    get termType() { return 'Literal'; }
    get value() { return this._v; }
    get language() { return 'ar'; }
    get direction() { return 'rtl'; }
    get datatype() { return nn('http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString'); }
    toJSON() { return { termType: this.termType, value: this.value, language: this.language, direction: this.direction, datatype: this.datatype }; }
  }
  const s = new holos.Store();
  try {
    const quads = [
      q(new Named('urn:ex:a'), new Named('urn:ex:p'), new Lit('7', '')),
      q(nn('urn:ex:a'), nn('urn:ex:q'), { termType: 'Literal', value: 'no datatype here' }),
      q(nn('urn:ex:a'), nn('urn:ex:r'), new N3Like('مرحبا')),
    ];
    assert.strictEqual(s.addAll(new Set(quads)), 3, 'any iterable');
    const [seven] = s.objects(nn('urn:ex:a'), nn('urn:ex:p'), undefined);
    assert.deepStrictEqual([seven.value, seven.datatype.value], ['7', 'http://www.w3.org/2001/XMLSchema#integer'], 'a datatype from a getter');
    const [plain] = s.objects(nn('urn:ex:a'), nn('urn:ex:q'), undefined);
    assert.strictEqual(plain.datatype.value, 'http://www.w3.org/2001/XMLSchema#string');
    const [hello] = s.objects(nn('urn:ex:a'), nn('urn:ex:r'), undefined);
    assert.deepStrictEqual([hello.value, hello.language, hello.direction], ['مرحبا', 'ar', 'rtl']);
    assert.ok(holos.serialize(quads, 'ntriples', undefined).includes('"7"^^<http://www.w3.org/2001/XMLSchema#integer>'));
    // What the property path refuses is refused the same way.
    assert.throws(() => s.addAll([q(nn('not an iri'), nn('urn:ex:p'), nn('urn:ex:o'))]), /not an iri/);
    // And what match gives back goes in again whole: the store's own round trip.
    const copy = new holos.Store();
    try {
      assert.strictEqual(copy.addAll(s.match(undefined, undefined, undefined, undefined)), 3);
      assert.strictEqual(copy.dump('nquads'), s.dump('nquads'));
    } finally {
      copy.free?.();
    }
  } finally {
    s.free?.();
  }
});

// The turtle viewer's four reports from 0.34.0, one check each.
check('a topology property gives each resource once, however it reaches a geometry', () => {
  const s = new holos.Store();
  try {
    s.loadTurtle(`@prefix ex: <urn:ex:> . @prefix geo: <http://www.opengis.net/ont/geosparql#> .
      ex:region geo:hasGeometry ex:rg ; geo:hasDefaultGeometry ex:rg .
      ex:rg geo:asWKT "POLYGON((0 0, 10 0, 10 10, 0 10, 0 0))"^^geo:wktLiteral .
      ex:site a ex:Site ; geo:hasGeometry ex:sg ; geo:hasDefaultGeometry ex:sg .
      ex:sg geo:asWKT "POINT(1 1)"^^geo:wktLiteral ;
            geo:asGeoJSON '{"type":"Point","coordinates":[1,1]}'^^geo:geoJSONLiteral .`, undefined);
    const rows = s.query('PREFIX geo: <http://www.opengis.net/ont/geosparql#> SELECT ?a WHERE { ?a a <urn:ex:Site> ; geo:sfWithin <urn:ex:region> }', undefined);
    assert.deepStrictEqual(rows.map((r) => r.a.value), ['urn:ex:site'], 'was eight rows');
  } finally {
    s.free?.();
  }
});

check('parse reports the prefixes an RDF/XML document declares', () => {
  const xml = `<?xml version="1.0"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="urn:ex:">
  <rdf:Description rdf:about="urn:ex:a"><ex:p rdf:resource="urn:ex:b"/></rdf:Description>
</rdf:RDF>`;
  assert.deepStrictEqual(holos.parse(xml, 'rdfxml', undefined).prefixes,
    { rdf: 'http://www.w3.org/1999/02/22-rdf-syntax-ns#', ex: 'urn:ex:' });
});

check('parse stops RDF/XML at its first mistake, and says where', () => {
  // pwin/SemopsSystem#91: past the misspelt end tag, ex:b's properties were hung on ex:a.
  const xml = `<?xml version="1.0"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="http://example.org/t#">
  <rdf:Description rdf:about="http://example.org/t#a">
    <ex:p>one</ex:p>
  </rdf:Descriptio>
  <rdf:Description rdf:about="http://example.org/t#b">
    <ex:p>two</ex:p>
  </rdf:Description>
</rdf:RDF>`;
  const { quads, errors } = holos.parse(xml, 'rdfxml', undefined);
  assert.deepStrictEqual(quads.map((q) => q.object.value), ['one']);
  assert.strictEqual(errors.length, 1, JSON.stringify(errors));
  const [e] = errors;
  assert.deepStrictEqual([e.line, e.column, e.endLine, e.endColumn], [4, 2, 4, 19], JSON.stringify(e));
  const cut = holos.parse(xml.slice(0, xml.indexOf('  </rdf:Descriptio>')), 'rdfxml', undefined);
  assert.strictEqual(cut.quads.length, 1);
  assert.match(cut.errors[0].message, /<rdf:Description> is never closed/);
});

check('parse keeps the Turtle statement after an object left out, and a TriG one in its graph', () => {
  // pwin/SemopsSystem#92: the mistake is found at the `.`, and `next` was lost with it.
  const ttl = `@prefix ex: <http://example.org/t#> .
ex:a ex:p ex:o .
ex:bad ex:p .
ex:next ex:p ex:o .
ex:last ex:p ex:o .
`;
  const t = holos.parse(ttl, 'turtle', undefined);
  assert.deepStrictEqual(t.quads.map((q) => q.subject.value.split('#')[1]), ['a', 'next', 'last']);
  assert.strictEqual(t.errors.length, 1);
  const trig = 'PREFIX ex: <http://example.org/t#>\nex:g {\n  ex:bad ex:p .\n  ex:next ex:p ex:o .\n}\n';
  const g = holos.parse(trig, 'trig', undefined);
  assert.deepStrictEqual(g.quads.map((q) => q.graph.value), ['http://example.org/t#g']);
  assert.strictEqual(g.errors.length, 1, JSON.stringify(g.errors));
});

check('parse ends a short string left open at its line, and reads on from the next', () => {
  // pwin/SemopsSystem#101: the commonest state of a document mid-edit, a literal just opened.
  const doc = `@prefix ex: <http://example.org/t#> .
ex:a ex:p ex:o .
ex:c ex:p "oops .
ex:d ex:p ex:o .
ex:e ex:p "fine" .
ex:f ex:p ex:o .
`;
  for (const [format, text] of [['turtle', doc], ['trig', `@prefix ex: <http://example.org/t#> .\nex:g {\n${doc.split('\n').slice(1).join('\n')}}\n`]]) {
    const r = holos.parse(text, format, undefined);
    assert.deepStrictEqual(r.quads.map((q) => q.subject.value.split('#')[1]), ['a', 'd', 'e', 'f'], format);
    assert.strictEqual(r.errors.length, 1, `${format}: ${JSON.stringify(r.errors)}`);
    assert.strictEqual(r.errors[0].line, format === 'turtle' ? 2 : 3, 'the open string\'s line');
  }
});

check('parse gives anonymous blank nodes the same ids every time', () => {
  const doc = '<urn:ex:a> <urn:ex:p> [ <urn:ex:q> _:x ] . _:x <urn:ex:r> ( 1 2 ) .';
  const ids = () => holos.parse(doc, 'turtle', undefined).quads
    .flatMap((q) => [q.subject, q.object]).filter((t) => t.termType === 'BlankNode').map((t) => t.value);
  const first = ids();
  assert.deepStrictEqual(ids(), first);
  assert.ok(first.includes('x') && first.includes('b0'), first.join(' '));
});

check('JSON-LD refuses a triple term, and says which formats carry one', () => {
  const quads = holos.parse('<urn:ex:a> <urn:ex:said> <<( <urn:ex:s> <urn:ex:p> <urn:ex:o> )>> .', 'ntriples', undefined).quads;
  assert.throws(() => holos.serialize(quads, 'jsonld', undefined), /JSON-LD has no syntax.*turtle/);
  const s = new holos.Store();
  try {
    s.addAll(quads);
    assert.throws(() => s.dump('jsonld'), /JSON-LD has no syntax/);
  } finally {
    s.free?.();
  }
});

check('loads JSON-LD', () => {
  const s = new holos.Store();
  try {
    const n = s.load('{"@id": "urn:ex:a", "urn:ex:p": [{"@value": "x"}]}', 'jsonld', undefined);
    assert.strictEqual(n, 1);
    assert.strictEqual(s.query('SELECT ?o WHERE { <urn:ex:a> <urn:ex:p> ?o }', undefined)[0].o.value, 'x');
    assert.ok(s.dump('jsonld').includes('urn:ex:a'));
  } finally {
    s.free?.();
  }
});

check('sparqlAlgebra writes a query or an update as SSE, and refuses what is neither', () => {
  assert.strictEqual(holos.sparqlAlgebra('SELECT ?s WHERE { ?s ?p ?o }', undefined),
    '(project (?s) (bgp (triple ?s ?p ?o)))');
  const optional = holos.sparqlAlgebra('SELECT * WHERE { ?s <urn:a> ?a OPTIONAL { ?s <urn:b> ?b } }', undefined);
  assert.ok(optional.includes('(leftjoin'), optional);
  assert.ok(holos.sparqlAlgebra('INSERT DATA { <urn:s> <urn:p> 1 }', undefined).startsWith('(update'));
  assert.ok(holos.sparqlAlgebra('SELECT * WHERE { <s> ?p ?o }', 'http://example.org/').includes('<http://example.org/s>'));
  assert.throws(() => holos.sparqlAlgebra('SELECT ?s WHERE { ?s ?p }', undefined), /SPARQL syntax error/);
});

console.log(failures === 0 ? '\nall checks passed' : `\n${failures} check(s) failed`);
process.exit(failures === 0 ? 0 : 1);
