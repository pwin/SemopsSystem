//! From `sh:ValidationResult`s to findings, and from several arms' findings to one list:
//! the suite's `checks/merge.py`, rule for rule, since the point is that the two report the
//! same rows.

use oxrdf::{Graph, NamedNodeRef, NamedOrBlankNodeRef, TermRef};
use std::collections::HashMap;

/// One finding: what the suite calls a result row.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Finding {
    /// `None` when no check in the registry claims the result.
    pub check_id: Option<String>,
    pub category: Option<String>,
    pub title: Option<String>,
    /// `Violation`, `Warning` or `Info`, or the severity IRI if it is none of those.
    pub severity: String,
    /// What the check declared, when a severity policy moved it ([`super::Severities`]);
    /// `None` when it was not moved, so a value means "this was re-mapped". Left out of JSON
    /// when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared_severity: Option<String>,
    /// The focus node's IRI, or a blank node's label (see `focus_is_blank`).
    pub focus_node: String,
    /// A property path in SPARQL syntax; several paths are sorted and joined with `, `.
    pub path: Option<String>,
    /// The values, sorted and joined with `, `; the focus node when the result has none.
    pub value: Option<String>,
    pub message: String,
    pub remediation: Option<String>,
    /// Which arms reported it: `sparql`, `literal-typing`.
    pub sources: Vec<String>,
    /// Whether the focus node is a blank node, whose label names nothing a reader can
    /// look up and differs between runs.
    pub focus_is_blank: bool,
    /// Where what the finding rests on came from: named graphs, or files for triples in a
    /// file's default graph ([`super::origins`]). Empty when unknown, or when everything
    /// checked came from one place; left out of JSON then.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<String>,
    /// What `origins` were taken from: `premises`, the asserted triples of the OWL 2 RL
    /// clash behind REA-005 and REA-006; `axiom`, the triples of the axiom outside a profile,
    /// for REA-010 to REA-012; `triple`, the finding's own triple; or `focus`, the triples
    /// describing its focus node. `None` when there are no origins.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basis: Option<&'static str>,
    /// The triples the check that made the finding says it rests on, and the basis they
    /// give: a clash's asserted premises, or an axiom's triples. What
    /// [`super::origins::attribute`] reads. Not reported.
    #[serde(skip)]
    pub grounds: Option<(&'static str, Vec<oxrdf::Triple>)>,
    /// The file the finding is in, when the check knows: the TARQL checks, which read query
    /// files, from a result's `oq:sourceFile`. Left out of JSON when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_file: Option<String>,
    /// The line in `source_file`, from 1, from a result's `oq:sourceLine`. Left out of JSON
    /// when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    /// When the registry names no check for the finding, the check it names itself by: the
    /// stem of the query file it came from, or its shape's `oq:checkId` (failing that, the
    /// shape's own name). [`unify`] keys on it beside `check_id`, so the findings of two
    /// checks a project's registry does not list stay two findings, while one such check
    /// found by both arms is still one (#187). `None` when `check_id` is set, or when
    /// nothing names the check. Not reported.
    #[serde(skip)]
    pub unmapped_as: Option<String>,
}

/// What a message calls a focus node with no name, as the portable queries do.
pub const ANONYMOUS_FOCUS: &str = "[a blank node]";

/// The predicate a result's clash premises are written with, as triple terms: a name of this
/// crate's own, read here and never reported.
pub(super) const PREMISE: &str = "https://semantechs.co.uk/ontology-quality/premise";

/// Likewise for the triples of the axiom a profile finding is about.
pub(super) const AXIOM: &str = "https://semantechs.co.uk/ontology-quality/axiom-triple";

/// Where in a file a result is, when the check that made it knows: the TARQL checks' queries
/// say so, from the facts graph.
const SOURCE_FILE: &str = "https://semantechs.co.uk/ontology-quality/sourceFile";
const SOURCE_LINE: &str = "https://semantechs.co.uk/ontology-quality/sourceLine";

/// Each predicate a result's grounds are written with, and the basis they give.
const GROUNDS: [(&str, &str); 2] = [(PREMISE, "premises"), (AXIOM, "axiom")];

const SH: &str = "http://www.w3.org/ns/shacl#";

fn sh(local: &'static str) -> NamedNodeRef<'static> {
    match local {
        "resultSeverity" => {
            NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#resultSeverity")
        }
        "focusNode" => NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#focusNode"),
        "resultPath" => NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#resultPath"),
        "value" => NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#value"),
        "resultMessage" => NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#resultMessage"),
        "sourceConstraintComponent" => {
            NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#sourceConstraintComponent")
        }
        "sourceShape" => NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#sourceShape"),
        "inversePath" => NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#inversePath"),
        "alternativePath" => {
            NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#alternativePath")
        }
        "zeroOrMorePath" => {
            NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#zeroOrMorePath")
        }
        "oneOrMorePath" => NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#oneOrMorePath"),
        "zeroOrOnePath" => NamedNodeRef::new_unchecked("http://www.w3.org/ns/shacl#zeroOrOnePath"),
        _ => unreachable!("not a SHACL term this module uses: {local}"),
    }
}

/// A term as Python's `str()` of an rdflib term gives it: an IRI without brackets, a
/// literal's lexical form, a blank node's bare label.
fn text(term: TermRef<'_>) -> String {
    match term {
        TermRef::NamedNode(n) => n.as_str().to_owned(),
        TermRef::BlankNode(b) => b.as_str().to_owned(),
        TermRef::Literal(l) => l.value().to_owned(),
        #[allow(unreachable_patterns)]
        other => other.to_string(),
    }
}

fn as_subject(term: TermRef<'_>) -> Option<NamedOrBlankNodeRef<'_>> {
    match term {
        TermRef::NamedNode(n) => Some(n.into()),
        TermRef::BlankNode(b) => Some(b.into()),
        _ => None,
    }
}

/// The members of the RDF list starting at `head`.
fn collection<'a>(graph: &'a Graph, head: TermRef<'a>) -> Vec<TermRef<'a>> {
    let mut out = Vec::new();
    let mut node = head;
    while let Some(cell) = as_subject(node) {
        if out.len() > 10_000 {
            break;
        }
        let Some(first) = graph.object_for_subject_predicate(cell, oxrdf::vocab::rdf::FIRST) else {
            break;
        };
        out.push(first);
        match graph.object_for_subject_predicate(cell, oxrdf::vocab::rdf::REST) {
            Some(rest) => node = rest,
            None => break,
        }
    }
    out
}

/// A `sh:resultPath` value as a SPARQL property path: a blank-node path structure rendered
/// rather than named by its label, which changes between runs.
pub(super) fn path_expression(graph: &Graph, node: TermRef<'_>, depth: usize) -> String {
    let Some(subject) = as_subject(node).filter(|s| s.is_blank_node() && depth <= 10) else {
        return text(node);
    };
    for (operator, suffix) in [
        ("zeroOrMorePath", "*"),
        ("oneOrMorePath", "+"),
        ("zeroOrOnePath", "?"),
    ] {
        if let Some(inner) = graph.object_for_subject_predicate(subject, sh(operator)) {
            return format!("({}){suffix}", path_expression(graph, inner, depth + 1));
        }
    }
    if let Some(inverse) = graph.object_for_subject_predicate(subject, sh("inversePath")) {
        return format!("^({})", path_expression(graph, inverse, depth + 1));
    }
    if let Some(alternatives) = graph.object_for_subject_predicate(subject, sh("alternativePath")) {
        return collection(graph, alternatives)
            .into_iter()
            .map(|m| path_expression(graph, m, depth + 1))
            .collect::<Vec<_>>()
            .join("|");
    }
    if graph
        .object_for_subject_predicate(subject, oxrdf::vocab::rdf::FIRST)
        .is_some()
    {
        return collection(graph, node)
            .into_iter()
            .map(|m| path_expression(graph, m, depth + 1))
            .collect::<Vec<_>>()
            .join("/");
    }
    text(node)
}

/// Several values as one string, sorted and deduplicated so one finding always renders
/// the same.
fn joined(mut values: Vec<String>) -> Option<String> {
    if values.is_empty() {
        return None;
    }
    values.sort();
    values.dedup();
    Some(values.join(", "))
}

/// A message with a blank node label taken back out, in either spelling.
fn without_blank_label(message: &str, label: &str) -> String {
    let bare = label.strip_prefix("_:").unwrap_or(label);
    if bare.is_empty() {
        return message.to_owned();
    }
    let mut message = message.replace(&format!("_:{bare}"), ANONYMOUS_FOCUS);
    if bare.len() >= 8 {
        message = message.replace(bare, ANONYMOUS_FOCUS);
    }
    message
}

/// Fills in a message's `{$this}`, `{$value}` and `{$path}`, and keeps a blank focus node's
/// label out of it.
pub(super) fn substitute(
    message: &str,
    focus: Option<&str>,
    path: Option<&str>,
    value: Option<&str>,
    focus_is_blank: bool,
) -> String {
    if message.is_empty() {
        return String::new();
    }
    let mut message = message.to_owned();
    let mut focus = focus.map(str::to_owned);
    let mut value = value.map(str::to_owned);
    if focus_is_blank && let Some(label) = focus.as_deref().filter(|f| !f.is_empty()) {
        message = without_blank_label(&message, label);
        if value.as_deref() == Some(label) {
            value = Some(ANONYMOUS_FOCUS.to_owned());
        }
        focus = Some(ANONYMOUS_FOCUS.to_owned());
    }
    if !message.contains('{') {
        return message;
    }
    for (name, replacement) in [
        ("this", focus),
        ("value", value),
        ("path", path.map(str::to_owned)),
    ] {
        if let Some(replacement) = replacement {
            message = message
                .replace(&format!("{{${name}}}"), &replacement)
                .replace(&format!("{{?{name}}}"), &replacement);
        }
    }
    message
}

pub(super) fn severity_label(iri: &str) -> String {
    match iri.strip_prefix(SH) {
        Some(local @ ("Violation" | "Warning" | "Info")) => local.to_owned(),
        _ => iri.to_owned(),
    }
}

/// Every `sh:ValidationResult` in a results graph, as findings from one arm.
pub fn extract(results: &Graph, registry: &crate::Registry, source: &str) -> Vec<Finding> {
    extract_named(results, registry, source, |_| None)
}

/// As [`extract`], with `name_of` giving each result the check it names itself by when the
/// registry has none for it: [`Finding::unmapped_as`].
pub(super) fn extract_named(
    results: &Graph,
    registry: &crate::Registry,
    source: &str,
    name_of: impl Fn(NamedOrBlankNodeRef<'_>) -> Option<String>,
) -> Vec<Finding> {
    let mut subjects: Vec<NamedOrBlankNodeRef<'_>> = Vec::new();
    for triple in results.triples_for_predicate(sh("resultSeverity")) {
        if !subjects.contains(&triple.subject) {
            subjects.push(triple.subject);
        }
    }
    subjects
        .into_iter()
        .map(|result| {
            let one = |p: &'static str| results.object_for_subject_predicate(result, sh(p));
            let all = |p: &'static str| results.objects_for_subject_predicate(result, sh(p));
            let severity = one("resultSeverity").map(text).unwrap_or_default();
            let focus = one("focusNode");
            let focus_is_blank = matches!(focus, Some(TermRef::BlankNode(_)));
            let focus_text = focus.map(text);
            let path = joined(
                all("resultPath")
                    .map(|p| path_expression(results, p, 0))
                    .collect(),
            );
            let mut value = joined(all("value").map(text).collect());
            if value.is_none() {
                value.clone_from(&focus_text);
            }
            let message = one("resultMessage").map(text).unwrap_or_default();
            let component = one("sourceConstraintComponent").map(text);
            let shape = one("sourceShape").map(text);
            let check_id = registry
                .resolve_check_id(component.as_deref(), shape.as_deref())
                .map(str::to_owned);
            let check = check_id.as_deref().and_then(|id| registry.get(id));
            let unmapped_as = if check_id.is_none() {
                name_of(result)
            } else {
                None
            };
            Finding {
                category: check.map(|c| c.category.clone()),
                title: check.map(|c| c.title.clone()),
                remediation: check.map(|c| c.remediation.clone()),
                check_id,
                severity: severity_label(&severity),
                declared_severity: None,
                message: substitute(
                    &message,
                    focus_text.as_deref(),
                    path.as_deref(),
                    value.as_deref(),
                    focus_is_blank,
                ),
                focus_node: focus_text.unwrap_or_default(),
                path,
                value,
                sources: vec![source.to_owned()],
                focus_is_blank,
                origins: Vec::new(),
                basis: None,
                grounds: GROUNDS.iter().find_map(|&(predicate, basis)| {
                    let triples: Vec<oxrdf::Triple> = results
                        .objects_for_subject_predicate(
                            result,
                            NamedNodeRef::new_unchecked(predicate),
                        )
                        .filter_map(|o| match o {
                            TermRef::Triple(t) => Some(t.clone()),
                            _ => None,
                        })
                        .collect();
                    (!triples.is_empty()).then_some((basis, triples))
                }),
                source_file: results
                    .object_for_subject_predicate(result, NamedNodeRef::new_unchecked(SOURCE_FILE))
                    .map(text),
                line: results
                    .object_for_subject_predicate(result, NamedNodeRef::new_unchecked(SOURCE_LINE))
                    .and_then(|l| text(l).parse().ok()),
                unmapped_as,
            }
        })
        .collect()
}

/// Which check a finding is: its check id, or when the registry names none, the check it
/// names itself by ([`Finding::unmapped_as`]).
type Check = (Option<String>, Option<String>);

/// An arm, a check, a path and a value: where anonymous findings are counted.
type Bucket = (String, Check, Option<String>, Option<String>);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    /// A check, a focus node, a path and a value, and for a profile finding its message
    /// ([`apart`]).
    Named(
        Check,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    ),
    /// A blank focus node's label is not comparable between arms, so the nth anonymous
    /// finding an arm reports for a (check, path, value) pairs with the nth another reports.
    Anonymous(Check, Option<String>, Option<String>, usize),
}

/// What keeps two findings of one check on one focus node, path and value apart, when the
/// check knows: a profile finding's message, which names the construct and quotes the axiom
/// it is in. A property's domain and range can both be outside OWL 2 RL as the same
/// construct, and the two findings differ only there (#198). Only the profile checks report
/// REA-010 to REA-012, so no other arm's finding has to pair with them. `None` for the rest,
/// which merge on the four alone, as the suite's do.
fn apart(finding: &Finding) -> Option<String> {
    matches!(finding.grounds, Some(("axiom", _))).then(|| finding.message.clone())
}

/// The order an arm's findings are merged in, which decides the message kept where two merge:
/// what the finding says, and never a blank node's label, which differs between runs. Without
/// it, the order is the results graph's, which follows its result nodes' random labels (#198).
fn arrival(f: &Finding) -> impl Ord + '_ {
    (
        (&f.check_id, &f.unmapped_as),
        f.focus_is_blank,
        if f.focus_is_blank {
            ""
        } else {
            f.focus_node.as_str()
        },
        (&f.path, &f.value),
        &f.message,
        (&f.source_file, f.line),
    )
}

/// Merges several arms' findings: one finding reached by two arms is one finding listing
/// both, keeping the first arm's message; then orders them by severity, category, check id
/// and focus node. Each arm's findings are taken in a fixed order ([`arrival`]), so the same
/// findings always merge the same way.
pub fn unify(arms: Vec<Vec<Finding>>) -> Vec<Finding> {
    let mut merged: Vec<Finding> = Vec::new();
    let mut index: HashMap<Key, usize> = HashMap::new();
    let mut anonymous: HashMap<Bucket, usize> = HashMap::new();
    let arms = arms.into_iter().map(|mut arm| {
        arm.sort_by(|a, b| arrival(a).cmp(&arrival(b)));
        arm
    });
    for finding in arms.flatten() {
        let check: Check = (finding.check_id.clone(), finding.unmapped_as.clone());
        let key = if finding.focus_is_blank {
            let arm = finding.sources.first().cloned().unwrap_or_default();
            let bucket = (
                arm,
                check.clone(),
                finding.path.clone(),
                finding.value.clone(),
            );
            let ordinal = anonymous.entry(bucket).or_insert(0);
            let key = Key::Anonymous(check, finding.path.clone(), finding.value.clone(), *ordinal);
            *ordinal += 1;
            key
        } else {
            Key::Named(
                check,
                finding.focus_node.clone(),
                finding.path.clone(),
                finding.value.clone(),
                apart(&finding),
            )
        };
        match index.get(&key) {
            Some(&i) => {
                let sources = &mut merged[i].sources;
                sources.extend(finding.sources);
                sources.sort();
                sources.dedup();
            }
            None => {
                index.insert(key, merged.len());
                merged.push(finding);
            }
        }
    }
    order(&mut merged);
    merged
}

/// The suite's order: by severity, then category, then check id, then focus node.
pub(crate) fn order(findings: &mut [Finding]) {
    let rank = |s: &str| match s {
        "Violation" => 0,
        "Warning" => 1,
        "Info" => 2,
        _ => 9,
    };
    findings.sort_by(|a, b| {
        (
            rank(&a.severity),
            a.category.as_deref().unwrap_or("zzz"),
            a.check_id.as_deref().unwrap_or("zzz"),
            &a.focus_node,
        )
            .cmp(&(
                rank(&b.severity),
                b.category.as_deref().unwrap_or("zzz"),
                b.check_id.as_deref().unwrap_or("zzz"),
                &b.focus_node,
            ))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_filled_and_blank_labels_kept_out() {
        assert_eq!(
            substitute(
                "{$this} is odd at {$path}",
                Some("http://x/a"),
                Some("http://x/p"),
                None,
                false
            ),
            "http://x/a is odd at http://x/p"
        );
        assert_eq!(
            substitute(
                "A label on _:b0 has no tag; {$value}",
                Some("b0"),
                None,
                Some("b0"),
                true
            ),
            "A label on [a blank node] has no tag; [a blank node]"
        );
        assert_eq!(
            substitute("{$maxCount} left alone", Some("x"), None, None, false),
            "{$maxCount} left alone"
        );
    }

    fn unmapped(arm: &str, name: Option<&str>, message: &str) -> Finding {
        Finding {
            check_id: None,
            category: None,
            title: None,
            severity: "Violation".to_owned(),
            declared_severity: None,
            focus_node: "http://x/e1".to_owned(),
            path: Some("http://x/worksIn".to_owned()),
            value: Some("http://x/ENG".to_owned()),
            message: message.to_owned(),
            remediation: None,
            sources: vec![arm.to_owned()],
            focus_is_blank: false,
            origins: Vec::new(),
            basis: None,
            grounds: None,
            source_file: None,
            line: None,
            unmapped_as: name.map(str::to_owned),
        }
    }

    #[test]
    fn two_unmapped_checks_on_one_triple_stay_two_findings() {
        // #187: STR-006 and DAT-002 both report an employee's worksIn target; with no
        // registry entry for either, both are UNMAPPED, and used to merge into one.
        let merged = unify(vec![vec![
            unmapped("sparql", Some("STR-006"), "Object is never given a type"),
            unmapped(
                "sparql",
                Some("DAT-002"),
                "Reference target is never a subject",
            ),
        ]]);
        assert_eq!(merged.len(), 2);
    }

    /// A REA-012 finding on `ex:knows`, as the profile check makes it: its axiom's triples
    /// are its grounds, and the value names the construct.
    fn outside_rl(message: &str) -> Finding {
        Finding {
            check_id: Some("REA-012".to_owned()),
            severity: "Info".to_owned(),
            focus_node: "https://example.org/knows".to_owned(),
            path: None,
            value: Some("superclass".to_owned()),
            grounds: Some(("axiom", Vec::new())),
            ..unmapped("owl-profile", None, message)
        }
    }

    const DOMAIN: &str = "owl:Thing is not a superclass expression in OWL 2 RL \
                          [ObjectPropertyDomain(<https://example.org/knows> owl:Thing)]";
    const RANGE: &str = "owl:Thing is not a superclass expression in OWL 2 RL \
                         [ObjectPropertyRange(<https://example.org/knows> owl:Thing)]";

    #[test]
    fn a_propertys_domain_and_range_outside_a_profile_stay_two_findings() {
        // #198: one value and one focus node, two axioms; the two used to merge into one,
        // keeping whichever message the results graph gave first.
        for arm in [
            vec![outside_rl(DOMAIN), outside_rl(RANGE)],
            vec![outside_rl(RANGE), outside_rl(DOMAIN)],
        ] {
            let merged = unify(vec![arm]);
            let messages: Vec<&str> = merged.iter().map(|f| f.message.as_str()).collect();
            assert_eq!(messages, [DOMAIN, RANGE]);
        }
    }

    #[test]
    fn one_profile_violation_reported_twice_is_one_finding() {
        let merged = unify(vec![vec![outside_rl(DOMAIN), outside_rl(DOMAIN)]]);
        assert_eq!(merged.len(), 1);
    }

    #[test]
    fn findings_that_merge_keep_one_message_whatever_order_they_come_in() {
        // Two results of one check on one triple in one arm are one finding, as the suite
        // has them; the message kept no longer follows the results graph's order.
        for arm in [
            vec![
                unmapped("sparql", Some("PRJ-001"), "second"),
                unmapped("sparql", Some("PRJ-001"), "first"),
            ],
            vec![
                unmapped("sparql", Some("PRJ-001"), "first"),
                unmapped("sparql", Some("PRJ-001"), "second"),
            ],
        ] {
            let merged = unify(vec![arm]);
            assert_eq!(merged.len(), 1);
            assert_eq!(merged[0].message, "first");
        }
    }

    #[test]
    fn one_unmapped_check_found_by_both_arms_is_one_finding() {
        let merged = unify(vec![
            vec![unmapped("shacl", Some("PRJ-001"), "from the shape")],
            vec![unmapped("sparql", Some("PRJ-001"), "from the query")],
        ]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].sources, ["shacl", "sparql"]);
        assert_eq!(merged[0].message, "from the shape");
    }
}
