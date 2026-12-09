// semops-wasm's TypeScript declarations carry holos-wasm's types through the re-exported
// `Store`, `parse` and `serialize` (pwin/SemopsSystem#100). Compiled with
// `tsc --noEmit --strict`, not run; holos-wasm/tests/types.ts checks the types in full.

import { parse, serialize, Store } from "../pkg-node/semops_wasm";
import type { EntailReport, ParseResult, Quad, QueryResult, Term } from "../pkg-node/semops_wasm";

const parsed: ParseResult = parse("<urn:a> <urn:p> <urn:o> .", "turtle", undefined);
const store = new Store();
const added: number = store.addAll(parsed.quads);
const matched: Quad[] = store.match(undefined, undefined, undefined, undefined);
const objects: Term[] = matched.map((q) => q.object);
const result: QueryResult = store.query("ASK {}", undefined);
const entailed: EntailReport = store.entail("owl-rl", undefined, undefined);
const text: string = serialize(matched, "nquads", undefined);
