// semops-wasm's TypeScript declarations carry holos-wasm's types through the re-exported
// `Store`, `parse` and `serialize` (pwin/SemopsSystem#100), and type its own results and the
// validator's (#117). Compiled with `tsc --noEmit --strict`, not run;
// holos-wasm/tests/types.ts checks the store's types in full.

import {
  check,
  diff,
  listChecks,
  owlBounds,
  owlClassify,
  owlProfile,
  parse,
  prefixAlignment,
  repair,
  serialize,
  Store,
  sparqlAlgebra,
  validateTurtle,
} from "../pkg-node/semops_wasm";
import type {
  AlignmentReport,
  BoundsReport,
  CheckInfo,
  CheckReport,
  Classification,
  DiffReport,
  EntailReport,
  Finding,
  ParseResult,
  ProfileReport,
  Quad,
  QueryResult,
  RepairReport,
  Severity,
  Term,
  ValidationResult,
} from "../pkg-node/semops_wasm";

const parsed: ParseResult = parse("<urn:a> <urn:p> <urn:o> .", "turtle", undefined);
const store = new Store();
const added: number = store.addAll(parsed.quads);
const matched: Quad[] = store.match(undefined, undefined, undefined, undefined);
const objects: Term[] = matched.map((q) => q.object);
const result: QueryResult = store.query("ASK {}", undefined);
const entailed: EntailReport = store.entail("owl-rl", undefined, undefined);
const text: string = serialize(matched, "nquads", undefined);
const pretty: string = serialize(matched, "turtle", { ex: "urn:ex:" }, { pretty: true });
const prettyStore: string = store.serialize("turtle", undefined, { pretty: true });
const sse: string = sparqlAlgebra("SELECT * WHERE { ?s ?p ?o }", undefined);
const versions: DiffReport = diff("<urn:a> a <urn:C> .", "<urn:a> a <urn:C> .", "turtle");
const bump: "major" | "minor" | "patch" | "none" = versions.bump;
const repaired: RepairReport = repair("<urn:a> a <urn:C> .", "turtle", { checks: ["DOC-001"] });
const repairedPlain: RepairReport = repair("<urn:a> a <urn:C> .", undefined);
const alignment: AlignmentReport = prefixAlignment({ "q.rq": "CONSTRUCT {} WHERE {}" }, { "o.ttl": "" });
const clean: boolean = alignment.is_clean && repaired.rewritten && repairedPlain.repairs.length >= 0 && bump !== undefined;

// The quality checks.
const report: CheckReport = check("<urn:a> <urn:p> <urn:o> .", "turtle", "both", undefined, {
  "VOC-001": "Warning",
});
const first: Finding | undefined = report.findings[0];
const severity: Severity | undefined = first?.severity;
const checkId: string | undefined = first?.checkId;
const complete: boolean = report.complete;
const checks: CheckInfo[] = listChecks();
const native: (string | undefined)[] = checks.map((c) => c.native);
const notRun: (string | undefined)[] = checks.map((c) => c.notRun);
const withQueries: boolean[] = checks.map((c) => c.withQueries);
// TARQL queries by file name; each finding may say where it is.
const tarql: CheckReport = check("", "turtle", "both", undefined, undefined, { "q.rq": "CONSTRUCT {} WHERE {}" });
const place: [string | undefined, number | undefined] = [tarql.findings[0]?.sourceFile, tarql.findings[0]?.line];
// @ts-expect-error "Fatal" is not a severity
check("", undefined, undefined, undefined, { "VOC-001": "Fatal" });

// The validator's results.
const results: ValidationResult[] = validateTurtle("", "", undefined).results;
const focus: string[] = results.map((r) => r.focusNode);
const paths: (string | undefined)[] = results.map((r) => r.path);

// The OWL functions.
const profile: ProfileReport = owlProfile("", undefined, undefined);
const inDl: boolean = profile.profiles.DL.inProfile;
const classified: Classification = owlClassify("", undefined, undefined);
const supers: string[] | undefined = classified.superclasses["urn:A"];
const classesDecided: boolean = classified.classesComplete;
const bounds: BoundsReport = owlBounds("", undefined, "SELECT * WHERE { ?s ?p ?o }", undefined);
const consistency: "consistent" | "inconsistent" | "unknown" = bounds.consistency;
const certain: Record<string, string>[] | boolean | undefined = bounds.query?.certain;
const undecided: [string, string][] = bounds.undecided.classes;
