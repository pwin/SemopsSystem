//! The SPARQL 1.1 Protocol's dataset parameters, over HTTP: `default-graph-uri` and
//! `named-graph-uri` scope a query wherever the protocol lets a client put them, in the query
//! string or in a URL-encoded POST body (#37).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

/// A request, returning the status line and the body.
fn send(
    port: u16,
    method: &str,
    target: &str,
    content_type: &str,
    body: &str,
) -> Option<(String, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    write!(
        stream,
        "{method} {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
         Accept: application/sparql-results+json\r\nContent-Type: {content_type}\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    let status = response.lines().next()?.to_owned();
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_owned())
        .unwrap_or_default();
    Some((status, body))
}

fn start() -> (Server, u16) {
    let port = free_port();
    let child = Command::new(env!("CARGO_BIN_EXE_holos-server"))
        .args(["--listen", &format!("127.0.0.1:{port}"), "--no-ui"])
        .env("OTEL_SDK_DISABLED", "true")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("holos-server starts");
    let server = Server(child);
    let deadline = Instant::now() + Duration::from_secs(30);
    while send(port, "GET", "/health", "text/plain", "").is_none() {
        assert!(Instant::now() < deadline, "the server did not start");
        std::thread::sleep(Duration::from_millis(100));
    }
    (server, port)
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The values bound to `var` in a SPARQL JSON result, in order.
fn values(body: &str, var: &str) -> Vec<String> {
    let json: serde_json::Value =
        serde_json::from_str(body).unwrap_or_else(|e| panic!("{e}: {body}"));
    let mut out: Vec<String> = json["results"]["bindings"]
        .as_array()
        .expect("bindings")
        .iter()
        .filter_map(|b| b[var]["value"].as_str().map(str::to_owned))
        .collect();
    out.sort();
    out
}

const FORM: &str = "application/x-www-form-urlencoded";
const COUNT: &str = "SELECT (COUNT(*) AS ?n) WHERE { ?s ?p ?o }";
const GRAPHS: &str = "SELECT DISTINCT ?g WHERE { GRAPH ?g { ?s ?p ?o } }";

fn setup() -> (Server, u16) {
    let (server, port) = start();
    let update = "INSERT DATA { GRAPH <urn:g1> { <urn:a> <urn:p> 1 } \
                  GRAPH <urn:g2> { <urn:b> <urn:p> 2 . <urn:c> <urn:p> 3 } }";
    let (status, body) = send(
        port,
        "POST",
        "/update",
        FORM,
        &format!("update={}", encode(update)),
    )
    .expect("update");
    assert!(status.contains(" 20"), "{status}: {body}");
    (server, port)
}

#[test]
fn default_graph_uri_scopes_a_query_wherever_it_is_given() {
    let (_server, port) = setup();
    let q = encode(COUNT);
    let count = |method: &str, target: &str, content_type: &str, body: &str| {
        let (status, body) = send(port, method, target, content_type, body).expect("answer");
        assert!(status.contains("200"), "{status}: {body}");
        values(&body, "n")
    };
    // In the URL, for GET and for both POST encodings.
    assert_eq!(
        count(
            "GET",
            &format!("/query?query={q}&default-graph-uri=urn:g1"),
            FORM,
            ""
        ),
        ["1"]
    );
    assert_eq!(
        count(
            "POST",
            "/query?default-graph-uri=urn:g1",
            "application/sparql-query",
            COUNT
        ),
        ["1"]
    );
    assert_eq!(
        count(
            "POST",
            "/query?default-graph-uri=urn:g1",
            FORM,
            &format!("query={q}")
        ),
        ["1"]
    );
    // In a form body: the case #37 is about.
    assert_eq!(
        count(
            "POST",
            "/query",
            FORM,
            &format!("query={q}&default-graph-uri=urn%3Ag1")
        ),
        ["1"]
    );
    // Two default graphs in one body are merged.
    assert_eq!(
        count(
            "POST",
            "/query",
            FORM,
            &format!("default-graph-uri=urn%3Ag1&query={q}&default-graph-uri=urn%3Ag2")
        ),
        ["3"]
    );
}

#[test]
fn named_graph_uri_in_a_form_body_limits_the_named_graphs() {
    let (_server, port) = setup();
    let body = format!("query={}&named-graph-uri=urn%3Ag2", encode(GRAPHS));
    let (status, body) = send(port, "POST", "/query", FORM, &body).expect("answer");
    assert!(status.contains("200"), "{status}: {body}");
    assert_eq!(values(&body, "g"), ["urn:g2"]);
}
