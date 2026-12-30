#!/usr/bin/env node
//
// The combined module, run in Node: the store, the SHACL engine and the quality checks from
// one require().
//
//   node crates/semops-wasm/build.mjs nodejs
//   node crates/semops-wasm/tests/smoke.cjs
//
// As holos-wasm's smoke test says, the faults that matter here compile for
// wasm32-unknown-unknown and fail only when called (threads, clocks), so only running the
// module in a real host checks them.
'use strict';

const path = require('node:path');
const assert = require('node:assert');

const PKG = path.join(__dirname, '..', 'pkg-node', 'semops_wasm.js');
let semops;
try {
  semops = require(PKG);
} catch (err) {
  console.error(`could not load ${PKG}`);
  console.error('build it first: node crates/semops-wasm/build.mjs nodejs');
  console.error(String(err).split('\n')[0]);
  process.exit(2);
}

const DATA = `
@prefix ex: <https://example.org/> .
ex:inkwell a ex:Shop ; ex:staff 3 .
ex:bookwyrm a ex:Shop ; ex:staff 0 .
`;

const SHAPES = `
@prefix ex: <https://example.org/> .
@prefix sh: <http://www.w3.org/ns/shacl#> .
ex:ShopShape a sh:NodeShape ; sh:targetClass ex:Shop ;
  sh:property [ sh:path ex:staff ; sh:minInclusive 1 ] .
`;

const ONTOLOGY = `
@prefix owl:  <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix ex:   <https://example.org/o#> .
<https://example.org/o> a owl:Ontology .
ex:Shop a owl:Class .
ex:Bookshop rdfs:subClassOf ex:Shop .
ex:sells a owl:ObjectProperty ; rdfs:domain ex:Shop ; rdfs:range ex:Undeclared .
`;

let passed = 0;
function test(name, fn) {
  fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

test('the version is the workspace release', () => {
  assert.match(semops.version(), /^\d+\.\d+\.\d+/);
});

test('the store loads Turtle and answers SPARQL', () => {
  const store = new semops.Store();
  assert.strictEqual(store.loadTurtle(DATA, undefined), 4);
  const rows = store.query(
    'SELECT ?s WHERE { ?s <https://example.org/staff> ?n FILTER(?n > 0) }', undefined);
  assert.strictEqual(rows.length, 1);
  // NOW() reaches the JavaScript clock rather than panicking.
  assert.strictEqual(store.query('ASK { FILTER(YEAR(NOW()) > 2000) }', undefined), true);
});

test('the SHACL engine validates', () => {
  const report = semops.validateTurtle(DATA, SHAPES, undefined);
  assert.strictEqual(report.conforms, false);
  assert.strictEqual(report.length, 1);
  const validator = semops.Validator.fromTurtle(SHAPES, undefined);
  const fixed = validator.validateTurtle(DATA.replace('ex:staff 0', 'ex:staff 2'), undefined);
  assert.strictEqual(fixed.conforms, true);
  assert.ok(semops.rdfsClosure(SHAPES, undefined).length > 0);
});

test('the quality checks run', () => {
  const checks = semops.listChecks();
  assert.strictEqual(checks.length, 61);
  assert.ok(checks.every((c) => c.id && c.title && c.defaultSeverity));
  // Each check says how check() runs it; some only the suite or the extension runs.
  const byId = Object.fromEntries(checks.map((c) => [c.id, c]));
  assert.ok(byId['STR-001'].sparql && byId['STR-001'].shacl && byId['STR-001'].runs);
  assert.strictEqual(byId['VOC-001'].native, 'vocabulary');
  assert.ok(byId['TQL-004'].runs && byId['TQL-004'].withQueries);
  assert.strictEqual(checks.filter((c) => c.runs).length, 61);
  assert.strictEqual(checks.filter((c) => c.withData).length, 5);
  assert.deepStrictEqual(checks.filter((c) => c.withQueries).map((c) => c.id), ['TQL-001', 'TQL-002', 'TQL-003', 'TQL-004', 'TQL-005']);
  const run = semops.check(ONTOLOGY, 'turtle', 'both', undefined);
  assert.strictEqual(run.complete, true, JSON.stringify(run.failed));
  assert.ok(run.findings.length > 0, 'an undeclared range class and unlabelled terms');
  const ids = new Set(run.findings.map((f) => f.checkId));
  assert.ok([...ids].some((id) => id && id.length > 0));
  assert.ok(run.findings.every((f) => ['Violation', 'Warning', 'Info'].includes(f.severity)));
  // A severity set per check applies to that check's findings, and to no other check's.
  const first = run.findings[0];
  const lowered = semops.check(ONTOLOGY, 'turtle', 'both', undefined, { [first.checkId]: 'Info' });
  const mine = lowered.findings.filter((f) => f.checkId === first.checkId);
  assert.ok(mine.length > 0 && mine.every((f) => f.severity === 'Info'));
  const others = (r) => r.findings.filter((f) => f.checkId !== first.checkId).map((f) => f.severity);
  assert.deepStrictEqual(others(lowered).sort(), others(run).sort());
  // TriG's named graphs are each finding's origins (decision 0017); one graph gives none.
  assert.ok(run.findings.every((f) => f.origins === undefined && f.basis === undefined));
  const modules = `@prefix : <https://example.org/m#> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
<https://example.org/core/1.0> { :Person a owl:Class ; rdfs:label "Person"@en . }
<https://example.org/hr/1.0> { :Employee a owl:Class ; rdfs:label "employee " . }`;
  const sty = semops.check(modules, 'trig').findings.find((f) => f.checkId === 'STY-003');
  assert.deepStrictEqual(sty.origins, ['https://example.org/hr/1.0']);
  assert.strictEqual(sty.basis, 'triple');
  // TARQL queries, by file name, are reviewed beside the ontology: TQL-004 says where.
  const query = `prefix ex: <https://example.org/>
CONSTRUCT { ?holder_IRI a ex:Holder }
WHERE { BIND(CONCAT("ex:_Holder_", ?id) AS ?holder_IRI) }`;
  const tarql = semops.check(ONTOLOGY, 'turtle', 'both', undefined, undefined, { 'holders.rq': query });
  assert.strictEqual(tarql.complete, true, JSON.stringify(tarql.failed));
  const tql004 = tarql.findings.find((f) => f.checkId === 'TQL-004');
  assert.strictEqual(tql004.sourceFile, 'holders.rq');
  assert.strictEqual(tql004.line, 3);
  assert.ok(run.findings.every((f) => f.sourceFile === undefined && f.line === undefined));
});

// The geometry functions are the engine's, so this checks they cross to wasm32 and that
// the corrections to spargeo's answers are in the module the browser gets.
// holos-wasm's graph API, under the same names here: parse and serialize without a store,
// and the Store's own reads. Its full checks are in holos-wasm's smoke test.
test('diff, repair and prefixAlignment answer as the command does', () => {
  const v1 = '@prefix ex: <https://example.org/> . @prefix owl: <http://www.w3.org/2002/07/owl#> . ex:A a owl:Class . ex:B a owl:Class .';
  const v2 = '@prefix ex: <https://example.org/> . @prefix owl: <http://www.w3.org/2002/07/owl#> . ex:A a owl:Class .';
  const d = semops.diff(v1, v2, 'turtle');
  assert.strictEqual(d.bump, 'major');
  assert.strictEqual(d.removed_classes.length, 1, JSON.stringify(d.removed_classes));
  assert.ok(d.text.includes('Suggested version bump'), d.text);
  assert.strictEqual(semops.diff(v1, v1).bump, 'none');
  // A class with no label: a repair adds one, appended to the Turtle as it was.
  const r = semops.repair(v1, 'turtle', { language: 'en' });
  assert.ok(Array.isArray(r.repairs) && typeof r.rewritten === 'boolean');
  if (r.repairs.length && !r.rewritten) assert.ok(r.text.startsWith(v1), r.text);
  assert.throws(() => semops.repair(v1, 'turtle', { redundantEquivalencePolicy: 'neither' }));
  const a = semops.prefixAlignment(
    { 'q.rq': 'PREFIX ex: <https://example.org/other#>\nCONSTRUCT { ?s a ex:Thing } WHERE { BIND(IRI(?id) AS ?s) }' },
    { 'onto.ttl': '@prefix ex: <https://example.org/> . ex:Thing a <http://www.w3.org/2002/07/owl#Class> .' },
  );
  assert.strictEqual(a.is_clean, false);
  assert.strictEqual(a.prefix_misalignments[0].kind, 'namespace_mismatch', JSON.stringify(a));
  assert.ok(a.text.length > 0);
});

test('parse, serialize and the Store graph API are this package\'s too', () => {
  const { quads, prefixes, errors } = semops.parse(DATA, 'turtle', undefined);
  assert.strictEqual(quads.length, 4);
  assert.deepStrictEqual(Object.keys(prefixes), ['ex']);
  assert.strictEqual(errors.length, 0);
  const text = semops.serialize(quads, 'turtle', prefixes);
  assert.ok(text.includes('ex:inkwell'), text);
  // Nested for reading (#165): a blank node used once in place, a list as a list.
  const nested = semops.parse('@prefix ex: <https://example.org/> . ex:s ex:p [ ex:q ( 1 2 ) ] .', 'turtle', undefined);
  const pretty = semops.serialize(nested.quads, 'turtle', nested.prefixes, { pretty: true });
  assert.ok(pretty.includes('ex:s ex:p [ ex:q ( 1 2 ) ] .'), pretty);
  assert.ok(!semops.serialize(nested.quads, 'turtle', nested.prefixes).includes('[ ex:q'), 'the default is unchanged');
  const nestedStore = new semops.Store();
  nestedStore.addAll(nested.quads);
  assert.ok(nestedStore.serialize('turtle', nested.prefixes, { pretty: true }).includes('( 1 2 )'));
  nestedStore.free();
  const store = new semops.Store();
  assert.strictEqual(store.addAll(quads), 4);
  const shops = store.subjects(undefined, { termType: 'NamedNode', value: 'https://example.org/Shop' }, undefined);
  assert.deepStrictEqual(shops.map((t) => t.value).sort(), ['https://example.org/bookwyrm', 'https://example.org/inkwell']);
  store.free();
});

const OWL_SHAPES = `@prefix ex: <https://example.org/> . @prefix sh: <http://www.w3.org/ns/shacl#> .
ex:PersonShape a sh:NodeShape ; sh:targetClass ex:Person ;
  sh:property [ sh:path ex:name ; sh:minCount 1 ] .`;
const OWL_DATA = `@prefix ex: <https://example.org/> . @prefix owl: <http://www.w3.org/2002/07/owl#> .
ex:Human owl:equivalentClass ex:Person . ex:bob a ex:Human .`;

// The SHACL engine validates against the OWL 2 RL closure HOLOS computes: here through
// owl:equivalentClass, which RDFS knows nothing of.
test('SHACL validates against the OWL 2 RL closure', () => {
  const validator = semops.Validator.fromTurtle(OWL_SHAPES, undefined);
  assert.ok(validator.validateTurtle(OWL_DATA, undefined, 'rdfs').conforms);
  const report = validator.validateTurtle(OWL_DATA, undefined, 'owl-rl');
  assert.ok(!report.conforms);
  assert.strictEqual(report.results.length, 1);
  assert.strictEqual(report.results[0].focusNode, 'https://example.org/bob');
});

test('GeoSPARQL runs, with the engine\'s corrections', () => {
  const store = new semops.Store();
  const value = (expression) => store.query(
    'PREFIX geo: <http://www.opengis.net/ont/geosparql#> '
    + 'PREFIX geof: <http://www.opengis.net/def/function/geosparql/> '
    + `SELECT ?r WHERE { BIND((${expression}) AS ?r) }`, undefined)[0].r.value;
  const wkt = (text) => `"${text}"^^geo:wktLiteral`;
  const square = wkt('POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))');
  // Inside the square, sharing two of its edges: within it, but not Egenhofer-inside it.
  const corner = wkt('POLYGON((0 0, 0.5 0, 0.5 0.5, 0 0.5, 0 0))');
  assert.strictEqual(value(`geof:sfWithin(${corner}, ${square})`), 'true');
  assert.strictEqual(value(`geof:ehInside(${corner}, ${square})`), 'false');
  assert.strictEqual(value(`geof:isSimple(${wkt('LINESTRING(0 0, 1 1, 1 0, 0 1)')})`), 'false');
  assert.strictEqual(value(`geof:coordinateDimension(${wkt('POINT Z(1 2 3)')})`), '3');
  store.free();
});

test('owlProfile() says which OWL 2 profiles a graph is in', () => {
  const report = semops.owlProfile(`@prefix : <http://example.com/> .
    @prefix owl: <http://www.w3.org/2002/07/owl#> . @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
    :p a owl:ObjectProperty . :A a owl:Class . :B a owl:Class .
    :p rdfs:domain [ a owl:Class ; owl:unionOf ( :A :B ) ] .`);
  assert.strictEqual(report.profiles.DL.inProfile, true);
  for (const name of ['EL', 'QL', 'RL']) {
    assert.strictEqual(report.profiles[name].inProfile, false);
    assert.strictEqual(report.profiles[name].violations.length, 1);
    assert.match(report.profiles[name].violations[0].axiom, /^ObjectPropertyDomain\(/);
  }
  assert.strictEqual(report.unparsed, 0);
  assert.throws(() => semops.owlProfile(':a :b'), /./);
});

test('owlClassify() classifies a graph as OWL 2 EL', () => {
  const c = semops.owlClassify(`@prefix : <http://example.com/> .
    @prefix owl: <http://www.w3.org/2002/07/owl#> . @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
    :hasChild a owl:ObjectProperty . :Person a owl:Class . :Woman a owl:Class ; rdfs:subClassOf :Person .
    :Parent a owl:Class ; owl:equivalentClass [ a owl:Class ; owl:intersectionOf ( :Person
      [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] ) ] .
    :Mother a owl:Class ; rdfs:subClassOf :Woman ,
      [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] .`);
  assert.strictEqual(c.consistent, true);
  assert.strictEqual(c.complete, true);
  assert.strictEqual(c.classesComplete, true);
  assert.deepStrictEqual(c.superclasses['http://example.com/Mother'],
    ['http://example.com/Parent', 'http://example.com/Woman']);
});

test('owlBounds() gives both bounds and a query\'s certain and undecided answers', () => {
  const text = `@prefix : <http://example.com/> .
    @prefix owl: <http://www.w3.org/2002/07/owl#> . @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
    :locatedIn a owl:ObjectProperty ; rdfs:domain [ a owl:Class ; owl:unionOf ( :Bookshop :Publisher ) ] .
    :Bookshop a owl:Class . :Publisher a owl:Class . :Bookshop owl:disjointWith :Publisher .
    :x :locatedIn :town . :y a :Bookshop ; :locatedIn :town .`;
  const b = semops.owlBounds(text, undefined,
    'PREFIX : <http://example.com/> SELECT ?x ?c WHERE { ?x a ?c ; :locatedIn :town }', undefined);
  assert.strictEqual(b.consistency, 'consistent');
  assert.strictEqual(b.exact, false);
  assert.deepStrictEqual(b.lower.classes, [['http://example.com/y', 'http://example.com/Bookshop']]);
  assert.deepStrictEqual(b.query.certain, [{ x: '<http://example.com/y>', c: '<http://example.com/Bookshop>' }]);
  assert.strictEqual(b.query.undecided.length, 2);
  assert.throws(() => semops.owlBounds(text, undefined, 'SELECT * WHERE { ?s ?p ?o } LIMIT 1', undefined),
    /LIMIT or OFFSET is not monotone/);
});

test('sparqlAlgebra, from holos-wasm, writes a query\'s algebra as SSE', () => {
  assert.strictEqual(semops.sparqlAlgebra('SELECT ?s WHERE { ?s ?p ?o }', undefined),
    '(project (?s) (bgp (triple ?s ?p ?o)))');
  assert.throws(() => semops.sparqlAlgebra('not sparql', undefined), /SPARQL syntax error/);
});

test('a bad name is an error, not a silent default', () => {
  assert.throws(() => semops.check(ONTOLOGY, 'yaml', undefined, undefined), /unknown RDF format/);
  assert.throws(() => semops.check(ONTOLOGY, undefined, 'owl', undefined), /unknown engine/);
  assert.throws(() => semops.check(ONTOLOGY, 'turtle', 'both', undefined, { 'NOPE-001': 'Info' }), /is not a check in this registry/);
  assert.throws(() => semops.check(ONTOLOGY, 'turtle', 'both', undefined, { 'VOC-001': 'Fatal' }), /'Fatal' is not a severity/);
});

console.log(`\n${passed} passed`);
