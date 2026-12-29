//! The algebra of a SPARQL query or update, written in SSE.
//!
//! SSE, SPARQL S-Expressions, is the notation Jena introduced for the algebra a query compiles
//! to: `SELECT ?s WHERE { ?s ?p ?o }` is `(project (?s) (bgp (triple ?s ?p ?o)))`. Reading
//! it shows what a query means once its syntax is gone: which patterns are joined, where a
//! `FILTER` applies, what an `OPTIONAL` is a left join of. That is the question a query plan
//! does not answer, since a plan says how the engine runs a query, not what it asked.
//!
//! The text is parsed with the parser every entry point uses ([`crate::Engine::parser`]), so
//! the algebra is the one the engine plans from, custom aggregates included.

use crate::EngineError;
use spargebra::SparqlParser;

/// The SSE of `text`, read as a query or, if it is not one, as an update.
///
/// `base` resolves relative IRIs, as a query's `BASE` would.
///
/// # Errors
///
/// [`EngineError::Syntax`] when `text` is neither. The error is the query parser's when the
/// text uses a query form (`SELECT`, `CONSTRUCT`, `DESCRIBE` or `ASK`) and the update
/// parser's otherwise, since that is the reading the author meant.
/// [`EngineError::BadRequest`] for a `base` that is not an IRI.
pub fn sparql_algebra(text: &str, base: Option<&str>) -> Result<String, EngineError> {
    let query_error = match parser(base)?.parse_query(text) {
        Ok(query) => return Ok(query.to_sse()),
        Err(error) => error,
    };
    match parser(base)?.parse_update(text) {
        Ok(update) => Ok(update.to_sse()),
        Err(update_error) if !uses_query_form(text) => Err(update_error.into()),
        Err(_) => Err(query_error.into()),
    }
}

fn parser(base: Option<&str>) -> Result<SparqlParser, EngineError> {
    let parser = crate::Engine::parser();
    match base {
        Some(base) => parser
            .with_base_iri(base)
            .map_err(|e| EngineError::BadRequest(format!("base <{base}>: {e}"))),
        None => Ok(parser),
    }
}

/// Whether `text` has a query form keyword as a word, outside comments and IRIs. Strings are
/// not skipped, so a literal holding `"select"` counts; the cost is only which of two syntax
/// errors is shown.
fn uses_query_form(text: &str) -> bool {
    let mut words = String::with_capacity(text.len());
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        let mut in_iri = false;
        for c in line.chars() {
            match c {
                '<' => in_iri = true,
                '>' => in_iri = false,
                _ if in_iri => {}
                c if c.is_alphanumeric() => words.push(c.to_ascii_uppercase()),
                _ => words.push(' '),
            }
        }
        words.push(' ');
    }
    words
        .split_whitespace()
        .any(|w| matches!(w, "SELECT" | "CONSTRUCT" | "DESCRIBE" | "ASK"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_written_as_its_algebra() {
        let sse = sparql_algebra("SELECT ?s WHERE { ?s ?p ?o }", None).unwrap();
        assert_eq!(sse, "(project (?s) (bgp (triple ?s ?p ?o)))");
    }

    #[test]
    fn an_optional_is_a_left_join_and_a_filter_wraps_what_it_filters() {
        let sse = sparql_algebra(
            "PREFIX ex: <http://example.org/> \
             SELECT * WHERE { ?s ex:a ?a OPTIONAL { ?s ex:b ?b } FILTER(?a > 1) }",
            None,
        )
        .unwrap();
        assert!(
            sse.contains("(filter (> ?a \"1\"^^<http://www.w3.org/2001/XMLSchema#integer>)"),
            "{sse}"
        );
        assert!(sse.contains("(leftjoin"), "{sse}");
        assert!(sse.contains("<http://example.org/a>"), "{sse}");
    }

    #[test]
    fn an_update_is_written_too() {
        let sse = sparql_algebra(
            "INSERT DATA { <http://example.org/s> <http://example.org/p> 1 }",
            None,
        )
        .unwrap();
        assert!(sse.starts_with("(update"), "{sse}");
        assert!(sse.contains("insertData"), "{sse}");
    }

    #[test]
    fn a_custom_aggregate_parses_as_the_engine_parses_it() {
        let sse = sparql_algebra(
            "PREFIX geof: <http://www.opengis.net/def/function/geosparql/> \
             SELECT (geof:aggUnion(?g) AS ?u) WHERE { ?f ?p ?g }",
            None,
        )
        .unwrap();
        assert!(
            sse.contains("http://www.opengis.net/def/function/geosparql/aggUnion"),
            "{sse}"
        );
    }

    #[test]
    fn a_relative_iri_is_resolved_against_the_base() {
        let sse =
            sparql_algebra("SELECT * WHERE { <s> ?p ?o }", Some("http://example.org/")).unwrap();
        assert!(sse.contains("<http://example.org/s>"), "{sse}");
    }

    #[test]
    fn a_broken_query_gets_the_query_parsers_error_and_a_broken_update_the_update_parsers() {
        let query = sparql_algebra("SELECT ?s WHERE { ?s ?p }", None).unwrap_err();
        let update = sparql_algebra("INSERT DATA { <http://example.org/s> }", None).unwrap_err();
        assert!(matches!(query, EngineError::Syntax(_)), "{query}");
        assert!(matches!(update, EngineError::Syntax(_)), "{update}");
        assert_ne!(query.to_string(), update.to_string());
    }

    #[test]
    fn a_query_form_is_found_as_a_word_and_not_in_a_comment_or_an_iri() {
        assert!(uses_query_form("prefix ex: <x>\nselect * {}"));
        assert!(!uses_query_form("# select\nINSERT DATA {}"));
        assert!(!uses_query_form(
            "INSERT DATA { <http://example.org/ask> <p> <o> }"
        ));
        assert!(!uses_query_form("DELETE WHERE { ?selected ?p ?o }"));
    }

    #[test]
    fn a_base_that_is_not_an_iri_is_refused() {
        let error = sparql_algebra("SELECT * {}", Some("not an iri")).unwrap_err();
        assert!(matches!(error, EngineError::BadRequest(_)), "{error}");
    }
}
