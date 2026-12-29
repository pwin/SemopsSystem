//! WebAssembly bindings for the HOLOS store and SPARQL engine.
//!
//! The same surface as the Python bindings (`crates/holos-python`), reduced to what a
//! single-threaded host without a filesystem can honour: build a store, load RDF from a
//! string, ask a SPARQL query. A caller who knows the Python bindings will recognise the
//! shape, and — deliberately — the *answers* are identical, because both are thin wrappers
//! over the same `holos_engine::Engine`.
//!
//! # What a wasm build cannot do, and why
//!
//! None of these are oversights. Each is a property of the host rather than of the engine:
//!
//! * **No persistence.** RocksDB does not build for wasm32, so the store is in memory. That
//!   is the default backend anyway — `holos-store`'s `rocksdb` feature is opt-in — so this
//!   is the ordinary build rather than a stripped one.
//! * **No file paths.** `std::fs` compiles for wasm32 and then fails at runtime, so RDF
//!   arrives as a string the host has already read. Nothing is streamed, so a load costs
//!   memory proportional to the document; a browser tab is not where a 60 GB dump goes.
//! * **No spilling `ORDER BY`.** The external merge sort needs somewhere to put its run
//!   files. A sort here is bounded by memory instead, and a large one exhausts the module
//!   rather than reaching for disk.
//! * **No query timeout and no memory ceiling.** Both are enforced by a watchdog thread
//!   sampling a clock, and `wasm32-unknown-unknown` has neither.
//!   `holos_engine::QueryOptions::guard` returns `None` there, and this module exposes no
//!   way to ask for a limit — so nobody can set one and believe it is being honoured.
//! * **One thread.** A load parses and interns in one serial loop instead of overlapping
//!   them. Same answer, same order, less throughput.
//!
//! # Why the panic hook
//!
//! A Rust panic reaches JS as `RuntimeError: unreachable`, with no message and no stack,
//! which is indistinguishable from a bug in the host. `console_error_panic_hook` makes it
//! say what failed. Installed by [`start`], which wasm-bindgen calls on module
//! instantiation, so a host cannot forget to.
#![allow(clippy::needless_pass_by_value)]

mod graph;
mod rdfjs;
mod service;

pub use graph::{parse, serialize, sparql_algebra};

use holos_engine::spatial::SpatialIndex;
use holos_engine::{Engine, QueryOptions};
use holos_security::{Policy, Principal, Session};
use oxrdfio::{RdfFormat, RdfSerializer};
use rdfjs::term_to_js;
use spareval::QueryResults;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

/// Installs the panic hook. Called by wasm-bindgen when the module is instantiated, unless
/// the `start` feature is off and a module that links this crate installs it.
#[cfg_attr(feature = "start", wasm_bindgen(start))]
pub fn start() {
    console_error_panic_hook::set_once();
}

/// The RDF syntax a name stands for.
///
/// The same names the Python bindings accept, so a format string is portable between them.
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
            return Err(JsError::new(&format!(
                "unknown RDF format {other:?}; expected turtle, ntriples, trig, nquads, \
                 rdfxml, n3 or jsonld"
            ))
            .into())
        }
    })
}

fn failed(context: &str, error: &impl std::fmt::Display) -> JsValue {
    JsError::new(&format!("{context}: {error}")).into()
}

/// An in-memory RDF 1.2 store with a SPARQL 1.2 engine over it.
#[wasm_bindgen]
pub struct Store {
    engine: Engine,
    /// Answers to `SERVICE` clauses, supplied by the host. See `service.rs` for why a cache
    /// rather than a network client, and `queryFederated` for how the host fills it.
    services: crate::service::CachingServiceHandler,
    /// An R-tree over the store's geometry literals, so a topology query against a constant
    /// region probes the tree rather than testing every geometry. Brought up to date after
    /// every write, at a cost proportional to the literals that write interned; and checked
    /// to be current before each use, so an index that missed a write costs a scan, never
    /// a row. The server keeps one the same way.
    spatial: Arc<SpatialIndex>,
}

#[wasm_bindgen]
impl Store {
    /// A new, empty store.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self {
            engine: Engine::new(),
            services: crate::service::CachingServiceHandler::new(),
            spatial: Arc::default(),
        }
    }

    /// Quads the store holds.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn size(&self) -> usize {
        self.engine.store().len()
    }

    /// Distinct terms in the dictionary.
    ///
    /// Reliably smaller than expected, because every integer, float, dateTime and short
    /// string is inlined into its 64-bit id and never reaches the dictionary at all.
    #[wasm_bindgen(getter, js_name = dictionarySize)]
    #[must_use]
    pub fn dictionary_size(&self) -> usize {
        self.engine.store().dictionary_len()
    }

    /// Load RDF from a string, returning how many quads were added.
    ///
    /// `format` takes the same names as the Python bindings. `base` resolves relative IRIs
    /// in the document.
    pub fn load(
        &mut self,
        text: &str,
        format: &str,
        base: Option<String>,
    ) -> Result<usize, JsValue> {
        let rdf_format = format_by_name(format)?;
        let added = self
            .engine
            .bulk_load(text.as_bytes(), rdf_format, base.as_deref())
            .map_err(|e| failed("loading RDF", &e))?;
        self.refresh_spatial();
        Ok(added)
    }

    /// Load Turtle, which is the common case.
    #[wasm_bindgen(js_name = loadTurtle)]
    pub fn load_turtle(&mut self, text: &str, base: Option<String>) -> Result<usize, JsValue> {
        self.load(text, "turtle", base)
    }

    /// Run a SPARQL 1.2 query.
    ///
    /// Returns a boolean for ASK, an array of N-Triples strings for CONSTRUCT and DESCRIBE,
    /// and for SELECT an array of objects keyed by variable name whose values are terms in
    /// RDF/JS shape — `{termType, value}`, plus `language` and `datatype` on a literal.
    ///
    /// **Terms rather than strings, since 0.17.0.** They were rendered as N-Triples strings,
    /// which made every consumer parse term syntax to get at a value, and no RDF library in
    /// JS accepts a bare term string as input. `{termType, value}` is what rdf-js specifies
    /// and what oxigraph returns, so a caller can hand these straight to n3 or compare them
    /// field by field. `queryRdf` is there for when a *document* is wanted instead.
    ///
    /// CONSTRUCT stays N-Triples strings, deliberately: it is one serialisation every RDF
    /// library in JS can parse without first agreeing on a term model, and a graph is
    /// usually wanted as a graph. A returned triple carries no trailing separator, matching
    /// the Python bindings; a caller reassembling a document adds one.
    #[wasm_bindgen(unchecked_return_type = "QueryResult")]
    pub fn query(&self, query: &str, base: Option<String>) -> Result<JsValue, JsValue> {
        // Anonymous and permit-all: policy enforcement is a server concern, and a module
        // running inside the caller's own process has nobody to keep secrets from. The
        // engine still goes through the session and view, so this is the same evaluation
        // path the server takes rather than a shortcut around it.
        let session = Session::open(
            self.engine.store(),
            Principal::anonymous(),
            Policy::permit_all(),
        )
        .map_err(|e| failed("opening a session", &e))?;
        let view = self.engine.view(&session);
        let (results, _) = Engine::query_with(&view, query, &self.options(base))
            .map_err(|e| failed("querying", &e))?;

        Self::results_to_js(results)
    }

    /// The query plan, as JSON, with the statistics from actually running it.
    ///
    /// HOLOS has had this since the CLI's `--explain`; it was simply not reachable from here,
    /// so a browser could run a query far faster than a server and still not say how.
    ///
    /// **It evaluates.** The results are drained and discarded, because an explanation
    /// serialised before the results are consumed reports zeroes for every operator — the
    /// statistics are gathered as rows flow through it. So this costs a full run and answers
    /// what that run did, rather than what the planner intended.
    ///
    /// # Errors
    ///
    /// As `query`, plus the case where the engine returns no explanation at all, which would
    /// mean the request for one was dropped on the way through.
    pub fn explain(&self, query: &str, base: Option<String>) -> Result<String, JsValue> {
        let session = Session::open(
            self.engine.store(),
            Principal::anonymous(),
            Policy::permit_all(),
        )
        .map_err(|e| failed("opening a session", &e))?;
        let view = self.engine.view(&session);

        let options = self.options(base).explaining();
        let (results, explanation) =
            Engine::query_with(&view, query, &options).map_err(|e| failed("querying", &e))?;

        // Drained before the explanation is written, not after: see above.
        match results {
            QueryResults::Boolean(_) => {}
            QueryResults::Graph(triples) => {
                for triple in triples {
                    triple.map_err(|e| failed("reading a result triple", &e))?;
                }
            }
            QueryResults::Solutions(solutions) => {
                for solution in solutions {
                    solution.map_err(|e| failed("reading a solution", &e))?;
                }
            }
        }

        let Some(explanation) = explanation else {
            return Err(JsError::new(
                "the engine returned no explanation, which should not happen when one was asked                  for",
            )
            .into());
        };
        let mut out = Vec::new();
        explanation
            .write_in_json(&mut out)
            .map_err(|e| failed("writing the explanation", &e))?;
        String::from_utf8(out).map_err(|e| failed("the explanation was not UTF-8", &e))
    }

    /// Apply a SPARQL 1.1 Update, returning what changed:
    /// `{inserted, deleted, graphsCreated, graphsDropped}`.
    ///
    /// **All-or-nothing.** If any operation fails the store is left exactly as it was, so a
    /// refused write cannot leave half an update behind.
    #[wasm_bindgen(unchecked_return_type = "UpdateReport")]
    pub fn update(&mut self, update: &str, base: Option<String>) -> Result<JsValue, JsValue> {
        let mut session = Session::open(
            self.engine.store(),
            Principal::anonymous(),
            Policy::permit_all(),
        )
        .map_err(|e| failed("opening a session", &e))?;
        let outcome =
            holos_engine::update::update(&mut self.engine, &mut session, update, base.as_deref())
                .map_err(|e| failed("updating", &e))?;
        self.refresh_spatial();

        let out = js_sys::Object::new();
        for (key, value) in [
            ("inserted", outcome.inserted),
            ("deleted", outcome.deleted),
            ("graphsCreated", outcome.graphs_created),
            ("graphsDropped", outcome.graphs_dropped),
        ] {
            let _ = js_sys::Reflect::set(
                &out,
                &JsValue::from_str(key),
                // f64, because a JS number is one and usize would silently become a BigInt
                // for large values -- which is a different type to a caller doing
                // arithmetic on it.
                &JsValue::from_f64(value as f64),
            );
        }
        Ok(out.into())
    }

    /// Materialise entailments into a graph of their own, as `holos entail` and the Python
    /// binding's `Store.entail` do.
    ///
    /// `profile` is `"rdfs"` (the default) or `"owl-rl"`: the OWL 2 RL/RDF rules on top of
    /// RDFS. The conclusions go into `graph`, `https://holos.dev/ns#entailed` unless named,
    /// so a query sees them by naming the graph (`GRAPH <…> { … }`) and `update("DROP GRAPH
    /// <…>")` removes them again.
    ///
    /// Returns `{added, rounds, graph, profile, inconsistencyCount, inconsistencies}`. Under
    /// `"owl-rl"`, `inconsistencies` holds one `{rule, message, terms}` per contradiction the
    /// rules found (`cax-dw`, `eq-diff1`, `cls-com`, …), the first thousand of them, with the
    /// terms the rule matched in rdf-js shape: the individual and the two classes, the two
    /// individuals. The closure is written even when there are some.
    ///
    /// Running it twice adds nothing the second time. A closure larger than `budget` new
    /// triples (ten million by default) is refused and writes nothing.
    #[wasm_bindgen(unchecked_return_type = "EntailReport")]
    pub fn entail(
        &mut self,
        profile: Option<String>,
        graph: Option<String>,
        budget: Option<usize>,
    ) -> Result<JsValue, JsValue> {
        use holos_engine::entailment::{self, Profile};
        let profile = profile.unwrap_or_else(|| "rdfs".to_owned());
        let regime = match profile.as_str() {
            "rdfs" => Profile::Rdfs,
            "owl-rl" => Profile::OwlRl,
            other => {
                return Err(JsError::new(&format!(
                    "unknown profile {other:?}; expected \"rdfs\" or \"owl-rl\""
                ))
                .into())
            }
        };
        let iri = graph.unwrap_or_else(|| entailment::DEFAULT_GRAPH_IRI.to_owned());
        let graph_node =
            oxrdf::NamedNode::new(&iri).map_err(|e| failed(&format!("graph {iri:?}"), &e))?;
        // The graph name has to be a term id, and interning it is the only way to get one:
        // encoding a quad interns its terms without inserting it. As the Python binding does.
        let graph_id = self
            .engine
            .store_mut()
            .encode_quad(
                oxrdf::Quad::new(
                    graph_node.clone(),
                    oxrdf::NamedNode::new_unchecked("https://holos.dev/ns#entailmentGraphMarker"),
                    graph_node,
                    oxrdf::GraphName::DefaultGraph,
                )
                .as_ref(),
            )
            .map_err(|e| failed("naming the graph", &e))?
            .object;
        let mut session = Session::open(
            self.engine.store(),
            Principal::anonymous(),
            Policy::permit_all(),
        )
        .map_err(|e| failed("opening a session", &e))?;
        let report = entailment::materialise_profile(
            &mut self.engine,
            &mut session,
            Some(graph_id),
            budget.unwrap_or(entailment::DEFAULT_BUDGET),
            regime,
        )
        .map_err(|e| failed("entailing", &e))?;
        self.refresh_spatial();

        let out = js_sys::Object::new();
        let set = |object: &js_sys::Object, key: &str, value: &JsValue| {
            let _ = js_sys::Reflect::set(object, &JsValue::from_str(key), value);
        };
        // f64, for the reason `update` gives.
        set(&out, "added", &JsValue::from_f64(report.added as f64));
        set(&out, "rounds", &JsValue::from_f64(report.rounds as f64));
        set(&out, "graph", &JsValue::from_str(&iri));
        set(&out, "profile", &JsValue::from_str(&profile));
        set(
            &out,
            "inconsistencyCount",
            &JsValue::from_f64(report.clash_count as f64),
        );
        let clashes = js_sys::Array::new();
        for clash in &report.clashes {
            let item = js_sys::Object::new();
            set(&item, "rule", &JsValue::from_str(clash.rule));
            set(&item, "message", &JsValue::from_str(&clash.message));
            let terms = js_sys::Array::new();
            for term in &clash.terms {
                terms.push(&term_to_js(term));
            }
            set(&item, "terms", &terms.into());
            // The triples the rule matched: asserted (with their graphs), entailed or implied.
            let premises = js_sys::Array::new();
            for p in &clash.premises {
                let premise = js_sys::Object::new();
                let subject: oxrdf::Term = p.triple.subject.clone().into();
                let predicate: oxrdf::Term = p.triple.predicate.clone().into();
                set(&premise, "subject", &term_to_js(&subject));
                set(&premise, "predicate", &term_to_js(&predicate));
                set(&premise, "object", &term_to_js(&p.triple.object));
                set(&premise, "status", &JsValue::from_str(p.status_name()));
                let graphs = js_sys::Array::new();
                for g in p.graph_names() {
                    graphs.push(&JsValue::from_str(&g));
                }
                set(&premise, "graphs", &graphs.into());
                premises.push(&premise.into());
            }
            set(&item, "premises", &premises.into());
            clashes.push(&item.into());
        }
        set(&out, "inconsistencies", &clashes.into());
        Ok(out.into())
    }

    /// Run a CONSTRUCT or DESCRIBE and return the graph serialised in `format`.
    ///
    /// For when a caller wants a *document* rather than terms: a preview pane showing
    /// Turtle, or a payload to hand to something that parses RDF but does not speak this
    /// binding's shapes. `query` remains the way to get the triples themselves.
    ///
    /// A SELECT or ASK is refused rather than serialised, because neither produces a graph
    /// and "here is an empty document" would be the wrong way to say so.
    #[wasm_bindgen(js_name = queryRdf)]
    pub fn query_rdf(
        &self,
        query: &str,
        format: &str,
        base: Option<String>,
    ) -> Result<String, JsValue> {
        let rdf_format = format_by_name(format)?;
        let session = Session::open(
            self.engine.store(),
            Principal::anonymous(),
            Policy::permit_all(),
        )
        .map_err(|e| failed("opening a session", &e))?;
        let view = self.engine.view(&session);
        let (results, _) = Engine::query_with(&view, query, &self.options(base))
            .map_err(|e| failed("querying", &e))?;

        let QueryResults::Graph(triples) = results else {
            return Err(JsError::new(
                "queryRdf needs a CONSTRUCT or DESCRIBE; a SELECT or ASK produces no graph to                  serialise -- use query() for those",
            )
            .into());
        };

        let mut writer = RdfSerializer::from_format(rdf_format).for_writer(Vec::new());
        for triple in triples {
            let triple = triple.map_err(|e| failed("reading a result triple", &e))?;
            writer
                .serialize_triple(triple.as_ref())
                .map_err(|e| failed("serialising a result triple", &e))?;
        }
        let bytes = writer
            .finish()
            .map_err(|e| failed("finishing the document", &e))?;
        String::from_utf8(bytes).map_err(|e| failed("the serialiser produced invalid UTF-8", &e))
    }

    /// The options every query from this store runs with: the spatial index, and the base
    /// IRI when there is one.
    fn options(&self, base: Option<String>) -> QueryOptions {
        let options = QueryOptions::new().with_spatial(Arc::clone(&self.spatial));
        match base {
            Some(base) => options.with_base_iri(base),
            None => options,
        }
    }

    /// Brings the spatial index up to date after a write. A failure loses speed, not
    /// answers: the query path sees the index no longer describes the store and scans.
    fn refresh_spatial(&self) {
        let _ = self.spatial.refresh(self.engine.store());
    }

    /// Query results as the JavaScript values documented on [`Self::query`].
    ///
    /// Shared by `query` and `queryFederated` rather than written twice: the two have to
    /// produce the same shapes or a host cannot move between them, and two copies of this
    /// match is how they would stop.
    fn results_to_js(results: QueryResults<'_>) -> Result<JsValue, JsValue> {
        match results {
            QueryResults::Boolean(value) => Ok(JsValue::from_bool(value)),
            QueryResults::Graph(triples) => {
                let out = js_sys::Array::new();
                for triple in triples {
                    let triple = triple.map_err(|e| failed("reading a result triple", &e))?;
                    out.push(&JsValue::from_str(&triple.to_string()));
                }
                Ok(out.into())
            }
            QueryResults::Solutions(solutions) => {
                let names: Vec<String> = solutions
                    .variables()
                    .iter()
                    .map(|v| v.as_str().to_owned())
                    .collect();
                // The rows go to JavaScript as one JSON text, not a property at a time
                // (pwin/SemopsSystem#93): see rdfjs.rs.
                let mut rows = rdfjs::Rows::new();
                for solution in solutions {
                    let solution = solution.map_err(|e| failed("reading a solution", &e))?;
                    // An unbound variable is left off the object rather than set to null.
                    // "This row has no value here" and "this row has the value null" are
                    // different facts, and RDF has no null to mean the first.
                    rows.push(names.iter().filter_map(|name| {
                        solution
                            .get(name.as_str())
                            .map(|term| (name.as_str(), term))
                    }));
                }
                let out = rows.finish()?;
                // The projected variables, in order, on the array itself.
                //
                // Added in 0.19.0 because the rows cannot carry this. An unbound variable is
                // absent from a row, so a variable unbound in *every* row is invisible, and a
                // result with no rows has no columns at all -- while `head.vars` in the SPARQL
                // results JSON format must list every projected variable either way. Without
                // it a caller has to parse the projection out of the query text, which the
                // turtle-editor-viewer was doing, with a regex, for exactly this reason.
                //
                // A property on the array rather than a wrapper object, so `result.length` and
                // `for (const row of result)` keep working on what `query` already returned.
                let variables = js_sys::Array::new();
                for name in &names {
                    variables.push(&JsValue::from_str(name));
                }
                js_sys::Reflect::set(&out, &JsValue::from_str("variables"), &variables)?;
                Ok(out.into())
            }
        }
    }

    /// Run a query that may contain `SERVICE`, one pass at a time.
    ///
    /// Returns `{pending: [{endpoint, query}, …]}` when the engine asked for an endpoint this
    /// store has no answer for, and `{result: …}` -- shaped exactly as `query` returns -- when
    /// it did not. The host fetches each pending query, hands it back with `cacheService`, and
    /// calls this again:
    ///
    /// ```js
    /// for (let round = 0; round < 8; round += 1) {
    ///   const pass = store.queryFederated(q, undefined);
    ///   if (!pass.pending.length) return pass.result;
    ///   for (const { endpoint, query } of pass.pending) {
    ///     // The host decides what may be called. Nothing in the wasm can reach the network.
    ///     store.cacheService(endpoint, query, await fetchSparqlJson(endpoint, query));
    ///   }
    /// }
    /// throw new Error('SERVICE did not settle');
    /// ```
    ///
    /// **A pass with anything pending has wrong results, and says so by having them.** The
    /// unanswered `SERVICE` contributed no rows, so the join above it lost rows too. Discard
    /// `result` whenever `pending` is non-empty rather than showing it.
    ///
    /// More than two rounds are possible and not a fault: a `SERVICE` whose pattern carries
    /// bindings from an earlier join only takes its final shape once that join has rows, so an
    /// answer can reveal a request that could not have been seen before. The cap belongs to the
    /// host because only the host knows how long it is prepared to wait.
    ///
    /// A query with no `SERVICE` never consults the handler, so `pending` is empty and this is
    /// `query` with one more allocation.
    #[wasm_bindgen(js_name = queryFederated, unchecked_return_type = "FederatedPass")]
    pub fn query_federated(&self, query: &str, base: Option<String>) -> Result<JsValue, JsValue> {
        self.services.begin_pass();

        let session = Session::open(
            self.engine.store(),
            Principal::anonymous(),
            Policy::permit_all(),
        )
        .map_err(|e| failed("opening a session", &e))?;
        let view = self.engine.view(&session);
        // Parsed here rather than inside the engine, because the handler-taking entry point
        // takes a parsed query -- it is the one place a caller supplies its own handler, so it
        // cannot also be the one that hides the parse. Same construction holos-engine uses.
        let mut parser = Engine::parser();
        if let Some(base) = base.as_deref() {
            parser = parser
                .with_base_iri(base)
                .map_err(|e| failed("the base IRI is not an IRI", &e))?;
        }
        let parsed = parser
            .parse_query(query)
            .map_err(|e| failed("parsing the query", &e))?;
        let options = self
            .options(None)
            .with_service_handler(self.services.clone());
        let (results, _) = Engine::query_prepared_with_options(&view, &parsed, &options)
            .map_err(|e| failed("querying", &e))?;
        let value = Self::results_to_js(results)?;

        let pending = js_sys::Array::new();
        for request in self.services.pending() {
            let entry = js_sys::Object::new();
            let _ = js_sys::Reflect::set(
                &entry,
                &JsValue::from_str("endpoint"),
                &JsValue::from_str(&request.endpoint),
            );
            let _ = js_sys::Reflect::set(
                &entry,
                &JsValue::from_str("query"),
                &JsValue::from_str(&request.query),
            );
            pending.push(&entry);
        }

        let out = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&out, &JsValue::from_str("pending"), &pending);
        let _ = js_sys::Reflect::set(&out, &JsValue::from_str("result"), &value);
        Ok(out.into())
    }

    /// Give the store an endpoint's answer to one of `queryFederated`'s pending queries.
    ///
    /// `results` is SPARQL Results JSON, which is what an endpoint returns for
    /// `Accept: application/sparql-results+json`. `query` must be the string the pending entry
    /// carried, byte for byte: it is the cache key, so a reformatted query is a different
    /// question and will be asked again.
    #[wasm_bindgen(js_name = cacheService)]
    pub fn cache_service(&self, endpoint: &str, query: &str, results: &str) {
        self.services.cache(endpoint, query, results);
    }

    /// Everything the store holds, serialised in `format`.
    ///
    /// Use N-Quads or TriG for a store with named graphs. Turtle and N-Triples have nowhere
    /// to put a graph name, and the serialiser **refuses** such a quad rather than writing
    /// it into the default graph — measured, and the right behaviour: flattening would move
    /// data between graphs while reporting success. The error says which formats can carry
    /// it. A store with only a default graph serialises to any of the four.
    ///
    /// This is how a caller enumerates the store: there is no quad iterator on this binding,
    /// because crossing the boundary once with a document beats crossing it once per quad,
    /// and every JS RDF library can parse what comes back.
    pub fn dump(&self, format: &str) -> Result<String, JsValue> {
        let rdf_format = format_by_name(format)?;
        let session = Session::open(
            self.engine.store(),
            Principal::anonymous(),
            Policy::permit_all(),
        )
        .map_err(|e| failed("opening a session", &e))?;
        let view = self.engine.view(&session);
        // The same dump as the command line, Python and the server: one pass over the
        // default graph and every named graph, refusing a named graph in a format that
        // cannot carry one with a message that names the formats that can.
        let (_, bytes) = holos_engine::dump::write(&view, rdf_format, Vec::new())
            .map_err(|e| failed("dumping the store", &e))?;
        String::from_utf8(bytes).map_err(|e| failed("the serialiser produced invalid UTF-8", &e))
    }
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}
