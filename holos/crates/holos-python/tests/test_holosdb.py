"""Tests for the Python bindings.

Run against an installed wheel:

    maturin develop --release
    python -m pytest crates/holos-python/tests -v
"""

import os
import tempfile

import pytest

import holosdb
from holosdb import IRI, BlankNode, Policy, Principal, Store

EX = "http://example.com/"
HR_TRIG = os.path.join(
    os.path.dirname(__file__), "..", "..", "..", "examples", "hr.trig"
)


@pytest.fixture
def store():
    s = Store()
    s.load(HR_TRIG)
    return s


# --------------------------------------------------------------------------- basics


def test_the_wheel_reports_what_it_contains():
    # A Python extra cannot toggle compiled code, so this is the only reliable way to ask.
    assert isinstance(holosdb.has_rocksdb(), bool)
    assert holosdb.__version__


def test_load_and_count(store):
    assert len(store) == 21
    assert store.dictionary_size > 0
    assert not store.is_persistent


def test_named_graphs(store):
    graphs = store.named_graphs()
    assert len(graphs) == 3
    assert any("public" in g for g in graphs)


def test_the_dictionary_is_smaller_than_the_term_count(store):
    # Integers and short strings are inlined into their ids and never reach the
    # dictionary, so this inequality is the encoding working rather than a coincidence.
    assert store.dictionary_size < len(store) * 3


# --------------------------------------------------------------------------- querying


def test_select_returns_solutions(store):
    rows = store.query(f"SELECT ?n WHERE {{ GRAPH ?g {{ ?s <{EX}name> ?n }} }}")
    assert {r["n"] for r in rows} == {"Alice", "Bob", "Carol"}


def test_ask_returns_a_bool(store):
    assert store.query("ASK { GRAPH ?g { ?s ?p ?o } }") is True
    assert store.query(f"ASK {{ ?s <{EX}nothing> ?o }}") is False


def test_construct_returns_triples(store):
    out = store.query(
        f"CONSTRUCT {{ ?s ?p ?o }} WHERE {{ GRAPH ?g {{ ?s <{EX}name> ?o . BIND(<{EX}name> AS ?p) }} }}"
    )
    assert isinstance(out, list)
    assert all(isinstance(t, str) for t in out)
    assert len(out) == 3


def test_literals_become_natural_python_types(store):
    rows = store.query(f"SELECT ?v WHERE {{ GRAPH ?g {{ ?s <{EX}salary> ?v }} }}")
    values = sorted(r["v"] for r in rows)
    assert values == [88000, 95000, 102000]
    assert all(isinstance(v, int) for v in values)


def test_term_gives_the_lossless_form(store):
    rows = store.query(f"SELECT ?v WHERE {{ GRAPH ?g {{ ?s <{EX}salary> ?v }} }} LIMIT 1")
    assert "XMLSchema#integer" in rows[0].term("v")


def test_node_gives_the_term_itself():
    store = Store()
    store.load_text(
        '<http://example.com/a> <http://example.com/p> "1.0E0"^^<http://www.w3.org/2001/XMLSchema#double> , '
        '"x"@en , _:b , <http://example.com/o> .'
    )
    rows = store.query("SELECT ?o ?missing WHERE { ?s ?p ?o OPTIONAL { ?s <http://example.com/none> ?missing } }")
    by_kind = {type(r.node("o")).__name__ + ":" + str(r.node("o")): r for r in rows if not isinstance(r.node("o"), BlankNode)}
    # The lexical form as written, where row["o"] gives the float 1.0.
    assert "Literal:1.0E0" in by_kind
    assert by_kind["Literal:1.0E0"]["o"] == 1.0
    assert by_kind["Literal:1.0E0"].node("o").datatype == IRI("http://www.w3.org/2001/XMLSchema#double")
    assert by_kind["Literal:x"].node("o").language == "en"
    assert by_kind["IRI:http://example.com/o"].node(0) == IRI("http://example.com/o")
    blank = [r.node("o") for r in rows if isinstance(r.node("o"), BlankNode)]
    assert len(blank) == 1 and not str(blank[0]).startswith("_:")
    assert all(r.node("missing") is None for r in rows)
    with pytest.raises(KeyError):
        rows[0].node("nope")


def test_solution_access_by_name_position_and_dict(store):
    rows = store.query(f"SELECT ?s ?n WHERE {{ GRAPH ?g {{ ?s <{EX}name> ?n }} }} LIMIT 1")
    row = rows[0]
    assert row["s"] == row[0]
    assert row.variables == ["s", "n"]
    assert set(row.to_dict()) == {"s", "n"}
    assert len(row) == 2


def test_an_unbound_variable_is_none(store):
    rows = store.query(
        f"SELECT ?n ?missing WHERE {{ GRAPH ?g {{ ?s <{EX}name> ?n }} "
        f"OPTIONAL {{ ?s <{EX}nothing> ?missing }} }} LIMIT 1"
    )
    assert rows[0]["missing"] is None


def test_a_decimal_product_is_rounded_rather_than_left_unbound(store):
    # Decimal arithmetic comes from the patched oxsdatatypes in vendor/, which the wheel has
    # to resolve as the native build does. The registry crate left this product unbound,
    # because it needs more than 18 fractional digits.
    rows = store.query("SELECT ((1.3 * 31.583333333333333333) AS ?x) WHERE {}")
    assert rows[0]["x"] is not None
    assert rows[0].term("x") == (
        '"41.058333333333333333"^^<http://www.w3.org/2001/XMLSchema#decimal>'
    )


def test_dates_compare_in_a_filter():
    # xsd:date values come from spareval's sep-0002 feature, which the wheel has to resolve as
    # the native build does. Without it `<` between two dates is a type error, the FILTER
    # drops the row, and this returns nothing.
    s = Store()
    prefixes = "PREFIX ex: <http://example.com/> PREFIX xsd: <http://www.w3.org/2001/XMLSchema#> "
    s.update(
        prefixes + 'INSERT DATA { ex:a ex:on "2025-06-12"^^xsd:date . '
        'ex:b ex:on "2023-05-10"^^xsd:date }'
    )
    rows = s.query(prefixes + 'SELECT ?s WHERE { ?s ex:on ?d FILTER(?d >= "2024-11-04"^^xsd:date) }')
    assert [r.term("s") for r in rows] == ["<http://example.com/a>"]


def test_an_unknown_variable_raises(store):
    rows = store.query(f"SELECT ?n WHERE {{ GRAPH ?g {{ ?s <{EX}name> ?n }} }} LIMIT 1")
    with pytest.raises(KeyError):
        _ = rows[0]["nope"]


def test_a_syntax_error_is_its_own_exception(store):
    with pytest.raises(holosdb.SyntaxError):
        store.query("SELECT nonsense")


# --------------------------------------------------------------------------- policy


def test_a_denied_predicate_disappears(store):
    q = f"SELECT ?v WHERE {{ GRAPH ?g {{ ?s <{EX}salary> ?v }} }}"
    assert len(store.query(q)) == 3
    policy = Policy().deny_predicate(f"{EX}salary")
    assert store.query(q, policy=policy) == []


def test_except_role_exempts_the_role(store):
    # Deny beats allow at equal specificity, so "everyone except HR" is only expressible
    # through negation in the principal match. This is the test that it works.
    q = f"SELECT ?v WHERE {{ GRAPH ?g {{ ?s <{EX}salary> ?v }} }}"
    policy = Policy().deny_predicate(f"{EX}salary", except_role="hr")
    assert store.query(q, policy=policy, principal=Principal.anonymous()) == []
    assert len(store.query(q, policy=policy, principal=Principal(roles=["hr"]))) == 3


def test_clearance_gates_a_labelled_graph(store):
    q = f"SELECT ?n WHERE {{ GRAPH <{EX}reviews> {{ ?s <{EX}reviewNote> ?n }} }}"
    policy = Policy().label_graph(f"{EX}reviews", 3)
    assert store.query(q, policy=policy) == []
    assert len(store.query(q, policy=policy, principal=Principal(clearance=3))) == 1
    # Clearance 2 does not dominate a level-3 label.
    assert store.query(q, policy=policy, principal=Principal(clearance=2)) == []


def test_count_cannot_leak_hidden_rows(store):
    # The property that makes scan-level enforcement worth having: an aggregate sees the
    # sub-dataset, not the whole one with a filter on top.
    policy = Policy().deny_predicate(f"{EX}salary")
    rows = store.query(
        f"SELECT (COUNT(*) AS ?n) WHERE {{ GRAPH ?g {{ ?s <{EX}salary> ?o }} }}",
        policy=policy,
    )
    assert rows[0]["n"] == 0


def test_filter_not_exists_cannot_probe_for_hidden_rows(store):
    # Without scan-level enforcement this is the classic leak: NOT EXISTS over a hidden
    # predicate would report "absent" for rows that are merely invisible — which is the
    # correct answer here, and the point is that it is *consistently* correct.
    policy = Policy().deny_predicate(f"{EX}salary")
    rows = store.query(
        f"SELECT ?n WHERE {{ GRAPH ?g {{ ?s <{EX}name> ?n }} "
        f"FILTER NOT EXISTS {{ ?s <{EX}salary> ?v }} }}",
        policy=policy,
    )
    assert len(rows) == 3


def test_deny_all_hides_everything_until_granted(store):
    q = f"SELECT ?n WHERE {{ GRAPH ?g {{ ?s <{EX}name> ?n }} }}"
    assert store.query(q, policy=Policy.deny_all()) == []
    granted = Policy.deny_all().allow_graph(f"{EX}public")
    assert len(store.query(q, policy=granted)) == 3


# --------------------------------------------------------------------------- writing


def test_add_a_quad():
    s = Store()
    assert s.add(f"{EX}a", f"{EX}p", "hello") is True
    assert s.add(f"{EX}a", f"{EX}p", "hello") is False  # idempotent
    assert len(s) == 1
    assert s.query("SELECT ?o WHERE { ?s ?p ?o }")[0]["o"] == "hello"


def test_add_typed_objects():
    s = Store()
    s.add(f"{EX}a", f"{EX}int", 42)
    s.add(f"{EX}a", f"{EX}float", 1.5)
    s.add(f"{EX}a", f"{EX}bool", True)
    s.add(f"{EX}a", f"{EX}iri", f"<{EX}target>")
    rows = {r["p"]: r["o"] for r in s.query("SELECT ?p ?o WHERE { ?s ?p ?o }")}
    assert rows[f"{EX}int"] == 42
    assert rows[f"{EX}float"] == 1.5
    assert rows[f"{EX}bool"] is True
    assert rows[f"{EX}iri"] == f"{EX}target"


def test_insert_data():
    s = Store()
    out = s.update(f"INSERT DATA {{ <{EX}a> <{EX}p> <{EX}b> }}")
    assert out["inserted"] == 1
    assert len(s) == 1


def test_delete_insert_rewrites():
    s = Store()
    s.update(f"INSERT DATA {{ <{EX}a> <{EX}status> <{EX}draft> }}")
    out = s.update(
        f"DELETE {{ ?s <{EX}status> <{EX}draft> }} "
        f"INSERT {{ ?s <{EX}status> <{EX}live> }} "
        f"WHERE  {{ ?s <{EX}status> <{EX}draft> }}"
    )
    assert (out["deleted"], out["inserted"]) == (1, 1)
    assert s.query(f"ASK {{ ?s <{EX}status> <{EX}live> }}") is True


def test_an_update_is_all_or_nothing():
    # The second operation cannot succeed, so the first must not survive either.
    s = Store()
    s.update(f"INSERT DATA {{ <{EX}keep> <{EX}p> <{EX}b> }}")
    with pytest.raises(holosdb.HolosError):
        s.update(
            f"INSERT DATA {{ <{EX}new> <{EX}p> <{EX}x> }} ; DROP GRAPH <{EX}missing>"
        )
    assert len(s) == 1, "the rolled-back insert must be gone, the earlier quad kept"


def test_graph_operations():
    s = Store()
    assert s.update(f"CREATE GRAPH <{EX}g>")["graphsCreated"] == 1
    s.update(f"INSERT DATA {{ GRAPH <{EX}g> {{ <{EX}a> <{EX}p> <{EX}b> }} }}")
    assert len(s) == 1
    assert s.update(f"DROP GRAPH <{EX}g>")["graphsDropped"] == 1
    assert len(s) == 0


def test_a_denied_write_is_refused_and_rolled_back():
    s = Store()
    policy = Policy().deny_predicate(f"{EX}secret")
    # deny_predicate covers reads; a write-denying rule needs the same scope on WRITE,
    # which the fluent API expresses through deny_all plus a grant.
    with pytest.raises(holosdb.PolicyError):
        s.update(
            f"INSERT DATA {{ <{EX}a> <{EX}p> <{EX}b> }}",
            policy=Policy.deny_all(),
        )
    assert len(s) == 0


def test_a_fail_closed_read_says_access_denied_and_nothing_else():
    # The class names the kind, so the message is the detail alone. From 0.23.0 to 0.25.0 a
    # sorted query carried "query evaluation failed: " in front: the sort collects the rows
    # inside the engine, so the denial came back wrapped as an evaluation error and kept that
    # error's wording. An unsorted query, denied as it is drained, never did.
    s = Store()
    s.update(
        f'INSERT DATA {{ <{EX}a> <{EX}name> "A" ; <{EX}secret> 1 . '
        f'<{EX}b> <{EX}name> "B" ; <{EX}secret> 2 }}'
    )
    policy = Policy().deny_predicate(f"{EX}secret").fail_closed()
    for order in ("", "ORDER BY ?n"):
        query = f"SELECT ?n ?v WHERE {{ ?s <{EX}name> ?n OPTIONAL {{ ?s <{EX}secret> ?v }} }} {order}"
        with pytest.raises(holosdb.PolicyError) as raised:
            s.query(query, policy=policy)
        assert str(raised.value) == "access denied by policy", order


def test_an_update_cannot_delete_what_the_principal_cannot_read():
    s = Store()
    s.update(f"INSERT DATA {{ <{EX}a> <{EX}salary> 100 . <{EX}a> <{EX}name> 'A' }}")
    policy = Policy().deny_predicate(f"{EX}salary")
    out = s.update("DELETE WHERE { ?s ?p ?o }", policy=policy)
    assert out["deleted"] == 1
    assert len(s) == 1, "the unreadable quad survives"


def test_an_update_syntax_error_is_reported():
    with pytest.raises(holosdb.SyntaxError):
        Store().update("INSERT DATA { not sparql")


# --------------------------------------------------------------------------- compression


def test_a_gzipped_ntriples_file_loads(tmp_path):
    import gzip

    path = tmp_path / "data.nt.gz"
    with gzip.open(path, "wt") as f:
        f.write(f"<{EX}a> <{EX}p> <{EX}o> .\n<{EX}b> <{EX}p> <{EX}o> .\n")
    s = Store()
    assert s.load(str(path)) == 2
    assert len(s) == 2


def test_a_gzipped_nquads_file_keeps_its_graphs(tmp_path):
    import gzip

    path = tmp_path / "data.nq.gz"
    with gzip.open(path, "wt") as f:
        f.write(f"<{EX}a> <{EX}p> <{EX}o> <{EX}g1> .\n")
        f.write(f"<{EX}b> <{EX}p> <{EX}o> <{EX}g2> .\n")
    s = Store()
    s.load(str(path))
    # Inferring N-Triples from the `.gz` would have flattened both graphs into one.
    assert len(s.named_graphs()) == 2


def test_concatenated_gzip_members_all_load(tmp_path):
    # A single-member decoder reads the first chunk and reports success, which is how a
    # concatenated dump loses most of itself without anyone noticing.
    import gzip
    import io as _io

    path = tmp_path / "multi.nt.gz"
    with open(path, "wb") as out:
        for i in range(4):
            buf = _io.BytesIO()
            with gzip.GzipFile(fileobj=buf, mode="wb") as g:
                g.write(f"<{EX}s{i}> <{EX}p> <{EX}o> .\n".encode())
            out.write(buf.getvalue())
    s = Store()
    assert s.load(str(path)) == 4


def _three_graphs():
    s = Store()
    s.update(
        f"INSERT DATA {{ <{EX}a> <{EX}p> <{EX}o> . "
        f"GRAPH <{EX}g1> {{ <{EX}b> <{EX}p> 1 }} "
        f'GRAPH <{EX}g2> {{ <{EX}c> <{EX}secret> "x"@en }} }}'
    )
    return s


def test_a_dump_restores_into_an_empty_store_graphs_and_all(tmp_path):
    # Memory as the store, a file as the backup: what dump writes, load must read back
    # whole, with every quad in the graph it came from.
    s = _three_graphs()
    path = tmp_path / "backup.nq.gz"
    assert s.dump(str(path)) == 3
    restored = Store()
    assert restored.load(str(path)) == 3
    assert sorted(restored.named_graphs()) == [f"<{EX}g1>", f"<{EX}g2>"]
    rows = restored.query(f"SELECT ?o WHERE {{ GRAPH <{EX}g2> {{ ?s <{EX}secret> ?o }} }}")
    assert [r["o"] for r in rows] == ["x"]


def test_a_format_that_cannot_hold_a_graph_is_refused_and_the_old_file_kept(tmp_path):
    s = _three_graphs()
    path = tmp_path / "backup.ttl"
    path.write_text("# an earlier backup\n", encoding="utf-8")
    with pytest.raises(holosdb.HolosError, match="nquads or trig"):
        s.dump(str(path))
    # Written beside the target and renamed only when finished, so a failure part-way
    # leaves the earlier file as it was and nothing half-written next to it.
    assert path.read_text(encoding="utf-8") == "# an earlier backup\n"
    assert [p.name for p in tmp_path.iterdir()] == ["backup.ttl"]


def test_a_dump_under_a_policy_writes_what_the_principal_may_read(tmp_path):
    s = _three_graphs()
    path = tmp_path / "public.nq"
    assert s.dump(str(path), policy=Policy().deny_predicate(f"{EX}secret")) == 2
    assert f"{EX}secret" not in path.read_text(encoding="utf-8")


def test_dump_needs_a_format_it_can_name(tmp_path):
    with pytest.raises(ValueError, match="cannot infer an RDF format"):
        _three_graphs().dump(str(tmp_path / "backup.bin"))


# --------------------------------------------------------------------------- geospatial


def test_geosparql_functions_include_the_ones_this_project_adds():
    # Deliberately not a count. This asserted `len(fns) == 45`, which went stale the moment
    # the set operations were wrapped and again when geof:distance was replaced -- and it
    # went stale silently, because nothing runs the wheel tests until a release. A count is
    # a test of arithmetic; what matters is that the functions are actually there.
    fns = set(holosdb.geosparql_functions())
    geof = "http://www.opengis.net/def/function/geosparql/"

    # Added by this project because spargeo does not carry them.
    for name in ["buffer", "boundary"]:
        assert geof + name in fns, f"geof:{name} is missing"

    # Replaced by this project, so they must still be registered exactly once each.
    for name in ["union", "intersection", "difference", "symDifference", "distance"]:
        assert geof + name in fns, f"geof:{name} is missing"

    # And the ones that come from spargeo, so a wiring mistake that dropped the whole
    # upstream set would be caught rather than looking like a shorter list. Taken from the
    # registry rather than from memory: geo:asWKT is a *property*, not a function, and
    # asserting it here failed in CI for exactly that reason.
    for name in ["sfWithin", "sfIntersects", "envelope", "asGeoJSON", "relate"]:
        assert geof + name in fns, f"geof:{name} is missing"

    assert len(fns) == len(holosdb.geosparql_functions()), "the list contains duplicates"


def test_buffer_and_boundary_evaluate():
    s = Store()
    rows = s.query(
        """
        PREFIX geof: <http://www.opengis.net/def/function/geosparql/>
        PREFIX geo:  <http://www.opengis.net/ont/geosparql#>
        PREFIX uom:  <http://www.opengis.net/def/uom/OGC/1.0/>
        SELECT ?area ?boundary WHERE {
          BIND(geof:area(geof:buffer("POINT(0 51.5)"^^geo:wktLiteral, 1000, uom:metre),
                         uom:square_metre) AS ?area)
          BIND(geof:boundary("POLYGON((0 0,0 1,1 1,1 0,0 0))"^^geo:wktLiteral) AS ?boundary)
        }
        """
    )
    # pi * 1000^2 = 3_141_593; the polygon approximating the circle lands just above.
    assert 3_100_000 < rows[0]["area"] < 3_200_000
    assert "MULTILINESTRING" in rows[0]["boundary"]


# --------------------------------------------------------------------------- shacl


def test_validate_reports_conformance(tmp_path):
    data = tmp_path / "d.ttl"
    data.write_text(
        f"@prefix ex: <{EX}> .\nex:a a ex:Person ; ex:name 'A' .\nex:b a ex:Person .\n"
    )
    shapes = tmp_path / "s.ttl"
    shapes.write_text(
        f"""@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix ex: <{EX}> .
ex:PersonShape a sh:NodeShape ;
  sh:targetClass ex:Person ;
  sh:property [ sh:path ex:name ; sh:minCount 1 ] .
"""
    )
    s = Store()
    s.load(str(data))
    report = s.validate(str(shapes))
    assert report["conforms"] is False
    assert report["violations"] == 1  # ex:b has no name


def _person_files(tmp_path):
    data = tmp_path / "d.ttl"
    data.write_text(
        f"@prefix ex: <{EX}> .\nex:a a ex:Person ; ex:name 'A' .\nex:b a ex:Person .\n"
    )
    shapes = tmp_path / "s.ttl"
    shapes.write_text(
        f"""@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix ex: <{EX}> .
ex:PersonShape a sh:NodeShape ;
  sh:targetClass ex:Person ;
  sh:property [ sh:path ex:name ; sh:minCount 1 ] .
"""
    )
    return data, shapes


def test_validating_again_gives_the_same_count_and_leaves_nothing(tmp_path):
    # validate() loaded the shapes into a named graph of the store and kept them, and the
    # blank-node property shape was a new copy on every load: 1, 2, 3, ... with the data
    # unchanged, shared by both engines. A single validate() could not see it.
    data, shapes = _person_files(tmp_path)
    s = Store()
    s.load(str(data))
    counts = [s.validate(str(shapes), engine=e)["violations"] for e in ("native", "adapted") * 3]
    assert counts == [1] * 6
    assert s.named_graphs() == []


@pytest.mark.skipif(not holosdb.has_rocksdb(), reason="built without persistence")
def test_validating_a_persistent_store_leaves_nothing_on_disk(tmp_path):
    data, shapes = _person_files(tmp_path)
    path = str(tmp_path / "db")
    with Store(path) as s:
        s.load(str(data))
        size = s.dictionary_size
        assert [s.validate(str(shapes))["violations"] for _ in range(3)] == [1, 1, 1]
    with Store(path) as s:
        assert s.named_graphs() == []
        assert s.dictionary_size == size
        assert s.validate(str(shapes))["violations"] == 1


def test_the_default_engine_is_the_one_holos_validate_uses(tmp_path):
    # `holos validate` defaulted to the native validator and this to the adapted one, so the
    # same shapes were refused on the command line and validated here. Both are adapted now.
    data, shapes = _person_files(tmp_path)
    s = Store()
    s.load(str(data))
    assert s.validate(str(shapes))["engine"] == "adapted"


def test_shapes_an_earlier_version_left_are_reported_and_not_read(tmp_path):
    data, shapes = _person_files(tmp_path)
    s = Store()
    s.load(str(data))
    for _ in range(2):  # what two calls of the old validate() left behind
        s.load(str(shapes), graph="urn:holos:python:shapes")
    with pytest.warns(UserWarning, match="DROP GRAPH <urn:holos:python:shapes>"):
        assert s.validate(str(shapes))["violations"] == 1


# --------------------------------------------------------------------------- persistence


@pytest.mark.skipif(not holosdb.has_rocksdb(), reason="built without persistence")
def test_a_persistent_store_survives_reopening():
    with tempfile.TemporaryDirectory() as d:
        path = os.path.join(d, "db")
        with Store(path) as s:
            s.add(f"{EX}a", f"{EX}p", "kept")
            assert s.is_persistent
        with Store(path) as again:
            assert len(again) == 1
            assert again.query("SELECT ?o WHERE { ?s ?p ?o }")[0]["o"] == "kept"


@pytest.mark.skipif(not holosdb.has_rocksdb(), reason="built without persistence")
def test_one_process_at_a_time_holds_a_store():
    with tempfile.TemporaryDirectory() as d:
        path = os.path.join(d, "db")
        with Store(path):
            # The exclusive RocksDB lock is what stops a second reader corrupting things.
            with pytest.raises(OSError):
                Store(path)
        # ...and releasing it is what makes the directory usable again.
        Store(path).close()


def test_close_is_idempotent_and_the_store_then_refuses_work():
    s = Store()
    s.add(f"{EX}a", f"{EX}p", "x")
    assert not s.is_closed
    s.close()
    s.close()  # closing twice is fine
    assert s.is_closed
    assert repr(s) == "Store(closed)"
    with pytest.raises(holosdb.HolosError):
        len(s)
    with pytest.raises(holosdb.HolosError):
        s.query("SELECT * WHERE { ?s ?p ?o }")


def test_the_context_manager_does_not_swallow_exceptions():
    with pytest.raises(ValueError):
        with Store() as s:
            s.add(f"{EX}a", f"{EX}p", "x")
            raise ValueError("boom")


# --------------------------------------------------------------------------- bounded queries
#
# What a program writing its own queries -- an agent, a notebook, a service -- needs from the
# store: a time limit, a row cap, the planner's statistics, the plan, and failures it can tell
# apart without reading the message.


def _many(tmp_path, n=3000):
    path = tmp_path / "many.nt"
    path.write_text(
        "".join(f"<{EX}s{i}> <{EX}p{i % 7}> <{EX}o{i % 11}> .\n" for i in range(n))
    )
    s = Store()
    s.load(str(path))
    return s


def test_a_query_past_its_timeout_raises_and_is_still_a_holos_error(tmp_path):
    s = _many(tmp_path)
    # A three-way cross product of 3000 triples: 2.7e10 combinations, never finished.
    q = "SELECT (COUNT(*) AS ?n) WHERE { ?a ?b ?c . ?d ?e ?f . ?g ?h ?i }"
    with pytest.raises(holosdb.QueryTimeoutError):
        s.query(q, timeout=0.2)
    assert issubclass(holosdb.QueryTimeoutError, holosdb.HolosError)


def test_drop_graph_removes_a_graph_in_batches(tmp_path):
    # #164: a graph removed batch by batch, each its own commit, then the graph itself.
    s = Store(str(tmp_path / "store")) if holosdb.has_rocksdb() else Store()
    triples = " ".join(f"<{EX}s{i}> <{EX}p> <{EX}o{i}> ." for i in range(25))
    s.update(f"INSERT DATA {{ GRAPH <{EX}g> {{ {triples} }} <{EX}a> <{EX}p> <{EX}b> }}")
    assert s.drop_graph(f"{EX}g", batch=10) == 25
    assert len(s) == 1 and s.named_graphs() == []
    with pytest.raises(holosdb.HolosError, match="no such graph"):
        s.drop_graph(IRI(f"{EX}g"))


def test_the_commit_limit_is_its_own_holos_error():
    # A persistent store's limit on one commit (#155) is caught on its own, so a program can
    # take the bulk path rather than read "corrupt store" in a message. The Rust tests reach
    # the limit itself; four million buffered rows is too many for a unit test here.
    assert issubclass(holosdb.CommitLimitError, holosdb.HolosError)
    assert holosdb.CommitLimitError.__module__ == "holosdb"
    assert "CommitLimitError" in holosdb.__all__


@pytest.mark.parametrize("bad", [0, -1, float("nan"), float("inf")])
def test_a_timeout_must_be_a_positive_number_of_seconds(bad):
    with pytest.raises(ValueError):
        Store().query("ASK {}", timeout=bad)


def test_limit_caps_rows_and_triples(tmp_path):
    s = _many(tmp_path, 50)
    assert len(s.query("SELECT ?s WHERE { ?s ?p ?o }", limit=5)) == 5
    assert len(s.query("SELECT ?s WHERE { ?s ?p ?o }", limit=500)) == 50
    assert len(s.query("CONSTRUCT { ?s ?p ?o } WHERE { ?s ?p ?o }", limit=3)) == 3
    assert s.query("SELECT ?s WHERE { ?s ?p ?o }", limit=0) == []


def test_reorder_changes_the_plan_not_the_answer(tmp_path):
    s = _many(tmp_path, 400)
    q = f"SELECT ?s ?o WHERE {{ ?s <{EX}p3> ?o . ?s <{EX}p3> <{EX}o5> }}"
    plain = sorted(r.to_dict()["s"] for r in s.query(q))
    assert plain and plain == sorted(r.to_dict()["s"] for r in s.query(q, reorder=True))


def test_reorder_refuses_a_group_by_estimated_over_budget_before_running_it(tmp_path):
    # Two unconnected patterns: 25 million estimated input rows, over the ten-million budget.
    # Without statistics nothing can be estimated, so only reorder=True refuses it.
    s = _many(tmp_path, 5000)
    q = "SELECT ?a (COUNT(*) AS ?n) WHERE { ?a ?b ?c . ?d ?e ?f } GROUP BY ?a"
    with pytest.raises(holosdb.QueryRefusedError) as refused:
        s.query(q, reorder=True)
    assert "GROUP BY" in str(refused.value)


def test_explain_returns_the_plan_with_its_row_counts(tmp_path):
    s = _many(tmp_path, 100)
    plan = s.explain(f"SELECT ?s WHERE {{ ?s <{EX}p1> ?o }}")
    assert isinstance(plan, dict) and "plan" in plan
    text = str(plan)
    assert "number of results" in text, "measured, not just named"


def test_predicate_counts_cover_every_graph(tmp_path):
    s = Store()
    s.add(f"{EX}a", f"{EX}p", f"<{EX}b>")
    s.add(f"{EX}a", f"{EX}p", f"<{EX}c>")
    s.add(f"{EX}a", f"{EX}q", f"<{EX}b>", graph=f"{EX}g")
    assert s.predicate_counts() == [(f"{EX}p", 2), (f"{EX}q", 1)]


def test_validate_returns_each_result_and_both_engines_agree(tmp_path):
    data, shapes = _person_files(tmp_path)
    s = Store()
    s.load(str(data))
    by_engine = {}
    for engine in ("adapted", "native"):
        report = s.validate(str(shapes), engine=engine)
        assert len(report["results"]) == report["violations"] == 1
        (result,) = report["results"]
        assert result["focus"] == f"{EX}b"
        assert result["path"] == f"{EX}name"
        assert result["severity"] == "Violation"
        assert result["component"].endswith("MinCountConstraintComponent")
        by_engine[engine] = (result["focus"], result["path"], result["severity"], result["component"])
    assert by_engine["adapted"] == by_engine["native"]


def test_a_syntax_error_is_still_a_syntax_error():
    with pytest.raises(holosdb.SyntaxError):
        Store().query("SELECT WHERE")


def test_a_duration_adds_to_a_date_time_in_either_order():
    # The optimizer orders the operands of `+` by hash, and before 0.26.4 the evaluator took a
    # duration only after the dateTime, so a sum was unbound whenever the duration hashed
    # lower. On the native build that was 23 of these 30 pairs.
    s = Store()
    prefixes = "PREFIX xsd: <http://www.w3.org/2001/XMLSchema#> "
    date_times = ["2025-03-08T00:00:00Z", "2024-01-01T12:00:00Z", "2026-11-18T09:30:00",
                  "1999-12-31T23:59:59Z", "2025-07-15T00:00:00", "2030-02-28T10:00:00Z"]
    durations = ['"P1D"^^xsd:dayTimeDuration', '"PT1H"^^xsd:dayTimeDuration',
                 '"P1M"^^xsd:yearMonthDuration', '"P2Y"^^xsd:yearMonthDuration',
                 '"P1DT2H"^^xsd:duration']
    unbound = []
    for dt in date_times:
        for dur in durations:
            lit = f'"{dt}"^^xsd:dateTime'
            sums = []
            for expr in (f"{lit} + {dur}", f"{dur} + {lit}"):
                v = s.query(prefixes + f"SELECT ?v WHERE {{ BIND({expr} AS ?v) }}")[0]["v"]
                if v is None:
                    unbound.append(expr)
                sums.append(v)
            assert sums[0] == sums[1], (dt, dur, sums)
    assert unbound == []
    row = s.query(prefixes + 'SELECT ?v WHERE { BIND("2025-03-08T00:00:00Z"^^xsd:dateTime'
                  ' + "P2Y"^^xsd:yearMonthDuration AS ?v) }')[0]
    assert row.term("v") == '"2027-03-08T00:00:00Z"^^<http://www.w3.org/2001/XMLSchema#dateTime>'


ENTAILED = "https://holos.dev/ns#entailed"


def _family(tmp_path):
    path = tmp_path / "family.ttl"
    path.write_text(
        f"""@prefix ex: <{EX}> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
ex:ancestor a owl:TransitiveProperty .
ex:parentOf rdfs:subPropertyOf ex:ancestor .
ex:Human owl:equivalentClass ex:Person .
ex:Cat owl:disjointWith ex:Dog .
ex:ann a ex:Human ; ex:parentOf ex:bea . ex:bea ex:parentOf ex:cat .
ex:felix a ex:Cat , ex:Dog .
""",
        encoding="utf-8",
    )
    return path


def _ancestors(s):
    rows = s.query(f"SELECT ?x WHERE {{ GRAPH <{ENTAILED}> {{ <{EX}ann> <{EX}ancestor> ?x }} }}")
    return {r["x"] for r in rows}


def test_entail_owl_rl_writes_its_own_graph_and_reports_inconsistencies(tmp_path):
    s = Store()
    s.load(str(_family(tmp_path)))
    before = len(s)
    report = s.entail(profile="owl-rl")
    assert report["profile"] == "owl-rl" and report["graph"] == ENTAILED
    assert report["added"] > 0 and len(s) == before + report["added"]
    # Through the sub-property, then transitivity.
    assert _ancestors(s) == {f"{EX}bea", f"{EX}cat"}
    assert s.query(f"ASK {{ GRAPH <{ENTAILED}> {{ <{EX}ann> a <{EX}Person> }} }}")
    assert report["inconsistencyCount"] == 1
    (clash,) = report["inconsistencies"]
    assert clash["rule"] == "cax-dw" and f"{EX}felix" in clash["message"]
    # The terms the rule matched: the individual, then the two disjoint classes.
    assert len(clash["terms"]) == 3 and clash["terms"][0] == f"{EX}felix"
    # And the triples it rests on, each asserted (in its graphs), entailed or implied.
    assert str(clash["premises"][-1]["predicate"]).endswith("#disjointWith")
    assert all(p["subject"] for p in clash["premises"])
    assert {p["status"] for p in clash["premises"]} <= {"asserted", "entailed", "implied"}
    assert all(p["graphs"] == ["default"] for p in clash["premises"] if p["status"] == "asserted")
    # Idempotent, and the entailment can be dropped again exactly.
    assert s.entail(profile="owl-rl")["added"] == 0
    s.update(f"DROP GRAPH <{ENTAILED}>")
    assert len(s) == before


def test_entail_rdfs_is_the_default_and_knows_no_owl(tmp_path):
    s = Store()
    s.load(str(_family(tmp_path)))
    report = s.entail()
    assert report["profile"] == "rdfs" and report["inconsistencies"] == []
    # The sub-property, but not transitivity or equivalence: those are OWL.
    assert _ancestors(s) == {f"{EX}bea"}
    assert not s.query(f"ASK {{ GRAPH <{ENTAILED}> {{ <{EX}ann> a <{EX}Person> }} }}")


def test_entail_into_a_named_graph_with_a_budget(tmp_path):
    s = Store()
    s.load(str(_family(tmp_path)))
    before = len(s)
    with pytest.raises(holosdb.HolosError, match="exceeded 1"):
        s.entail(profile="owl-rl", budget=1)
    assert len(s) == before, "a closure over budget writes nothing"
    report = s.entail(profile="owl-rl", graph=f"{EX}inferred")
    assert report["graph"] == f"{EX}inferred" and f"<{EX}inferred>" in s.named_graphs()
    with pytest.raises(ValueError, match="owl-rl"):
        s.entail(profile="owl")


# The graph API: terms as objects, the store read triple by triple.

from holosdb import DEFAULT_GRAPH, Literal, TripleTerm  # noqa: E402

RDF_NS = "http://www.w3.org/1999/02/22-rdf-syntax-ns#"
XSD_NS = "http://www.w3.org/2001/XMLSchema#"


def _graph_file(tmp_path):
    path = tmp_path / "people.ttl"
    path.write_text(
        f"""@prefix ex: <{EX}> .
@prefix rdf: <{RDF_NS}> .
@prefix xsd: <{XSD_NS}> .
ex:alice a ex:Person ; ex:name "Alice" , "Alicia"@es ; ex:age 30 ; ex:knows ex:bob ;
    ex:tags ( ex:a ex:b ex:c ) .
ex:bob a ex:Person ; ex:name "Bob" ; ex:homepage "http://bob.example" .
[] ex:note "anonymous" .
ex:source rdf:reifies <<( ex:alice ex:knows ex:bob )>> .
""",
        encoding="utf-8",
    )
    return path


def _graph_store(tmp_path):
    s = Store()
    s.load(str(_graph_file(tmp_path)))
    s.add(IRI(f"{EX}carol"), IRI(f"{EX}name"), Literal("Carol"), graph=f"{EX}hr")
    return s


def test_triples_returns_terms_that_keep_their_kind(tmp_path):
    s = _graph_store(tmp_path)
    found = s.triples(IRI(f"{EX}alice"), IRI(f"{EX}age"))
    assert found == [(IRI(f"{EX}alice"), IRI(f"{EX}age"), Literal(30))]
    (_, _, age) = found[0]
    assert age.datatype == f"{XSD_NS}integer" and age.to_python() == 30 and age.value == "30"
    # A literal that looks like an IRI stays a literal.
    (homepage,) = s.objects(f"{EX}bob", f"{EX}homepage")
    assert isinstance(homepage, Literal) and homepage != IRI("http://bob.example")


@pytest.mark.parametrize(
    "datatype, lexical",
    [
        ("integer", str(10**50 + 1)),
        ("long", "-9223372036854775808"),
        ("int", "42"),
        ("short", "+003"),
        ("byte", "-128"),
        ("nonNegativeInteger", "3"),
        ("positiveInteger", "1"),
        ("nonPositiveInteger", "0"),
        ("negativeInteger", "-1"),
        ("unsignedLong", "18446744073709551615"),
        ("unsignedInt", "4294967295"),
        ("unsignedShort", "65535"),
        ("unsignedByte", "255"),
    ],
)
def test_integer_datatypes_give_python_ints(datatype, lexical):
    literal = Literal(lexical, datatype=f"{XSD_NS}{datatype}")
    s = Store()
    s.load_text(f"<{EX}s> <{EX}n> {literal.n3()} .", format="nquads")
    row = s.query("SELECT ?n WHERE { ?s ?p ?n }")[0]
    for value in (row["n"], row[0], row.to_dict()["n"], literal.to_python()):
        assert type(value) is int and value == int(lexical)
    assert row.term("n") == literal.n3()


@pytest.mark.parametrize(
    "datatype, lexical",
    [
        ("short", "1_2"),
        ("byte", "128"),
        ("positiveInteger", "0"),
        ("nonNegativeInteger", str(-(10**50))),
        ("unsignedInt", "-1"),
        ("unsignedLong", str(2**64)),
    ],
)
def test_invalid_integer_literals_keep_their_lexical_form(datatype, lexical):
    assert Literal(lexical, datatype=f"{XSD_NS}{datatype}").to_python() == lexical


def test_an_iri_stands_in_for_its_string_and_a_literal_does_not():
    assert IRI(f"{EX}a") == f"{EX}a" and f"{EX}a" == IRI(f"{EX}a")
    assert f"{EX}a" in {IRI(f"{EX}a")} and IRI(f"{EX}a") in {f"{EX}a"}
    assert {IRI(f"{EX}a"): 1}[f"{EX}a"] == 1
    assert Literal("x") != "x" and Literal("x") == Literal("x")
    assert Literal("x") != Literal("x", language="en")
    assert Literal("x", language="en").datatype == f"{RDF_NS}langString"
    assert IRI(f"{EX}a").n3() == f"<{EX}a>" and Literal("a", language="en").n3() == '"a"@en'
    with pytest.raises(ValueError):
        IRI("not an iri")


def test_subjects_predicates_objects_and_value(tmp_path):
    s = _graph_store(tmp_path)
    people = s.subjects(f"{RDF_NS}type", IRI(f"{EX}Person"))
    assert sorted(map(str, people)) == [f"{EX}alice", f"{EX}bob"]
    names = s.objects(f"{EX}alice", f"{EX}name")
    assert set(names) == {Literal("Alice"), Literal("Alicia", language="es")}
    assert IRI(f"{EX}knows") in s.predicates(f"{EX}alice", IRI(f"{EX}bob"))
    assert s.value(f"{EX}alice", f"{EX}age") == Literal(30)
    assert s.value(f"{EX}nobody", f"{EX}age") is None
    assert s.value(f"{EX}nobody", f"{EX}age", default=0) == 0
    with pytest.raises(ValueError, match="exactly two"):
        s.value(f"{EX}alice")


def test_items_reads_an_rdf_list(tmp_path):
    s = _graph_store(tmp_path)
    head = s.value(f"{EX}alice", f"{EX}tags")
    assert isinstance(head, BlankNode)
    assert s.items(head) == [IRI(f"{EX}a"), IRI(f"{EX}b"), IRI(f"{EX}c")]


def test_graph_selects_every_graph_the_default_or_one(tmp_path):
    s = _graph_store(tmp_path)
    name = IRI(f"{EX}name")
    every = {o for (_, _, o) in s.triples(predicate=name)}
    assert Literal("Carol") in every and Literal("Bob") in every
    default = {o for (_, _, o) in s.triples(predicate=name, graph=DEFAULT_GRAPH)}
    assert Literal("Carol") not in default and Literal("Bob") in default
    assert s.triples(predicate=name, graph=f"{EX}hr") == [
        (IRI(f"{EX}carol"), name, Literal("Carol"))
    ]
    # A term the store has never seen matches nothing.
    assert s.triples(predicate=f"{EX}never") == []
    assert s.triples(predicate=name, graph=f"{EX}nograph") == []


def test_blank_nodes_and_triple_terms_round_trip(tmp_path):
    s = _graph_store(tmp_path)
    (anon,) = s.subjects(f"{EX}note")
    assert isinstance(anon, BlankNode)
    assert s.objects(anon, f"{EX}note") == [Literal("anonymous")]
    (statement,) = s.objects(f"{EX}source", f"{RDF_NS}reifies")
    assert isinstance(statement, TripleTerm)
    assert (statement.subject, statement.predicate, statement.object) == (
        IRI(f"{EX}alice"),
        IRI(f"{EX}knows"),
        IRI(f"{EX}bob"),
    )
    assert s.subjects(f"{RDF_NS}reifies", statement) == [IRI(f"{EX}source")]
    assert s.add(BlankNode("fresh"), IRI(f"{EX}note"), Literal("new", language="en"))
    assert s.value(BlankNode("fresh"), f"{EX}note") == Literal("new", language="en")


def test_graph_reads_follow_the_policy(tmp_path):
    s = _graph_store(tmp_path)
    policy = Policy().deny_predicate(f"{EX}age")
    assert s.triples(f"{EX}alice", f"{EX}age") != []
    assert s.triples(f"{EX}alice", f"{EX}age", policy=policy) == []
    assert s.value(f"{EX}alice", f"{EX}age", policy=policy) is None


def test_prefixes_are_read_from_the_document_and_written_back(tmp_path):
    path = _graph_file(tmp_path)
    assert holosdb.prefixes(str(path)) == {"ex": EX, "rdf": RDF_NS, "xsd": XSD_NS}
    s = Store()
    s.load(str(path))
    text = s.serialize(prefixes={"ex": EX})
    assert f"@prefix ex: <{EX}> ." in text and "ex:alice" in text
    out = tmp_path / "out.ttl"
    s.dump(str(out), prefixes={"ex": EX})
    assert holosdb.prefixes(str(out)) == {"ex": EX}
    back = Store()
    back.load(str(out))
    assert len(back) == len(s), "the dump reads back whole"


def test_pretty_turtle_nests_blank_nodes_and_lists(tmp_path):
    # #165: a blank node used once is written in place, and a list as a list; the graph read
    # back is the same.
    s = Store()
    s.load_text(
        f"@prefix ex: <{EX}> . ex:shape ex:property [ ex:path ex:name ; ex:in ( 1 2 ) ] .",
        format="turtle",
    )
    text = s.serialize(prefixes={"ex": EX}, pretty=True)
    assert "ex:shape ex:property [" in text and "ex:in ( 1 2 )" in text, text
    assert "_:" not in text, text
    assert "_:" in s.serialize(prefixes={"ex": EX}), "the default is unchanged"
    back = Store()
    back.load_text(text, format="turtle")
    assert back.canonical_hash() == s.canonical_hash()
    out = tmp_path / "shape.ttl"
    s.dump(str(out), prefixes={"ex": EX}, pretty=True)
    assert out.read_text(encoding="utf-8") == text


def test_load_text_reads_rdf_from_memory():
    s = Store()
    turtle = f'@prefix ex: <{EX}> . ex:a ex:p "x" ; ex:q <rel> .'
    assert s.load_text(turtle, base=f"{EX}base/") == 2
    assert s.value(f"{EX}a", f"{EX}q") == IRI(f"{EX}base/rel")
    # Bytes, into a named graph. A relative IRI with no base is a parse error, as in a file.
    assert s.load_text(turtle.encode("utf-8"), base=f"{EX}base/", graph=f"{EX}g") == 2
    assert s.triples(predicate=f"{EX}p", graph=f"{EX}g") == [(IRI(f"{EX}a"), IRI(f"{EX}p"), Literal("x"))]
    nt = f'<{EX}b> <{EX}p> "y" .\n'
    assert s.load_text(nt, format="ntriples") == 1
    assert holosdb.prefixes_text(turtle, base=f"{EX}base/") == {"ex": EX}
    with pytest.raises(holosdb.HolosError):
        s.load_text(turtle)
    with pytest.raises(holosdb.HolosError):
        s.load_text("this is not turtle")


# --- #60: prefixes in document order, the entailment graph in a query, the str-object trap

# Decoys first, in a comment and in strings: a scanner that read them would put `mid` and
# `alpha` ahead of `zeta`.
ORDERED = """# @prefix mid: <http://not.example/> .
<http://x.example/s> <http://x.example/p> "@prefix alpha: <http://not.example/> ." .
<http://x.example/s> <http://x.example/q> \"\"\"
@prefix mid: <http://not.example/> .
\"\"\" .
@prefix zeta: <http://z.example/> .
PREFIX alpha: <http://a.example/>
@prefix mid: <http://m.example/> .
@prefix : <http://e.example/> .
:y zeta:p mid:z ; alpha:q "" .
"""


def test_prefixes_come_in_the_order_the_document_declares_them(tmp_path):
    expected = ["zeta", "alpha", "mid", ""]
    # The parser keeps them in a hash map, whose order changed from run to run.
    for _ in range(5):
        assert list(holosdb.prefixes_text(ORDERED)) == expected
    path = tmp_path / "module.ttl"
    path.write_text(ORDERED, encoding="utf-8")
    assert list(holosdb.prefixes(str(path))) == expected
    assert holosdb.prefixes(str(path))["zeta"] == "http://z.example/"


def test_rdf_xml_prefixes_are_its_xmlns_declarations():
    """The RDF/XML parser reports no prefixes, so they are read from the declarations."""
    xml = (
        '<?xml version="1.0"?>\n'
        '<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="urn:ex:">\n'
        '  <rdf:Description rdf:about="urn:ex:a"><ex:p rdf:resource="urn:ex:b"/></rdf:Description>\n'
        "</rdf:RDF>\n"
    )
    assert holosdb.prefixes_text(xml, format="rdfxml") == {
        "rdf": "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
        "ex": "urn:ex:",
    }


def test_query_sees_the_entailment_graph_through_default_graph():
    s = Store()
    s.load_text(
        f"@prefix ex: <{EX}> . @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .\n"
        "ex:Dog rdfs:subClassOf ex:Animal . ex:rex a ex:Dog .\n"
    )
    s.entail()
    q = f"SELECT ?c WHERE {{ <{EX}rex> a ?c }}"
    assert {r["c"] for r in s.query(q)} == {f"{EX}Dog"}, "the default graph alone, as before"
    both = [holosdb.DEFAULT_GRAPH, holosdb.IRI(ENTAILED)]
    assert {r["c"] for r in s.query(q, default_graph=both)} == {f"{EX}Dog", f"{EX}Animal"}
    assert {r["c"] for r in s.query(q, default_graph=[ENTAILED])} == {f"{EX}Animal"}
    assert s.explain(q, default_graph=both) is not None
    with pytest.raises(ValueError):
        s.query(q, default_graph=[holosdb.BlankNode("g")])


def test_the_reads_take_a_list_of_graphs():
    s = Store()
    s.load_text(
        f"@prefix ex: <{EX}> . @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .\n"
        "ex:Dog rdfs:subClassOf ex:Animal . ex:rex a ex:Dog .\n"
    )
    s.load_text(f"<{EX}rex> a <{EX}Cat> .", graph=f"{EX}other")
    s.entail()
    rex, rdf_type = holosdb.IRI(f"{EX}rex"), f"{RDF_NS}type"
    both = [holosdb.DEFAULT_GRAPH, holosdb.IRI(ENTAILED)]
    assert set(s.objects(rex, rdf_type, graph=both)) == {f"{EX}Dog", f"{EX}Animal"}
    # A tuple works as a list does; other graphs stay out; every graph is still None.
    assert set(s.objects(rex, rdf_type, graph=tuple(both))) == {f"{EX}Dog", f"{EX}Animal"}
    assert f"{EX}Cat" in set(s.objects(rex, rdf_type))
    # A triple in two of the graphs is one triple; a graph the store has never seen adds none.
    s.add(rex, rdf_type, holosdb.IRI(f"{EX}Animal"))
    found = s.triples(rex, rdf_type, None, graph=both + [f"{EX}nowhere"])
    assert len(found) == 2
    assert s.subjects(rdf_type, holosdb.IRI(f"{EX}Animal"), graph=both) == [f"{EX}rex"]
    # A str is one graph's IRI, not a sequence of one-letter graphs.
    assert s.objects(rex, rdf_type, graph=f"{EX}other") == [f"{EX}Cat"]


def test_a_str_object_that_reads_as_an_iri_warns_and_stays_a_literal():
    s = Store()
    s.add(f"{EX}rex", f"{RDF_NS}type", f"<{EX}Dog>")
    with pytest.warns(UserWarning, match=r"IRI\("):
        found = s.subjects(f"{RDF_NS}type", f"{EX}Dog")
    assert found == [], "a literal, so nothing matches"
    assert s.subjects(f"{RDF_NS}type", holosdb.IRI(f"{EX}Dog")) == [f"{EX}rex"]
    import warnings

    with warnings.catch_warnings():
        warnings.simplefilter("error")
        s.add(f"{EX}rex", f"{EX}name", "Rex")  # ordinary text: no warning
        s.add(f"{EX}rex", f"{EX}note", holosdb.Literal(f"{EX}Dog"))  # a literal, said so


# --- parse_results: another engine's SPARQL results, as Store.query() returns its own

SRJ = """{ "head": { "vars": ["s", "n", "label"] },
  "results": { "bindings": [
    { "s": { "type": "uri", "value": "http://example.com/a" },
      "n": { "type": "literal", "value": "42",
             "datatype": "http://www.w3.org/2001/XMLSchema#integer" },
      "label": { "type": "literal", "value": "A", "xml:lang": "en" } },
    { "s": { "type": "uri", "value": "http://example.com/b" } } ] } }"""


def test_parse_results_gives_what_query_gives():
    rows = holosdb.parse_results(SRJ)
    assert [r.variables for r in rows][0] == ["s", "n", "label"]
    assert rows[0]["s"] == "http://example.com/a"
    assert rows[0]["n"] == 42, "a typed literal comes back as its value"
    assert "@en" in rows[0].term("label")
    assert rows[1]["n"] is None, "unbound"
    # The same answer the store gives to the same query over the same data.
    s = Store()
    s.load_text(
        '@prefix ex: <http://example.com/> . ex:a ex:n 42 ; ex:label "A"@en . ex:b ex:x 1 .'
    )
    own = s.query(
        "SELECT ?s ?n ?label WHERE { ?s ?p ?o OPTIONAL { ?s <http://example.com/n> ?n ;"
        " <http://example.com/label> ?label } } ORDER BY ?s LIMIT 2"
    )
    assert [(r["s"], r["n"]) for r in own][:1] == [(r["s"], r["n"]) for r in rows][:1]


def test_parse_results_reads_every_format_and_ask():
    assert holosdb.parse_results('{ "head": {}, "boolean": true }') is True
    xml = (
        '<?xml version="1.0"?><sparql xmlns="http://www.w3.org/2005/sparql-results#">'
        '<head><variable name="s"/></head><results><result><binding name="s">'
        "<uri>http://example.com/a</uri></binding></result></results></sparql>"
    )
    assert holosdb.parse_results(xml, format="xml")[0]["s"] == "http://example.com/a"
    assert holosdb.parse_results(xml.encode(), format="application/sparql-results+xml")[0]["s"] == "http://example.com/a"
    tsv = "?s\t?n\n<http://example.com/a>\t42\n"
    (row,) = holosdb.parse_results(tsv, format="tsv")
    assert row["s"] == "http://example.com/a" and row["n"] == 42
    # CSV drops the term kinds, so it is refused rather than guessed at.
    with pytest.raises(ValueError, match="ask for json, xml or tsv"):
        holosdb.parse_results("s,n\r\nhttp://example.com/a,42\r\n", format="csv")


def test_parse_results_refuses_what_it_cannot_read():
    with pytest.raises(ValueError):
        holosdb.parse_results("{ not json")
    with pytest.raises(ValueError, match="unknown results format"):
        holosdb.parse_results("", format="yaml")
    with pytest.raises(ValueError, match="str or bytes"):
        holosdb.parse_results(42)


# --------------------------------------------------------------------------- OWL 2 profiles

OWL_PREFIXES = """@prefix : <http://example.com/> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
"""


def test_owl_profile_text_reports_each_profile():
    report = holosdb.owl_profile_text(
        OWL_PREFIXES
        + """
        :p a owl:ObjectProperty . :A a owl:Class . :B a owl:Class .
        :p rdfs:domain [ a owl:Class ; owl:unionOf ( :A :B ) ] .
        """
    )
    profiles = report["profiles"]
    assert profiles["DL"]["inProfile"] is True
    for name in ("EL", "QL", "RL"):
        assert profiles[name]["inProfile"] is False
        [violation] = profiles[name]["violations"]
        assert "ObjectUnionOf" in violation["message"]
        assert violation["axiom"].startswith("ObjectPropertyDomain(")
    assert report["unparsed"] == 0
    assert report["expressivity"] == "ALU"


def test_owl_profile_reads_files_and_names_undeclared_terms(tmp_path):
    path = tmp_path / "o.ttl"
    path.write_text(OWL_PREFIXES + ":A a owl:Class . :A rdfs:subClassOf :B .\n")
    report = holosdb.owl_profile(path)
    dl = report["profiles"]["DL"]
    assert dl["inProfile"] is False
    assert [v["rule"] for v in dl["violations"]] == ["undeclared"]
    assert report["profiles"]["EL"]["inProfile"] is False


def test_owl_profile_text_notes_what_the_owl_api_also_accepts():
    report = holosdb.owl_profile_text(
        OWL_PREFIXES
        + ":p a owl:ObjectProperty . :A a owl:Class . :B a owl:Class . "
        + ":A rdfs:subClassOf [ owl:onProperty :p ; owl:someValuesFrom :B ] ."
    )
    assert report["profiles"]["DL"]["inProfile"] is True
    assert any("owl:Restriction" in n["message"] for n in report["notes"])


def test_owl_profile_text_refuses_bad_rdf():
    with pytest.raises(holosdb.SyntaxError):
        holosdb.owl_profile_text(":a :b")


def test_owl_classify_text_gives_the_el_hierarchy():
    c = holosdb.owl_classify_text(
        OWL_PREFIXES
        + """
        :hasChild a owl:ObjectProperty . :Person a owl:Class .
        :Woman a owl:Class ; rdfs:subClassOf :Person .
        :Parent a owl:Class ; owl:equivalentClass [ a owl:Class ; owl:intersectionOf ( :Person
            [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] ) ] .
        :Mother a owl:Class ; rdfs:subClassOf :Woman ,
            [ a owl:Restriction ; owl:onProperty :hasChild ; owl:someValuesFrom :Person ] .
        :ann a owl:NamedIndividual , :Mother .
        """
    )
    assert c["consistent"] and c["complete"]
    assert c["superclasses"][EX + "Mother"] == [EX + "Parent", EX + "Woman"]
    assert c["types"][EX + "ann"] == [EX + "Mother"]
    assert c["unsatisfiable"] == []


def test_owl_classify_reports_unsatisfiable_classes_and_inconsistency(tmp_path):
    path = tmp_path / "o.ttl"
    path.write_text(
        OWL_PREFIXES
        + ":B a owl:Class . :C a owl:Class . :B owl:disjointWith :C . "
        + ":A a owl:Class ; rdfs:subClassOf :B , :C .\n"
    )
    c = holosdb.owl_classify(path)
    assert c["unsatisfiable"] == [EX + "A"]
    inconsistent = holosdb.owl_classify_text(
        OWL_PREFIXES + ":B a owl:Class . :C a owl:Class . :B owl:disjointWith :C . :x a :B , :C ."
    )
    assert inconsistent["consistent"] is False


def test_owl_classify_says_when_it_may_be_incomplete():
    c = holosdb.owl_classify_text(
        OWL_PREFIXES
        + ":r a owl:ObjectProperty . :A a owl:Class . :B a owl:Class . "
        + ":A rdfs:subClassOf [ a owl:Restriction ; owl:onProperty :r ; owl:allValuesFrom :B ] ."
    )
    assert c["complete"] is False
    assert c["classesComplete"] is False
    assert any("outside OWL 2 EL" in reason for reason in c["incomplete"])
    assert len(c["ignoredAxioms"]) == 1


def test_owl_classify_tells_the_classes_apart_from_the_individuals():
    # A data range nothing restricts, and a person's name: only the individuals' values are
    # left unchecked, so the classes' answers are complete (#159).
    ranged = ":name a owl:DatatypeProperty ; rdfs:range <http://www.w3.org/2001/XMLSchema#string> . "
    c = holosdb.owl_classify_text(
        OWL_PREFIXES + ranged + ":Person a owl:Class . :alice a :Person ; :name \"Alice\" ."
    )
    assert c["complete"] is False
    assert c["classesComplete"] is True
    assert c["incomplete"] == [
        "individuals' data values are not checked against data ranges, functional data "
        "properties or datatype definitions"
    ]
    assert holosdb.owl_classify_text(OWL_PREFIXES + ranged)["complete"] is True


BOUNDS_UNION = (
    OWL_PREFIXES
    + """
    :locatedIn a owl:ObjectProperty ;
        rdfs:domain [ a owl:Class ; owl:unionOf ( :Bookshop :Publisher ) ] .
    :Bookshop a owl:Class . :Publisher a owl:Class . :Bookshop owl:disjointWith :Publisher .
    :x :locatedIn :town ; rdfs:label "Inkwell" . :y a :Bookshop ; :locatedIn :town .
    """
)


def test_owl_bounds_text_gives_both_bounds_and_what_is_undecided():
    b = holosdb.owl_bounds_text(BOUNDS_UNION)
    assert b["consistency"] == "consistent"
    assert b["exact"] is False and b["upperComplete"] is True
    assert b["lower"]["classes"] == [(EX + "y", EX + "Bookshop")]
    assert b["undecided"]["classes"] == [(EX + "x", EX + "Bookshop"), (EX + "x", EX + "Publisher")]
    assert b["lower"]["contradiction"] is None


def test_owl_bounds_answers_a_query_over_both_bounds(tmp_path):
    path = tmp_path / "o.ttl"
    path.write_text(BOUNDS_UNION)
    b = holosdb.owl_bounds(
        path,
        query="PREFIX : <http://example.com/> SELECT ?x ?c WHERE { ?x a ?c ; :locatedIn :town }",
    )
    certain = [(r["x"], r["c"]) for r in b["query"]["certain"]]
    undecided = [(r["x"], r["c"]) for r in b["query"]["undecided"]]
    assert certain == [(EX + "y", EX + "Bookshop")]
    assert undecided == [(EX + "x", EX + "Bookshop"), (EX + "x", EX + "Publisher")]
    ask = holosdb.owl_bounds_text(
        BOUNDS_UNION,
        query='PREFIX : <http://example.com/> '
        'PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#> '
        'ASK { ?s a :Publisher ; rdfs:label "Inkwell" }',
    )
    assert ask["query"] == {"certain": False, "possible": True}


def test_owl_bounds_refuses_a_query_that_is_not_monotone():
    with pytest.raises(holosdb.QueryRefusedError, match="OPTIONAL"):
        holosdb.owl_bounds_text(
            BOUNDS_UNION, query="SELECT ?x WHERE { ?x a ?c OPTIONAL { ?x ?p ?o } }"
        )
    with pytest.raises(holosdb.SyntaxError):
        holosdb.owl_bounds_text(BOUNDS_UNION, query="SELECT WHERE")


def test_owl_bounds_finds_an_inconsistency():
    b = holosdb.owl_bounds_text(
        OWL_PREFIXES
        + ":d a owl:DatatypeProperty , owl:FunctionalProperty . :x :d 1921 , 1923 .",
        query="SELECT ?x WHERE { ?x ?p ?o }",
    )
    assert b["consistency"] == "inconsistent"
    assert "functional data property" in b["lower"]["contradiction"]
    assert "query" not in b


def test_canonical_nquads_and_their_hash_identify_the_dataset():
    # #55: the same restriction, its blank node labelled two ways, is one dataset.
    turtle = (
        "@prefix : <https://example.org/> . @prefix owl: <http://www.w3.org/2002/07/owl#> . "
        "@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> . "
        ":Parent rdfs:subClassOf [ a owl:Restriction ; owl:onProperty :hasChild ] ."
    )
    ntriples = (
        "_:z <http://www.w3.org/2002/07/owl#onProperty> <https://example.org/hasChild> .\n"
        "<https://example.org/Parent> <http://www.w3.org/2000/01/rdf-schema#subClassOf> _:z .\n"
        "_:z <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> "
        "<http://www.w3.org/2002/07/owl#Restriction> .\n"
    )
    a, b = Store(), Store()
    a.load_text(turtle)
    b.load_text(ntriples, format="nt")
    assert a.serialize(format="nquads", canonical=True) == b.serialize(format="nquads", canonical=True)
    assert "_:c14n0" in a.serialize(format="nquads", canonical=True)
    assert a.canonical_hash() == b.canonical_hash()
    assert len(a.canonical_hash("sha384")) == 96
    with pytest.raises(ValueError, match="nquads"):
        a.serialize(format="turtle", canonical=True)
    with pytest.raises(ValueError, match="sha256"):
        a.canonical_hash("md5")



# --- parse: a document as its author wrote it; sparql_algebra: a query's algebra in SSE

# Subjects out of alphabetical order, and prefixes declared out of it, so neither a sort
# nor a hash map could pass for document order.
WRITTEN = """@prefix ex: <http://example.com/> .
@prefix b: <http://b.example/> .
@prefix a: <http://a.example/> .

ex:zebra a ex:Thing .
ex:apple a ex:Thing ; ex:label "apple"@en .
ex:mango a ex:Thing .
"""


def test_parse_gives_the_quads_in_the_order_the_document_writes_them():
    for _ in range(5):
        document = holosdb.parse_text(WRITTEN)
        assert [q[0] for q in document["quads"]] == [
            f"{EX}zebra", f"{EX}apple", f"{EX}apple", f"{EX}mango"
        ]
    assert list(document["prefixes"]) == ["ex", "b", "a"]
    assert document["errors"] == []
    subject, predicate, value, graph = document["quads"][2]
    assert isinstance(subject, holosdb.IRI) and predicate == f"{EX}label"
    assert isinstance(value, holosdb.Literal) and value.language == "en"
    assert graph == holosdb.DEFAULT_GRAPH
    assert len({graph, holosdb.DEFAULT_GRAPH}) == 1


def test_parse_reads_a_file_and_a_named_graph(tmp_path):
    import gzip

    path = tmp_path / "doc.ttl.gz"
    path.write_bytes(gzip.compress(WRITTEN.encode("utf-8")))
    assert len(holosdb.parse(str(path))["quads"]) == 4
    trig = f"<{EX}g> {{ <{EX}s> <{EX}p> <{EX}o> }}"
    (quad,) = holosdb.parse_text(trig, format="trig")["quads"]
    assert quad[3] == f"{EX}g" and quad[3] != holosdb.DEFAULT_GRAPH


def test_parse_reports_a_syntax_error_where_it_is_and_reads_on():
    text = f"<{EX}a> <{EX}p> .\n<{EX}b> <{EX}p> <{EX}c> .\n"
    document = holosdb.parse_text(text)
    assert [q[0] for q in document["quads"]] == [f"{EX}b"]
    (error,) = document["errors"]
    assert error["line"] == 0 and set(error) == {"message", "line", "column", "end_line", "end_column"}


def test_sparql_algebra_writes_a_query_or_an_update_as_sse():
    assert holosdb.sparql_algebra("SELECT ?s WHERE { ?s ?p ?o }") == "(project (?s) (bgp (triple ?s ?p ?o)))"
    assert "(leftjoin" in holosdb.sparql_algebra(
        f"SELECT * WHERE {{ ?s <{EX}a> ?a OPTIONAL {{ ?s <{EX}b> ?b }} }}"
    )
    assert holosdb.sparql_algebra(f"INSERT DATA {{ <{EX}s> <{EX}p> 1 }}").startswith("(update")
    assert f"<{EX}s>" in holosdb.sparql_algebra("SELECT * WHERE { <s> ?p ?o }", base=EX)
    with pytest.raises(holosdb.SyntaxError):
        holosdb.sparql_algebra("SELECT ?s WHERE { ?s ?p }")


def test_an_aggregate_over_a_join_under_from_reads_the_graph_from_names():
    """#153, as ukciv found it: with the data in a named graph and FROM naming it, an aggregate
    over two joined patterns came back 0. The same query in GRAPH, or with default_graph, was
    right, and so were the rows without the aggregate."""
    s = Store()
    s.load_text(
        f'<{EX}o1> <{EX}value> "5"^^<http://www.w3.org/2001/XMLSchema#integer> <{EX}g> .\n'
        f'<{EX}o2> <{EX}value> "7"^^<http://www.w3.org/2001/XMLSchema#integer> <{EX}g> .\n'
        f"<{EX}o1> <{EX}period> <{EX}p1> <{EX}g> .\n"
        f"<{EX}o2> <{EX}period> <{EX}p2> <{EX}g> .\n",
        format="nquads",
    )
    w = f"?o <{EX}period> ?p ; <{EX}value> ?v"
    one = lambda q, **kw: next(iter(s.query(q, **kw))).to_dict()  # noqa: E731
    assert one(f"SELECT (SUM(?v) AS ?x) FROM <{EX}g> WHERE {{ {w} }}") == {"x": 12}
    assert one(f"SELECT (COUNT(*) AS ?n) FROM <{EX}g> WHERE {{ {w} }}") == {"n": 2}
    assert one(f"SELECT (SUM(?v) AS ?x) WHERE {{ GRAPH <{EX}g> {{ {w} }} }}") == {"x": 12}
    assert one(f"SELECT (SUM(?v) AS ?x) WHERE {{ {w} }}", default_graph=[f"{EX}g"]) == {"x": 12}
    predicates = {r.to_dict()["p"] for r in s.query(f"SELECT DISTINCT ?p FROM <{EX}g> WHERE {{ ?s ?p ?o }}")}
    assert predicates == {f"{EX}value", f"{EX}period"}


def test_remove_takes_a_quad_as_add_does_blank_node_and_all():
    s = Store()
    b = BlankNode("x")
    s.add(b, f"{EX}p", Literal("1"))
    s.add(f"{EX}a", f"{EX}p", b)
    ((subject, _, _),) = s.triples(None, f"{EX}p", Literal("1"))
    assert s.remove(subject, f"{EX}p", Literal("1")) is True
    assert s.remove(subject, f"{EX}p", Literal("1")) is False
    assert len(s) == 1
