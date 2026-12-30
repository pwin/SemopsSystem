//! Added in SemOps System. Turtle and TriG laid out for people to read
//! (pwin/SemopsSystem#165): a blank node used
//! once is written in place as `[ … ]`, and a well-formed list as `( … )`.
//!
//! Opt-in, through `TriGSerializer::with_pretty` and `TurtleSerializer::with_pretty`. Whether
//! a blank node can be nested depends on every other use of it, so this mode buffers the
//! document and writes it at `finish`, where the default mode streams. Terms are written by
//! the same code as the streaming writer, so prefixes, IRIs and every lexical form come out
//! the same; only the layout differs, and the graph read back is the same graph.
//!
//! A blank node keeps its label where nesting it would change or lose something:
//! - it is the object of more than one triple, or of none;
//! - it names a graph, or appears inside a triple term;
//! - its own triples are in a graph other than the one that refers to it;
//! - it is on a cycle of blank nodes, where one of them has to be written first, by label.
//!
//! A list is written as `( … )` where every node is a blank node used once, with exactly one
//! `rdf:first`, one `rdf:rest` and nothing else, and the chain ends in `rdf:nil`. Anything
//! else stays as its triples, nested as far as the rules above allow.

use crate::trig::{TurtlePredicate, TurtleTerm};
use oxiri::Iri;
use oxrdf::vocab::rdf;
use oxrdf::{BlankNode, GraphName, NamedNode, NamedOrBlankNode, Quad, Term, TermRef};
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};

/// One subject's predicates, in the order first seen, each with its objects.
type Description = Vec<(NamedNode, Vec<Term>)>;

/// The longest line a nested blank node or a list is written on before it is broken.
const INLINE_WIDTH: usize = 80;

struct Graph {
    name: GraphName,
    /// Subjects in the order first seen, with what is said about each.
    subjects: Vec<(NamedOrBlankNode, Description)>,
    index: HashMap<NamedOrBlankNode, usize>,
}

struct Layout<'a> {
    prefixes: &'a Vec<(String, String)>,
    base_iri: &'a Option<Iri<String>>,
    graphs: Vec<Graph>,
    /// Blank nodes written in place rather than by label.
    nested: HashSet<BlankNode>,
}

/// Writes `quads` as Turtle (all in the default graph) or `TriG`, nested where it can be.
pub(crate) fn write(
    quads: &[Quad],
    prefixes: &Vec<(String, String)>,
    base_iri: &Option<Iri<String>>,
    mut writer: impl Write,
) -> io::Result<()> {
    let layout = Layout::new(quads, prefixes, base_iri);
    for graph in &layout.graphs {
        let base = usize::from(!graph.name.is_default_graph());
        match &graph.name {
            GraphName::NamedNode(n) => writeln!(writer, "{} {{", layout.term(n.as_ref().into()))?,
            GraphName::BlankNode(b) => writeln!(writer, "{} {{", layout.term(b.as_ref().into()))?,
            GraphName::DefaultGraph => (),
        }
        for (subject, description) in &graph.subjects {
            if let NamedOrBlankNode::BlankNode(b) = subject {
                if layout.nested.contains(b) {
                    continue;
                }
            }
            let subject_text = match subject {
                NamedOrBlankNode::NamedNode(n) => layout.term(n.as_ref().into()),
                NamedOrBlankNode::BlankNode(b) => layout.term(b.as_ref().into()),
            };
            writeln!(
                writer,
                "{}{} {} .",
                tabs(base),
                subject_text,
                layout.pairs(graph, description, base + 1, true)
            )?;
        }
        if !graph.name.is_default_graph() {
            writeln!(writer, "}}")?;
        }
    }
    Ok(())
}

impl<'a> Layout<'a> {
    fn new(
        quads: &[Quad],
        prefixes: &'a Vec<(String, String)>,
        base_iri: &'a Option<Iri<String>>,
    ) -> Self {
        let mut graphs: Vec<Graph> = Vec::new();
        let mut graph_index: HashMap<GraphName, usize> = HashMap::new();
        // For each blank node: how many triples have it as their object, and in which graph.
        let mut incoming: HashMap<BlankNode, (usize, usize)> = HashMap::new();
        // The graphs each blank node is described in, as a subject.
        let mut described_in: HashMap<BlankNode, HashSet<usize>> = HashMap::new();
        // Blank nodes that must keep their label whatever else holds.
        let mut pinned: HashSet<BlankNode> = HashSet::new();

        for quad in quads {
            let g = *graph_index
                .entry(quad.graph_name.clone())
                .or_insert_with(|| {
                    graphs.push(Graph {
                        name: quad.graph_name.clone(),
                        subjects: Vec::new(),
                        index: HashMap::new(),
                    });
                    graphs.len() - 1
                });
            if let GraphName::BlankNode(b) = &quad.graph_name {
                pinned.insert(b.clone());
            }
            if let NamedOrBlankNode::BlankNode(b) = &quad.subject {
                described_in.entry(b.clone()).or_default().insert(g);
            }
            match &quad.object {
                Term::BlankNode(b) => {
                    let entry = incoming.entry(b.clone()).or_insert((0, g));
                    entry.0 += 1;
                    if entry.1 != g {
                        pinned.insert(b.clone());
                    }
                }
                #[cfg(feature = "rdf-12")]
                Term::Triple(t) => pin_inside(t, &mut pinned),
                _ => (),
            }
            let graph = &mut graphs[g];
            let s = *graph.index.entry(quad.subject.clone()).or_insert_with(|| {
                graph.subjects.push((quad.subject.clone(), Vec::new()));
                graph.subjects.len() - 1
            });
            let description = &mut graph.subjects[s].1;
            match description.iter_mut().find(|(p, _)| *p == quad.predicate) {
                Some((_, objects)) => {
                    if !objects.contains(&quad.object) {
                        objects.push(quad.object.clone());
                    }
                }
                None => description.push((quad.predicate.clone(), vec![quad.object.clone()])),
            }
        }

        let mut nested: HashSet<BlankNode> = incoming
            .into_iter()
            .filter(|(b, (count, g))| {
                *count == 1
                    && !pinned.contains(b)
                    && described_in
                        .get(b)
                        .is_none_or(|graphs| graphs.iter().all(|d| d == g))
            })
            .map(|(b, _)| b)
            .collect();

        // A cycle of blank nodes, each used once, has no way in from outside it. Walk from
        // everything written at the top level; whatever that does not reach is on such a
        // cycle (or hangs from one), and the first of it in document order is written at the
        // top level instead, by label.
        let mut layout = Self {
            prefixes,
            base_iri,
            graphs,
            nested: HashSet::new(),
        };
        std::mem::swap(&mut layout.nested, &mut nested);
        loop {
            let mut reached = HashSet::new();
            for graph in &layout.graphs {
                for (subject, description) in &graph.subjects {
                    let top = match subject {
                        NamedOrBlankNode::BlankNode(b) => !layout.nested.contains(b),
                        NamedOrBlankNode::NamedNode(_) => true,
                    };
                    if top {
                        layout.reach(graph, description, &mut reached);
                    }
                }
            }
            let stranded = layout.graphs.iter().find_map(|graph| {
                graph
                    .subjects
                    .iter()
                    .find_map(|(subject, _)| match subject {
                        NamedOrBlankNode::BlankNode(b)
                            if layout.nested.contains(b) && !reached.contains(b) =>
                        {
                            Some(b.clone())
                        }
                        _ => None,
                    })
            });
            match stranded {
                Some(b) => {
                    layout.nested.remove(&b);
                }
                None => break,
            }
        }
        layout
    }

    /// Marks every nested blank node reachable from `description`.
    fn reach(&self, graph: &Graph, description: &Description, reached: &mut HashSet<BlankNode>) {
        for (_, objects) in description {
            for object in objects {
                if let Term::BlankNode(b) = object {
                    if self.nested.contains(b) && reached.insert(b.clone()) {
                        if let Some(inner) = Self::description(graph, b) {
                            self.reach(graph, inner, reached);
                        }
                    }
                }
            }
        }
    }

    fn description<'g>(graph: &'g Graph, b: &BlankNode) -> Option<&'g Description> {
        graph
            .index
            .get(&NamedOrBlankNode::BlankNode(b.clone()))
            .map(|&i| &graph.subjects[i].1)
    }

    fn term<'t>(&'t self, term: TermRef<'t>) -> TurtleTerm<'t> {
        TurtleTerm::new(term, self.prefixes, self.base_iri)
    }

    fn predicate<'t>(&'t self, predicate: &'t NamedNode) -> TurtlePredicate<'t> {
        TurtlePredicate::new(predicate.as_ref(), self.prefixes, self.base_iri)
    }

    /// A predicate-object list. The first pair follows what precedes it on the same line when
    /// `first_inline`; every other pair starts a line indented `depth` tabs.
    fn pairs(
        &self,
        graph: &Graph,
        description: &Description,
        depth: usize,
        first_inline: bool,
    ) -> String {
        description
            .iter()
            .enumerate()
            .map(|(i, (predicate, objects))| {
                let indent = if i == 0 && first_inline {
                    String::new()
                } else {
                    tabs(depth)
                };
                let objects = objects
                    .iter()
                    .map(|o| self.object(graph, o, depth))
                    .collect::<Vec<_>>()
                    .join(" , ");
                format!("{indent}{} {objects}", self.predicate(predicate))
            })
            .collect::<Vec<_>>()
            .join(" ;\n")
    }

    /// An object, on a line indented `depth` tabs: nested, a list, or the term itself.
    fn object(&self, graph: &Graph, object: &Term, depth: usize) -> String {
        match object {
            Term::BlankNode(b) if self.nested.contains(b) => {
                if let Some(items) = self.list(graph, b) {
                    return self.list_text(graph, &items, depth);
                }
                match Self::description(graph, b) {
                    None => "[]".to_owned(),
                    Some(description) => match self.inline(graph, description) {
                        Some(text) => format!("[ {text} ]"),
                        None => format!(
                            "[\n{}\n{}]",
                            self.pairs(graph, description, depth + 1, false),
                            tabs(depth)
                        ),
                    },
                }
            }
            Term::NamedNode(n) if n.as_ref() == rdf::NIL => "()".to_owned(),
            _ => self.term(object.as_ref()).to_string(),
        }
    }

    /// A description short and flat enough for one line: one predicate, and objects that are
    /// written on one line themselves.
    fn inline(&self, graph: &Graph, description: &Description) -> Option<String> {
        let [(predicate, objects)] = description.as_slice() else {
            return None;
        };
        let objects = objects
            .iter()
            .map(|o| {
                let text = self.object(graph, o, 0);
                (!text.contains('\n')).then_some(text)
            })
            .collect::<Option<Vec<_>>>()?;
        let text = format!("{} {}", self.predicate(predicate), objects.join(" , "));
        (text.len() <= INLINE_WIDTH).then_some(text)
    }

    fn list_text(&self, graph: &Graph, items: &[&Term], depth: usize) -> String {
        let inline = items
            .iter()
            .map(|item| self.object(graph, item, depth))
            .collect::<Vec<_>>();
        let one_line = format!("( {} )", inline.join(" "));
        if !one_line.contains('\n') && one_line.len() <= INLINE_WIDTH {
            return one_line;
        }
        let lines = items
            .iter()
            .map(|item| format!("{}{}", tabs(depth + 1), self.object(graph, item, depth + 1)))
            .collect::<Vec<_>>()
            .join("\n");
        format!("(\n{lines}\n{})", tabs(depth))
    }

    /// The items of the well-formed list that starts at `head`, or `None` if it is not one.
    fn list<'g>(&self, graph: &'g Graph, head: &BlankNode) -> Option<Vec<&'g Term>> {
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        let mut node = head.clone();
        loop {
            if !self.nested.contains(&node) || !seen.insert(node.clone()) {
                return None;
            }
            let description = Self::description(graph, &node)?;
            let [(p1, o1), (p2, o2)] = description.as_slice() else {
                return None;
            };
            let (first, rest) = match (p1.as_ref(), p2.as_ref()) {
                (rdf::FIRST, rdf::REST) => (o1, o2),
                (rdf::REST, rdf::FIRST) => (o2, o1),
                _ => return None,
            };
            let ([item], [next]) = (first.as_slice(), rest.as_slice()) else {
                return None;
            };
            items.push(item);
            match next {
                Term::NamedNode(n) if n.as_ref() == rdf::NIL => return Some(items),
                Term::BlankNode(b) => node = b.clone(),
                _ => return None,
            }
        }
    }
}

#[cfg(feature = "rdf-12")]
fn pin_inside(triple: &oxrdf::Triple, pinned: &mut HashSet<BlankNode>) {
    if let NamedOrBlankNode::BlankNode(b) = &triple.subject {
        pinned.insert(b.clone());
    }
    match &triple.object {
        Term::BlankNode(b) => {
            pinned.insert(b.clone());
        }
        Term::Triple(t) => pin_inside(t, pinned),
        _ => (),
    }
}

fn tabs(n: usize) -> String {
    "\t".repeat(n)
}

#[cfg(test)]
#[expect(clippy::unwrap_used)]
mod tests {
    use crate::{TriGParser, TriGSerializer};
    use oxrdf::dataset::CanonicalizationAlgorithm;
    use oxrdf::{Dataset, Quad};

    const PREFIXES: &[(&str, &str)] = &[
        ("ex", "http://example.com/"),
        ("sh", "http://www.w3.org/ns/shacl#"),
        ("xsd", "http://www.w3.org/2001/XMLSchema#"),
        ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
    ];

    fn parse(text: &str) -> Vec<Quad> {
        let mut parser = TriGParser::new();
        for (p, ns) in PREFIXES {
            parser = parser.with_prefix(*p, *ns).unwrap();
        }
        parser.for_slice(text).collect::<Result<_, _>>().unwrap()
    }

    fn pretty(quads: &[Quad]) -> String {
        let mut serializer = TriGSerializer::new();
        for (p, ns) in PREFIXES {
            serializer = serializer.with_prefix(*p, *ns).unwrap();
        }
        let mut writer = serializer.with_pretty().for_writer(Vec::new());
        for quad in quads {
            writer.serialize_quad(quad).unwrap();
        }
        String::from_utf8(writer.finish().unwrap()).unwrap()
    }

    fn canonical(quads: &[Quad]) -> Dataset {
        let mut dataset: Dataset = quads.iter().collect();
        dataset.canonicalize(CanonicalizationAlgorithm::Unstable);
        dataset
    }

    /// The document laid out, after checking that it reads back as the same graph.
    fn round_trip(text: &str) -> String {
        let quads = parse(text);
        let out = pretty(&quads);
        assert_eq!(canonical(&quads), canonical(&parse(&out)), "{out}");
        out.lines()
            .filter(|l| !l.starts_with("@prefix"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_shape_nests_its_blank_nodes_and_lists() {
        let out = round_trip(
            "ex:S a sh:NodeShape ; sh:property _:p .
             _:p sh:path ex:name ; sh:minCount 1 ; sh:or _:l1 .
             _:l1 rdf:first _:i1 ; rdf:rest _:l2 .
             _:i1 sh:datatype xsd:string .
             _:l2 rdf:first _:i2 ; rdf:rest rdf:nil .
             _:i2 sh:datatype xsd:date .",
        );
        assert_eq!(
            out,
            "ex:S a sh:NodeShape ;\n\tsh:property [\n\t\tsh:path ex:name ;\n\t\tsh:minCount 1 ;\n\t\tsh:or ( [ sh:datatype xsd:string ] [ sh:datatype xsd:date ] )\n\t] ."
        );
    }

    #[test]
    fn a_blank_node_used_twice_keeps_its_label() {
        let out = round_trip("ex:a ex:p _:b . ex:c ex:p _:b . _:b ex:q 1 .");
        assert!(out.contains("ex:a ex:p _:b ."), "{out}");
        assert!(out.contains("_:b ex:q 1 ."), "{out}");
        assert!(!out.contains('['), "{out}");
    }

    #[test]
    fn a_cycle_of_blank_nodes_is_written_whole() {
        let out = round_trip("_:x ex:p _:y . _:y ex:p _:x .");
        assert_eq!(out, "_:x ex:p [ ex:p _:x ] .");
    }

    #[test]
    fn a_list_is_written_as_a_list() {
        let out = round_trip("ex:a ex:p ( 1 \"two\" ex:three ( 4 ) ) .");
        assert_eq!(out, "ex:a ex:p ( 1 \"two\" ex:three ( 4 ) ) .");
    }

    #[test]
    fn a_malformed_list_is_left_as_its_triples() {
        let out = round_trip("ex:a ex:p _:l . _:l rdf:first 1 , 2 ; rdf:rest rdf:nil .");
        assert!(!out.contains("( 1"), "{out}");
        assert!(out.contains("rdf:first 1 , 2"), "{out}");
        let extra = round_trip("ex:a ex:p _:l . _:l rdf:first 1 ; rdf:rest rdf:nil ; ex:q 3 .");
        assert!(!extra.contains("( 1"), "{extra}");
    }

    #[test]
    fn the_empty_list_and_an_empty_blank_node() {
        assert_eq!(round_trip("ex:a ex:p () ."), "ex:a ex:p () .");
        assert_eq!(round_trip("ex:a ex:p [] ."), "ex:a ex:p [] .");
    }

    #[test]
    fn a_long_description_breaks_onto_lines() {
        let out = round_trip("ex:a ex:p [ ex:q 1 ; ex:r 2 ] , [ ex:s 3 ] .");
        assert_eq!(
            out,
            "ex:a ex:p [\n\t\tex:q 1 ;\n\t\tex:r 2\n\t] , [ ex:s 3 ] ."
        );
    }

    #[test]
    fn trig_nests_inside_each_graph_and_keeps_a_label_across_graphs() {
        let out = round_trip(
            "ex:g { ex:a ex:p [ ex:q 1 ; ex:r 2 ] . _:z ex:q 1 } ex:h { ex:b ex:p _:z }",
        );
        assert!(
            out.contains("ex:g {\n\tex:a ex:p [\n\t\t\tex:q 1 ;\n\t\t\tex:r 2\n\t\t] ."),
            "{out}"
        );
        assert!(out.contains("_:z"), "{out}");
    }

    #[test]
    fn lexical_forms_are_kept() {
        let out = round_trip(
            "ex:a ex:p [ ex:d \"8990\"^^xsd:decimal ] , [ ex:b \"1\"^^xsd:boolean ] , [ ex:t \"2026-01-01T00:00:00Z\"^^xsd:dateTime ] .",
        );
        assert!(out.contains("\"8990\"^^xsd:decimal"), "{out}");
        assert!(out.contains("\"1\"^^xsd:boolean"), "{out}");
        assert!(
            out.contains("\"2026-01-01T00:00:00Z\"^^xsd:dateTime"),
            "{out}"
        );
    }

    #[cfg(feature = "rdf-12")]
    #[test]
    fn a_blank_node_in_a_triple_term_keeps_its_label() {
        let out = round_trip("ex:a ex:p _:b . _:b ex:q 1 . ex:c ex:r <<( _:b ex:q 1 )>> .");
        assert!(out.contains("ex:a ex:p _:b ."), "{out}");
    }

    #[test]
    fn nothing_written_for_nothing() {
        assert_eq!(pretty(&[]), "");
    }
}
