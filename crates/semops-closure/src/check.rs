//! An entry's import closure, resolved through a catalogue and checked against a policy.
//!
//! The rules are the workbook tool's, with its names and meanings:
//!
//! | Rule | Fails when |
//! |---|---|
//! | `UNRESOLVED` | an import has no catalogue entry |
//! | `VERSION` | the file an import resolves to declares another `owl:versionIRI` |
//! | `UNPINNED` | an import names a series IRI, not a version IRI |
//! | `CYCLE` | the imports form a cycle |
//! | `LAYER` | a module imports from its own layer or a higher one, or from a series with no layer |
//! | `CONFLICT` | two versions of one series are in the closure, an extract counting as its source |
//! | `OWNERSHIP` | a module declares a term in another series' namespace |
//! | `DIRECT` | a module uses a term without importing its owner directly |
//! | `UNDECLARED` | a module uses a term the owner's version in the closure does not declare |
//! | `FANOUT`, `DEPTH` | warnings: more direct imports, or a longer import path, than the thresholds |
//!
//! `OWNERSHIP`, `DIRECT` and `UNDECLARED` are not applied while an import is unresolved or
//! resolves to the wrong file: the graph is not yet what it claims to be.

use crate::header::{Document, read};
use crate::paths::display;
use crate::policy::Policy;
use crate::{Error, catalog};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

/// Vocabularies no series owns: using them needs no import.
const STANDARD: [&str; 3] = [
    "http://www.w3.org/",
    "http://purl.org/dc/",
    "http://xmlns.com/foaf/",
];

/// How serious a finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The closure fails.
    Error,
    /// Reported, and the closure still passes.
    Warning,
}

impl Severity {
    fn label(self) -> &'static str {
        match self {
            Severity::Error => "ERROR",
            Severity::Warning => "WARNING",
        }
    }
}

/// One rule's finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// The rule: `CYCLE`, `LAYER` and so on.
    pub rule: &'static str,
    /// How serious it is.
    pub severity: Severity,
    /// What was found.
    pub message: String,
    /// The module version the finding is about, where it is about one: the module to change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
}

/// The closure of an entry, and what the rules found in it. Serialised, it has the keys of
/// the workbook tool's report, in its order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// The entry: the version IRI the closure was resolved from.
    pub entry: String,
    /// Whether no rule failed (warnings aside).
    pub valid: bool,
    /// Whether every import resolved.
    pub resolved: bool,
    /// What the rules found, in the order they ran.
    pub findings: Vec<Finding>,
    /// The version IRIs in the closure, sorted.
    pub closure: Vec<String>,
    /// Each member's series (its ontology IRI).
    pub series: BTreeMap<String, String>,
    /// Each member's imports, sorted.
    pub dependencies: BTreeMap<String, Vec<String>>,
    /// Dependencies first, or `None` when the imports form a cycle.
    pub load_order: Option<Vec<String>>,
    /// The longest import path from the entry, in edges, when every import resolved and
    /// there is no cycle.
    pub depth: Option<usize>,
    /// Each member's file.
    pub files: BTreeMap<String, String>,
    /// Each member's file, as a path.
    #[serde(skip)]
    pub paths: BTreeMap<String, PathBuf>,
}

impl Report {
    /// The exit status the command gives: 0 pass, 1 a rule failed, 2 an import did not
    /// resolve.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        if self.resolved {
            i32::from(!self.valid)
        } else {
            2
        }
    }

    /// The report as text: one line per finding, then `PASS` or `FAIL`.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut lines: Vec<String> = self
            .findings
            .iter()
            .map(|f| format!("{:7} {:10} {}", f.severity.label(), f.rule, f.message))
            .collect();
        let n = self.closure.len();
        if self.valid {
            lines.push(format!(
                "PASS: {} has an acyclic closure of {n} ontologies, one version per series, \
                 import depth {}",
                self.entry,
                self.depth
                    .map_or_else(|| "unknown".to_owned(), |d| d.to_string())
            ));
        } else {
            lines.push(format!("FAIL: {} ({n} ontologies resolved)", self.entry));
        }
        lines.join("\n")
    }
}

struct Findings(Vec<Finding>);

impl Findings {
    fn add(&mut self, rule: &'static str, message: String, module: Option<&str>) {
        self.add_as(rule, Severity::Error, message, module);
    }

    fn add_as(
        &mut self,
        rule: &'static str,
        severity: Severity,
        message: String,
        module: Option<&str>,
    ) {
        self.0.push(Finding {
            rule,
            severity,
            message,
            module: module.map(ToOwned::to_owned),
        });
    }

    fn any(&self, rules: &[&str]) -> bool {
        self.0.iter().any(|f| rules.contains(&f.rule))
    }
}

/// Resolves the import closure of `entry` through the catalogue at `catalog`, and applies
/// every rule of `policy`.
///
/// # Errors
///
/// A catalogue or a member file that cannot be read, or a member without exactly one
/// `owl:Ontology` header.
pub fn check(entry: &str, catalog: &Path, policy: &Policy) -> Result<Report, Error> {
    let catalog = catalog::load(catalog)?;
    let mut findings = Findings(Vec::new());
    let (docs, deps) = resolve(entry, &catalog, policy, &mut findings)?;

    let resolved = !findings.any(&["UNRESOLVED"]);
    let cycles = find_cycles(&deps);
    for c in &cycles {
        findings.add("CYCLE", c.join(" -> "), c.first().map(String::as_str));
    }

    layers(policy, &deps, &docs, &mut findings);
    let by_series = conflicts(policy, &deps, &docs, &mut findings);

    // Ownership, direct imports and undeclared terms, while the graph is what it claims.
    if !findings.any(&["UNRESOLVED", "VERSION"]) {
        terms(policy, &docs, &by_series, &mut findings);
    }

    // Rules of thumb: warnings only.
    let limits = &policy.thresholds;
    for (iri, ts) in &deps {
        if ts.len() > limits.max_direct_imports {
            findings.add_as(
                "FANOUT",
                Severity::Warning,
                format!("{iri} has {} direct imports", ts.len()),
                Some(iri),
            );
        }
    }
    let depth = (resolved && cycles.is_empty()).then(|| depth_from(entry, &deps));
    if let Some(d) = depth
        && d > limits.max_depth
    {
        findings.add_as(
            "DEPTH",
            Severity::Warning,
            format!("import depth {d} exceeds {}", limits.max_depth),
            Some(entry),
        );
    }

    let valid = !findings.0.iter().any(|f| f.severity == Severity::Error);
    let paths: BTreeMap<String, PathBuf> = docs
        .keys()
        .map(|iri| (iri.clone(), catalog[iri].clone()))
        .collect();
    Ok(Report {
        entry: entry.to_owned(),
        valid,
        resolved,
        findings: findings.0,
        closure: docs.keys().cloned().collect(),
        series: docs
            .iter()
            .map(|(iri, d)| (iri.clone(), d.header.ontology_iri.clone()))
            .collect(),
        load_order: cycles.is_empty().then(|| load_order(&deps)),
        dependencies: deps,
        depth,
        files: paths
            .iter()
            .map(|(iri, p)| (iri.clone(), display(p)))
            .collect(),
        paths,
    })
}

/// Each member's imports, by version IRI.
type Imports = BTreeMap<String, Vec<String>>;

/// The members and their imports, breadth first from the entry as the tool resolves them,
/// with `UNRESOLVED`, `UNPINNED` and `VERSION`. Each finding names the module whose import
/// it is about.
fn resolve(
    entry: &str,
    catalog: &indexmap::IndexMap<String, PathBuf>,
    policy: &Policy,
    findings: &mut Findings,
) -> Result<(BTreeMap<String, Document>, Imports), Error> {
    let mut docs: BTreeMap<String, Document> = BTreeMap::new();
    let mut deps: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut queue: VecDeque<String> = VecDeque::from([entry.to_owned()]);
    let mut seen: HashSet<String> = HashSet::new();
    let mut importer: HashMap<String, String> = HashMap::new();
    while let Some(iri) = queue.pop_front() {
        if !seen.insert(iri.clone()) {
            continue;
        }
        let by = importer.get(&iri).map(String::as_str);
        let Some(path) = catalog.get(&iri) else {
            findings.add("UNRESOLVED", format!("no catalogue entry for {iri}"), by);
            continue;
        };
        let doc = read(path)?;
        let h = &doc.header;
        if h.version_iri.as_deref() != Some(iri.as_str()) {
            if h.ontology_iri == iri {
                if policy.rules.require_versioned_imports {
                    findings.add(
                        "UNPINNED",
                        format!("{iri} is a series IRI; import a version IRI instead"),
                        by,
                    );
                }
            } else {
                let file = path
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default();
                findings.add(
                    "VERSION",
                    format!(
                        "{iri} resolves to {file}, which declares owl:versionIRI {}",
                        h.version_iri.as_deref().unwrap_or("None")
                    ),
                    Some(&iri),
                );
            }
        }
        for i in &h.imports {
            if !seen.contains(i) {
                importer.entry(i.clone()).or_insert_with(|| iri.clone());
                queue.push_back(i.clone());
            }
        }
        deps.insert(iri.clone(), h.imports.clone());
        docs.insert(iri, doc);
    }
    Ok((docs, deps))
}

/// `LAYER`: imports point strictly downwards, or sideways if the policy allows it.
fn layers(
    policy: &Policy,
    deps: &BTreeMap<String, Vec<String>>,
    docs: &BTreeMap<String, Document>,
    findings: &mut Findings,
) {
    for (a, targets) in deps {
        for b in targets {
            let Some(doc_b) = docs.get(b) else { continue };
            let sa = &docs[a].header.ontology_iri;
            let sb = &doc_b.header.ontology_iri;
            match (policy.layer_of(sa), policy.layer_of(sb)) {
                (None, _) => findings.add("LAYER", format!("no layer assigned to {sa}"), Some(a)),
                (_, None) => findings.add("LAYER", format!("no layer assigned to {sb}"), Some(a)),
                (Some(la), Some(lb)) => {
                    if sa == sb {
                        findings.add(
                            "LAYER",
                            format!("{a} imports another version of its own series: {b}"),
                            Some(a),
                        );
                    } else if lb > la || (lb == la && !policy.rules.allow_same_layer) {
                        findings.add(
                            "LAYER",
                            format!("{a} (layer {la}) imports {b} (layer {lb})"),
                            Some(a),
                        );
                    }
                }
            }
        }
    }
}

/// `CONFLICT`: one version per series, counting an extract as a version of its source.
/// Returns each series' versions in the closure.
fn conflicts(
    policy: &Policy,
    deps: &BTreeMap<String, Vec<String>>,
    docs: &BTreeMap<String, Document>,
    findings: &mut Findings,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut by_series: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (iri, d) in docs {
        by_series
            .entry(policy.family_of(&d.header.ontology_iri).to_owned())
            .or_default()
            .insert(iri.clone());
    }
    let severity = if policy.rules.version_conflicts == "warning" {
        Severity::Warning
    } else {
        Severity::Error
    };
    for (series, versions) in &by_series {
        if versions.len() < 2 {
            continue;
        }
        let detail: Vec<String> = versions
            .iter()
            .map(|v| {
                let importers: BTreeSet<&str> = deps
                    .iter()
                    .filter(|(_, ts)| ts.contains(v))
                    .map(|(a, _)| a.as_str())
                    .collect();
                let extract = if &docs[v].header.ontology_iri == series {
                    ""
                } else {
                    " (an extract)"
                };
                let by = if importers.is_empty() {
                    "entry".to_owned()
                } else {
                    importers.into_iter().collect::<Vec<_>>().join(", ")
                };
                format!("{v}{extract} imported by {by}")
            })
            .collect();
        findings.add_as(
            "CONFLICT",
            severity,
            format!(
                "{} versions of {series}: {}",
                versions.len(),
                detail.join("; ")
            ),
            None,
        );
    }
    by_series
}

/// `OWNERSHIP`, `DIRECT` and `UNDECLARED`.
fn terms(
    policy: &Policy,
    docs: &BTreeMap<String, Document>,
    by_series: &BTreeMap<String, BTreeSet<String>>,
    findings: &mut Findings,
) {
    let rules = &policy.rules;
    // Each series' terms, as its version (or versions) in the closure declare them.
    let mut declared_in: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for d in docs.values() {
        declared_in
            .entry(policy.family_of(&d.header.ontology_iri))
            .or_default()
            .extend(d.declared.iter().map(String::as_str));
    }
    for (iri, d) in docs {
        let own = policy.family_of(&d.header.ontology_iri);
        let direct: HashSet<&str> = d
            .header
            .imports
            .iter()
            .filter_map(|i| docs.get(i))
            .map(|imported| policy.family_of(&imported.header.ontology_iri))
            .collect();
        for t in &d.declared {
            if let Some(owner) = policy.series_for(t)
                && owner != own
            {
                findings.add(
                    "OWNERSHIP",
                    format!("{iri} declares {t}, which belongs to {owner}"),
                    Some(iri),
                );
            }
        }
        for t in &d.used {
            let Some(owner) = policy.series_for(t) else {
                continue;
            };
            if STANDARD.iter().any(|s| t.starts_with(s)) {
                continue;
            }
            if rules.require_direct_imports && owner != own && !direct.contains(owner) {
                findings.add(
                    "DIRECT",
                    format!("{iri} uses {t} but does not import {owner} directly"),
                    Some(iri),
                );
            }
            if rules.require_declared_terms
                && let Some(declared) = declared_in.get(owner)
                && !declared.contains(t.as_str())
            {
                let versions: Vec<&str> = by_series
                    .get(owner)
                    .map(|v| v.iter().map(String::as_str).collect())
                    .unwrap_or_default();
                findings.add(
                    "UNDECLARED",
                    format!(
                        "{iri} uses {t}, which {} does not declare",
                        versions.join(", ")
                    ),
                    Some(iri),
                );
            }
        }
    }
}

/// Every cycle a depth-first search finds, each as the path round it, its first node again
/// at the end.
fn find_cycles(deps: &BTreeMap<String, Vec<String>>) -> Vec<Vec<String>> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Grey,
        Black,
    }
    fn visit<'a>(
        n: &'a str,
        deps: &'a BTreeMap<String, Vec<String>>,
        state: &mut HashMap<&'a str, State>,
        stack: &mut Vec<&'a str>,
        cycles: &mut Vec<Vec<String>>,
    ) {
        match state.get(n) {
            Some(State::Grey) => {
                let start = stack.iter().position(|m| *m == n).unwrap_or(0);
                let mut cycle: Vec<String> =
                    stack[start..].iter().map(|m| (*m).to_owned()).collect();
                cycle.push(n.to_owned());
                cycles.push(cycle);
                return;
            }
            Some(State::Black) => return,
            None => {}
        }
        state.insert(n, State::Grey);
        stack.push(n);
        if let Some(ms) = deps.get(n) {
            let mut ms: Vec<&String> = ms.iter().collect();
            ms.sort();
            for m in ms {
                visit(m, deps, state, stack, cycles);
            }
        }
        stack.pop();
        state.insert(n, State::Black);
    }
    let mut state = HashMap::new();
    let mut stack = Vec::new();
    let mut cycles = Vec::new();
    for n in deps.keys() {
        visit(n, deps, &mut state, &mut stack, &mut cycles);
    }
    cycles
}

/// Dependencies first: a topological order of an acyclic graph, an import that did not
/// resolve included where it is imported.
fn load_order(deps: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    fn visit<'a>(
        n: &'a str,
        deps: &'a BTreeMap<String, Vec<String>>,
        done: &mut HashSet<&'a str>,
        order: &mut Vec<String>,
    ) {
        if !done.insert(n) {
            return;
        }
        if let Some(ms) = deps.get(n) {
            let mut ms: Vec<&String> = ms.iter().collect();
            ms.sort();
            for m in ms {
                visit(m, deps, done, order);
            }
        }
        order.push(n.to_owned());
    }
    let mut done = HashSet::new();
    let mut order = Vec::new();
    for n in deps.keys() {
        visit(n, deps, &mut done, &mut order);
    }
    order
}

/// The longest import path from `entry`, in edges. Only for an acyclic, resolved graph.
fn depth_from(entry: &str, deps: &BTreeMap<String, Vec<String>>) -> usize {
    fn depth<'a>(
        n: &'a str,
        deps: &'a BTreeMap<String, Vec<String>>,
        memo: &mut HashMap<&'a str, usize>,
    ) -> usize {
        if let Some(d) = memo.get(n) {
            return *d;
        }
        let d = match deps.get(n) {
            Some(ms) if !ms.is_empty() => {
                1 + ms.iter().map(|m| depth(m, deps, memo)).max().unwrap_or(0)
            }
            _ => 0,
        };
        memo.insert(n, d);
        d
    }
    depth(entry, deps, &mut HashMap::new())
}

/// Every module that imports `target`, directly or through others: what must be released
/// again to move the whole closure off `target`.
#[must_use]
pub fn importers_of(target: &str, deps: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut hits: BTreeSet<&str> = BTreeSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for (a, ts) in deps {
            if !hits.contains(a.as_str())
                && ts.iter().any(|t| t == target || hits.contains(t.as_str()))
            {
                hits.insert(a);
                changed = true;
            }
        }
    }
    hits.into_iter().map(ToOwned::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(edges: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        edges
            .iter()
            .map(|(a, bs)| {
                (
                    (*a).to_owned(),
                    bs.iter().map(|b| (*b).to_owned()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn a_cycle_is_the_path_round_it() {
        let g = graph(&[("a", &["b"]), ("b", &["c"]), ("c", &["a"])]);
        assert_eq!(find_cycles(&g), [["a", "b", "c", "a"]]);
    }

    #[test]
    fn dependencies_come_first() {
        let g = graph(&[
            ("hr", &["core", "people"]),
            ("people", &["core"]),
            ("core", &[]),
        ]);
        assert_eq!(load_order(&g), ["core", "people", "hr"]);
        assert_eq!(depth_from("hr", &g), 2);
        assert_eq!(importers_of("core", &g), ["hr", "people"]);
    }
}
