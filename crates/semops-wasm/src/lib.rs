//! SemOps System for WebAssembly.
//!
//! One module holds the toolchain a browser or Node can run:
//!
//! - HOLOS's in-memory store and SPARQL 1.2 engine: `Store`, `parse`, `serialize` and
//!   `sparqlAlgebra` (a query's algebra in SSE), from holos-wasm.
//! - The SHACL engine: `Validator`, `Report`, `validateTurtle` and `rdfsClosure`, from
//!   shacl-wasm.
//! - The 61 ontology quality checks: [`check`] and [`list_checks`] (`listChecks`), which run
//!   on both engines, as `semops check` does.
//! - The OWL 2 profile report: [`owl_profile`] (`owlProfile`), as `semops profile` gives it.
//! - OWL 2 EL classification: [`owl_classify`] (`owlClassify`), as `semops classify` gives it.
//! - The OWL 2 bounds, and a query's answers over them: [`owl_bounds`] (`owlBounds`), as
//!   `semops bounds` gives them.
//!
//! The classes and functions of holos-wasm and shacl-wasm keep their names and signatures,
//! so code written against either moves here by changing its import. The two engines share
//! one copy of the RDF model, parsers and SPARQL evaluator, where two packages carried two.

use oxrdf::Triple;
use oxrdfio::{RdfFormat, RdfParser};
use semops_checks::run::{self, Engine};
use serde::Serialize;
use wasm_bindgen::prelude::*;

pub use holos_wasm::{Store, parse, serialize, sparql_algebra};
pub use shacl_wasm::{Report, Validator, rdfs_closure_turtle, validate_turtle_once};

/// Installs the panic hook, for both engines, when the module is instantiated.
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
}

/// The SemOps System release this module was built from.
#[wasm_bindgen]
#[must_use]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

fn error(message: impl std::fmt::Display) -> JsValue {
    JsError::new(&message.to_string()).into()
}

/// The RDF syntax a name stands for: the names holos-wasm and the Python bindings accept.
fn format_by_name(name: &str) -> Result<RdfFormat, JsValue> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "turtle" | "ttl" => RdfFormat::Turtle,
        "ntriples" | "nt" | "n-triples" => RdfFormat::NTriples,
        "trig" => RdfFormat::TriG,
        "nquads" | "nq" | "n-quads" => RdfFormat::NQuads,
        "rdfxml" | "rdf" | "xml" => RdfFormat::RdfXml,
        "n3" => RdfFormat::N3,
        "jsonld" | "json-ld" => RdfFormat::JsonLd {
            profile: oxrdfio::JsonLdProfileSet::empty(),
        },
        other => {
            return Err(error(format!(
                "unknown RDF format {other:?}; expected turtle, ntriples, trig, nquads, \
                 rdfxml, n3 or jsonld"
            )));
        }
    })
}

fn engine_by_name(name: &str) -> Result<Engine, JsValue> {
    match name {
        "both" => Ok(Engine::Both),
        "sparql" => Ok(Engine::Sparql),
        "shacl" => Ok(Engine::Shacl),
        other => Err(error(format!(
            "unknown engine {other:?}; expected both, sparql or shacl"
        ))),
    }
}

/// The shapes [`check`], [`list_checks`] and the OWL functions return, for TypeScript
/// (pwin/SemopsSystem#117). wasm-bindgen can only call a `JsValue` `any`; the functions name
/// these with `unchecked_return_type`, and the JavaScript is unchanged.
#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = r#"
/** A check's severity. */
export type Severity = "Violation" | "Warning" | "Info";

/** One finding of `check()`. */
export interface Finding {
  checkId: string | undefined;
  category: string | undefined;
  title: string | undefined;
  severity: Severity;
  /** What the check declared, when `check()`'s `severity` moved it; absent otherwise. */
  declaredSeverity?: Severity;
  focusNode: string;
  focusIsBlank: boolean;
  path: string | undefined;
  value: string | undefined;
  message: string;
  remediation: string | undefined;
  sources: string[];
  /**
   * The named graphs what the finding rests on came from, in TriG or N-Quads input; absent
   * when unknown, or when every triple came from one graph.
   */
  origins?: string[];
  /**
   * What `origins` were taken from: the asserted premises of the OWL 2 RL contradiction
   * behind REA-005 or REA-006, the triples of the axiom outside a profile (REA-010 to
   * REA-012), the finding's own triple, or its focus node's description.
   */
  basis?: "premises" | "axiom" | "triple" | "focus";
  /** The file the finding is in, where the check knows: the TARQL checks' query files. */
  sourceFile?: string;
  /** The line in `sourceFile`, from 1. */
  line?: number;
}

/** A portable query that did not run: its check found nothing, which is not passing. */
export interface FailedQuery {
  checkId: string;
  error: string;
}

/** What `check()` returns. `complete` is false when any query is in `failed`. */
export interface CheckReport {
  findings: Finding[];
  failed: FailedQuery[];
  complete: boolean;
}

/** A check in the registry, as `listChecks()` gives it. */
export interface CheckInfo {
  id: string;
  category: string;
  metric: string;
  defaultSeverity: Severity;
  title: string;
  description: string;
  remediation: string;
  sparql: boolean;
  shacl: boolean;
  /** The source name of the native code that runs the check; undefined when none does. */
  native: string | undefined;
  withData: boolean;
  /** The check reads TARQL query files, and runs when `check()` is given `queries`. */
  withQueries: boolean;
  runs: boolean;
  /** Why nothing runs the check; undefined when something does. */
  notRun: string | undefined;
}

/** One violation of an OWL 2 profile, or a note, in `owlProfile()`'s report. */
export interface ProfileViolation {
  rule: string;
  message: string;
  /** The axiom, in the functional-style syntax. */
  axiom?: string;
  /** The triples concerned, as N-Triples, when there is no axiom to name. */
  triples?: string[];
}

/** What `owlProfile()` returns. */
export interface ProfileReport {
  profiles: Record<"DL" | "EL" | "QL" | "RL", { inProfile: boolean; violations: ProfileViolation[] }>;
  expressivity: string;
  notes: ProfileViolation[];
  triples: number;
  axioms: number;
  logicalAxioms: number;
  unparsed: number;
}

/** What `owlClassify()` returns. */
export interface Classification {
  consistent: boolean;
  complete: boolean;
  /** Whether the answers about the classes are complete; reasons about individuals alone leave them so. */
  classesComplete: boolean;
  incomplete: string[];
  ignoredAxioms: string[];
  /** Each class's direct named superclasses. */
  superclasses: Record<string, string[]>;
  equivalents: string[][];
  unsatisfiable: string[];
  /** Each named individual's direct types. */
  types: Record<string, string[]>;
}

/** One bound's model in `owlBounds()`'s report. */
export interface BoundModel {
  facts: number;
  /** `[individual, class]` pairs. */
  classes: [string, string][];
  /** `[subject, property, object]` triples. */
  properties: [string, string, string][];
  same: string[][];
  contradiction: string | undefined;
}

/** What `owlBounds()` returns. */
export interface BoundsReport {
  consistency: "consistent" | "inconsistent" | "unknown";
  exact: boolean;
  upperComplete: boolean;
  lower: BoundModel;
  upper: BoundModel;
  undecided: { classes: [string, string][]; properties: [string, string, string][] };
  notes: string[];
  /** A query's answers: rows of N-Triples terms for a SELECT, or booleans for an ASK. */
  query?:
    | { variables: string[]; certain: Record<string, string>[]; undecided: Record<string, string>[] }
    | { certain: boolean; possible: boolean };
}

/** A version claim the change does not bear out. */
export interface VersionClaim { kind: string; message: string }

/**
 * What `diff()` returns: the Ontology Quality Suite's `diff.json`, with its field names. Each
 * kind of change is a list; `bump` is the suggested bump.
 */
export interface DiffReport {
  old: string;
  new: string;
  bump: "major" | "minor" | "patch" | "none";
  added_classes: unknown[];
  removed_classes: unknown[];
  added_properties: unknown[];
  removed_properties: unknown[];
  added_subclass_edges: unknown[];
  removed_subclass_edges: unknown[];
  added_disjoint_pairs: unknown[];
  removed_disjoint_pairs: unknown[];
  added_equivalent_classes: unknown[];
  removed_equivalent_classes: unknown[];
  added_equivalent_properties: unknown[];
  removed_equivalent_properties: unknown[];
  added_characteristics: unknown[];
  removed_characteristics: unknown[];
  narrowed_domain: unknown[];
  widened_domain: unknown[];
  narrowed_range: unknown[];
  widened_range: unknown[];
  changed_annotation_terms: unknown[];
  version_claims: VersionClaim[];
  /** The report as `semops diff` prints it. */
  text: string;
}

/** What `repair()` takes beside the document. Each has the command's default. */
export interface RepairOptions {
  /** Repair only these checks' findings; the default is every check with a repair. */
  checks?: string[];
  /** The language tag of labels a repair adds: "en". */
  language?: string;
  /** The owl:versionInfo a repair adds: "0.1.0". */
  versionInfo?: string;
  /** The base IRI of an owl:Ontology a repair declares. */
  ontologyBase?: string;
  /** Which axiom LOG-003's repair keeps. */
  redundantEquivalencePolicy?: "keepEquivalentClass" | "keepSubClassOf";
}

/** One repair `repair()` made. */
export interface Repair {
  check_id: string;
  title: string;
  focus_node: string;
  kind: "insert" | "replace";
  /** How many triples it added and removed. */
  added: number;
  removed: number;
  /** The SPARQL Update it ran. */
  update: string;
}

/** What `repair()` returns. */
export interface RepairReport {
  /** The repaired document. */
  text: string;
  /** Whether it was written out whole, losing the original's comments and layout. */
  rewritten: boolean;
  repairs: Repair[];
}

/** What `prefixAlignment()` returns, with the suite's field names. */
export interface AlignmentReport {
  prefix_misalignments: { tarql_file: string; prefix: string; tarql_namespace: string; kind: "namespace_mismatch" | "prefix_name_mismatch" | "undeclared_namespace"; detail: string }[];
  undeclared_terms: { kind: "class" | "property"; term: string; detail: string }[];
  undeclared_iris: { tarql_file: string; iri: string; detail: string }[];
  unparsed_queries: { tarql_file: string; error: string }[];
  is_clean: boolean;
  /** The report as `semops prefix-alignment` prints it. */
  text: string;
}
"#;

/// A finding, as JavaScript sees it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsFinding {
    check_id: Option<String>,
    category: Option<String>,
    title: Option<String>,
    severity: String,
    /// What the check declared, when `severity` moved it; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    declared_severity: Option<String>,
    focus_node: String,
    focus_is_blank: bool,
    path: Option<String>,
    value: Option<String>,
    message: String,
    remediation: Option<String>,
    sources: Vec<String>,
    /// The named graphs what the finding rests on came from; absent when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    origins: Vec<String>,
    /// `triple` or `focus`; absent when there are no origins.
    #[serde(skip_serializing_if = "Option::is_none")]
    basis: Option<&'static str>,
    /// The file the finding is in, where the check knows; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    source_file: Option<String>,
    /// The line in `source_file`; absent when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u64>,
}

/// A portable query that did not run. Its check found nothing, which is not the same as
/// passing, so a caller gating on the result has to see it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsFailure {
    check_id: String,
    error: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsRun {
    findings: Vec<JsFinding>,
    failed: Vec<JsFailure>,
    complete: bool,
}

/// Runs the ontology quality checks over RDF text: an ontology, its data, or both in one
/// document.
///
/// `format` defaults to `turtle`; `engine` is `both` (the default, both formulations
/// merged), `sparql` (the portable queries on HOLOS) or `shacl` (the shapes on the SHACL
/// engine, which misses the checks that have only a query); `base` resolves relative IRIs.
/// `severity`, an object such as `{ "VOC-001": "Violation" }`, sets a check's severity over
/// the registry's default, as `semops check --severity` does. `queries`, an object of TARQL
/// query texts by file name, is reviewed as `semops check --queries` reviews files: TQL-001 to
/// TQL-005 compare the queries' BIND statements across files and with their CONSTRUCT
/// templates, and CNF-001 to CNF-005 check what the templates build against the ontology.
///
/// Returns `{ findings, failed, complete }`. Each finding carries `checkId`, `category`,
/// `title`, `severity` (`Violation`, `Warning` or `Info`), `focusNode`, `focusIsBlank`,
/// `path`, `value`, `message`, `remediation` and `sources`, and `sourceFile` and `line` where
/// the check knows the place in a file, as the TARQL checks do. `failed` lists the queries
/// that did not run, and `complete` is false when there are any.
///
/// # Errors
///
/// If the text does not parse, `format` or `engine` is not one of the names above, or
/// `severity` names a check the registry does not have or a severity other than
/// `Violation`, `Warning` or `Info`.
#[wasm_bindgen(unchecked_return_type = "CheckReport")]
pub fn check(
    text: &str,
    format: Option<String>,
    engine: Option<String>,
    base: Option<String>,
    #[wasm_bindgen(unchecked_param_type = "Record<string, Severity> | null | undefined")]
    severity: JsValue,
    // Optional, so a TypeScript call written before it keeps compiling.
    #[wasm_bindgen(unchecked_optional_param_type = "Record<string, string> | null")]
    queries: JsValue,
) -> Result<JsValue, JsValue> {
    let format = format_by_name(format.as_deref().unwrap_or("turtle"))?;
    let engine = engine_by_name(engine.as_deref().unwrap_or("both"))?;
    let severities = if severity.is_undefined() || severity.is_null() {
        run::Severities::default()
    } else {
        let pairs: std::collections::HashMap<String, String> =
            serde_wasm_bindgen::from_value(severity).map_err(error)?;
        run::Severities::new(semops_checks::Registry::builtin(), pairs).map_err(error)?
    };
    // With the named graphs of TriG or N-Quads as each triple's origins.
    let (triples, origins) =
        run::origins::parse_with_origins(text.as_bytes(), format, base.as_deref())
            .map_err(error)?;
    let queries: Vec<run::tarql::Source> = if queries.is_undefined() || queries.is_null() {
        Vec::new()
    } else {
        let texts: std::collections::BTreeMap<String, String> =
            serde_wasm_bindgen::from_value(queries).map_err(error)?;
        texts
            .into_iter()
            .map(|(path, text)| run::tarql::Source { path, text })
            .collect()
    };
    let mut outcome = run::check_with(
        &triples,
        semops_checks::Registry::builtin(),
        &semops_checks::queries(),
        engine,
    )
    .map_err(error)?;
    if !queries.is_empty() {
        outcome.extend(
            run::tarql::check(
                &queries,
                &triples,
                semops_checks::Registry::builtin(),
                &semops_checks::queries(),
            )
            .map_err(error)?,
        );
    }
    run::attribute(&mut outcome.findings, &origins);
    outcome.set_severities(&severities);
    let complete = outcome.complete();
    let result = JsRun {
        findings: outcome
            .findings
            .into_iter()
            .map(|f| JsFinding {
                check_id: f.check_id,
                category: f.category,
                title: f.title,
                severity: f.severity,
                declared_severity: f.declared_severity,
                focus_node: f.focus_node,
                focus_is_blank: f.focus_is_blank,
                path: f.path,
                value: f.value,
                message: f.message,
                remediation: f.remediation,
                sources: f.sources,
                origins: f.origins,
                basis: f.basis,
                source_file: f.source_file,
                line: f.line,
            })
            .collect(),
        failed: outcome
            .queries
            .into_iter()
            .filter_map(|q| {
                q.error.map(|error| JsFailure {
                    check_id: q.id,
                    error,
                })
            })
            .collect(),
        complete,
    };
    serde_wasm_bindgen::to_value(&result).map_err(error)
}

/// A check in the registry, as JavaScript sees it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsCheck<'a> {
    id: &'a str,
    category: &'a str,
    metric: &'a str,
    default_severity: &'a str,
    title: &'a str,
    description: &'a str,
    remediation: &'a str,
    sparql: bool,
    shacl: bool,
    native: Option<&'static str>,
    with_data: bool,
    with_queries: bool,
    runs: bool,
    not_run: Option<&'static str>,
}

/// The registry's checks, in its order: `{ id, category, metric, defaultSeverity, title,
/// description, remediation, sparql, shacl, native, withData, withQueries, runs, notRun }`
/// each. `withData` checks (CNF-001 to CNF-005) need the data given apart from the ontology,
/// which [`check`], reading one text, cannot do: `semops check --data` and the Python
/// `check(data=...)` run them; they also check what TARQL `queries` build, so [`check`] runs
/// them when it is given those. `withQueries` checks (TQL-001 to TQL-005) run when [`check`]
/// is given TARQL `queries`. The rest say how [`check`] runs it: whether it has a SPARQL and
/// a SHACL formulation, the source name of the native code that runs it under every engine
/// (or `undefined`), and why nothing runs it (or `undefined`). A check that only the Python
/// suite or the VS Code extension ran would have `runs` false; every check in this registry
/// runs, given what it reads.
///
/// # Errors
///
/// Never in practice: only if the registry or its shapes cannot be read, or turned into
/// JavaScript values.
#[wasm_bindgen(js_name = listChecks, unchecked_return_type = "CheckInfo[]")]
pub fn list_checks() -> Result<JsValue, JsValue> {
    let registry = semops_checks::Registry::builtin();
    let coverage = run::coverage(registry).map_err(error)?;
    let checks: Vec<JsCheck<'_>> = registry
        .checks()
        .iter()
        .zip(&coverage)
        .map(|(c, how)| JsCheck {
            id: &c.id,
            category: &c.category,
            metric: &c.metric,
            default_severity: &c.default_severity,
            title: &c.title,
            description: &c.description,
            remediation: &c.remediation,
            sparql: how.sparql,
            shacl: how.shacl,
            native: how.native,
            with_data: how.with_data,
            with_queries: how.with_queries,
            runs: how.runs(),
            not_run: how.not_run,
        })
        .collect();
    serde_wasm_bindgen::to_value(&checks).map_err(error)
}

/// A profile violation, or a note, as JavaScript sees it.
#[derive(Serialize)]
struct JsViolation {
    rule: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    axiom: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    triples: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsProfile {
    in_profile: bool,
    violations: Vec<JsViolation>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsProfileReport {
    profiles: std::collections::BTreeMap<&'static str, JsProfile>,
    expressivity: String,
    notes: Vec<JsViolation>,
    triples: usize,
    axioms: usize,
    logical_axioms: usize,
    unparsed: usize,
}

/// The OWL 2 profile report for RDF text: which of OWL 2 DL, EL, QL and RL it is in, and for
/// each it is not in, which axiom breaks which rule, as `semops profile` reports it.
///
/// `format` defaults to `turtle`; `base` resolves relative IRIs. Returns `{ profiles,
/// expressivity, notes, triples, axioms, logicalAxioms, unparsed }`, where `profiles` maps
/// `DL`, `EL`, `QL` and `RL` to `{ inProfile, violations }` and each violation has `rule`,
/// `message` and, where there is one, the `axiom` in the functional-style syntax (or the
/// `triples` it concerns). EL's, QL's and RL's lists hold only their own rules' violations;
/// their verdicts also need OWL 2 DL. `notes` lists RDF read the way the OWL API reads it,
/// which changes no verdict.
///
/// # Errors
///
/// If the text does not parse, or `format` is not one of the names [`check`] takes.
#[wasm_bindgen(js_name = owlProfile, unchecked_return_type = "ProfileReport")]
pub fn owl_profile(
    text: &str,
    format: Option<String>,
    base: Option<String>,
) -> Result<JsValue, JsValue> {
    let format = format_by_name(format.as_deref().unwrap_or("turtle"))?;
    let mut parser = RdfParser::from_format(format);
    if let Some(base) = base {
        parser = parser.with_base_iri(&base).map_err(error)?;
    }
    let triples = parser
        .for_slice(text.as_bytes())
        .map(|quad| quad.map(Triple::from))
        .collect::<Result<Vec<_>, _>>()
        .map_err(error)?;
    let ontology = holos_owl::read(triples);
    let report = holos_owl::check(&ontology);
    let violation = |v: &holos_owl::Violation| JsViolation {
        rule: v.rule,
        message: v.message.clone(),
        axiom: v.axiom.map(|ix| ontology.axioms[ix].to_string()),
        triples: v
            .triples
            .iter()
            .map(|&i| format!("{} .", ontology.triples[i]))
            .collect(),
    };
    let result = JsProfileReport {
        profiles: holos_owl::Profile::ALL
            .iter()
            .map(|&p| {
                let r = report.get(p);
                (
                    p.short(),
                    JsProfile {
                        in_profile: r.in_profile,
                        violations: r.violations.iter().map(violation).collect(),
                    },
                )
            })
            .collect(),
        expressivity: report.expressivity.clone(),
        notes: report.notes.iter().map(violation).collect(),
        triples: ontology.triples.len(),
        axioms: ontology.axioms.len(),
        logical_axioms: ontology
            .axioms
            .iter()
            .filter(|a| a.axiom.is_logical())
            .count(),
        unparsed: ontology.unparsed.len(),
    };
    to_object(&result)
}

/// A value as a plain JavaScript object: maps become objects, not `Map`s, so that
/// `report.profiles.DL` reads as it does in JSON.
fn to_object(value: &impl Serialize) -> Result<JsValue, JsValue> {
    value
        .serialize(&serde_wasm_bindgen::Serializer::new().serialize_maps_as_objects(true))
        .map_err(error)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsClassification {
    consistent: bool,
    complete: bool,
    classes_complete: bool,
    incomplete: Vec<String>,
    ignored_axioms: Vec<String>,
    superclasses: std::collections::BTreeMap<String, Vec<String>>,
    equivalents: Vec<Vec<String>>,
    unsatisfiable: Vec<String>,
    types: std::collections::BTreeMap<String, Vec<String>>,
}

/// The OWL 2 EL classification of RDF text, as `semops classify` gives it: consequence-based,
/// as ELK classifies.
///
/// `format` defaults to `turtle`; `base` resolves relative IRIs. Returns `{ consistent,
/// complete, classesComplete, incomplete, ignoredAxioms, superclasses, equivalents,
/// unsatisfiable, types }`: `complete` says whether every subsumption that follows was found
/// (it is when the ontology is in OWL 2 EL), `incomplete` why not; `classesComplete` whether
/// the answers about the classes are, whatever is left out about individuals alone;
/// `superclasses` and `types` map each class and named individual to its direct named
/// superclasses and types.
///
/// # Errors
///
/// If the text does not parse, or `format` is not one of the names [`check`] takes.
#[wasm_bindgen(js_name = owlClassify, unchecked_return_type = "Classification")]
pub fn owl_classify(
    text: &str,
    format: Option<String>,
    base: Option<String>,
) -> Result<JsValue, JsValue> {
    let format = format_by_name(format.as_deref().unwrap_or("turtle"))?;
    let mut parser = RdfParser::from_format(format);
    if let Some(base) = base {
        parser = parser.with_base_iri(&base).map_err(error)?;
    }
    let triples = parser
        .for_slice(text.as_bytes())
        .map(|quad| quad.map(Triple::from))
        .collect::<Result<Vec<_>, _>>()
        .map_err(error)?;
    let ontology = holos_owl::read(triples);
    let c = holos_owl::classify(&ontology);
    let names = |v: &[oxrdf::NamedNode]| v.iter().map(|n| n.as_str().to_owned()).collect();
    let map = |pairs: &[(oxrdf::NamedNode, Vec<oxrdf::NamedNode>)]| {
        pairs
            .iter()
            .map(|(k, v)| (k.as_str().to_owned(), names(v)))
            .collect()
    };
    let result = JsClassification {
        consistent: c.consistent,
        complete: c.is_complete(),
        classes_complete: c.classes_complete(),
        incomplete: c.incomplete.clone(),
        ignored_axioms: c
            .ignored
            .iter()
            .map(|&i| ontology.axioms[i].to_string())
            .collect(),
        superclasses: map(&c.superclasses),
        equivalents: c.equivalents.iter().map(|s| names(s)).collect(),
        unsatisfiable: names(&c.unsatisfiable),
        types: map(&c.types),
    };
    to_object(&result)
}

#[derive(Serialize)]
struct JsModel {
    facts: usize,
    classes: Vec<[String; 2]>,
    properties: Vec<[String; 3]>,
    same: Vec<Vec<String>>,
    contradiction: Option<String>,
}

#[derive(Serialize)]
struct JsGap {
    classes: Vec<[String; 2]>,
    properties: Vec<[String; 3]>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum JsAnswers {
    Solutions {
        variables: Vec<String>,
        certain: Vec<std::collections::BTreeMap<String, String>>,
        undecided: Vec<std::collections::BTreeMap<String, String>>,
    },
    Boolean {
        certain: bool,
        possible: bool,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsBounds {
    consistency: &'static str,
    exact: bool,
    upper_complete: bool,
    lower: JsModel,
    upper: JsModel,
    undecided: JsGap,
    notes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    query: Option<JsAnswers>,
}

/// Lower and upper bounds on what RDF text, read as OWL 2 axioms, entails about its
/// individuals, as `semops bounds` gives them, and a query's answers over them.
///
/// The lower bound certainly follows; nothing outside the upper bound follows if the
/// ontology is consistent; what only the upper bound has is undecided. `query`, a monotone
/// SPARQL `SELECT` or `ASK` (no `OPTIONAL`, `MINUS`, `EXISTS`, aggregates, `LIMIT`, `GRAPH` or
/// `SERVICE`), is answered over both. Returns `{ consistency, exact, upperComplete, lower,
/// upper, undecided, notes, query }`: `consistency` is `consistent`, `inconsistent` or
/// `unknown`; `lower` and `upper` hold `classes` (`[individual, class]`), `properties`
/// (`[subject, property, object]`), `same` and `contradiction`; `query` has `certain` and
/// `undecided` rows (each variable's term in N-Triples) for a `SELECT`, or `certain` and
/// `possible` for an `ASK`, and is absent when there is no query or the ontology is
/// inconsistent, which entails every answer.
///
/// # Errors
///
/// If the text or the query does not parse, the query is not monotone, or `format` is not one
/// of the names [`check`] takes.
#[wasm_bindgen(js_name = owlBounds, unchecked_return_type = "BoundsReport")]
pub fn owl_bounds(
    text: &str,
    format: Option<String>,
    query: Option<String>,
    base: Option<String>,
) -> Result<JsValue, JsValue> {
    use holos_owl::Consistency;
    use holos_owl::model::Individual;
    let format = format_by_name(format.as_deref().unwrap_or("turtle"))?;
    let mut parser = RdfParser::from_format(format);
    if let Some(base) = &base {
        parser = parser.with_base_iri(base).map_err(error)?;
    }
    let triples = parser
        .for_slice(text.as_bytes())
        .map(|quad| quad.map(Triple::from))
        .collect::<Result<Vec<_>, _>>()
        .map_err(error)?;
    let ontology = holos_owl::read(triples);
    let b = holos_owl::bounds(&ontology);
    let name = |i: &Individual| match i {
        Individual::Named(n) => n.as_str().to_owned(),
        Individual::Anonymous(b) => b.to_string(),
    };
    let classes = |v: &[(Individual, oxrdf::NamedNode)]| {
        v.iter()
            .map(|(i, c)| [name(i), c.as_str().to_owned()])
            .collect()
    };
    let properties = |v: &[(Individual, oxrdf::NamedNode, Individual)]| {
        v.iter()
            .map(|(s, p, o)| [name(s), p.as_str().to_owned(), name(o)])
            .collect()
    };
    let model = |m: &holos_owl::bounds::Model| JsModel {
        facts: m.facts,
        classes: classes(&m.classes),
        properties: properties(&m.properties),
        same: m
            .same
            .iter()
            .map(|s| s.iter().map(name).collect())
            .collect(),
        contradiction: m.clash.clone(),
    };
    let answers = match &query {
        Some(q) if b.consistency != Consistency::Inconsistent => Some(
            holos_engine::owl_bounds::answer(&ontology, &b, q, base.as_deref()).map_err(error)?,
        ),
        _ => None,
    };
    let query = answers.map(|a| match a {
        holos_engine::owl_bounds::Answers::Solutions {
            variables,
            certain,
            possible,
        } => {
            let rows = |rows: Vec<Vec<Option<oxrdf::Term>>>| {
                rows.into_iter()
                    .map(|row| {
                        variables
                            .iter()
                            .zip(row)
                            .filter_map(|(v, t)| t.map(|t| (v.as_str().to_owned(), t.to_string())))
                            .collect()
                    })
                    .collect()
            };
            JsAnswers::Solutions {
                certain: rows(certain),
                undecided: rows(possible),
                variables: variables.iter().map(|v| v.as_str().to_owned()).collect(),
            }
        }
        holos_engine::owl_bounds::Answers::Boolean { certain, possible } => {
            JsAnswers::Boolean { certain, possible }
        }
    });
    let result = JsBounds {
        consistency: match b.consistency {
            Consistency::Consistent => "consistent",
            Consistency::Inconsistent => "inconsistent",
            Consistency::Unknown => "unknown",
        },
        exact: b.exact(),
        upper_complete: b.upper_complete,
        lower: model(&b.lower),
        upper: model(&b.upper),
        undecided: JsGap {
            classes: classes(&b.class_gap()),
            properties: properties(&b.property_gap()),
        },
        notes: b.notes.clone(),
        query,
    };
    to_object(&result)
}

/// Two versions of an ontology compared, as `semops diff` compares them and the Ontology
/// Quality Suite's `version-diff`: classes, properties, subclass edges, disjointness,
/// equivalence, domains, ranges, property characteristics, and labels and comments. Removing
/// or narrowing anything is a major change, adding or widening a minor one, and changing only
/// labels and comments a patch. Imports are not followed.
///
/// `old` and `new` are documents in `format` (Turtle unless given). Returns the suite's
/// `diff.json`, with `version_claims`, the release's version claims the change does not bear
/// out, and `text`, the report as the command prints it.
///
/// # Errors
///
/// If either document does not parse, or `format` is not one of the names `check` takes.
#[wasm_bindgen(unchecked_return_type = "DiffReport")]
pub fn diff(old: &str, new: &str, format: Option<String>) -> Result<JsValue, JsValue> {
    let format = format_by_name(format.as_deref().unwrap_or("turtle"))?;
    let parse = |text: &str| {
        run::origins::parse_with_origins(text.as_bytes(), format, None)
            .map(|(triples, _)| triples)
            .map_err(error)
    };
    let comparison = semops_checks::diff::compare(&parse(old)?, &parse(new)?);
    let mut value = comparison.json();
    value["text"] = serde_json::Value::String(comparison.text("old", "new"));
    to_object(&value)
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct RepairOptions {
    checks: Vec<String>,
    language: Option<String>,
    version_info: Option<String>,
    ontology_base: Option<String>,
    redundant_equivalence_policy: Option<String>,
}

/// The quality checks' repairs, run on a document, as `semops repair` runs them: the checks,
/// then each finding's quick fix, a SPARQL Update bound to the finding and to the project's
/// standards, one after another.
///
/// `text` is a document in `format` (Turtle unless given). Returns the repaired document, as
/// `text`; `rewritten`, whether it was written out whole, without the original's comments and
/// layout (a repair removed triples, or the document is not Turtle), rather than the original
/// with the added triples appended; and `repairs`, one per repair made.
///
/// # Errors
///
/// If the document does not parse, `format` is not one of the names `check` takes, an option
/// is not one the type allows, or a repair fails.
#[wasm_bindgen(unchecked_return_type = "RepairReport")]
pub fn repair(
    text: &str,
    format: Option<String>,
    #[wasm_bindgen(unchecked_optional_param_type = "RepairOptions | null")] options: JsValue,
) -> Result<JsValue, JsValue> {
    use semops_checks::repair::{self, Kind, Standards};
    let rdf_format = format_by_name(format.as_deref().unwrap_or("turtle"))?;
    let options: RepairOptions = if options.is_undefined() || options.is_null() {
        RepairOptions::default()
    } else {
        serde_wasm_bindgen::from_value(options).map_err(error)?
    };
    let defaults = Standards::default();
    let policy = options
        .redundant_equivalence_policy
        .unwrap_or(defaults.redundant_equivalence_policy.clone());
    if !matches!(policy.as_str(), "keepEquivalentClass" | "keepSubClassOf") {
        return Err(error(format!(
            "redundantEquivalencePolicy is keepEquivalentClass or keepSubClassOf, not {policy:?}"
        )));
    }
    let standards = Standards {
        default_language_tag: options
            .language
            .unwrap_or(defaults.default_language_tag.clone()),
        redundant_equivalence_policy: policy,
        default_ontology_base_iri: options
            .ontology_base
            .unwrap_or(defaults.default_ontology_base_iri.clone()),
        default_version_info: options
            .version_info
            .unwrap_or(defaults.default_version_info.clone()),
        ..defaults
    };
    let (triples, _) =
        run::origins::parse_with_origins(text.as_bytes(), rdf_format, None).map_err(error)?;
    let prefixes: std::collections::BTreeMap<String, String> =
        holos_engine::prefixes::declared(rdf_format, text.as_bytes(), None)
            .map_err(error)?
            .into_iter()
            .collect();
    let repaired = repair::repair_document(
        triples,
        &prefixes,
        text,
        rdf_format == RdfFormat::Turtle,
        &options.checks,
        &standards,
    )
    .map_err(error)?;
    let repairs: Vec<serde_json::Value> = repaired
        .applied
        .iter()
        .map(|a| {
            serde_json::json!({
                "check_id": a.outcome.check_id,
                "title": a.outcome.title,
                "focus_node": a.focus_node,
                "kind": if a.outcome.kind == Kind::Insert { "insert" } else { "replace" },
                "added": a.outcome.added.len(),
                "removed": a.outcome.removed.len(),
                "update": a.outcome.update,
            })
        })
        .collect();
    to_object(&serde_json::json!({
        "text": repaired.text,
        "rewritten": repaired.rewritten,
        "repairs": repairs,
    }))
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct AlignmentOptions {
    ignore_prefixes: Vec<String>,
}

/// TARQL queries against the ontology set they map into, as `semops prefix-alignment` reports
/// them, and the Ontology Quality Suite's `tarql-prefix-alignment`.
///
/// `queries` and `ontologies` are `{name: text}`. An ontology's format is told from its name
/// (`.ttl`, `.owl`, `.rdf`, `.xml`, `.nt`, ...), and Turtle when the name does not say. Each
/// `PREFIX` a query declares is compared with the ontology documents' prefixes, leaving out
/// `rdf`, `rdfs`, `owl`, `xsd`, `xml` and `options.ignorePrefixes`; then the classes and
/// properties the CONSTRUCT templates build that the ontology set never declares are listed,
/// and the IRIs the WHERE clauses name that it does not declare, in a namespace it declares
/// other terms in.
///
/// # Errors
///
/// If an ontology document does not parse, or a template is not Turtle once its variables
/// are entities.
#[wasm_bindgen(js_name = prefixAlignment, unchecked_return_type = "AlignmentReport")]
pub fn prefix_alignment(
    #[wasm_bindgen(unchecked_param_type = "Record<string, string>")] queries: JsValue,
    #[wasm_bindgen(unchecked_param_type = "Record<string, string>")] ontologies: JsValue,
    #[wasm_bindgen(unchecked_optional_param_type = "{ ignorePrefixes?: string[] } | null")]
    options: JsValue,
) -> Result<JsValue, JsValue> {
    let queries: std::collections::BTreeMap<String, String> =
        serde_wasm_bindgen::from_value(queries).map_err(error)?;
    let ontologies: std::collections::BTreeMap<String, String> =
        serde_wasm_bindgen::from_value(ontologies).map_err(error)?;
    let options: AlignmentOptions = if options.is_undefined() || options.is_null() {
        AlignmentOptions::default()
    } else {
        serde_wasm_bindgen::from_value(options).map_err(error)?
    };
    let sources: Vec<run::tarql::Source> = queries
        .into_iter()
        .map(|(path, text)| run::tarql::Source { path, text })
        .collect();
    let documents: Vec<(&str, &str)> = ontologies
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let ontology = run::alignment::Ontology::from_texts(&documents).map_err(error)?;
    let ignore = run::alignment::ignored(&options.ignore_prefixes);
    let report = run::alignment::check(&sources, &ontology, &ignore).map_err(error)?;
    let mut value = serde_json::to_value(&report).map_err(error)?;
    value["text"] = serde_json::Value::String(report.text());
    to_object(&value)
}
