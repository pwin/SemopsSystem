//! TARQL queries against their ontology set report what the suite's `tarql-prefix-alignment`
//! reports.
//!
//! `fixtures/tarql/expected/alignment.json` is the suite's own report, from
//! `sketch/prefix_alignment.py` at commit d9300e6, over the queries in `drift/`, `facts/` and
//! `alignment/` against `ontology.ttl`, run from `fixtures/tarql/`: its fields and its text,
//! with `/` in the paths. Between them the queries seed each kind of prefix misalignment, an
//! undeclared class and two undeclared properties.

use semops_checks::run::alignment::{self, Ontology};
use semops_checks::run::tarql::{self, Source};
use serde::Deserialize;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tarql")
}

/// A path as the suite's run from `fixtures/tarql/` names it.
fn relative(path: &str) -> String {
    let root = format!("{}/", fixtures().display()).replace('\\', "/");
    path.replace(&root, "")
}

fn queries() -> Vec<Source> {
    let folders: Vec<PathBuf> = ["drift", "facts", "alignment"]
        .iter()
        .map(|f| fixtures().join(f))
        .collect();
    let paths: Vec<&Path> = folders.iter().map(PathBuf::as_path).collect();
    tarql::read(&paths)
        .expect("queries")
        .into_iter()
        .map(|s| Source {
            path: relative(&s.path),
            text: s.text,
        })
        .collect()
}

#[derive(Debug, Deserialize, PartialEq)]
struct Misalignment {
    tarql_file: String,
    prefix: String,
    tarql_namespace: String,
    kind: String,
    detail: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Term {
    kind: String,
    term: String,
    detail: String,
}

#[derive(Deserialize)]
struct Expected {
    prefix_misalignments: Vec<Misalignment>,
    undeclared_terms: Vec<Term>,
    is_clean: bool,
    text: String,
}

#[test]
fn the_report_is_the_suites() {
    let ontology = Ontology::read(&[fixtures().join("ontology.ttl").as_path()]).expect("ontology");
    let report = alignment::check(&queries(), &ontology, &alignment::ignored(&[])).expect("report");
    let expected: Expected = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("expected/alignment.json")).expect("expected"),
    )
    .expect("json");
    let ours: Vec<Misalignment> = report
        .prefix_misalignments
        .iter()
        .map(|m| Misalignment {
            tarql_file: m.tarql_file.clone(),
            prefix: m.prefix.clone(),
            tarql_namespace: m.tarql_namespace.clone(),
            kind: m.kind.to_owned(),
            detail: relative(&m.detail),
        })
        .collect();
    assert_eq!(ours, expected.prefix_misalignments);
    let terms: Vec<Term> = report
        .undeclared_terms
        .iter()
        .map(|t| Term {
            kind: t.kind.to_owned(),
            term: t.term.clone(),
            detail: t.detail.clone(),
        })
        .collect();
    assert_eq!(terms, expected.undeclared_terms);
    assert_eq!(report.is_clean, expected.is_clean);
    // The suite's report, then what its tool does not read: the IRIs the WHERE clauses name.
    // holders_to_rdf.rq names catalogue:Lender, which the ontology does not declare, beside
    // catalogue:Item, which it does; the drift and facts queries name only tarql: and xsd:
    // terms, outside vocabularies the ontology declares nothing in.
    let iris: Vec<(&str, &str)> = report
        .undeclared_iris
        .iter()
        .map(|i| (i.tarql_file.as_str(), i.iri.as_str()))
        .collect();
    assert_eq!(
        iris,
        [(
            "alignment/holders_to_rdf.rq",
            "https://example.org/catalogue/Lender"
        )]
    );
    assert!(report.unparsed_queries.is_empty());
    assert_eq!(
        relative(&report.text()),
        format!(
            "{}\n1 IRI(s) named in a WHERE clause but not declared in the ontology set:\n  \
             [undeclared_iri] alignment/holders_to_rdf.rq: <https://example.org/catalogue/Lender>",
            expected.text
        )
    );
}

fn source(text: &str) -> Source {
    Source {
        path: "q.rq".to_owned(),
        text: text.to_owned(),
    }
}

#[test]
fn a_where_clause_is_read_for_the_terms_it_names() {
    let iris = alignment::where_iris(&source(
        r#"PREFIX ex: <https://example.org/o#>
PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>
CONSTRUCT { ?s ex:built ex:InTemplate }
WHERE {
  ?s a ex:Pattern ; ex:path/ex:step ?o .
  VALUES ?v { ex:Valued }
  FILTER(?o != ex:Filtered && ?n = "1"^^ex:Datatype)
  BIND(ex:function(?o) AS ?f)
  GRAPH ex:graph { ?s ex:inGraph ?x }
  FILTER EXISTS { ?s ex:existing ?y }
  { SELECT ?s WHERE { ?s ex:selected ?z } }
}"#,
    ))
    .expect("parses");
    let named: Vec<&str> = iris
        .iter()
        .map(|i| i.trim_start_matches("https://example.org/o#"))
        .collect();
    // Patterns, paths, VALUES, constants and nested patterns; not the template, a function's
    // name, a literal's datatype or a graph's name.
    assert_eq!(
        named,
        [
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
            "Filtered",
            "Pattern",
            "Valued",
            "existing",
            "inGraph",
            "path",
            "selected",
            "step",
        ]
    );
}

#[test]
fn a_query_that_does_not_parse_is_listed_as_not_checked() {
    let ontology = Ontology::read(&[fixtures().join("ontology.ttl").as_path()]).expect("ontology");
    let broken = source(
        "PREFIX ex: <https://example.org/roads/>\nCONSTRUCT { ?a a ex:Road } WHERE { ?a undeclared:p ?b }",
    );
    let report = alignment::check(&[broken], &ontology, &alignment::ignored(&[])).expect("report");
    assert_eq!(report.unparsed_queries.len(), 1);
    assert_eq!(report.unparsed_queries[0].tarql_file, "q.rq");
    assert!(!report.is_clean, "a query not read is not a clean one");
    assert!(
        report.text().contains("[unparsed] q.rq: "),
        "{}",
        report.text()
    );
}

#[test]
fn an_ignored_prefix_and_a_clean_set() {
    let ontology = Ontology::read(&[fixtures().join("ontology.ttl").as_path()]).expect("ontology");
    let more = ["tarql".to_owned(), "exd".to_owned()];
    let report =
        alignment::check(&queries(), &ontology, &alignment::ignored(&more)).expect("report");
    assert!(
        report
            .prefix_misalignments
            .iter()
            .all(|m| m.prefix != "tarql" && m.prefix != "exd")
    );
    // A query that uses the ontology's own prefixes and terms has nothing to report.
    let clean = Source {
        path: "clean.rq".to_owned(),
        text: "PREFIX ex: <https://example.org/roads/>\nCONSTRUCT { ?r a ex:Road ; ex:hasSurface ?s }\nWHERE {}\n"
            .to_owned(),
    };
    let report = alignment::check(&[clean], &ontology, &alignment::ignored(&[])).expect("report");
    assert!(report.is_clean, "{report:?}");
    assert_eq!(
        report.text(),
        "No prefix/namespace misalignments or undeclared classes/properties found."
    );
}

#[test]
fn an_ontology_folder_is_read_for_its_ontology_files() {
    let ontology = Ontology::read(&[fixtures().as_path()]).expect("ontology");
    assert_eq!(
        ontology
            .files
            .iter()
            .map(|f| relative(f))
            .collect::<Vec<_>>(),
        ["ontology.ttl"]
    );
    let error = Ontology::read(&[fixtures().join("drift").as_path()]).expect_err("none there");
    assert!(error.to_string().contains("no ontology files"), "{error}");
}

/// The ontology set read from texts, as WebAssembly passes it, reports what the same
/// documents read from files report.
#[test]
fn an_ontology_read_from_texts_reports_as_one_read_from_files() {
    let path = fixtures().join("ontology.ttl");
    let text = std::fs::read_to_string(&path).expect("ontology");
    let from_files = Ontology::read(&[path.as_path()]).expect("ontology");
    // Named as the file reader names it, so the messages that name the file agree.
    let name = path.display().to_string().replace('\\', "/");
    let from_texts = Ontology::from_texts(&[(name.as_str(), text.as_str())]).expect("ontology");
    let ignore = alignment::ignored(&[]);
    let a = alignment::check(&queries(), &from_files, &ignore).expect("report");
    let b = alignment::check(&queries(), &from_texts, &ignore).expect("report");
    assert_eq!(
        serde_json::to_value(&a).expect("JSON")["prefix_misalignments"],
        serde_json::to_value(&b).expect("JSON")["prefix_misalignments"]
    );
    assert_eq!(
        serde_json::to_value(&a).expect("JSON")["undeclared_terms"],
        serde_json::to_value(&b).expect("JSON")["undeclared_terms"]
    );
    assert_eq!(a.is_clean, b.is_clean);
}

/// #184: five kinds of item a project's aligned mappings reported, none of them a misalignment.
#[test]
fn five_kinds_of_false_positive_are_not_reported() {
    let ontology = Ontology::from_texts(&[
        (
            "scx.ttl",
            "@prefix scx: <https://example.org/scx/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
scx:Link a owl:Class .
scx:suppliesTo a owl:ObjectProperty .
scx:rows a owl:DatatypeProperty .
xsd:date a rdfs:Datatype .
",
        ),
        // A vocabulary written with its own namespace as the empty prefix, which says what it
        // prefers to be called.
        (
            "geo.ttl",
            "@prefix : <http://www.opengis.net/ont/geosparql#> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix vann: <http://purl.org/vocab/vann/> .
<http://www.opengis.net/ont/geosparql> a owl:Ontology ;
  vann:preferredNamespacePrefix \"geo\" ;
  vann:preferredNamespaceUri \"http://www.opengis.net/ont/geosparql#\" .
:Feature a owl:Class .
",
        ),
        // And one that says nothing about a prefix.
        (
            "spdx.ttl",
            "@prefix : <http://spdx.org/rdf/terms#> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
:Checksum a owl:Class .
",
        ),
    ])
    .expect("ontology");
    let query = source(
        "PREFIX scx: <https://example.org/scx/>
PREFIX geo: <http://www.opengis.net/ont/geosparql#>
PREFIX spdx: <http://spdx.org/rdf/terms#>
PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>
CONSTRUCT {
  ?s scx:suppliesTo ?c ~ ?link .
  ?link a ?class ; ?property ?value ; scx:rows ?n .
  ?f a geo:Feature . ?k a spdx:Checksum .
}
WHERE {
  BIND (IRI(CONCAT(STR(scx:), ?slug)) AS ?link)
  BIND (STRDT(?bytes, xsd:nonNegativeInteger) AS ?n)
}",
    );
    let report = alignment::check(&[query], &ontology, &alignment::ignored(&[])).expect("report");
    assert!(report.prefix_misalignments.is_empty(), "{}", report.text());
    assert!(report.undeclared_terms.is_empty(), "{}", report.text());
    assert!(report.undeclared_iris.is_empty(), "{}", report.text());
}

#[test]
fn a_vocabulary_s_preferred_prefix_is_compared_and_a_real_typo_still_reported() {
    let ontology = Ontology::from_texts(&[(
        "geo.ttl",
        "@prefix : <http://www.opengis.net/ont/geosparql#> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix vann: <http://purl.org/vocab/vann/> .
<http://www.opengis.net/ont/geosparql> a owl:Ontology ;
  vann:preferredNamespacePrefix \"geo\" ;
  vann:preferredNamespaceUri \"http://www.opengis.net/ont/geosparql#\" .
:Feature a owl:Class .
",
    )])
    .expect("ontology");
    let query = source(
        "PREFIX gs: <http://www.opengis.net/ont/geosparql#>
CONSTRUCT { ?f a gs:Feature } WHERE { ?f gs:hasGeometrie ?g }",
    );
    let report = alignment::check(&[query], &ontology, &alignment::ignored(&[])).expect("report");
    let kinds: Vec<&str> = report.prefix_misalignments.iter().map(|m| m.kind).collect();
    assert_eq!(kinds, ["prefix_name_mismatch"], "{}", report.text());
    assert!(
        report.prefix_misalignments[0]
            .detail
            .contains("prefers 'geo:'")
    );
    let iris: Vec<&str> = report
        .undeclared_iris
        .iter()
        .map(|i| i.iri.as_str())
        .collect();
    assert_eq!(iris, ["http://www.opengis.net/ont/geosparql#hasGeometrie"]);
}
