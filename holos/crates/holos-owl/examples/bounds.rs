//! `cargo run -p holos-owl --example bounds -- (--lower|--upper) FILE...`: read RDF files as
//! one graph and print one bound's class and property assertions about named individuals, in
//! the canonical text form `HermitRealisation.java` prints, so the three can be compared:
//!
//! - `type <TAB> individual <TAB> class`;
//! - `prop <TAB> individual <TAB> property <TAB> individual`;
//! - `inconsistent`, alone, when the bound found a contradiction.
//!
//! A summary goes to standard error.

use holos_owl::model::Individual;
use holos_owl::{bounds, read};
use oxrdfio::{RdfFormat, RdfParser};

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let declared_only = args.iter().any(|a| a == "--declared");
    args.retain(|a| a != "--declared");
    let upper = match args.first().map(String::as_str) {
        Some("--upper") => true,
        Some("--lower") => false,
        _ => panic!("first argument: --lower or --upper"),
    };
    args.remove(0);
    let mut triples = Vec::new();
    for path in args {
        let format = match path.rsplit('.').next().unwrap_or("ttl") {
            "owl" | "rdf" | "rdfs" => RdfFormat::RdfXml,
            ext => RdfFormat::from_extension(ext).unwrap_or(RdfFormat::Turtle),
        };
        let file = std::fs::File::open(&path).expect("open");
        for q in RdfParser::from_format(format).for_reader(file) {
            let q = q.expect("parse");
            triples.push(oxrdf::Triple::new(q.subject, q.predicate, q.object));
        }
    }
    let start = std::time::Instant::now();
    let o = read(triples);
    // With --declared, only declared object properties: the OWL API reads an undeclared
    // property as an annotation, so HermiT has no assertions about it.
    let mut declared = std::collections::HashSet::new();
    for rec in &o.axioms {
        if let holos_owl::Axiom::Declaration(holos_owl::model::EntityKind::ObjectProperty, n) =
            &rec.axiom
        {
            declared.insert(n.as_str().to_owned());
        }
    }
    let keep = |iri: &str| !declared_only || declared.contains(iri);
    let b = bounds(&o);
    eprintln!(
        "{:?}: {:?}; lower {} facts, upper {} facts; {} + {} rules; gap {} classes, {} properties{}{}",
        start.elapsed(),
        b.consistency,
        b.lower.facts,
        b.upper.facts,
        b.rules.0,
        b.rules.1,
        b.class_gap().len(),
        b.property_gap().len(),
        if b.upper_complete { "" } else { "; upper bound incomplete" },
        b.notes
            .iter()
            .map(|n| format!("\n  note: {n}"))
            .collect::<String>()
    );
    for m in [&b.lower, &b.upper] {
        if let Some(c) = &m.clash {
            eprintln!("  clash: {c}");
        }
    }
    let model = if upper { &b.upper } else { &b.lower };
    // The upper bound's contradiction counts only for consistency: its facts are a bound
    // whenever the ontology is consistent.
    if !upper && model.clash.is_some() {
        println!("inconsistent");
        return;
    }
    let named = |i: &Individual| match i {
        Individual::Named(n) => Some(n.as_str().to_owned()),
        Individual::Anonymous(_) => None,
    };
    let mut lines = Vec::new();
    for (i, c) in &model.classes {
        if let Some(i) = named(i) {
            lines.push(format!("type\t{i}\t{}", c.as_str()));
        }
    }
    for (i, p, j) in &model.properties {
        if !keep(p.as_str()) {
            continue;
        }
        if let (Some(i), Some(j)) = (named(i), named(j)) {
            lines.push(format!("prop\t{i}\t{}\t{j}", p.as_str()));
        }
    }
    lines.sort();
    lines.dedup();
    for line in lines {
        println!("{line}");
    }
}
