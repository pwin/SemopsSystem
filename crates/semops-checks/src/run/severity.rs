//! Severity set per check over the registry's defaults, applied to finished findings: the
//! Ontology Quality Suite's `--severity-policy`, ported rule for rule from its
//! `checks/severity_policy.py`, so one policy file means the same in both.
//!
//! A check's declared severity is still the truth. `--fail-on` is one global threshold: it
//! says how strict a stage is, not which checks it cares about, and a policy says the second.
//! It is applied to finished findings, once, before reports, counts and `--fail-on`, so a
//! check that ran as a shape and as a query is one finding by then and cannot be half
//! re-mapped. A finding it moves keeps what the check declared, in `declared_severity`, and
//! every re-mapping is returned as a [`Change`] for the caller to print. Nothing is relabelled
//! quietly.
//!
//! The canonical file names its stages; `extends` pulls another stage in and applies the rest
//! on top, the nearest winning:
//!
//! ```json
//! { "stages": {
//!     "sketch":  { "STR-003": "Info", "QUA-004": "off" },
//!     "draft":   { "extends": "sketch", "STR-003": "Warning" },
//!     "release": { "extends": "draft", "STR-003": "Violation" } } }
//! ```
//!
//! A file with no `stages` is one stage, and a list of single-key objects is accepted, as
//! people write by hand. `off` is not a severity: it drops the check's findings, for "we did
//! not ask", where `Info` is "we looked, and here it is".

use super::{Error, Run, merge};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// The three severities, as the registry writes them.
pub const LEVELS: [&str; 3] = ["Violation", "Warning", "Info"];
/// A policy's way of leaving a check out of a stage.
pub const OFF: &str = "off";
/// The stage a policy file with no `stages` key is read as.
pub const IMPLICIT_STAGE: &str = "default";
const EXTENDS: &str = "extends";

/// A policy file: its stages, each a map of check id to level, `extends` among them.
#[derive(Clone, Debug)]
pub struct Policy {
    /// The file's name, for messages.
    label: String,
    stages: BTreeMap<String, BTreeMap<String, String>>,
}

impl Policy {
    /// Reads a policy file.
    ///
    /// # Errors
    ///
    /// No file, not JSON, or a policy that cannot be used (see [`Policy::from_json`]).
    pub fn load(path: &Path) -> Result<Self, Error> {
        if !path.is_file() {
            return Err(Error::new(format!(
                "no severity policy at {}",
                path.display()
            )));
        }
        let text = std::fs::read_to_string(path)
            .map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
        Self::from_json(&text, &path.display().to_string())
    }

    /// A policy from its JSON text; `label` names it in messages.
    ///
    /// # Errors
    ///
    /// Not JSON; `stages` not a non-empty object; a stage that is neither an object nor a
    /// list of objects; a check listed twice in one stage with two levels; `extends` naming no
    /// stage, or stages extending each other in a cycle.
    pub fn from_json(text: &str, label: &str) -> Result<Self, Error> {
        let raw: serde_json::Value = serde_json::from_str(text)
            .map_err(|e| Error::new(format!("{label} is not valid JSON: {e}")))?;
        let stages = match raw.as_object().and_then(|o| o.get("stages")) {
            Some(stages) => {
                let stages = stages
                    .as_object()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        Error::new(format!("{label}: 'stages' must be a non-empty object"))
                    })?;
                stages
                    .iter()
                    .map(|(name, body)| Ok((name.clone(), stage_map(label, name, body)?)))
                    .collect::<Result<_, Error>>()?
            }
            None => BTreeMap::from([(
                IMPLICIT_STAGE.to_owned(),
                stage_map(label, IMPLICIT_STAGE, &raw)?,
            )]),
        };
        let policy = Self {
            label: label.to_owned(),
            stages,
        };
        policy.check_extends()?;
        Ok(policy)
    }

    /// The stage names, sorted.
    #[must_use]
    pub fn stage_names(&self) -> Vec<&str> {
        self.stages.keys().map(String::as_str).collect()
    }

    fn check_extends(&self) -> Result<(), Error> {
        for name in self.stages.keys() {
            let mut seen = vec![name.as_str()];
            let mut cursor = name.as_str();
            while let Some(parent) = self.stages[cursor].get(EXTENDS) {
                if !self.stages.contains_key(parent) {
                    return Err(Error::new(format!(
                        "{}: stage '{cursor}' extends '{parent}', which is not a stage here. \
                         Stages: {}",
                        self.label,
                        self.stage_names().join(", ")
                    )));
                }
                if seen.contains(&parent.as_str()) {
                    seen.push(parent);
                    return Err(Error::new(format!(
                        "{}: stages extend each other in a cycle: {}",
                        self.label,
                        seen.join(" -> ")
                    )));
                }
                seen.push(parent);
                cursor = parent;
            }
        }
        Ok(())
    }

    /// One stage's effective map of check id to level, `extends` applied, and the stage's
    /// name. A policy with one stage needs none named; one with several does, since picking
    /// the wrong stringency silently is what this exists to prevent.
    ///
    /// # Errors
    ///
    /// No stage named when there are several, or a stage the policy does not have.
    pub fn resolve(
        &self,
        stage: Option<&str>,
    ) -> Result<(String, BTreeMap<String, String>), Error> {
        let stage = match stage {
            Some(stage) => stage,
            None if self.stages.len() == 1 => self.stages.keys().next().expect("one stage"),
            None => {
                return Err(Error::new(format!(
                    "{} declares {} stages ({}); say which one with --stringency",
                    self.label,
                    self.stages.len(),
                    self.stage_names().join(", ")
                )));
            }
        };
        if !self.stages.contains_key(stage) {
            return Err(Error::new(format!(
                "{} has no stage '{stage}'. Stages: {}",
                self.label,
                self.stage_names().join(", ")
            )));
        }
        let mut chain = vec![stage];
        let mut cursor = stage;
        while let Some(parent) = self.stages[cursor].get(EXTENDS) {
            chain.push(parent);
            cursor = parent;
        }
        let mut resolved = BTreeMap::new();
        for name in chain.iter().rev() {
            for (id, level) in &self.stages[*name] {
                if id != EXTENDS {
                    resolved.insert(id.clone(), level.clone());
                }
            }
        }
        Ok((stage.to_owned(), resolved))
    }
}

/// One stage's map, from an object or a list of single-key objects. A value that is not a
/// string is kept as its JSON text, so validation can say what it is.
fn stage_map(
    label: &str,
    name: &str,
    body: &serde_json::Value,
) -> Result<BTreeMap<String, String>, Error> {
    let items: Vec<(&String, &serde_json::Value)> = match body {
        serde_json::Value::Object(o) => o.iter().collect(),
        serde_json::Value::Array(entries) => {
            let mut items = Vec::new();
            for entry in entries {
                let o = entry.as_object().ok_or_else(|| {
                    Error::new(format!(
                        "{label}: stage '{name}' has an entry that is not an object: {entry}"
                    ))
                })?;
                items.extend(o.iter());
            }
            items
        }
        other => {
            let kind = match other {
                serde_json::Value::Null => "null",
                serde_json::Value::Bool(_) => "a boolean",
                serde_json::Value::Number(_) => "a number",
                _ => "a string",
            };
            return Err(Error::new(format!(
                "{label}: stage '{name}' must be an object or a list of objects, found {kind}"
            )));
        }
    };
    let mut map = BTreeMap::new();
    for (key, value) in items {
        let value = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        if let Some(earlier) = map.get(key)
            && *earlier != value
        {
            // Keeping the last would make the file's meaning depend on its order.
            return Err(Error::new(format!(
                "{label}: stage '{name}' lists {key} twice, as '{earlier}' and as '{value}'"
            )));
        }
        map.insert(key.clone(), value);
    }
    Ok(map)
}

/// A check id without its dashes and zeros, for near-miss hints: `STR-0003` is `STR-003`.
fn squash(id: &str) -> String {
    id.replace(['-', '0'], "").to_uppercase()
}

/// Check id to level (`Violation`, `Warning`, `Info` or `off`), checked against the registry.
#[derive(Clone, Debug, Default)]
pub struct Severities(BTreeMap<String, String>);

impl Severities {
    /// Exactly the levels the registry writes, or `off`, as a policy file has them: a map a
    /// policy file and the Python suite would both accept. Every problem is named at once.
    ///
    /// # Errors
    ///
    /// A check the registry does not have (with the near misses it does have), or a level that
    /// is not one of the four.
    pub fn new<I, K, V>(registry: &crate::Registry, pairs: I) -> Result<Self, Error>
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: AsRef<str>,
    {
        let mut map = BTreeMap::new();
        for (id, level) in pairs {
            let (id, level) = (id.as_ref().to_owned(), level.as_ref().to_owned());
            if let Some(earlier) = map.get(&id)
                && *earlier != level
            {
                return Err(Error::new(format!(
                    "{id} is given twice, as '{earlier}' and as '{level}'"
                )));
            }
            map.insert(id, level);
        }
        let mut problems = Vec::new();
        for (id, level) in &map {
            if !registry.checks().iter().any(|c| &c.id == id) {
                let near: Vec<&str> = registry
                    .checks()
                    .iter()
                    .map(|c| c.id.as_str())
                    .filter(|other| squash(other) == squash(id))
                    .collect();
                let hint = if near.is_empty() {
                    String::new()
                } else {
                    format!(" -- did you mean {}?", near.join(", "))
                };
                problems.push(format!("{id} is not a check in this registry{hint}"));
            }
            if !LEVELS.contains(&level.as_str()) && level != OFF {
                problems.push(format!(
                    "{id}: '{level}' is not a severity. Use one of {}, or '{OFF}' to leave the \
                     check out of this stage",
                    LEVELS.join(", ")
                ));
            }
        }
        if problems.is_empty() {
            Ok(Self(map))
        } else {
            Err(Error::new(problems.join("; ")))
        }
    }

    /// `ID=LEVEL` pairs as `semops check --severity` takes them, the level in any case: a
    /// typing convenience, written as the registry writes it before [`Severities::new`] checks
    /// it.
    ///
    /// # Errors
    ///
    /// A pair without `=`, or as for [`Severities::new`].
    pub fn parse<S: AsRef<str>>(registry: &crate::Registry, pairs: &[S]) -> Result<Self, Error> {
        let split = pairs
            .iter()
            .map(|p| {
                let p = p.as_ref();
                let (id, level) = p.split_once('=').ok_or_else(|| {
                    Error::new(format!(
                        "`{p}`: a severity is ID=LEVEL, as VOC-001=Violation"
                    ))
                })?;
                let level = level.trim();
                let canonical = LEVELS
                    .iter()
                    .chain(std::iter::once(&OFF))
                    .find(|l| l.eq_ignore_ascii_case(level))
                    .map_or(level, |l| l);
                Ok((id.trim().to_owned(), canonical.to_owned()))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Self::new(registry, split)
    }

    /// These, with `over`'s entries on top: `--severity` over a policy's stage.
    #[must_use]
    pub fn layered(mut self, over: Self) -> Self {
        self.0.extend(over.0);
        self
    }

    /// How many checks this sets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether it sets none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// One check's re-mapping: for the line every run that makes one prints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub check_id: String,
    /// What the check declared.
    pub declared: String,
    /// What it was set to: a level, or `off`.
    pub applied: String,
    /// How many findings it moved, or dropped.
    pub findings: usize,
}

impl Change {
    /// Whether its findings were dropped.
    #[must_use]
    pub fn suppressed(&self) -> bool {
        self.applied == OFF
    }

    /// `QUA-004 Warning -> off (1 finding(s) dropped)`, `STR-002 Violation -> Warning (1
    /// finding(s))`: the suite's audit line.
    #[must_use]
    pub fn describe(&self) -> String {
        if self.suppressed() {
            format!(
                "{} {} -> off ({} finding(s) dropped)",
                self.check_id, self.declared, self.findings
            )
        } else {
            format!(
                "{} {} -> {} ({} finding(s))",
                self.check_id, self.declared, self.applied, self.findings
            )
        }
    }
}

impl Run {
    /// Re-maps the findings of the checks `severities` names, keeping what each declared, and
    /// drops those set `off`; orders the findings again, severity being the first thing they
    /// are ordered by. Returns one [`Change`] per check and declared severity it moved, for the
    /// caller to print.
    pub fn set_severities(&mut self, severities: &Severities) -> Vec<Change> {
        if severities.is_empty() {
            return Vec::new();
        }
        let mut counts: HashMap<(String, String), usize> = HashMap::new();
        let findings = std::mem::take(&mut self.findings);
        for mut f in findings {
            let target = f.check_id.as_deref().and_then(|id| severities.0.get(id));
            let Some(target) = target else {
                self.findings.push(f);
                continue;
            };
            let id = f.check_id.clone().unwrap_or_default();
            *counts.entry((id, f.severity.clone())).or_default() += 1;
            if target == OFF {
                continue;
            }
            if *target != f.severity {
                // Only when moved: a filled declared_severity means "this was re-mapped".
                let declared = std::mem::replace(&mut f.severity, target.clone());
                f.declared_severity = Some(declared);
            }
            self.findings.push(f);
        }
        merge::order(&mut self.findings);
        let mut changes: Vec<Change> = counts
            .into_iter()
            .filter(|((id, declared), _)| severities.0[id] != *declared)
            .map(|((id, declared), findings)| Change {
                applied: severities.0[&id].clone(),
                check_id: id,
                declared,
                findings,
            })
            .collect();
        changes.sort_by(|a, b| (&a.check_id, &a.declared).cmp(&(&b.check_id, &b.declared)));
        changes
    }
}
