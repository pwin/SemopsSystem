//! The graph API: rdf-js terms in and out, so a host can parse, build, read and write graphs
//! without a second RDF library beside this one.
//!
//! The Python binding has had this since 0.32.0 (`Store.triples`, `subjects`, `objects`,
//! `value`, `items`, `serialize`, `prefixes_text`). Without it a JavaScript host kept N3.js
//! for everything but evaluation: to parse a document into quads, to write quads back out with
//! prefixes, and to hold a graph between the two. These are the same operations, over the
//! same engine, under JavaScript's names.
//!
//! **Terms are rdf-js objects, both ways.** What comes out is what `query` already returns
//! (`{termType, value}`, plus `language`, `direction` and `datatype` on a literal, and a
//! triple term as a `Quad`). What goes in may be any object of that shape, so terms built by
//! N3.js's `DataFactory`, or by hand, are taken as they are.
//!
//! **A position left `undefined` or `null` matches anything**, and a graph left so means every
//! graph; `{termType: "DefaultGraph"}` means the default graph alone.

use crate::rdfjs::{quads_from_js, quads_to_js, term_to_js, terms_to_js};
use crate::{failed, Store};
use holos_engine::document::{parse_tolerantly, Issue};
use holos_security::{Policy, Principal, Session};
use holos_store::GraphFilter;
use oxrdf::{
    BaseDirection, BlankNode, GraphName, Literal, NamedNode, NamedOrBlankNode, Quad, Term, TermRef,
    Triple,
};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

// ---------------------------------------------------------------------------------
// rdf-js in
// ---------------------------------------------------------------------------------

fn get(object: &JsValue, key: &str) -> JsValue {
    js_sys::Reflect::get(object, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}

fn text(object: &JsValue, key: &str) -> Option<String> {
    get(object, key).as_string()
}

fn absent(value: &JsValue) -> bool {
    value.is_undefined() || value.is_null()
}

fn refused(what: &str, why: impl std::fmt::Display) -> JsValue {
    JsError::new(&format!("{what}: {why}")).into()
}

/// An rdf-js term as an RDF term.
pub(crate) fn to_term(value: &JsValue) -> Result<Term, JsValue> {
    let kind = text(value, "termType").ok_or_else(|| {
        refused(
            "not an rdf-js term",
            "an object with a termType is expected",
        )
    })?;
    let lexical = text(value, "value").unwrap_or_default();
    Ok(match kind.as_str() {
        "NamedNode" => NamedNode::new(&lexical)
            .map_err(|e| refused(&format!("<{lexical}>"), e))?
            .into(),
        "BlankNode" => BlankNode::new(&lexical)
            .map_err(|e| refused(&format!("_:{lexical}"), e))?
            .into(),
        "Literal" => {
            let language = text(value, "language").unwrap_or_default();
            let literal = if language.is_empty() {
                match text(&get(value, "datatype"), "value") {
                    Some(datatype) => Literal::new_typed_literal(
                        lexical,
                        NamedNode::new(&datatype)
                            .map_err(|e| refused(&format!("datatype <{datatype}>"), e))?,
                    ),
                    None => Literal::new_simple_literal(lexical),
                }
            } else {
                let direction = match text(value, "direction").as_deref() {
                    Some("ltr") => Some(BaseDirection::Ltr),
                    Some("rtl") => Some(BaseDirection::Rtl),
                    None | Some("") => None,
                    Some(other) => {
                        return Err(refused(
                            &format!("direction {other:?}"),
                            "expected \"ltr\", \"rtl\" or \"\"",
                        ))
                    }
                };
                match direction {
                    Some(direction) => Literal::new_directional_language_tagged_literal(
                        lexical, &language, direction,
                    ),
                    None => Literal::new_language_tagged_literal(lexical, &language),
                }
                .map_err(|e| refused(&format!("language {language:?}"), e))?
            };
            literal.into()
        }
        // rdf-js models a triple term as a Quad, which is how one comes out of here too.
        "Quad" | "Triple" => Term::Triple(Box::new(Triple::new(
            to_subject(&get(value, "subject"))?,
            to_predicate(&get(value, "predicate"))?,
            to_term(&get(value, "object"))?,
        ))),
        other => {
            return Err(refused(
                &format!("termType {other:?}"),
                "expected NamedNode, BlankNode, Literal or Quad",
            ))
        }
    })
}

fn to_subject(value: &JsValue) -> Result<NamedOrBlankNode, JsValue> {
    match to_term(value)? {
        Term::NamedNode(n) => Ok(n.into()),
        Term::BlankNode(b) => Ok(b.into()),
        other => Err(refused(
            &format!("{other} as a subject"),
            "a subject is an IRI or a blank node",
        )),
    }
}

fn to_predicate(value: &JsValue) -> Result<NamedNode, JsValue> {
    match to_term(value)? {
        Term::NamedNode(n) => Ok(n),
        other => Err(refused(
            &format!("{other} as a predicate"),
            "a predicate is an IRI",
        )),
    }
}

/// A graph position: `None` for every graph, when it was left out.
fn to_graph(value: &JsValue) -> Result<Option<GraphName>, JsValue> {
    if absent(value) {
        return Ok(None);
    }
    if text(value, "termType").as_deref() == Some("DefaultGraph") {
        return Ok(Some(GraphName::DefaultGraph));
    }
    Ok(Some(match to_term(value)? {
        Term::NamedNode(n) => n.into(),
        Term::BlankNode(b) => b.into(),
        other => {
            return Err(refused(
                &format!("{other} as a graph"),
                "a graph is named by an IRI or a blank node",
            ))
        }
    }))
}

/// An rdf-js quad; a quad with no graph is in the default graph.
pub(crate) fn to_quad(value: &JsValue) -> Result<Quad, JsValue> {
    Ok(Quad::new(
        to_subject(&get(value, "subject"))?,
        to_predicate(&get(value, "predicate"))?,
        to_term(&get(value, "object"))?,
        to_graph(&get(value, "graph"))?.unwrap_or(GraphName::DefaultGraph),
    ))
}

fn optional(value: &JsValue) -> Result<Option<Term>, JsValue> {
    if absent(value) {
        Ok(None)
    } else {
        to_term(value).map(Some)
    }
}

/// `{prefix: namespace}` from JavaScript, sorted by prefix: the Turtle and TriG writers write
/// prefixes by name whatever order they are given, so sorting only says so.
/// `options.pretty`, false when `options` is absent or does not say. Optional, and last, so a
/// caller written before it existed still type-checks.
fn pretty(options: Option<&js_sys::Object>) -> bool {
    options.is_some_and(|options| {
        js_sys::Reflect::get(options, &JsValue::from_str("pretty"))
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    })
}

fn prefix_pairs(prefixes: &JsValue) -> Result<Vec<(String, String)>, JsValue> {
    if absent(prefixes) {
        return Ok(Vec::new());
    }
    let mut pairs = Vec::new();
    for entry in js_sys::Object::entries(prefixes.unchecked_ref::<js_sys::Object>()).iter() {
        let pair = js_sys::Array::from(&entry);
        let name = pair.get(0).as_string().unwrap_or_default();
        let namespace = pair.get(1).as_string().ok_or_else(|| {
            refused(
                &format!("prefix {name:?}"),
                "its namespace must be a string",
            )
        })?;
        pairs.push((name, namespace));
    }
    pairs.sort();
    Ok(pairs)
}

// ---------------------------------------------------------------------------------
// rdf-js out
// ---------------------------------------------------------------------------------

fn issue_to_js(issue: &Issue) -> JsValue {
    let object = js_sys::Object::new();
    let set = |key: &str, value: &JsValue| {
        let _ = js_sys::Reflect::set(&object, &JsValue::from_str(key), value);
    };
    set("message", &JsValue::from_str(&issue.message));
    // f64: a JS number, which a line number always fits.
    #[allow(clippy::cast_precision_loss)]
    {
        set("line", &JsValue::from_f64(issue.start.0 as f64));
        set("column", &JsValue::from_f64(issue.start.1 as f64));
        set("endLine", &JsValue::from_f64(issue.end.0 as f64));
        set("endColumn", &JsValue::from_f64(issue.end.1 as f64));
    }
    object.into()
}

fn prefixes_to_js(prefixes: &[(String, String)]) -> JsValue {
    let object = js_sys::Object::new();
    for (name, namespace) in prefixes {
        let _ = js_sys::Reflect::set(
            &object,
            &JsValue::from_str(name),
            &JsValue::from_str(namespace),
        );
    }
    object.into()
}

// ---------------------------------------------------------------------------------
// parse and serialize, without a store
// ---------------------------------------------------------------------------------

/// Parse a document into rdf-js quads, keeping going past syntax errors where the format
/// allows: `{quads, prefixes, errors}`.
///
/// `quads` is every quad that parsed. `prefixes` is `{prefix: namespace}`, in the order the
/// document declares them. `errors` holds one `{message, line, column, endLine, endColumn}`
/// per syntax error, with zero-based lines and columns, as editors count them.
///
/// N-Triples and N-Quads recover at the next line; Turtle and TriG at the next statement,
/// inside a graph block in the same graph; a short string left open ends at its line, and only
/// a long one (`"""`) runs to the end of the file.
/// RDF/XML stops at its first mistake, keeping the quads before it, and places it on the tag
/// it was found in. JSON-LD stops at a mistake in the JSON, keeping only the top-level
/// objects closed before it. A document's blank node labels are its own, and the parser
/// keeps them.
///
/// Throws only for an unknown format or a `base` that is not an IRI.
#[wasm_bindgen(unchecked_return_type = "ParseResult")]
pub fn parse(text: &str, format: &str, base: Option<String>) -> Result<JsValue, JsValue> {
    let format = crate::format_by_name(format)?;
    let parsed = parse_tolerantly(text.as_bytes(), format, base.as_deref())
        .map_err(|e| JsValue::from(JsError::new(&e)))?;
    let quads = quads_to_js(&parsed.quads)?;
    let errors = js_sys::Array::new();
    for issue in &parsed.issues {
        errors.push(&issue_to_js(issue));
    }
    let out = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&out, &"quads".into(), &quads);
    let _ = js_sys::Reflect::set(&out, &"prefixes".into(), &prefixes_to_js(&parsed.prefixes));
    let _ = js_sys::Reflect::set(&out, &"errors".into(), &errors);
    Ok(out.into())
}

/// The algebra of a SPARQL query or update, written in SSE, the S-expression notation Jena
/// introduced: `SELECT ?s WHERE { ?s ?p ?o }` gives `(project (?s) (bgp (triple ?s ?p ?o)))`.
///
/// It shows what a query means once its syntax is gone: what is joined, where a `FILTER`
/// applies, what an `OPTIONAL` is a left join of. `Store.explain()` says how the engine ran it
/// instead. The text is read with the parser every query goes through, so the algebra is the
/// one the engine plans from; it is read as a query or, if it is not one, as an update. `base`
/// resolves relative IRIs.
///
/// Throws for text that is neither: the query parser's message when the text uses a query
/// form (`SELECT`, `CONSTRUCT`, `DESCRIBE`, `ASK`), the update parser's otherwise.
#[wasm_bindgen(js_name = sparqlAlgebra)]
pub fn sparql_algebra(text: &str, base: Option<String>) -> Result<String, JsValue> {
    holos_engine::algebra::sparql_algebra(text, base.as_deref())
        .map_err(|e| JsValue::from(JsError::new(&e.to_string())))
}

/// Write rdf-js quads as a document, with `prefixes` (`{prefix: namespace}`) where the format
/// has them. `options.pretty` lays Turtle and TriG out for people to read: a blank node used
/// once nested as `[ … ]`, a well-formed list as `( … )`.
///
/// Turtle and N-Triples have nowhere to put a graph name, so a quad in a named graph is
/// refused there rather than moved into the default graph; use `trig` or `nquads`.
#[wasm_bindgen]
pub fn serialize(
    #[wasm_bindgen(unchecked_param_type = "Iterable<QuadLike>")] quads: JsValue,
    format: &str,
    #[wasm_bindgen(unchecked_param_type = "Prefixes | null | undefined")] prefixes: JsValue,
    #[wasm_bindgen(unchecked_optional_param_type = "SerializeOptions")] options: Option<
        js_sys::Object,
    >,
) -> Result<String, JsValue> {
    let rdf_format = crate::format_by_name(format)?;
    let prefix_list = prefix_pairs(&prefixes)?;
    let quads = quads_from_js(&quads)?;
    // Turtle and TriG that need RDF 1.2 say so first (#120).
    let has_triple_term = quads.iter().any(|q| matches!(q.object, Term::Triple(_)));
    let mut out = Vec::new();
    if holos_engine::dump::announces_version(rdf_format, has_triple_term) {
        out.extend_from_slice(holos_engine::dump::VERSION_LINE.as_bytes());
    }
    let mut writer = holos_engine::dump::QuadWriter::new(
        rdf_format,
        &prefix_list,
        pretty(options.as_ref()),
        out,
    )
    .map_err(|e| JsValue::from(JsError::new(&e.to_string())))?;
    for quad in quads {
        writer.quad(quad.as_ref()).map_err(|e| {
            match holos_engine::dump::why_not(rdf_format, quad.as_ref()) {
                Some(why) => JsValue::from(JsError::new(&format!("cannot write {why} ({e})"))),
                None => failed("writing a quad", &e),
            }
        })?;
    }
    let bytes = writer
        .finish()
        .map_err(|e| failed("finishing the document", &e))?;
    String::from_utf8(bytes).map_err(|e| failed("the serialiser produced invalid UTF-8", &e))
}

// ---------------------------------------------------------------------------------
// the Store's graph methods
// ---------------------------------------------------------------------------------

/// Every quad matching a pattern, with its graph, in the store's order. A term the store has
/// never seen matches nothing, which is the answer, not an error.
fn scan(
    store: &holos_store::Store,
    pattern: [Option<Term>; 3],
    graph: Option<&GraphName>,
) -> Result<Vec<Quad>, String> {
    let lookup = |term: &Term| store.lookup_term(term.as_ref()).map_err(|e| e.to_string());
    let mut ids = [None; 3];
    for (slot, term) in ids.iter_mut().zip(&pattern) {
        if let Some(term) = term {
            match lookup(term)? {
                Some(id) => *slot = Some(id),
                None => return Ok(Vec::new()),
            }
        }
    }
    let filter = match graph {
        None => GraphFilter::Any,
        Some(GraphName::DefaultGraph) => GraphFilter::Default,
        Some(GraphName::NamedNode(n)) => match lookup(&n.clone().into())? {
            Some(id) => GraphFilter::Named(id),
            None => return Ok(Vec::new()),
        },
        Some(GraphName::BlankNode(b)) => match lookup(&b.clone().into())? {
            Some(id) => GraphFilter::Named(id),
            None => return Ok(Vec::new()),
        },
    };
    let decode = |id| -> Result<Term, String> {
        store
            .decode_term(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("the store cannot decode {id:?}"))
    };
    let mut out = Vec::new();
    for quad in store.quads_for_pattern(ids[0], ids[1], ids[2], filter) {
        let quad = quad.map_err(|e| e.to_string())?;
        let subject = match decode(quad.subject)? {
            Term::NamedNode(n) => NamedOrBlankNode::from(n),
            Term::BlankNode(b) => NamedOrBlankNode::from(b),
            other => return Err(format!("{other} stored as a subject")),
        };
        let Term::NamedNode(predicate) = decode(quad.predicate)? else {
            return Err("a predicate that is not an IRI".to_owned());
        };
        let graph_name = match quad.graph_name {
            None => GraphName::DefaultGraph,
            Some(id) => match decode(id)? {
                Term::NamedNode(n) => n.into(),
                Term::BlankNode(b) => b.into(),
                other => return Err(format!("{other} stored as a graph name")),
            },
        };
        out.push(Quad::new(
            subject,
            predicate,
            decode(quad.object)?,
            graph_name,
        ));
    }
    Ok(out)
}

/// The distinct terms in one position of the matching quads, in the order first met.
fn distinct(quads: &[Quad], position: usize) -> Result<js_sys::Array, JsValue> {
    let mut seen = std::collections::HashSet::new();
    terms_to_js(quads.iter().filter_map(|quad| {
        let term: TermRef<'_> = match position {
            0 => quad.subject.as_ref().into(),
            1 => quad.predicate.as_ref().into(),
            _ => quad.object.as_ref(),
        };
        seen.insert(term).then_some(term)
    }))
}

const RDF_FIRST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#first";
const RDF_REST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#rest";
const RDF_NIL: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil";

#[wasm_bindgen]
impl Store {
    fn session(&self) -> Result<Session, JsValue> {
        Session::open(
            self.engine.store(),
            Principal::anonymous(),
            Policy::permit_all(),
        )
        .map_err(|e| failed("opening a session", &e))
    }

    fn matching(&self, pattern: [&JsValue; 3], graph: &JsValue) -> Result<Vec<Quad>, JsValue> {
        let pattern = [
            optional(pattern[0])?,
            optional(pattern[1])?,
            optional(pattern[2])?,
        ];
        let graph = to_graph(graph)?;
        scan(self.engine.store(), pattern, graph.as_ref())
            .map_err(|e| JsValue::from(JsError::new(&e)))
    }

    /// Add an rdf-js quad, returning whether it was new. A quad with no graph goes into the
    /// default graph.
    pub fn add(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "QuadLike")] quad: JsValue,
    ) -> Result<bool, JsValue> {
        let quad = to_quad(&quad)?;
        let mut session = self.session()?;
        let added = self
            .engine
            .insert(&mut session, quad.as_ref())
            .map_err(|e| failed("adding a quad", &e))?;
        self.refresh_spatial();
        Ok(added)
    }

    /// Add an array of rdf-js quads, returning how many were new. One crossing for the lot,
    /// where `add` in a loop crosses once per quad.
    #[wasm_bindgen(js_name = addAll)]
    pub fn add_all(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "Iterable<QuadLike>")] quads: JsValue,
    ) -> Result<usize, JsValue> {
        let quads = quads_from_js(&quads)?;
        let mut session = self.session()?;
        let mut added = 0;
        for quad in &quads {
            if self
                .engine
                .insert(&mut session, quad.as_ref())
                .map_err(|e| failed("adding a quad", &e))?
            {
                added += 1;
            }
        }
        self.refresh_spatial();
        Ok(added)
    }

    /// Remove an rdf-js quad, returning whether it was there.
    pub fn delete(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "QuadLike")] quad: JsValue,
    ) -> Result<bool, JsValue> {
        let quad = to_quad(&quad)?;
        let mut session = self.session()?;
        self.engine
            .remove(&mut session, quad.as_ref())
            .map_err(|e| failed("removing a quad", &e))
    }

    /// Whether the store holds an rdf-js quad, in its graph (the default graph if it has none).
    pub fn has(
        &self,
        #[wasm_bindgen(unchecked_param_type = "QuadLike")] quad: JsValue,
    ) -> Result<bool, JsValue> {
        let quad = to_quad(&quad)?;
        self.engine
            .store()
            .contains(quad.as_ref())
            .map_err(|e| failed("looking up a quad", &e))
    }

    /// The quads matching a pattern, as rdf-js `Quad`s with their graphs. Leave a position
    /// `undefined` (or `null`) to match anything; leave `graph` out for every graph.
    #[wasm_bindgen(js_name = "match", unchecked_return_type = "Quad[]")]
    pub fn match_pattern(
        &self,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] subject: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] predicate: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] object: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] graph: JsValue,
    ) -> Result<js_sys::Array, JsValue> {
        let quads = self.matching([&subject, &predicate, &object], &graph)?;
        quads_to_js(&quads)
    }

    /// The distinct subjects of the quads matching `(?, predicate, object)`.
    #[wasm_bindgen(unchecked_return_type = "(NamedNode | BlankNode)[]")]
    pub fn subjects(
        &self,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] predicate: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] object: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] graph: JsValue,
    ) -> Result<js_sys::Array, JsValue> {
        let quads = self.matching([&JsValue::UNDEFINED, &predicate, &object], &graph)?;
        distinct(&quads, 0)
    }

    /// The distinct predicates of the quads matching `(subject, ?, object)`.
    #[wasm_bindgen(unchecked_return_type = "NamedNode[]")]
    pub fn predicates(
        &self,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] subject: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] object: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] graph: JsValue,
    ) -> Result<js_sys::Array, JsValue> {
        let quads = self.matching([&subject, &JsValue::UNDEFINED, &object], &graph)?;
        distinct(&quads, 1)
    }

    /// The distinct objects of the quads matching `(subject, predicate, ?)`.
    #[wasm_bindgen(unchecked_return_type = "Term[]")]
    pub fn objects(
        &self,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] subject: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] predicate: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] graph: JsValue,
    ) -> Result<js_sys::Array, JsValue> {
        let quads = self.matching([&subject, &predicate, &JsValue::UNDEFINED], &graph)?;
        distinct(&quads, 2)
    }

    /// The one term a pattern with exactly one position left out has there, or `undefined`
    /// when nothing matches: `store.value(cat, rdfs.label, undefined)`. Which of several is
    /// unspecified, as in the Python binding.
    #[wasm_bindgen(unchecked_return_type = "Term | undefined")]
    pub fn value(
        &self,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] subject: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] predicate: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] object: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] graph: JsValue,
    ) -> Result<JsValue, JsValue> {
        let given = [&subject, &predicate, &object];
        let missing: Vec<usize> = (0..3).filter(|&i| absent(given[i])).collect();
        let [position] = missing[..] else {
            return Err(
                JsError::new("value() needs exactly two of subject, predicate and object").into(),
            );
        };
        let quads = self.matching(given, &graph)?;
        Ok(quads.first().map_or(JsValue::UNDEFINED, |quad| {
            term_to_js(&match position {
                0 => quad.subject.clone().into(),
                1 => quad.predicate.clone().into(),
                _ => quad.object.clone(),
            })
        }))
    }

    /// The members of the RDF list starting at `head`, in order (`rdf:first`/`rdf:rest` to
    /// `rdf:nil`). A list that loops back on itself is followed once round.
    #[wasm_bindgen(unchecked_return_type = "Term[]")]
    pub fn items(
        &self,
        #[wasm_bindgen(unchecked_param_type = "TermLike")] head: JsValue,
        #[wasm_bindgen(unchecked_param_type = "TermLike | null | undefined")] graph: JsValue,
    ) -> Result<js_sys::Array, JsValue> {
        let graph = to_graph(&graph)?;
        let first: Term = NamedNode::new_unchecked(RDF_FIRST).into();
        let rest: Term = NamedNode::new_unchecked(RDF_REST).into();
        let nil: Term = NamedNode::new_unchecked(RDF_NIL).into();
        let mut node = to_term(&head)?;
        let mut seen = std::collections::HashSet::new();
        let mut members = Vec::new();
        let store = self.engine.store();
        while node != nil && seen.insert(node.clone()) {
            let one = |p: &Term| {
                scan(
                    store,
                    [Some(node.clone()), Some(p.clone()), None],
                    graph.as_ref(),
                )
                .map_err(|e| JsValue::from(JsError::new(&e)))
            };
            if let Some(quad) = one(&first)?.first() {
                members.push(quad.object.clone());
            }
            let Some(next) = one(&rest)?.first().map(|q| q.object.clone()) else {
                break;
            };
            node = next;
        }
        terms_to_js(members.iter().map(Term::as_ref))
    }

    /// Everything the store holds, as a document in `format`, with `prefixes`
    /// (`{prefix: namespace}`) where the format has them. As `dump`, which it is with
    /// prefixes. `options.pretty` lays Turtle and TriG out for people to read.
    #[wasm_bindgen(js_name = serialize)]
    pub fn serialize_store(
        &self,
        format: &str,
        #[wasm_bindgen(unchecked_param_type = "Prefixes | null | undefined")] prefixes: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "SerializeOptions")] options: Option<
            js_sys::Object,
        >,
    ) -> Result<String, JsValue> {
        let rdf_format = crate::format_by_name(format)?;
        let prefixes = prefix_pairs(&prefixes)?;
        let session = self.session()?;
        let view = self.engine.view(&session);
        let (_, bytes) = holos_engine::dump::write_with(
            &view,
            rdf_format,
            &prefixes,
            pretty(options.as_ref()),
            Vec::new(),
        )
        .map_err(|e| failed("serialising the store", &e))?;
        String::from_utf8(bytes).map_err(|e| failed("the serialiser produced invalid UTF-8", &e))
    }

    /// The store's named graphs, as rdf-js terms.
    #[wasm_bindgen(js_name = namedGraphs, unchecked_return_type = "(NamedNode | BlankNode)[]")]
    pub fn named_graphs(&self) -> Result<js_sys::Array, JsValue> {
        let store = self.engine.store();
        let mut graphs = Vec::new();
        for id in store
            .named_graphs()
            .map_err(|e| failed("listing the named graphs", &e))?
        {
            if let Ok(Some(term)) = store.decode_term(id) {
                graphs.push(term);
            }
        }
        terms_to_js(graphs.iter().map(Term::as_ref))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use holos_engine::Engine;
    use oxrdfio::RdfFormat;

    fn engine() -> Engine {
        let mut engine = Engine::new();
        engine
            .bulk_load(
                b"<urn:a> <urn:p> <urn:b> . <urn:a> <urn:q> \"x\" . <urn:c> <urn:p> <urn:b> .
                  <urn:list> <urn:has> ( <urn:one> <urn:two> ) .
                  <urn:g> { <urn:a> <urn:p> <urn:b> . }"
                    .as_slice(),
                RdfFormat::TriG,
                None,
            )
            .expect("load");
        engine
    }

    fn named(iri: &str) -> Term {
        NamedNode::new_unchecked(iri).into()
    }

    #[test]
    fn scan_matches_a_pattern_in_every_graph_or_one() {
        let engine = engine();
        let store = engine.store();
        let every = scan(
            store,
            [Some(named("urn:a")), Some(named("urn:p")), None],
            None,
        )
        .expect("scan");
        assert_eq!(every.len(), 2, "the default graph and <urn:g>: {every:?}");
        let default = scan(
            store,
            [Some(named("urn:a")), Some(named("urn:p")), None],
            Some(&GraphName::DefaultGraph),
        )
        .expect("scan");
        assert_eq!(default.len(), 1);
        let in_g = scan(
            store,
            [None, None, None],
            Some(&NamedNode::new_unchecked("urn:g").into()),
        )
        .expect("scan");
        assert_eq!(in_g.len(), 1);
        assert_eq!(in_g[0].graph_name, NamedNode::new_unchecked("urn:g").into());
        let nothing = scan(store, [Some(named("urn:never")), None, None], None).expect("scan");
        assert!(nothing.is_empty(), "an unknown term matches nothing");
    }
}
