// The TypeScript declarations in pkg-node/holos_wasm.d.ts, checked by compiling this file
// with `tsc --noEmit --strict` (pwin/SemopsSystem#100). It is not run: the smoke test checks
// the values themselves, and this checks that what the .d.ts says about them holds as a
// TypeScript host uses them.

import { parse, serialize, sparqlAlgebra, Store } from "../pkg-node/holos_wasm";
import type {
  EntailReport,
  FederatedPass,
  ParseResult,
  Quad,
  QueryResult,
  Term,
  UpdateReport,
} from "../pkg-node/holos_wasm";

// parse: quads, prefixes and errors, typed.
const parsed: ParseResult = parse('<urn:a> <urn:p> "x"@en .', "turtle", undefined);
const quad: Quad = parsed.quads[0];
const firstError: number = parsed.errors[0]?.line ?? 0;
const exPrefix: string | undefined = parsed.prefixes["ex"];

// A term narrows on termType, as rdf-js terms do.
const object: Term = quad.object;
if (object.termType === "Literal") {
  const language: string = object.language;
  const direction: "" | "ltr" | "rtl" = object.direction;
  const datatype: string = object.datatype.value;
} else if (object.termType === "Quad") {
  // A triple term: its parts are terms in their own right.
  const inner: string = object.subject.value;
}
const graph: "NamedNode" | "BlankNode" | "DefaultGraph" = quad.graph.termType;

// Output terms are plain data, without rdf-js's equals.
// @ts-expect-error: there is no equals to call
quad.subject.equals(quad.subject);

// What comes out goes back in, as an array or any iterable.
const store = new Store();
const added: number = store.addAll(parsed.quads);
store.addAll(new Set(parsed.quads));

// And so does any object of rdf-js shape: N3.js's terms are classes with getters.
class N3LikeNamedNode {
  constructor(private readonly id: string) {}
  get termType(): "NamedNode" {
    return "NamedNode";
  }
  get value(): string {
    return this.id;
  }
  equals(other: unknown): boolean {
    return other === this;
  }
}
const a = new N3LikeNamedNode("urn:a");
const p = new N3LikeNamedNode("urn:p");
store.add({ subject: a, predicate: p, object: { termType: "Literal", value: "1" } });
const matched: Quad[] = store.match(a, undefined, null, undefined);
const subjects: string[] = store.subjects(p, undefined, undefined).map((t) => t.value);
const predicates: "NamedNode"[] = store.predicates(a, undefined, undefined).map((t) => t.termType);
const objects: Term[] = store.objects(a, p, undefined);
const one: Term | undefined = store.value(a, p, undefined, undefined);
const members: Term[] = store.items(a, undefined);
const graphs: string[] = store.namedGraphs().map((t) => t.value);
const document: string = serialize(matched, "turtle", { ex: "urn:ex:" });

// query: narrow ASK, CONSTRUCT and SELECT apart.
const result: QueryResult = store.query("SELECT * WHERE { ?s ?p ?o }", undefined);
if (typeof result === "boolean") {
  const asked: boolean = result;
} else if (result.length > 0 && typeof result[0] === "string") {
  const triples = result as string[];
} else if ("variables" in result) {
  const variables: string[] = result.variables;
  const s: Term | undefined = result[0]?.["s"];
}
const pass: FederatedPass = store.queryFederated("ASK {}", undefined);
const endpoints: string[] = pass.pending.map((r) => r.endpoint);

// update and entail reports.
const update: UpdateReport = store.update("INSERT DATA { <urn:a> <urn:p> <urn:o> }", undefined);
const changed: number = update.inserted + update.deleted + update.graphsCreated;
const entailed: EntailReport = store.entail("owl-rl", undefined, undefined);
const clashTerms: Term[] = entailed.inconsistencies.flatMap((i) => i.terms);

// A query's algebra, in SSE.
const sse: string = sparqlAlgebra("SELECT * WHERE { ?s ?p ?o }", undefined);
