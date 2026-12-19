//! OWL 2 for HOLOS: the axioms of an ontology read from RDF, and the OWL 2 profile report.
//!
//! [`read`] groups a graph's triples into OWL 2 axioms by the reverse of the OWL 2 mapping to
//! RDF graphs, keeping for each axiom the triples it came from and setting aside the triples
//! that belong to none. [`check`] then says which of OWL 2 DL, EL, QL and RL the ontology is
//! in, and for each one it is not in, which axiom breaks which rule — what ROBOT's
//! `validate-profile` reports, without a JVM.
//!
//! ```
//! use holos_owl::{check, read, Profile};
//! use oxrdf::{NamedNode, Triple};
//!
//! let ex = |s: &str| NamedNode::new_unchecked(format!("https://example.org/{s}"));
//! let rdf_type = NamedNode::new_unchecked("http://www.w3.org/1999/02/22-rdf-syntax-ns#type");
//! let class = NamedNode::new_unchecked("http://www.w3.org/2002/07/owl#Class");
//! let sub = NamedNode::new_unchecked("http://www.w3.org/2000/01/rdf-schema#subClassOf");
//! let triples = vec![
//!     Triple::new(ex("Cat"), rdf_type.clone(), class.clone()),
//!     Triple::new(ex("Animal"), rdf_type, class),
//!     Triple::new(ex("Cat"), sub, ex("Animal")),
//! ];
//! let report = check(&read(triples));
//! assert!(Profile::ALL.iter().all(|&p| report.get(p).in_profile));
//! ```
//!
//! The axiom model follows the structural specification, and prints in its functional-style
//! syntax. Imports are not followed: merge an imports closure into one graph to check it.

#![forbid(unsafe_code)]
#![warn(missing_docs, clippy::pedantic)]
#![allow(clippy::module_name_repetitions, clippy::missing_errors_doc)]
// s/p/o, x/y/c and the like are the names the OWL 2 specifications write their patterns in.
#![allow(clippy::many_single_char_names)]
// The vocabulary's IRI constants and the model's types are used by the dozen in each module;
// naming each import would list the specification's vocabulary twice.
#![allow(clippy::wildcard_imports)]

pub mod el;
pub mod expressivity;
pub mod model;
pub mod profile;
mod read;
pub mod vocab;
mod walk;

pub use el::{classify, Classification};
pub use model::{Axiom, AxiomRecord, ClassExpression, DataRange, Ontology};
pub use profile::{check, Profile, ProfileReport, Report, Violation};
pub use read::read;
