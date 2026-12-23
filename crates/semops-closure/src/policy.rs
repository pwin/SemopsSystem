//! The governance policy: the layers, the series with their layer and namespace, the rules'
//! switches and the thresholds.
//!
//! It is TOML (`import-policy.toml`), or the workbook's JSON (`import-policy.json`,
//! `policyVersion` 2), chosen by the file's extension. The two have the same keys and
//! nesting:
//!
//! ```toml
//! policyVersion = 2
//!
//! [layers]
//! external = 0
//! core = 1
//! domain = 2
//!
//! [series."https://example.org/ontologies/core"]
//! layer = "core"
//! namespace = "https://example.org/ontologies/core#"
//!
//! [rules]
//! allowSameLayer = false     # an import within a layer is a LAYER failure
//! versionConflicts = "error" # or "warning"
//!
//! [thresholds]
//! maxDirectImports = 5
//! maxDepth = 5
//! ```

use crate::Error;
use indexmap::IndexMap;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// A governance policy.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    /// The policy format's version: 2.
    #[serde(default = "two")]
    pub policy_version: u32,
    /// Each layer's name and rank. An import points from a higher rank to a lower one.
    pub layers: BTreeMap<String, i64>,
    /// Each governed series, by its ontology IRI, in the order the file lists them.
    pub series: IndexMap<String, Series>,
    /// The rules' switches.
    #[serde(default)]
    pub rules: Rules,
    /// The limits that give warnings.
    #[serde(default)]
    pub thresholds: Thresholds,
}

fn two() -> u32 {
    2
}

/// A governed series.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Series {
    /// The name of its layer, one of [`Policy::layers`].
    pub layer: String,
    /// The namespace of the terms it owns.
    pub namespace: String,
    /// For an extract (a module of another series' terms, cut out by ROBOT), the series it
    /// was extracted from. An extract may declare its source's terms, counts as importing its
    /// source, owns none of them, and must not share a closure with it.
    #[serde(default)]
    pub extract_of: Option<String>,
}

/// The rules' switches.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is one of the policy file's switches, named as the file names it"
)]
pub struct Rules {
    /// Whether a module may import from its own layer. Off by default.
    pub allow_same_layer: bool,
    /// The severity of `CONFLICT`: `error` (the default) or `warning`.
    pub version_conflicts: String,
    /// Whether importing a series IRI rather than a version IRI is `UNPINNED`. On by default.
    pub require_versioned_imports: bool,
    /// Whether `DIRECT` applies. On by default.
    pub require_direct_imports: bool,
    /// Whether `UNDECLARED` applies. On by default.
    pub require_declared_terms: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            allow_same_layer: false,
            version_conflicts: "error".to_owned(),
            require_versioned_imports: true,
            require_direct_imports: true,
            require_declared_terms: true,
        }
    }
}

/// The limits that give warnings, not failures.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Thresholds {
    /// More direct imports than this is `FANOUT`.
    pub max_direct_imports: usize,
    /// A longer import path from the entry than this is `DEPTH`.
    pub max_depth: usize,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            max_direct_imports: 99,
            max_depth: 99,
        }
    }
}

impl Policy {
    /// Reads a policy file: TOML for a `.toml` name, otherwise JSON.
    ///
    /// # Errors
    ///
    /// A file that will not open or parse, or a series whose layer `layers` does not list.
    pub fn read(path: &Path) -> Result<Self, Error> {
        let shown = crate::paths::display(path);
        let text =
            std::fs::read_to_string(path).map_err(|e| Error(format!("reading {shown}: {e}")))?;
        let toml = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("toml"));
        if toml {
            Self::from_toml(&text)
        } else {
            Self::from_json(&text)
        }
        .map_err(|Error(e)| Error(format!("{shown}: {e}")))
    }

    /// Parses a policy in TOML.
    ///
    /// # Errors
    ///
    /// As [`Policy::read`].
    pub fn from_toml(text: &str) -> Result<Self, Error> {
        let policy: Self = toml::from_str(text).map_err(|e| Error(e.to_string()))?;
        policy.validated()
    }

    /// Parses a policy in the workbook's JSON.
    ///
    /// # Errors
    ///
    /// As [`Policy::read`].
    pub fn from_json(text: &str) -> Result<Self, Error> {
        let policy: Self = serde_json::from_str(text).map_err(|e| Error(e.to_string()))?;
        policy.validated()
    }

    fn validated(self) -> Result<Self, Error> {
        if self.policy_version != 2 {
            return Err(Error(format!(
                "policyVersion {} is not one this reads (2)",
                self.policy_version
            )));
        }
        for (iri, spec) in &self.series {
            if !self.layers.contains_key(&spec.layer) {
                return Err(Error(format!(
                    "series {iri} is in layer {:?}, which `layers` does not list",
                    spec.layer
                )));
            }
        }
        match self.rules.version_conflicts.as_str() {
            "error" | "warning" => Ok(self),
            other => Err(Error(format!(
                "rules.versionConflicts is \"error\" or \"warning\", not {other:?}"
            ))),
        }
    }

    /// The governed series that owns `iri`: the first whose namespace holds it. An extract
    /// shares its source's namespace but owns none of it.
    #[must_use]
    pub fn series_for(&self, iri: &str) -> Option<&str> {
        self.series
            .iter()
            .find(|(_, spec)| spec.extract_of.is_none() && iri.starts_with(&spec.namespace))
            .map(|(series, _)| series.as_str())
    }

    /// The series whose terms `series` carries: itself, or for an extract, its source.
    #[must_use]
    pub fn family_of<'a>(&'a self, series: &'a str) -> &'a str {
        self.series
            .get(series)
            .and_then(|spec| spec.extract_of.as_deref())
            .unwrap_or(series)
    }

    /// The rank of `series`'s layer, or `None` for a series the policy does not govern.
    #[must_use]
    pub fn layer_of(&self, series: &str) -> Option<i64> {
        let spec = self.series.get(series)?;
        self.layers.get(&spec.layer).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{
      "policyVersion": 2,
      "layers": {"core": 1, "domain": 2},
      "series": {
        "https://example.org/core": {"layer": "core", "namespace": "https://example.org/core#"},
        "https://example.org/core-extract": {"layer": "core", "namespace": "https://example.org/core#",
                                             "extractOf": "https://example.org/core"}
      },
      "rules": {"allowSameLayer": true},
      "thresholds": {"maxDepth": 3}
    }"#;

    const TOML: &str = r#"
      policyVersion = 2
      [layers]
      core = 1
      domain = 2
      [series."https://example.org/core"]
      layer = "core"
      namespace = "https://example.org/core#"
      [series."https://example.org/core-extract"]
      layer = "core"
      namespace = "https://example.org/core#"
      extractOf = "https://example.org/core"
      [rules]
      allowSameLayer = true  # comments are why TOML
      [thresholds]
      maxDepth = 3
    "#;

    #[test]
    fn toml_and_json_read_the_same() {
        let json = Policy::from_json(JSON).expect("json");
        let toml = Policy::from_toml(TOML).expect("toml");
        assert_eq!(json, toml);
        assert!(json.rules.allow_same_layer);
        assert!(json.rules.require_direct_imports, "defaults fill the rest");
        assert_eq!(json.thresholds.max_depth, 3);
        assert_eq!(json.thresholds.max_direct_imports, 99);
    }

    #[test]
    fn an_extract_owns_nothing_and_counts_as_its_source() {
        let p = Policy::from_json(JSON).expect("json");
        assert_eq!(
            p.series_for("https://example.org/core#Person"),
            Some("https://example.org/core")
        );
        assert_eq!(
            p.family_of("https://example.org/core-extract"),
            "https://example.org/core"
        );
        assert_eq!(p.layer_of("https://example.org/core"), Some(1));
        assert_eq!(p.layer_of("https://example.org/other"), None);
    }

    #[test]
    fn a_layer_that_is_not_listed_is_refused() {
        let bad = JSON.replace(
            r#""layer": "core", "namespace": "https://example.org/core#"}"#,
            r#""layer": "kernel", "namespace": "https://example.org/core#"}"#,
        );
        let err = Policy::from_json(&bad).expect_err("refused");
        assert!(err.0.contains("kernel"), "{err}");
    }
}
