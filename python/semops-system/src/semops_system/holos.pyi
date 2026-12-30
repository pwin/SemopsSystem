"""Type stubs for the compiled extension."""

import os
from typing import Any, Literal as _Choice, Sequence, TypedDict, Union, overload

__version__: str

class HolosError(Exception): ...
class SyntaxError(HolosError): ...
class PolicyError(HolosError): ...
class QueryRefusedError(HolosError): ...
class QueryTimeoutError(HolosError): ...
class CommitLimitError(HolosError): ...

class Principal:
    def __init__(
        self,
        id: str | None = None,
        *,
        roles: Sequence[str] | None = None,
        clearance: int | None = None,
    ) -> None: ...
    @staticmethod
    def anonymous() -> Principal: ...

class Policy:
    def __init__(self) -> None: ...
    @staticmethod
    def deny_all() -> Policy: ...
    def allow_graph(self, iri: str) -> Policy: ...
    def allow_predicate(self, iri: str) -> Policy: ...
    def deny_predicate(self, iri: str, *, except_role: str | None = None) -> Policy: ...
    def label_graph(self, iri: str, level: int) -> Policy: ...
    def fail_closed(self) -> Policy: ...

class QuerySolution:
    @overload
    def __getitem__(self, key: str) -> Any: ...
    @overload
    def __getitem__(self, key: int) -> Any: ...
    def __len__(self) -> int: ...
    @property
    def variables(self) -> list[str]: ...
    def node(self, key: str | int) -> Term | None: ...
    def term(self, name: str) -> str | None: ...
    def to_dict(self) -> dict[str, Any]: ...

class IRI:
    """An IRI. Equal to, and hashed as, the plain string of its IRI."""

    def __init__(self, value: str) -> None: ...
    @property
    def value(self) -> str: ...
    def n3(self) -> str: ...

class BlankNode:
    """A blank node, by the label the store gives it."""

    def __init__(self, label: str) -> None: ...
    @property
    def label(self) -> str: ...
    def n3(self) -> str: ...

class Literal:
    """A literal. Equal only to a literal with the same form, datatype, language, direction."""

    def __init__(
        self,
        value: str | int | float | bool,
        datatype: str | IRI | None = None,
        language: str | None = None,
        direction: _Choice["ltr", "rtl"] | None = None,
    ) -> None: ...
    @property
    def value(self) -> str: ...
    @property
    def datatype(self) -> IRI: ...
    @property
    def language(self) -> str | None: ...
    @property
    def direction(self) -> _Choice["ltr", "rtl"] | None: ...
    def to_python(self) -> str | int | float | bool: ...
    def n3(self) -> str: ...

class TripleTerm:
    """An RDF 1.2 triple term, `<<( s p o )>>`."""

    @property
    def subject(self) -> IRI | BlankNode: ...
    @property
    def predicate(self) -> IRI: ...
    @property
    def object(self) -> Term: ...
    def n3(self) -> str: ...

class DefaultGraph: ...

DEFAULT_GRAPH: DefaultGraph

Term = Union[IRI, BlankNode, Literal, TripleTerm]
Resource = Union[IRI, BlankNode, str]
ObjectLike = Union[Term, str, int, float, bool]
GraphLike = Union[IRI, BlankNode, str, DefaultGraph]

class Store:
    def __init__(self, path: str | None = None) -> None: ...
    def __len__(self) -> int: ...
    @property
    def dictionary_size(self) -> int: ...
    @property
    def is_persistent(self) -> bool: ...
    def named_graphs(self) -> list[str]: ...
    def load(
        self,
        path: str,
        *,
        format: str | None = None,
        graph: str | None = None,
        bulk: bool = False,
    ) -> int: ...
    def load_text(
        self,
        data: str | bytes,
        *,
        format: str = "turtle",
        base: str | None = None,
        graph: IRI | str | None = None,
    ) -> int: ...
    def dump(
        self,
        path: str,
        *,
        format: str | None = None,
        prefixes: dict[str, str] | None = None,
        principal: Principal | None = None,
        policy: Policy | None = None,
        pretty: bool = False,
    ) -> int: ...
    def serialize(
        self,
        *,
        format: str = "turtle",
        prefixes: dict[str, str] | None = None,
        principal: Principal | None = None,
        policy: Policy | None = None,
        canonical: bool = False,
        pretty: bool = False,
    ) -> str: ...
    def canonical_hash(
        self,
        algorithm: _Choice["sha256", "sha384"] = "sha256",
        *,
        principal: Principal | None = None,
        policy: Policy | None = None,
    ) -> str: ...
    def add(
        self,
        subject: Resource,
        predicate: IRI | str,
        object: ObjectLike,
        graph: GraphLike | None = None,
    ) -> bool: ...
    def remove(
        self,
        subject: Resource,
        predicate: IRI | str,
        object: ObjectLike,
        graph: GraphLike | None = None,
    ) -> bool: ...
    def triples(
        self,
        subject: Resource | None = None,
        predicate: IRI | str | None = None,
        object: ObjectLike | None = None,
        *,
        graph: GraphLike | Sequence[GraphLike] | None = None,
        principal: Principal | None = None,
        policy: Policy | None = None,
    ) -> list[tuple[IRI | BlankNode, IRI, Term]]: ...
    def subjects(
        self,
        predicate: IRI | str | None = None,
        object: ObjectLike | None = None,
        *,
        graph: GraphLike | Sequence[GraphLike] | None = None,
        principal: Principal | None = None,
        policy: Policy | None = None,
    ) -> list[IRI | BlankNode]: ...
    def predicates(
        self,
        subject: Resource | None = None,
        object: ObjectLike | None = None,
        *,
        graph: GraphLike | Sequence[GraphLike] | None = None,
        principal: Principal | None = None,
        policy: Policy | None = None,
    ) -> list[IRI]: ...
    def objects(
        self,
        subject: Resource | None = None,
        predicate: IRI | str | None = None,
        *,
        graph: GraphLike | Sequence[GraphLike] | None = None,
        principal: Principal | None = None,
        policy: Policy | None = None,
    ) -> list[Term]: ...
    def value(
        self,
        subject: Resource | None = None,
        predicate: IRI | str | None = None,
        object: ObjectLike | None = None,
        *,
        default: Any = None,
        graph: GraphLike | Sequence[GraphLike] | None = None,
        principal: Principal | None = None,
        policy: Policy | None = None,
    ) -> Term | Any: ...
    def items(
        self,
        head: Resource,
        *,
        graph: GraphLike | Sequence[GraphLike] | None = None,
        principal: Principal | None = None,
        policy: Policy | None = None,
    ) -> list[Term]: ...
    def query(
        self,
        query: str,
        *,
        principal: Principal | None = None,
        policy: Policy | None = None,
        base_iri: str | None = None,
        timeout: float | None = None,
        reorder: bool = False,
        limit: int | None = None,
        default_graph: list[GraphLike] | None = None,
    ) -> list[QuerySolution] | list[str] | bool: ...
    def explain(
        self,
        query: str,
        *,
        principal: Principal | None = None,
        policy: Policy | None = None,
        base_iri: str | None = None,
        timeout: float | None = None,
        reorder: bool = False,
        default_graph: list[GraphLike] | None = None,
    ) -> dict[str, Any]: ...
    def predicate_counts(self) -> list[tuple[str, int]]: ...
    def update(
        self,
        update: str,
        *,
        principal: Principal | None = None,
        policy: Policy | None = None,
        base_iri: str | None = None,
    ) -> dict[str, int]: ...
    def drop_graph(
        self,
        graph: IRI | str,
        *,
        batch: int = 200_000,
        principal: Principal | None = None,
        policy: Policy | None = None,
    ) -> int: ...
    def entail(
        self,
        *,
        profile: Literal["rdfs", "owl-rl"] = "rdfs",
        graph: str | None = None,
        budget: int | None = None,
        principal: Principal | None = None,
        policy: Policy | None = None,
    ) -> dict[str, Any]: ...
    def validate(
        self, shapes: str, *, engine: _Choice["native", "adapted"] = "adapted"
    ) -> dict[str, Any]: ...

def prefixes(path: str, *, format: str | None = None, base: str | None = None) -> dict[str, str]: ...
def prefixes_text(
    data: str | bytes, *, format: str = "turtle", base: str | None = None
) -> dict[str, str]: ...

class _ParseError(TypedDict):
    """A syntax error `parse` reports, with zero-based lines and columns."""

    message: str
    line: int
    column: int
    end_line: int
    end_column: int

class _Document(TypedDict):
    """A document as `parse` reads it: its quads in document order."""

    quads: list[
        tuple[
            IRI | BlankNode,
            IRI,
            IRI | BlankNode | Literal | TripleTerm,
            DefaultGraph | IRI | BlankNode,
        ]
    ]
    prefixes: dict[str, str]
    errors: list[_ParseError]

def parse(path: str, *, format: str | None = None, base: str | None = None) -> _Document: ...
def parse_text(
    data: str | bytes, *, format: str = "turtle", base: str | None = None
) -> _Document: ...
def sparql_algebra(text: str, *, base: str | None = None) -> str: ...
def parse_results(
    data: str | bytes, format: str = "json"
) -> list[QuerySolution] | bool: ...
def owl_profile(
    paths: str | os.PathLike[str] | list[str | os.PathLike[str]], base: str | None = None
) -> dict[str, Any]: ...
def owl_profile_text(
    text: str, format: str = "turtle", base: str | None = None
) -> dict[str, Any]: ...
def owl_classify(
    paths: str | os.PathLike[str] | list[str | os.PathLike[str]], base: str | None = None
) -> dict[str, Any]: ...
def owl_classify_text(
    text: str, format: str = "turtle", base: str | None = None
) -> dict[str, Any]: ...
def owl_bounds(
    paths: str | os.PathLike[str] | list[str | os.PathLike[str]],
    query: str | None = None,
    base: str | None = None,
) -> dict[str, Any]: ...
def owl_bounds_text(
    text: str,
    format: str = "turtle",
    query: str | None = None,
    base: str | None = None,
) -> dict[str, Any]: ...
def has_rocksdb() -> bool: ...
def geosparql_functions() -> list[str]: ...
