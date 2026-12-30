"""The capability floor (docs/decisions/0003), as checks a release must pass.

Each test exercises one thing SemOps System must do through the package's own names:
RDF 1.2, SPARQL 1.2, SEP-0002 dates, GeoSPARQL, the extension function libraries, SHACL
through both the store and the standalone engine, and tarka mapping, including the
SPARQL 1.2 step that lifts tarka's RDF 1.1 output to RDF 1.2.
"""

import polars as pl
import pytest

import semops_system as so
from semops_system.holos import Store

EX = "http://example.org/"
PREFIXES = f"""
PREFIX ex: <{EX}>
PREFIX rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#>
PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>
PREFIX geo: <http://www.opengis.net/ont/geosparql#>
PREFIX geof: <http://www.opengis.net/def/function/geosparql/>
PREFIX fn: <http://www.w3.org/2005/xpath-functions#>
PREFIX afn: <http://jena.apache.org/ARQ/function#>
PREFIX spif: <http://spinrdf.org/spif#>
PREFIX sh: <http://www.w3.org/ns/shacl#>
"""


def ask(store: Store, where: str) -> bool:
    result = store.query(PREFIXES + f"ASK {{ {where} }}")
    assert isinstance(result, bool)
    return result


def one(store: Store, select: str, var: str):
    rows = store.query(PREFIXES + select)
    assert len(rows) == 1, rows
    return rows[0].term(var)


def test_submodules_are_the_engines_modules():
    import semops_system.holos
    from semops_system.shacl import Shapes  # noqa: F401
    from semops_system.tarka import Mapping  # noqa: F401

    assert semops_system.holos is so.holos is so._native._holosdb
    assert so.shacl is so._native.shacl and so.tarka is so._native.tarka_rdf


def test_persistent_store_is_compiled_in():
    assert so.holos.has_rocksdb()


# ---------------------------------------------------------------- the quality checks

ONTOLOGY = """
@prefix owl:  <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix ex:   <https://example.org/shop#> .

<https://example.org/shop> a owl:Ontology .
ex:Shop a owl:Class ; rdfs:label "Shop"@en .
ex:Bookshop a owl:Class ; rdfs:subClassOf ex:Shop .
"""


def test_the_quality_checks_run_on_text_and_files(tmp_path):
    checks = so.list_checks()
    assert len(checks) == 61 and all(c["id"] and c["default_severity"] for c in checks)
    # Each check says how `check` runs it; the registry also lists some only the suite or
    # the extension runs.
    by_id = {c["id"]: c for c in checks}
    assert by_id["STR-001"]["sparql"] and by_id["STR-001"]["shacl"] and by_id["STR-001"]["runs"]
    assert by_id["VOC-001"]["native"] == "vocabulary" and by_id["VOC-001"]["runs"]
    assert by_id["TQL-004"]["with_queries"] and by_id["TQL-004"]["runs"]
    assert all((c["not_run"] is None) == c["runs"] for c in checks)
    assert sum(c["runs"] for c in checks) == 61
    assert [c["id"] for c in checks if c["with_queries"]] == [f"TQL-00{i}" for i in range(1, 6)]
    assert by_id["REA-012"]["native"] == "owl-profile" and by_id["REA-012"]["runs"]
    assert [c["id"] for c in checks if c["with_data"]] == [f"CNF-00{i}" for i in range(1, 6)]
    run = so.check_text(ONTOLOGY, "ttl")
    assert run["complete"], run["failed"]
    assert {f["severity"] for f in run["findings"]} <= {"Violation", "Warning", "Info"}
    # The same ten findings `semops check` gives on this file.
    assert len(run["findings"]) == 10
    path = tmp_path / "shop.ttl"
    path.write_text(ONTOLOGY, encoding="utf-8")
    assert len(so.check(str(path))["findings"]) == 10
    assert len(so.check(str(path), engine="sparql")["findings"]) >= 1
    with pytest.raises(ValueError):
        so.check(str(path), engine="owl")


STAGED = """
@prefix ex: <http://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
ex:Employee a owl:Class .
ex:Contractor a owl:Class ; rdfs:subClassOf ex:Employee ; owl:disjointWith ex:Employee .
ex:Intern a owl:Class ; rdfs:subClassOf ex:Missing .
"""


def test_check_runs_only_the_checks_asked_for(tmp_path):
    # pwin/SemopsSystem#177: a caller running the checks in stages runs each once.
    everything = so.check_text(STAGED, "ttl")
    found = {f["check_id"] for f in everything["findings"]}
    assert {"LOG-001", "VOC-001"} <= found and any(i.startswith("REA-") for i in found)
    run = so.check_text(STAGED, "ttl", checks=["LOG-001", "VOC-001"])
    assert {f["check_id"] for f in run["findings"]} == {"LOG-001", "VOC-001"}
    left_out = {n["check_id"] for n in run["not_run"] if n["reason"] == "is not among the checks asked for"}
    assert len(left_out) == len(so.list_checks()) - 2 and "LOG-001" not in left_out
    path = tmp_path / "staged.ttl"
    path.write_text(STAGED, encoding="utf-8")
    assert {f["check_id"] for f in so.check(str(path), checks=["LOG-001"])["findings"]} == {"LOG-001"}
    with pytest.raises(ValueError, match="LOG-999"):
        so.check_text(STAGED, "ttl", checks=["LOG-999"])


def test_check_adds_a_closure_when_asked():
    # Every Dog is an Animal, and Animal is disjoint with Robot. Asserted, rex is a Dog and a
    # Robot; with the RDFS closure rex is an Animal too, which REA-001 reads as asserted.
    text = """
@prefix ex: <http://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
ex:Dog a owl:Class ; rdfs:subClassOf ex:Animal .
ex:Animal a owl:Class ; owl:disjointWith ex:Robot .
ex:Robot a owl:Class .
ex:rex a ex:Dog , ex:Robot .
"""
    asserted = so.check_text(text, "ttl", checks=["REA-001"])
    closed = so.check_text(text, "ttl", checks=["REA-001"], inference="rdfs")
    assert len(closed["findings"]) > len(asserted["findings"])
    assert so.check_text(text, "ttl", inference="none", checks=["REA-001"]) == asserted
    with pytest.raises(ValueError, match="inference"):
        so.check_text(text, "ttl", inference="owl")


def test_check_takes_a_projects_own_registry_queries_and_shapes(tmp_path):
    # pwin/SemopsSystem#177: the suite's --registry, --sparql-dir and --shapes.
    import json

    (tmp_path / "sparql").mkdir()
    (tmp_path / "shapes").mkdir()
    (tmp_path / "registry.json").write_text(json.dumps({
        "namespace": "https://semantechs.co.uk/ontology-quality/",
        "checks": [{
            "id": "HOU-001", "category": "quality", "metric": "documentation", "default_severity": "Warning",
            "title": "Class without a comment", "description": "Every class says what it is for.",
            "remediation": "Add an rdfs:comment.", "cucumber_feature": "", "cucumber_scenario": "",
        }],
    }), encoding="utf-8")
    (tmp_path / "sparql" / "HOU-001.rq").write_text("""
PREFIX oq: <https://semantechs.co.uk/ontology-quality/>
PREFIX owl: <http://www.w3.org/2002/07/owl#>
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
PREFIX sh: <http://www.w3.org/ns/shacl#>
CONSTRUCT { _:r a sh:ValidationResult ; sh:resultSeverity sh:Warning ; sh:focusNode ?c ;
            sh:resultPath rdfs:comment ;
            sh:sourceConstraintComponent oq:HOU-001 ; sh:resultMessage "no comment" . }
WHERE { ?c a owl:Class . FILTER(isIRI(?c)) FILTER NOT EXISTS { ?c rdfs:comment ?x } }
""", encoding="utf-8")
    (tmp_path / "shapes" / "house.ttl").write_text("""
@prefix oq: <https://semantechs.co.uk/ontology-quality/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix sh: <http://www.w3.org/ns/shacl#> .
oq:HOU-001 a sh:NodeShape ; sh:targetClass owl:Class ;
    sh:property [ sh:path rdfs:comment ; sh:minCount 1 ; sh:severity sh:Warning ] .
""", encoding="utf-8")
    text = """
@prefix ex: <http://example.org/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
ex:Commented a owl:Class ; rdfs:comment "Has one." .
ex:Bare a owl:Class .
"""
    house = {"registry": str(tmp_path / "registry.json"), "sparql": [str(tmp_path / "sparql")],
             "shapes": str(tmp_path / "shapes")}
    for engine in ("sparql", "shacl", "both"):
        run = so.check_text(text, "ttl", engine=engine, **house)
        assert [(f["check_id"], f["focus_node"]) for f in run["findings"]] == [("HOU-001", "http://example.org/Bare")], engine
    # The house registry's ids are the ones checks= and severity= know.
    assert so.check_text(text, "ttl", checks=["HOU-001"], **house)["findings"]
    assert not so.check_text(text, "ttl", severity={"HOU-001": "off"}, **house)["findings"]
    with pytest.raises(ValueError, match="LOG-001"):
        so.check_text(text, "ttl", checks=["LOG-001"], **house)
    with pytest.raises(ValueError):
        so.check_text(text, "ttl", shapes=str(tmp_path / "missing"))


TWO_MODULES = """
@prefix : <https://example.org/m#> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
<https://example.org/core/1.0> { :Person a owl:Class ; rdfs:label "Person"@en . }
<https://example.org/hr/1.0> { :Employee a owl:Class ; rdfs:label "employee " . }
"""


def test_findings_say_which_graph_or_file_they_come_from(tmp_path):
    # Named graphs in TriG are origins; decision 0017.
    run = so.check_text(TWO_MODULES, "trig")
    sty = [f for f in run["findings"] if f["check_id"] == "STY-003"]
    assert sty and sty[0]["origins"] == ["https://example.org/hr/1.0"]
    assert sty[0]["basis"] == "triple"
    # So are files, for a triple in a file's default graph.
    (tmp_path / "a.ttl").write_text(ONTOLOGY, encoding="utf-8")
    (tmp_path / "b.ttl").write_text(
        "<https://example.org/m#Employee> a <http://www.w3.org/2002/07/owl#Class> .",
        encoding="utf-8",
    )
    run = so.check(str(tmp_path / "a.ttl"), str(tmp_path / "b.ttl"))
    employee = [f for f in run["findings"] if f["focus_node"].endswith("#Employee")]
    assert employee and all(f["origins"] == [str(tmp_path / "b.ttl").replace("\\", "/")] for f in employee)
    # One file: nothing to tell apart.
    one = so.check(str(tmp_path / "a.ttl"))["findings"]
    assert one and all(f["origins"] == [] and f["basis"] is None for f in one)


# ---------------------------------------------------------------- RDF 1.2 and SPARQL 1.2


def test_owl_rl_entailment_and_its_inconsistencies():
    store = Store()
    store.update(
        PREFIXES
        + """PREFIX owl: <http://www.w3.org/2002/07/owl#>
        INSERT DATA {
          ex:ancestor a owl:TransitiveProperty .
          ex:a ex:ancestor ex:b . ex:b ex:ancestor ex:c .
          ex:Cat owl:disjointWith ex:Dog . ex:felix a ex:Cat , ex:Dog .
        }"""
    )
    report = store.entail(profile="owl-rl")
    assert report["added"] > 0
    assert ask(store, f"GRAPH <{report['graph']}> {{ ex:a ex:ancestor ex:c }}")
    assert [c["rule"] for c in report["inconsistencies"]] == ["cax-dw"]
def test_the_graph_api_reads_terms_that_keep_their_kind():
    store = Store()
    store.update(PREFIXES + 'INSERT DATA { ex:alice ex:age 42 ; ex:name "Alice"@en ; ex:knows ex:bob }')
    IRI, Literal = so.holos.IRI, so.holos.Literal
    assert store.value(f"{EX}alice", f"{EX}age") == Literal(42)
    assert store.objects(f"{EX}alice", f"{EX}name") == [Literal("Alice", language="en")]
    assert store.objects(f"{EX}alice", f"{EX}knows") == [IRI(f"{EX}bob")] == [f"{EX}bob"]


def test_rdf12_triple_terms_and_annotations():
    store = Store()
    store.update(PREFIXES + 'INSERT DATA { ex:alice ex:age 42 {| ex:source ex:census |} }')
    # The annotation reifies the asserted triple: a reifier with rdf:reifies <<( … )>>.
    assert ask(store, "ex:alice ex:age 42 . ?r rdf:reifies <<( ex:alice ex:age 42 )>> ; ex:source ex:census")


def test_sparql12_triple_functions():
    store = Store()
    store.update(PREFIXES + "INSERT DATA { ex:r rdf:reifies <<( ex:a ex:p ex:b )>> }")
    assert one(store, "SELECT ?s WHERE { ?r rdf:reifies ?t FILTER(isTRIPLE(?t)) BIND(SUBJECT(?t) AS ?s) }", "s") == f"<{EX}a>"


def test_sep0002_dates_compare_by_value():
    assert ask(Store(), 'FILTER("2024-01-31"^^xsd:date < "2024-11-04"^^xsd:date)')
    assert ask(Store(), 'FILTER("2024-01-31T00:00:00Z"^^xsd:dateTime + "P1M"^^xsd:yearMonthDuration > "2024-02-01T00:00:00Z"^^xsd:dateTime)')


# ---------------------------------------------------------------- GeoSPARQL


def test_geosparql_functions_are_present():
    names = so.holos.geosparql_functions()
    assert any(n.endswith("sfWithin") for n in names)
    assert any(n.endswith("buffer") for n in names)


def test_geosparql_topology_and_distance():
    store = Store()
    assert ask(store, 'FILTER(geof:sfWithin("POINT(1 1)"^^geo:wktLiteral, "POLYGON((0 0, 0 2, 2 2, 2 0, 0 0))"^^geo:wktLiteral))')
    assert not ask(store, 'FILTER(geof:sfWithin("POINT(3 3)"^^geo:wktLiteral, "POLYGON((0 0, 0 2, 2 2, 2 0, 0 0))"^^geo:wktLiteral))')


# ---------------------------------------------------------------- OWL 2 profiles


def test_owl_profile_text_gives_the_four_verdicts():
    report = so.holos.owl_profile_text(
        "@prefix : <https://example.org/> . @prefix owl: <http://www.w3.org/2002/07/owl#> ."
        "@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> ."
        ":p a owl:ObjectProperty . :A a owl:Class . :B a owl:Class ."
        ":p rdfs:domain [ a owl:Class ; owl:unionOf ( :A :B ) ] ."
    )
    verdicts = {name: p["inProfile"] for name, p in report["profiles"].items()}
    assert verdicts == {"DL": True, "EL": False, "QL": False, "RL": False}


def test_owl_bounds_text_leaves_a_union_undecided():
    b = so.holos.owl_bounds_text(
        "@prefix : <https://example.org/> . @prefix owl: <http://www.w3.org/2002/07/owl#> ."
        "@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> ."
        ":p a owl:ObjectProperty . :A a owl:Class . :B a owl:Class ."
        ":p rdfs:domain [ a owl:Class ; owl:unionOf ( :A :B ) ] . :x :p :y .",
        query="SELECT ?c WHERE { <https://example.org/x> a ?c }",
    )
    assert b["consistency"] == "consistent"
    assert b["query"]["certain"] == []
    assert sorted(r["c"] for r in b["query"]["undecided"]) == [
        "https://example.org/A",
        "https://example.org/B",
    ]


# ---------------------------------------------------------------- extension functions


@pytest.mark.parametrize(
    ("expr", "expected"),
    [
        ('fn:upper-case("semops")', '"SEMOPS"'),
        ('fn:substring-before("tarka-rdf", "-")', '"tarka"'),
        ("afn:localname(<http://example.org/thing>)", '"thing"'),
        ('spif:titleCase("semops system")', '"Semops System"'),
        ('spif:buildString("{?1}-{?2}", "a", "b")', '"a-b"'),
    ],
)
def test_extension_functions_in_store_queries(expr, expected):
    assert one(Store(), f"SELECT ?v WHERE {{ BIND({expr} AS ?v) }}", "v") == expected


# ---------------------------------------------------------------- SHACL

SHAPES = f"""
@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
@prefix ex: <{EX}> .
ex:PersonShape a sh:NodeShape ;
  sh:targetClass ex:Person ;
  sh:property [ sh:path ex:age ; sh:datatype xsd:integer ; sh:maxCount 1 ] ;
  sh:sparql [
    sh:message "an adult must be 18 or over" ;
    sh:select "SELECT $this WHERE {{ $this <{EX}adult> true ; <{EX}age> ?a FILTER(?a < 18) }}"
  ] .
"""
DATA_BAD = f"""
@prefix ex: <{EX}> .
ex:bob a ex:Person ; ex:age 12 ; ex:adult true .
"""
DATA_GOOD = f"""
@prefix ex: <{EX}> .
ex:carol a ex:Person ; ex:age 40 ; ex:adult true .
"""


def test_shacl_engine_core_and_sparql_constraints():
    shapes = so.shacl.Shapes.from_turtle(SHAPES)
    assert shapes.validate_turtle(DATA_GOOD).conforms
    report = shapes.validate_turtle(DATA_BAD)
    assert not report.conforms
    assert len(report.results) == 1


def test_shacl_validates_against_the_owl_rl_closure():
    """`inference="owl-rl"` closes the data with HOLOS before validating: here
    through owl:equivalentClass, which RDFS knows nothing of."""
    shapes = so.shacl.Shapes.from_turtle(f"""
@prefix ex: <{EX}> . @prefix sh: <http://www.w3.org/ns/shacl#> .
ex:PersonShape a sh:NodeShape ; sh:targetClass ex:Person ;
  sh:property [ sh:path ex:name ; sh:minCount 1 ] .
""")
    data = f"""
@prefix ex: <{EX}> . @prefix owl: <http://www.w3.org/2002/07/owl#> .
ex:Human owl:equivalentClass ex:Person .
ex:bob a ex:Human .
"""
    assert shapes.validate_turtle(data).conforms
    assert shapes.validate_turtle(data, inference="rdfs").conforms
    report = shapes.validate_turtle(data, inference="owl-rl")
    assert not report.conforms
    assert [r.component for r in report.results] == ["MinCountConstraintComponent"]
    assert report.results[0].focus_node == f"<{EX}bob>"
    assert not shapes.validate_text(data, format="turtle", inference="owl-rl").conforms


def store_with(tmp_path, data: str) -> Store:
    path = tmp_path / "data.ttl"
    path.write_text(data, encoding="utf-8")
    store = Store()
    store.load(str(path))
    return store


def shapes_file(tmp_path, text: str) -> str:
    path = tmp_path / "shapes.ttl"
    path.write_text(text, encoding="utf-8")
    return str(path)


CORE_SHAPES = SHAPES.split("  sh:sparql [")[0].rstrip().rstrip(";") + " .\n"
DATA_TWO_AGES = f"""
@prefix ex: <{EX}> .
ex:dave a ex:Person ; ex:age 30, 31 .
"""


@pytest.mark.parametrize("engine", ["native", "adapted"])
def test_store_validates_core_with_both_validators(engine, tmp_path):
    store = store_with(tmp_path, DATA_TWO_AGES)
    result = store.validate(shapes_file(tmp_path, CORE_SHAPES), engine=engine)
    assert result["conforms"] is False
    assert result["violations"] == 1  # sh:maxCount 1


def test_store_validates_shacl_sparql_with_the_adapted_validator(tmp_path):
    store = store_with(tmp_path, DATA_BAD)
    result = store.validate(shapes_file(tmp_path, SHAPES), engine="adapted")
    assert result["conforms"] is False
    assert result["violations"] == 1


def test_native_validator_checks_shacl_sparql_too(tmp_path):
    """The native, incremental validator checks SHACL Core itself and hands SHACL-SPARQL
    constraints to the adapted engine, merging the reports. (HOLOS 0.27.0, which the bridge
    release installed, refused such shapes instead.)"""
    bad = store_with(tmp_path, DATA_BAD).validate(shapes_file(tmp_path, SHAPES), engine="native")
    assert bad["conforms"] is False and bad["violations"] == 1
    assert bad["results"][0]["component"].endswith("#SPARQLConstraintComponent")
    good = store_with(tmp_path, DATA_GOOD).validate(shapes_file(tmp_path, SHAPES), engine="native")
    assert good["conforms"] is True


# ---------------------------------------------------------------- tarka, and the RDF 1.2 lift

TARQL = f"""
PREFIX ex: <{EX}>
PREFIX apf: <http://jena.apache.org/ARQ/property#>
CONSTRUCT {{ ?person ex:tag ?tag }}
WHERE {{
  BIND(IRI(CONCAT("{EX}", ?id)) AS ?person)
  ?tag apf:strSplit (?tags ";")
}}
"""


def tarka_output() -> pl.DataFrame:
    frame = pl.DataFrame({"id": ["alice", "bob"], "tags": ["red;blue", "green"]})
    return so.tarka.Mapping.tarql(TARQL).triplify(frame)


def test_tarka_maps_with_apf_property_functions():
    triples = tarka_output()
    assert triples.height == 3
    assert set(triples["object"]) == {'"red"', '"blue"', '"green"'}


def test_sparql12_lifts_tarka_output_to_rdf12():
    """tarka stays RDF 1.1; a SPARQL 1.2 update in the engine builds the RDF 1.2."""
    store = Store()
    lines = " ".join(f"{s} {p} {o} ." for s, p, o in tarka_output().iter_rows())
    store.update(f"INSERT DATA {{ {lines} }}")
    # Annotate every mapped tag with where it came from: each asserted triple gets a reifier.
    store.update(
        PREFIXES
        + "INSERT { ?s ex:tag ?t {| ex:source ex:spreadsheet |} } WHERE { ?s ex:tag ?t }"
    )
    rows = store.query(PREFIXES + "SELECT ?r WHERE { ?r rdf:reifies <<( ?s ex:tag ?t )>> ; ex:source ex:spreadsheet }")
    assert len(rows) == 3


def test_data_is_checked_against_the_ontology(tmp_path):
    ontology = tmp_path / "ontology.ttl"
    ontology.write_text(
        "@prefix ex: <https://example.org/> . @prefix owl: <http://www.w3.org/2002/07/owl#> .\n"
        "@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .\n"
        "ex:Person a owl:Class . ex:worksFor a owl:ObjectProperty ; rdfs:domain ex:Person .\n",
        encoding="utf-8",
    )
    data = tmp_path / "data.ttl"
    data.write_text(
        "@prefix ex: <https://example.org/> .\n"
        'ex:acme a ex:Company ; ex:worksFor ex:acme ; ex:motto "Go" .\n',
        encoding="utf-8",
    )
    found = {f["check_id"] for f in so.check(str(ontology), data=[str(data)])["findings"]}
    # An undeclared class and property, a domain broken, and Person never used.
    assert {"CNF-001", "CNF-002", "CNF-003", "CNF-005"} <= found
    together = so.check(str(ontology), str(data))["findings"]
    assert not any((f["check_id"] or "").startswith("CNF-") for f in together)


ONTOLOGY_TEXT = (
    "@prefix ex: <https://example.org/> . @prefix owl: <http://www.w3.org/2002/07/owl#> .\n"
    "@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .\n"
    "ex:Person a owl:Class . ex:worksFor a owl:ObjectProperty ; rdfs:domain ex:Person .\n"
    "ex:Manager a owl:Class ; rdfs:subClassOf ex:Lead .\n"
)


def test_data_held_in_memory_is_checked_against_the_ontology():
    data = '@prefix ex: <https://example.org/> .\nex:acme a ex:Company ; ex:worksFor ex:acme .\n'
    found = {f["check_id"] for f in so.check_text(ONTOLOGY_TEXT, data=data)["findings"]}
    assert {"CNF-001", "CNF-003"} <= found
    # N-Triples data against a Turtle ontology. Typed, since an untyped subject's domain
    # cannot be judged and CNF-003 rightly says nothing about it.
    nt = (
        "<https://example.org/acme> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://example.org/Company> .\n"
        "<https://example.org/acme> <https://example.org/worksFor> <https://example.org/acme> .\n"
    )
    found = {f["check_id"] for f in so.check_text(ONTOLOGY_TEXT, data=nt, data_format="nt")["findings"]}
    assert "CNF-003" in found
    assert not any((f["check_id"] or "").startswith("CNF-") for f in so.check_text(ONTOLOGY_TEXT)["findings"])


def test_a_severity_set_per_check(tmp_path):
    def voc(run):
        return {f["severity"] for f in run["findings"] if f["check_id"] == "VOC-001"}

    assert voc(so.check_text(ONTOLOGY_TEXT)) == {"Warning"}
    assert voc(so.check_text(ONTOLOGY_TEXT, severity={"VOC-001": "Violation"})) == {"Violation"}
    path = tmp_path / "o.ttl"
    path.write_text(ONTOLOGY_TEXT, encoding="utf-8")
    assert voc(so.check(str(path), severity={"VOC-001": "Info"})) == {"Info"}
    with pytest.raises(ValueError, match="is not a check in this registry"):
        so.check_text(ONTOLOGY_TEXT, severity={"VOC-01": "Violation"})
    with pytest.raises(ValueError, match="is not a severity"):
        so.check(str(path), severity={"VOC-001": "Fatal"})


def test_a_severity_policy_as_the_suite_reads_it(tmp_path):
    policy = tmp_path / "severities.json"
    policy.write_text(
        '{ "stages": { "draft": { "VOC-001": "Info" },'
        ' "release": { "extends": "draft", "VOC-001": "Violation" } } }',
        encoding="utf-8",
    )
    run = so.check_text(ONTOLOGY_TEXT, severity_policy=str(policy), stringency="release")
    (voc,) = [f for f in run["findings"] if f["check_id"] == "VOC-001"]
    assert voc["severity"] == "Violation" and voc["declared_severity"] == "Warning"
    assert run["severity_changes"] == [
        {"check_id": "VOC-001", "declared": "Warning", "applied": "Violation", "findings": 1}
    ]
    assert all(f["declared_severity"] is None for f in run["findings"] if f["check_id"] != "VOC-001")
    # severity goes on top; off drops the check's findings.
    run = so.check_text(ONTOLOGY_TEXT, severity_policy=str(policy), stringency="draft", severity={"VOC-001": "off"})
    assert not any(f["check_id"] == "VOC-001" for f in run["findings"])
    with pytest.raises(ValueError, match="--stringency|stringency"):
        so.check_text(ONTOLOGY_TEXT, severity_policy=str(policy))
    with pytest.raises(ValueError, match="needs severity_policy"):
        so.check_text(ONTOLOGY_TEXT, stringency="release")
    with pytest.raises(ValueError, match="did you mean VOC-001"):
        so.check_text(ONTOLOGY_TEXT, severity={"VOC-0001": "Info"})


def test_a_run_says_which_checks_it_did_not_run():
    without = {c["check_id"] for c in so.check_text(ONTOLOGY_TEXT)["not_run"]}
    assert len(without) == 10 and "CNF-001" in without
    data = "@prefix ex: <https://example.org/> .\nex:a a ex:Person .\n"
    with_data = so.check_text(ONTOLOGY_TEXT, data=data)["not_run"]
    assert len(with_data) == 5 and all("--queries" in c["reason"] for c in with_data)
    both = so.check_text(ONTOLOGY_TEXT, data=data, queries={"q.rq": TARQL_QUERY})["not_run"]
    assert both == []


# A TARQL query with one of each: an ?x_IRI left a string (TQL-004), an ?x_DT left untyped
# (TQL-005), an ?x_IRI never bound (TQL-002) and a column (TQL-003).
TARQL_QUERY = """prefix ex: <https://example.org/>
CONSTRUCT { ?item_IRI ex:heldBy ?holder_IRI ; ex:copies ?copies_DT ; ex:owner ?owner_IRI ; ex:title ?title }
WHERE {
  BIND(CONCAT("ex:_Holder_", ?holderid) AS ?holder_IRI)
  BIND(STR(?copycount) AS ?copies_DT)
  BIND(IRI(CONCAT("https://example.org/", ?id)) AS ?item_IRI)
}
"""


def test_tarql_queries_are_reviewed_beside_the_ontology(tmp_path):
    def tql(run):
        return sorted((f["check_id"], f["focus_node"].rsplit("/", 1)[-1]) for f in run["findings"] if f["check_id"].startswith("TQL"))

    expected = [("TQL-002", "?owner_IRI"), ("TQL-003", "?title"), ("TQL-004", "4"), ("TQL-005", "5")]
    run = so.check_text(ONTOLOGY_TEXT, queries={"catalogue.rq": TARQL_QUERY})
    assert run["complete"], run["failed"]
    assert tql(run) == expected
    (tql004,) = [f for f in run["findings"] if f["check_id"] == "TQL-004"]
    assert (tql004["source_file"], tql004["line"]) == ("catalogue.rq", 4)
    assert all(f["source_file"] is None for f in run["findings"] if not f["check_id"].startswith("TQL"))
    # What the template builds is checked against the ontology, as the suite's sketch stage does.
    sketch = [f for f in run["findings"] if f["sources"] == ["sketch"]]
    assert ("CNF-002", "https://example.org/heldBy") in {(f["check_id"], f["focus_node"]) for f in sketch}
    # Files, or a folder read for its query files.
    (tmp_path / "catalogue.rq").write_text(TARQL_QUERY, encoding="utf-8")
    (tmp_path / "o.ttl").write_text(ONTOLOGY_TEXT, encoding="utf-8")
    run = so.check(str(tmp_path / "o.ttl"), queries=[str(tmp_path)])
    assert tql(run) == expected
    empty = tmp_path / "empty"
    empty.mkdir()
    with pytest.raises(OSError, match="no query files"):
        so.check(str(tmp_path / "o.ttl"), queries=[str(empty)])


def test_prefix_alignment_reports_as_the_suite_tool_does():
    from pathlib import Path

    tarql = Path(__file__).resolve().parents[3] / "crates/semops-checks/tests/fixtures/tarql"
    report = so.prefix_alignment([str(tarql / "alignment")], [str(tarql / "ontology.ttl")])
    assert not report["is_clean"]
    (mismatch,) = report["prefix_misalignments"]
    assert mismatch["kind"] == "prefix_name_mismatch" and mismatch["prefix"] == "catalogue"
    assert report["undeclared_terms"] == [
        {
            "kind": "property",
            "term": "https://example.org/catalogue/branch",
            "detail": "https://example.org/catalogue/branch is used in the TARQL query sketch but is "
            "never declared as a property in the given ontology set.",
        }
    ]
    assert report["text"].startswith("1 prefix/namespace misalignment(s):")
    # The WHERE clause names catalogue:Lender, which the ontology does not declare.
    assert [(i["tarql_file"].rsplit("/", 1)[-1], i["iri"]) for i in report["undeclared_iris"]] == [
        ("holders_to_rdf.rq", "https://example.org/catalogue/Lender")
    ]
    assert report["unparsed_queries"] == []
    ignored = so.prefix_alignment(
        [str(tarql / "alignment")], [str(tarql / "ontology.ttl")], ignore_prefixes=["catalogue"]
    )
    assert ignored["prefix_misalignments"] == []
    with pytest.raises(OSError, match="missing.ttl"):
        so.prefix_alignment([str(tarql / "alignment")], [str(tarql / "missing.ttl")])


def test_diff_compares_two_versions_as_the_command_does():
    from pathlib import Path

    diff = Path(__file__).resolve().parents[3] / "crates/semops-checks/tests/fixtures/diff"
    major = so.diff(diff / "v1.ttl", diff / "v2-major.ttl")
    assert major["bump"] == "major"
    assert "Suggested version bump" in major["text"]
    assert so.diff(str(diff / "v1.ttl"), str(diff / "v2-patch.ttl"))["bump"] == "patch"
    claims = so.diff(diff / "claims/v1.ttl", diff / "claims/v2-major-claims-compatible.ttl")
    assert claims["version_claims"], claims
    assert all({"kind", "message"} <= set(c) for c in claims["version_claims"])
    with pytest.raises(OSError):
        so.diff(diff / "missing.ttl", diff / "v1.ttl")


def test_repair_returns_the_repaired_document_and_writes_nothing():
    from pathlib import Path

    shop = Path(__file__).resolve().parents[3] / "crates/semops-checks/tests/fixtures/repair/shop.ttl"
    before = shop.read_bytes()
    report = so.repair(shop)
    assert shop.read_bytes() == before, "nothing is written"
    assert report["repairs"]
    assert {r["kind"] for r in report["repairs"]} <= {"insert", "replace"}
    store = so.holos.Store()
    store.load_text(report["text"], format="turtle")
    assert len(store) > 0
    one = report["repairs"][0]["check_id"]
    assert {r["check_id"] for r in so.repair(shop, checks=[one])["repairs"]} == {one}
    with pytest.raises(ValueError):
        so.repair(shop, redundant_equivalence_policy="neither")


def test_check_text_takes_the_format_names_holos_takes():
    # Valid as Turtle and as N-Triples alike.
    text = "<urn:a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2002/07/owl#Class> .\n"
    for name in ("turtle", "ttl", "ntriples", "nt", "text/turtle"):
        assert "findings" in so.check_text(text, name), name
