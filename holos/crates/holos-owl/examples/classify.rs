//! `cargo run -p holos-owl --example classify -- FILE...`: read RDF files as one graph,
//! classify it with the OWL 2 EL classifier, and print the taxonomy in the canonical text
//! form `ElkTaxonomy.java` prints, so the two can be compared with `diff`:
//!
//! - `sub <TAB> class <TAB> superclass` for each direct named superclass;
//! - `equiv <TAB> a <TAB> b …` for each set of equivalent classes;
//! - `unsat <TAB> class` for each unsatisfiable class;
//! - `inconsistent`, alone, when the ontology is.

use holos_owl::{classify, read};
use oxrdfio::{RdfFormat, RdfParser};

/// Every named superclass of each class, from the direct ones and the equivalences.
fn all_superclasses(c: &holos_owl::Classification) -> Vec<String> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut up: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (class, supers) in &c.superclasses {
        up.entry(class.as_str())
            .or_default()
            .extend(supers.iter().map(|s| s.as_str()));
    }
    for set in &c.equivalents {
        for a in set {
            for b in set {
                if a != b && b.as_str() != "http://www.w3.org/2002/07/owl#Thing" {
                    up.entry(a.as_str()).or_default().insert(b.as_str());
                }
            }
        }
    }
    let mut lines = Vec::new();
    for class in up.keys() {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<&str> = up[class].iter().copied().collect();
        while let Some(s) = stack.pop() {
            if seen.insert(s) {
                if let Some(next) = up.get(s) {
                    stack.extend(next.iter().copied());
                }
            }
        }
        seen.remove(class);
        // Equivalent classes are listed as such, not as superclasses, as the OWL API does.
        let equivalent = |s: &str| {
            c.equivalents.iter().any(|set| {
                set.iter().any(|n| n.as_str() == *class) && set.iter().any(|n| n.as_str() == s)
            })
        };
        for s in seen {
            if !equivalent(s) {
                lines.push(format!("sub\t{class}\t{s}"));
            }
        }
    }
    lines
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let all = args.first().is_some_and(|a| a == "--all");
    if all {
        args.remove(0);
    }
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
    let read_took = start.elapsed();
    let c = classify(&o);
    eprintln!(
        "read {read_took:?}, classified {:?}: {} contexts, {} subsumers, {} links, {} normalised axioms; {}",
        start.elapsed() - read_took,
        c.stats.contexts,
        c.stats.subsumers,
        c.stats.links,
        c.stats.axioms,
        if c.is_complete() {
            "complete".to_owned()
        } else {
            format!("possibly incomplete: {}", c.incomplete.join("; "))
        }
    );
    if !c.consistent {
        println!("inconsistent");
        return;
    }
    let mut lines = Vec::new();
    if all {
        lines = all_superclasses(&c);
    } else {
        for (class, supers) in &c.superclasses {
            for s in supers {
                lines.push(format!("sub\t{}\t{}", class.as_str(), s.as_str()));
            }
        }
    }
    for set in &c.equivalents {
        let names: Vec<&str> = set.iter().map(|n| n.as_str()).collect();
        lines.push(format!("equiv\t{}", names.join("\t")));
    }
    for u in &c.unsatisfiable {
        lines.push(format!("unsat\t{}", u.as_str()));
    }
    lines.sort();
    for line in lines {
        println!("{line}");
    }
}
