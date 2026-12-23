//! Modular ontologies, as decision 0016 sets out: a catalogue generated from release
//! headers, an entry's import closure resolved through it and checked against a governance
//! policy, the closure materialised, and a lock that records what it was built from.
//!
//! This is the modularisation workbook's `ontology_closure.py`, ported: [`catalog`] is its
//! `catalog`, [`check`] its `check_closure`, [`materialise`] its `materialise`, and [`lock`]
//! its lock files, at `lockfileVersion` 3, which adds the closure's RDFC-1.0 canonical hash.
//! The rules keep their names and meanings, and on the workbook's collection the reports are
//! the tool's.
//!
//! The tool's `reason`, `prefixes` and `dl` are `semops entail`, `bounds`, `profile` and
//! `check`, run over the closure this writes; its `extract` is ROBOT's.

#![warn(missing_docs, clippy::pedantic)]

pub mod catalog;
pub mod check;
mod header;
pub mod lock;
pub mod materialise;
mod paths;
pub mod policy;

pub use header::Header;

/// Why a closure could not be read, built or written: a file that would not open or parse,
/// a policy or catalogue that is not well formed. A rule that fails is a finding, not this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

const OWL: &str = "http://www.w3.org/2002/07/owl#";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const RDFS: &str = "http://www.w3.org/2000/01/rdf-schema#";
const PROV: &str = "http://www.w3.org/ns/prov#";
