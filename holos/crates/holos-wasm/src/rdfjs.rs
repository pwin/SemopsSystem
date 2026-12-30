//! rdf-js terms and quads across the JavaScript boundary, in one crossing each way.
//!
//! Built a property at a time, with `Reflect::set` and a new JavaScript string for every key,
//! a quad cost about fifteen boundary calls going out and as many coming in: some 12 µs a
//! quad, three to four times the N-Quads text path for the same graph
//! (pwin/SemopsSystem#93). Here a batch goes out as JSON text that JavaScript parses once,
//! and comes in as the JSON text JavaScript writes for it once.
//!
//! **Out.** [`term_to_js`], [`terms_to_js`] and [`quads_to_js`] write the rdf-js shape as
//! JSON, and `JSON.parse` builds the same plain objects the property-by-property code did,
//! with the same fields in the same order. This is the one place that shape is written, for
//! the graph API and for `query` and `entail` alike.
//!
//! **In.** [`quads_from_js`] asks `JSON.stringify` for the array. JSON describes an object by
//! its own properties, or by its `toJSON` where it has one; N3.js's terms have one that gives
//! every rdf-js field. Where JSON does not describe the array completely, the array is read
//! property by property instead, as before, so the two ways never give different quads; only
//! the time differs. That is so for a term whose fields are getters on its prototype, which
//! JSON does not see, a literal whose datatype JSON does not carry, and a field that is not a
//! string.

use crate::graph::to_quad;
use oxrdf::{
    BaseDirection, BlankNode, GraphName, GraphNameRef, Literal, NamedNode, NamedOrBlankNode, Quad,
    Term, TermRef, Triple,
};
use serde::Deserialize;
use std::fmt::Write as _;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

// ---------------------------------------------------------------------------------
// the TypeScript types
// ---------------------------------------------------------------------------------

/// What the values this module writes and reads are, for TypeScript (pwin/SemopsSystem#100).
///
/// wasm-bindgen can only call a `JsValue` `any`, so without these every structured value in
/// the `.d.ts` was `any`, and each TypeScript host declared the shapes again by hand, with
/// nothing to check its copy against this one. The functions name these types with
/// `unchecked_return_type` and `unchecked_param_type`; the JavaScript is unchanged.
///
/// What goes out is exact: plain data, with no rdf-js `equals` method, so `@rdfjs/types`'
/// `Term` would promise more than is there. What comes in is wider, because any object of
/// rdf-js shape is taken: N3.js's terms, `@rdfjs/data-model`'s, plain objects.
#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = r#"
/** An IRI. Terms from this package are plain data in rdf-js shape, without `equals`. */
export interface NamedNode { termType: "NamedNode"; value: string }
/** A blank node; `value` is its label, without `_:`. */
export interface BlankNode { termType: "BlankNode"; value: string }
/** A literal. `language` and `direction` are `""` where there is none. */
export interface Literal {
  termType: "Literal";
  value: string;
  language: string;
  direction: "" | "ltr" | "rtl";
  datatype: NamedNode;
}
/** The default graph, as a quad's `graph`. */
export interface DefaultGraph { termType: "DefaultGraph"; value: "" }
/** An RDF 1.2 triple term, which rdf-js models as a quad in the default graph. */
export interface TripleTerm {
  termType: "Quad";
  value: "";
  subject: NamedNode | BlankNode;
  predicate: NamedNode;
  object: Term;
  graph: DefaultGraph;
}
/** Any term this package gives out. */
export type Term = NamedNode | BlankNode | Literal | TripleTerm;
/** A quad, with its graph. */
export interface Quad {
  termType: "Quad";
  value: "";
  subject: NamedNode | BlankNode;
  predicate: NamedNode;
  object: Term;
  graph: NamedNode | BlankNode | DefaultGraph;
}
/**
 * A term as this package takes one in: any object of rdf-js shape, N3.js's terms and
 * `@rdfjs/data-model`'s included. What kind of term it is is checked when it is read.
 */
export interface TermLike {
  termType: string;
  value: string;
  language?: string | null;
  direction?: string | null;
  datatype?: { value: string } | null;
  subject?: TermLike;
  predicate?: TermLike;
  object?: TermLike;
}
/** A quad as this package takes one in. A quad with no graph is in the default graph. */
export interface QuadLike {
  subject: TermLike;
  predicate: TermLike;
  object: TermLike;
  graph?: TermLike | null;
}
/** `{prefix: namespace}`. */
export type Prefixes = Record<string, string>;
/** How `serialize` lays a document out. */
export interface SerializeOptions {
  /**
   * Lay Turtle and TriG out for people to read: a blank node used once is written in place
   * as `[ … ]`, and a well-formed list as `( … )`. The graph read back is the same. Other
   * formats ignore it.
   */
  pretty?: boolean;
}
/** One syntax error `parse` found. Lines and columns count from zero, as editors count them. */
export interface ParseError {
  message: string;
  line: number;
  column: number;
  endLine: number;
  endColumn: number;
}
/** What `parse` returns. */
export interface ParseResult { quads: Quad[]; prefixes: Prefixes; errors: ParseError[] }
/** One SELECT row: each bound variable's term, by name. An unbound variable is absent. */
export type SelectRow = Record<string, Term>;
/** A SELECT's rows, with its projected variables, in order, on the array. */
export type SelectResult = SelectRow[] & { variables: string[] };
/** What `query` returns: a boolean for ASK, N-Triples strings for CONSTRUCT, rows for SELECT. */
export type QueryResult = boolean | string[] | SelectResult;
/** One pass of `queryFederated`: the endpoints it still needs, and the result so far. */
export interface FederatedPass { pending: { endpoint: string; query: string }[]; result: QueryResult }
/** What `update` returns. */
export interface UpdateReport {
  inserted: number;
  deleted: number;
  graphsCreated: number;
  graphsDropped: number;
}
/**
 * A triple a contradiction rests on: asserted, in `graphs` (`"default"` for the default
 * graph), entailed by the rules, or implied by the schema.
 */
export interface Premise {
  subject: Term;
  predicate: Term;
  object: Term;
  status: "asserted" | "entailed" | "implied";
  graphs: string[];
}
/** One contradiction the OWL 2 RL rules found, with the terms the rule matched and its premises. */
export interface Inconsistency { rule: string; message: string; terms: Term[]; premises: Premise[] }
/** What `entail` returns. */
export interface EntailReport {
  added: number;
  rounds: number;
  graph: string;
  profile: string;
  inconsistencyCount: number;
  inconsistencies: Inconsistency[];
}
"#;

// ---------------------------------------------------------------------------------
// out
// ---------------------------------------------------------------------------------

/// `text` as a JSON string. Only `"`, `\` and the control characters need escaping; the rest
/// of UTF-8 is JSON as it is.
fn push_str(out: &mut String, text: &str) {
    out.push('"');
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        let escaped = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0..=0x1f => "",
            _ => continue,
        };
        // Every byte matched above is ASCII, so `at` is a character boundary.
        out.push_str(&text[start..at]);
        if escaped.is_empty() {
            let _ = write!(out, "\\u{byte:04x}");
        } else {
            out.push_str(escaped);
        }
        start = at + 1;
    }
    out.push_str(&text[start..]);
    out.push('"');
}

const DEFAULT_GRAPH: &str = r#"{"termType":"DefaultGraph","value":""}"#;

/// One term in rdf-js shape.
///
/// `{termType, value}`, plus `language`, `direction` and `datatype` on a literal: the fields
/// rdf-js specifies and oxigraph returns, so a caller can hand one to N3.js or compare it
/// field by field rather than parsing term syntax out of a string. A literal carries all
/// three, always: `language` and `direction` are `""` where there is none, because a field
/// that is sometimes absent makes every reader check before it can compare, and the datatype
/// of a language-tagged string is `rdf:langString`. (`direction` was left out until 0.19.0,
/// so an `rdf:dirLangString` arrived in a result row as a plain language-tagged string.)
///
/// A blank node's `value` is the bare label, without `_:`, as rdf-js says and every JS
/// library expects. The label is this engine's own and not necessarily the one in the
/// document loaded, because a parser may rename blank nodes.
///
/// An RDF 1.2 triple term is `termType: "Quad"` with `subject`, `predicate`, `object` and
/// `graph` as terms in their own right, `value` the empty string and `graph` the default
/// graph: the rdf-js shape, so it can be handed to a library that expects a quad. Until 0.20.0
/// it carried its N-Triples rendering in `value` and nothing else; two consumers threw
/// reading `.subject` of `undefined`.
fn push_term(out: &mut String, term: TermRef<'_>) {
    match term {
        TermRef::NamedNode(node) => {
            out.push_str(r#"{"termType":"NamedNode","value":"#);
            push_str(out, node.as_str());
            out.push('}');
        }
        TermRef::BlankNode(node) => {
            out.push_str(r#"{"termType":"BlankNode","value":"#);
            push_str(out, node.as_str());
            out.push('}');
        }
        TermRef::Literal(literal) => {
            out.push_str(r#"{"termType":"Literal","value":"#);
            push_str(out, literal.value());
            out.push_str(r#","language":"#);
            push_str(out, literal.language().unwrap_or(""));
            out.push_str(r#","direction":"#);
            push_str(
                out,
                match literal.direction() {
                    Some(BaseDirection::Ltr) => "ltr",
                    Some(BaseDirection::Rtl) => "rtl",
                    None => "",
                },
            );
            out.push_str(r#","datatype":{"termType":"NamedNode","value":"#);
            push_str(out, literal.datatype().as_str());
            out.push_str("}}");
        }
        TermRef::Triple(triple) => {
            out.push_str(r#"{"termType":"Quad","value":"","subject":"#);
            push_term(out, triple.subject.as_ref().into());
            out.push_str(r#","predicate":"#);
            push_term(out, triple.predicate.as_ref().into());
            out.push_str(r#","object":"#);
            push_term(out, triple.object.as_ref());
            out.push_str(r#","graph":"#);
            out.push_str(DEFAULT_GRAPH);
            out.push('}');
        }
    }
}

fn push_graph(out: &mut String, graph: GraphNameRef<'_>) {
    match graph {
        GraphNameRef::NamedNode(node) => push_term(out, node.into()),
        GraphNameRef::BlankNode(node) => push_term(out, node.into()),
        GraphNameRef::DefaultGraph => out.push_str(DEFAULT_GRAPH),
    }
}

/// A quad as an rdf-js `Quad`, with its graph.
fn push_quad(out: &mut String, quad: &Quad) {
    out.push_str(r#"{"termType":"Quad","value":"","subject":"#);
    push_term(out, quad.subject.as_ref().into());
    out.push_str(r#","predicate":"#);
    push_term(out, quad.predicate.as_ref().into());
    out.push_str(r#","object":"#);
    push_term(out, quad.object.as_ref());
    out.push_str(r#","graph":"#);
    push_graph(out, quad.graph_name.as_ref());
    out.push('}');
}

/// The JSON array of `items`, each written by `push`.
fn json_array<T>(items: impl IntoIterator<Item = T>, push: impl Fn(&mut String, T)) -> String {
    let mut json = String::from("[");
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        push(&mut json, item);
    }
    json.push(']');
    json
}

/// JSON written here, as JavaScript values. The JSON is always valid, so this fails only
/// when JavaScript runs out of memory.
fn parse(json: &str) -> Result<JsValue, JsValue> {
    js_sys::JSON::parse(json)
}

/// One RDF term as a JavaScript object in rdf-js shape: see [`push_term`].
pub(crate) fn term_to_js(term: &Term) -> JsValue {
    let mut json = String::new();
    push_term(&mut json, term.as_ref());
    // `undefined` only if JavaScript is out of memory, which is as far as that is worth
    // carrying from a function every result row calls.
    parse(&json).unwrap_or(JsValue::UNDEFINED)
}

/// Terms as an array of rdf-js terms, in one crossing.
pub(crate) fn terms_to_js<'a>(
    terms: impl IntoIterator<Item = TermRef<'a>>,
) -> Result<js_sys::Array, JsValue> {
    Ok(parse(&json_array(terms, push_term))?.unchecked_into())
}

/// SELECT rows, each an object of rdf-js terms keyed by variable name, built up a row at a
/// time and handed to JavaScript in one crossing.
pub(crate) struct Rows {
    json: String,
    empty: bool,
}

impl Rows {
    pub(crate) fn new() -> Self {
        Self {
            json: String::from("["),
            empty: true,
        }
    }

    /// One row, from its bound variables. JSON makes each name an own property, so a
    /// variable named `__proto__` is a field like any other, which `Reflect.set` did not
    /// give.
    pub(crate) fn push<'a>(&mut self, bindings: impl IntoIterator<Item = (&'a str, &'a Term)>) {
        if !self.empty {
            self.json.push(',');
        }
        self.empty = false;
        self.json.push('{');
        for (i, (name, term)) in bindings.into_iter().enumerate() {
            if i > 0 {
                self.json.push(',');
            }
            push_str(&mut self.json, name);
            self.json.push(':');
            push_term(&mut self.json, term.as_ref());
        }
        self.json.push('}');
    }

    pub(crate) fn finish(mut self) -> Result<js_sys::Array, JsValue> {
        self.json.push(']');
        Ok(parse(&self.json)?.unchecked_into())
    }
}

/// Quads as an array of rdf-js `Quad`s, in one crossing.
pub(crate) fn quads_to_js(quads: &[Quad]) -> Result<js_sys::Array, JsValue> {
    Ok(parse(&json_array(quads, push_quad))?.unchecked_into())
}

// ---------------------------------------------------------------------------------
// in
// ---------------------------------------------------------------------------------

/// An rdf-js term or quad as JSON describes it. A field that is not a string, or not an
/// object where one is expected, fails the whole array, which is then read property by
/// property.
#[derive(Deserialize)]
struct Wire {
    #[serde(rename = "termType", default)]
    term_type: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    direction: Option<String>,
    #[serde(default)]
    datatype: Option<Box<Wire>>,
    #[serde(default)]
    subject: Option<Box<Wire>>,
    #[serde(default)]
    predicate: Option<Box<Wire>>,
    #[serde(default)]
    object: Option<Box<Wire>>,
    #[serde(default)]
    graph: Option<Box<Wire>>,
}

/// As `graph::to_term` reads the same fields, or `None` where that reading might differ or
/// fail; the property-by-property reading then decides, and gives the error.
fn wire_term(wire: Wire) -> Option<Term> {
    let value = wire.value.unwrap_or_default();
    Some(match wire.term_type?.as_str() {
        "NamedNode" => NamedNode::new(value).ok()?.into(),
        "BlankNode" => BlankNode::new(value).ok()?.into(),
        "Literal" => {
            let language = wire.language.unwrap_or_default();
            if language.is_empty() {
                // Stricter than the property path, which reads a literal with no datatype as
                // a plain string: JSON may not carry a datatype that a getter would give.
                let datatype = wire.datatype?.value?;
                Literal::new_typed_literal(value, NamedNode::new(datatype).ok()?).into()
            } else {
                let direction = match wire.direction.as_deref() {
                    Some("ltr") => Some(BaseDirection::Ltr),
                    Some("rtl") => Some(BaseDirection::Rtl),
                    None | Some("") => None,
                    Some(_) => return None,
                };
                match direction {
                    Some(direction) => Literal::new_directional_language_tagged_literal(
                        value, &language, direction,
                    ),
                    None => Literal::new_language_tagged_literal(value, &language),
                }
                .ok()?
                .into()
            }
        }
        "Quad" | "Triple" => Term::Triple(Box::new(Triple::new(
            wire_subject(*wire.subject?)?,
            wire_predicate(*wire.predicate?)?,
            wire_term(*wire.object?)?,
        ))),
        _ => return None,
    })
}

fn wire_subject(wire: Wire) -> Option<NamedOrBlankNode> {
    match wire_term(wire)? {
        Term::NamedNode(node) => Some(node.into()),
        Term::BlankNode(node) => Some(node.into()),
        _ => None,
    }
}

fn wire_predicate(wire: Wire) -> Option<NamedNode> {
    match wire_term(wire)? {
        Term::NamedNode(node) => Some(node),
        _ => None,
    }
}

fn wire_quad(wire: Wire) -> Option<Quad> {
    let graph = match wire.graph {
        None => GraphName::DefaultGraph,
        Some(graph) if graph.term_type.as_deref() == Some("DefaultGraph") => {
            GraphName::DefaultGraph
        }
        Some(graph) => match wire_term(*graph)? {
            Term::NamedNode(node) => node.into(),
            Term::BlankNode(node) => node.into(),
            _ => return None,
        },
    };
    Some(Quad::new(
        wire_subject(*wire.subject?)?,
        wire_predicate(*wire.predicate?)?,
        wire_term(*wire.object?)?,
        graph,
    ))
}

/// The quads, if JSON describes every one of them completely.
fn quads_from_json(array: &js_sys::Array) -> Option<Vec<Quad>> {
    let json = String::from(js_sys::JSON::stringify(array).ok()?);
    let wires: Vec<Wire> = serde_json::from_str(&json).ok()?;
    if wires.len() != usize::try_from(array.length()).ok()? {
        return None;
    }
    wires.into_iter().map(wire_quad).collect()
}

/// An array (or any iterable) of rdf-js quads, in one crossing where JSON describes them and
/// a property at a time where it does not. A quad with no graph is in the default graph.
pub(crate) fn quads_from_js(quads: &JsValue) -> Result<Vec<Quad>, JsValue> {
    let array = js_sys::Array::from(quads);
    if let Some(quads) = quads_from_json(&array) {
        return Ok(quads);
    }
    array.iter().map(|value| to_quad(&value)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(text: &str) -> String {
        let mut out = String::new();
        push_str(&mut out, text);
        out
    }

    #[test]
    fn a_json_string_escapes_what_json_needs_and_nothing_else() {
        assert_eq!(json("plain"), r#""plain""#);
        assert_eq!(json("a \"b\" \\ c"), r#""a \"b\" \\ c""#);
        assert_eq!(json("one\ntwo\tthree\r"), r#""one\ntwo\tthree\r""#);
        assert_eq!(json("\u{1}\u{1f}"), r#""\u0001\u001f""#);
        assert_eq!(json("café \u{2028} 日本"), "\"café \u{2028} 日本\"");
        let back: String = serde_json::from_str(&json("x\"\\\n\u{7}é")).expect("valid JSON");
        assert_eq!(back, "x\"\\\n\u{7}é");
    }

    #[test]
    fn a_term_and_a_quad_are_written_in_rdf_js_shape() {
        let literal =
            Literal::new_directional_language_tagged_literal("hi", "en", BaseDirection::Rtl)
                .expect("valid");
        let mut out = String::new();
        push_term(&mut out, TermRef::Literal(literal.as_ref()));
        assert_eq!(
            out,
            r#"{"termType":"Literal","value":"hi","language":"en","direction":"rtl","datatype":{"termType":"NamedNode","value":"http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString"}}"#
        );
        let s = NamedNode::new_unchecked("urn:s");
        let quad = Quad::new(
            s.clone(),
            s.clone(),
            Term::Triple(Box::new(Triple::new(
                s.clone(),
                s.clone(),
                BlankNode::new_unchecked("b"),
            ))),
            GraphName::DefaultGraph,
        );
        let mut out = String::new();
        push_quad(&mut out, &quad);
        let value: serde_json::Value = serde_json::from_str(&out).expect("valid JSON");
        assert_eq!(value["object"]["termType"], "Quad");
        assert_eq!(value["object"]["object"]["value"], "b");
        assert_eq!(value["object"]["graph"]["termType"], "DefaultGraph");
        assert_eq!(value["graph"]["termType"], "DefaultGraph");
    }

    #[test]
    fn what_goes_out_comes_back_in() {
        let s = NamedNode::new_unchecked("urn:s");
        let quads = vec![
            Quad::new(
                s.clone(),
                s.clone(),
                Literal::new_simple_literal("a \"q\"\n"),
                s.clone(),
            ),
            Quad::new(
                BlankNode::new_unchecked("b0"),
                s.clone(),
                Literal::new_language_tagged_literal("x", "en").expect("valid"),
                GraphName::DefaultGraph,
            ),
            Quad::new(
                s.clone(),
                s.clone(),
                Term::Triple(Box::new(Triple::new(s.clone(), s.clone(), s.clone()))),
                BlankNode::new_unchecked("g"),
            ),
        ];
        let json = json_array(&quads, push_quad);
        let wires: Vec<Wire> = serde_json::from_str(&json).expect("valid JSON");
        let back: Option<Vec<Quad>> = wires.into_iter().map(wire_quad).collect();
        assert_eq!(back, Some(quads));
    }

    #[test]
    fn what_json_may_not_describe_completely_is_left_to_the_property_path() {
        let read = |text: &str| {
            let wire: Wire = serde_json::from_str(text).expect("valid JSON");
            wire_term(wire)
        };
        // A termType on the prototype: JSON sees only `value`.
        assert_eq!(read(r#"{"value":"urn:a"}"#), None);
        // A literal with no datatype in JSON.
        assert_eq!(
            read(r#"{"termType":"Literal","value":"x","language":""}"#),
            None
        );
        // A direction that is not one.
        assert_eq!(
            read(r#"{"termType":"Literal","value":"x","language":"en","direction":"up"}"#),
            None
        );
        // An IRI that is not one: the property path gives the error.
        assert_eq!(
            read(r#"{"termType":"NamedNode","value":"not an iri"}"#),
            None
        );
        // A field that is not a string fails the decoding itself.
        assert!(serde_json::from_str::<Wire>(r#"{"termType":"NamedNode","value":5}"#).is_err());
        // And N3.js's own toJSON for a typed literal is read in full.
        assert!(read(
            r#"{"termType":"Literal","value":"1","language":"","direction":"","datatype":{"termType":"NamedNode","value":"http://www.w3.org/2001/XMLSchema#integer"}}"#
        )
        .is_some());
    }
}
