//! `cargo run -p holos-owl --example profile -- FILE...`: read RDF files as one graph and
//! print the OWL 2 profile report, with the violations counted by rule.

use holos_owl::{check, read, Profile};
use oxrdfio::{RdfFormat, RdfParser};
use std::collections::BTreeMap;

fn format_of(path: &str) -> RdfFormat {
    match path.rsplit('.').next().unwrap_or("ttl") {
        "owl" | "rdf" | "rdfs" => RdfFormat::RdfXml,
        ext => RdfFormat::from_extension(ext).unwrap_or(RdfFormat::Turtle),
    }
}

fn load(path: &str) -> Result<Vec<oxrdf::Triple>, String> {
    let format = format_of(path);
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut triples = Vec::new();
    for q in RdfParser::from_format(format).for_reader(file) {
        let q = q.map_err(|e| e.to_string())?;
        triples.push(oxrdf::Triple::new(q.subject, q.predicate, q.object));
    }
    Ok(triples)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--each") {
        // One line per file, in the format of OwlApiProfiles.java.
        for path in &args[1..] {
            match load(path) {
                Err(e) => println!("{path}\tERROR\t{e}"),
                Ok(triples) => {
                    let report = check(&read(triples));
                    let mut line = path.clone();
                    for p in Profile::ALL {
                        let r = report.get(p);
                        let own = r.violations.len();
                        line.push_str(&format!(
                            "\t{}={}/{own}",
                            p.short(),
                            if r.in_profile { "in" } else { "out" }
                        ));
                    }
                    line.push_str(&format!("\t{}", report.expressivity));
                    println!("{line}");
                }
            }
        }
        return;
    }
    let mut triples = Vec::new();
    let mut verbose = false;
    for path in args {
        if path == "-v" {
            verbose = true;
            continue;
        }
        let format = format_of(&path);
        let file = std::fs::File::open(&path).expect("open");
        for q in RdfParser::from_format(format).for_reader(file) {
            let q = q.expect("parse");
            triples.push(oxrdf::Triple::new(q.subject, q.predicate, q.object));
        }
    }
    let start = std::time::Instant::now();
    let o = read(triples);
    let report = check(&o);
    eprintln!(
        "{} triples, {} axioms, {} unparsed, {:?}",
        o.triples.len(),
        o.axioms.len(),
        o.unparsed.len(),
        start.elapsed()
    );
    println!("expressivity: {}", report.expressivity);
    for p in Profile::ALL {
        let r = report.get(p);
        let mut by_rule: BTreeMap<&str, usize> = BTreeMap::new();
        for v in &r.violations {
            *by_rule.entry(v.rule).or_default() += 1;
        }
        println!(
            "{p}: {} ({} violations) {:?}",
            if r.in_profile { "in" } else { "NOT in" },
            r.violations.len(),
            by_rule
        );
        if verbose {
            for v in &r.violations {
                let at = v
                    .axiom
                    .map(|i| format!(" [{}]", o.axioms[i]))
                    .unwrap_or_default();
                println!("  {}: {}{at}", v.rule, v.message);
            }
        }
    }
}
