//! The `reqwest` adapter's contract (spec §3.2, §13.3), against a loopback server that only this
//! test's resolver can reach: one exchange per send, no redirect followed, no proxy, the fixed
//! User-Agent, the resolver's refusal reported as blocked, timeouts, and aborts.
#![cfg(not(loom))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use notcho_core::network::{
    FilteringResolver, HttpClient, HttpError, HttpRequest, HttpResponse, MemoryResolver,
    ResolveError, Resolver,
};
use notcho_network::{ReqwestClient, SystemResolver, USER_AGENT};
use url::Url;

/// Long enough for a slow CI machine; the exchanges themselves take milliseconds.
const PATIENCE: Duration = Duration::from_secs(20);
const HOST: &str = "contract.test";

/// What the server read: the request line and headers (lowercased names), then the body.
#[derive(Debug)]
struct Seen {
    line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// A one-connection HTTP/1.1 server on loopback. It answers `reply` (raw bytes), or never if
/// `reply` is `None`, and reports what it read.
fn serve(reply: Option<&'static [u8]>) -> (u16, Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let seen = read_request(&stream);
        let _ = tx.send(seen);
        match reply {
            Some(bytes) => {
                let _ = (&stream).write_all(bytes);
            }
            // Hold the connection open until the client goes away.
            None => {
                let _ = (&stream).read(&mut [0; 1]);
            }
        }
    });
    (port, rx)
}

fn read_request(stream: &TcpStream) -> Seen {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':').unwrap();
        headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
    }
    let length = headers
        .iter()
        .find(|(n, _)| n == "content-length")
        .map_or(0, |(_, v)| v.parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    Seen {
        line: line.trim_end().to_owned(),
        headers,
        body,
    }
}

fn client() -> ReqwestClient {
    ReqwestClient::new(Arc::new(
        MemoryResolver::default().with(HOST, &["127.0.0.1"]),
    ))
    .unwrap()
}

fn request(port: u16, path: &str) -> HttpRequest {
    HttpRequest {
        method: "GET".into(),
        url: Url::parse(&format!("http://{HOST}:{port}{path}")).unwrap(),
        headers: Vec::new(),
        body: Vec::new(),
        timeout: PATIENCE,
    }
}

fn exchange(client: &ReqwestClient, request: HttpRequest) -> Result<HttpResponse, HttpError> {
    let (tx, rx) = mpsc::channel();
    let _in_flight = client.send(request, Box::new(move |r| tx.send(r).unwrap()));
    rx.recv_timeout(PATIENCE).unwrap()
}

#[test]
fn a_get_returns_status_headers_and_body() {
    let (port, seen) = serve(Some(
        b"HTTP/1.1 201 Created\r\nContent-Length: 5\r\nX-Reply: yes\r\n\r\nhello",
    ));
    let mut get = request(port, "/a/b?c=d");
    get.headers.push(("x-plugin".into(), "one".into()));
    let response = exchange(&client(), get).unwrap();
    assert_eq!(response.status, 201);
    assert_eq!(response.body, b"hello");
    assert!(
        response
            .headers
            .contains(&("x-reply".to_owned(), "yes".to_owned()))
    );

    let seen = seen.recv_timeout(PATIENCE).unwrap();
    assert_eq!(seen.line, "GET /a/b?c=d HTTP/1.1");
    assert_eq!(seen.header("x-plugin"), Some("one"));
    assert_eq!(seen.header("host"), Some(format!("{HOST}:{port}").as_str()));
    assert_eq!(seen.header("user-agent"), Some(USER_AGENT));
    assert_eq!(seen.header("cookie"), None);
}

#[test]
fn the_user_agent_is_notcho_and_its_version() {
    assert_eq!(USER_AGENT, concat!("Notcho/", env!("CARGO_PKG_VERSION")));
}

#[test]
fn a_post_sends_its_body() {
    let (port, seen) = serve(Some(b"HTTP/1.1 204 No Content\r\n\r\n"));
    let mut post = request(port, "/submit");
    post.method = "POST".into();
    post.body = b"{\"a\":1}".to_vec();
    let response = exchange(&client(), post).unwrap();
    assert_eq!(response.status, 204);
    assert!(response.body.is_empty());

    let seen = seen.recv_timeout(PATIENCE).unwrap();
    assert_eq!(seen.line, "POST /submit HTTP/1.1");
    assert_eq!(seen.body, b"{\"a\":1}");
}

#[test]
fn a_redirect_is_returned_not_followed() {
    let (port, _seen) = serve(Some(
        b"HTTP/1.1 302 Found\r\nLocation: http://contract.test/elsewhere\r\nContent-Length: 0\r\n\r\n",
    ));
    let response = exchange(&client(), request(port, "/")).unwrap();
    assert_eq!(response.status, 302);
    assert!(response.headers.contains(&(
        "location".to_owned(),
        "http://contract.test/elsewhere".to_owned()
    )));
}

#[test]
fn an_address_the_filter_refuses_is_reported_as_blocked() {
    let (port, _seen) = serve(Some(b"HTTP/1.1 200 OK\r\n\r\n"));
    let filtered = FilteringResolver::new(MemoryResolver::default().with(HOST, &["127.0.0.1"]));
    let client = ReqwestClient::new(Arc::new(filtered)).unwrap();
    assert_eq!(
        exchange(&client, request(port, "/")),
        Err(HttpError::Blocked {
            host: HOST.into(),
            address: "127.0.0.1".parse().unwrap(),
        })
    );
}

#[test]
fn a_name_that_does_not_resolve_fails() {
    let client = ReqwestClient::new(Arc::new(MemoryResolver::default())).unwrap();
    let Err(HttpError::Failed(why)) = exchange(&client, request(1, "/")) else {
        panic!("expected a failure");
    };
    assert!(why.contains("`contract.test` did not resolve"), "{why}");
}

#[test]
fn a_refused_connection_fails() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    assert!(matches!(
        exchange(&client(), request(port, "/")),
        Err(HttpError::Failed(_))
    ));
}

#[test]
fn an_invalid_method_or_header_fails_without_sending() {
    let mut bad_method = request(1, "/");
    bad_method.method = "GE T".into();
    assert!(matches!(
        exchange(&client(), bad_method),
        Err(HttpError::Failed(_))
    ));

    let mut bad_header = request(1, "/");
    bad_header.headers.push(("bad name".into(), "x".into()));
    assert!(matches!(
        exchange(&client(), bad_header),
        Err(HttpError::Failed(_))
    ));
}

#[test]
fn a_silent_server_times_out() {
    let (port, _seen) = serve(None);
    let mut slow = request(port, "/");
    slow.timeout = Duration::from_millis(200);
    assert_eq!(exchange(&client(), slow), Err(HttpError::TimedOut));
}

#[test]
fn an_aborted_exchange_is_never_answered() {
    let (port, seen) = serve(None);
    let (tx, rx) = mpsc::channel();
    let client = client();
    let in_flight = client.send(request(port, "/"), Box::new(move |r| tx.send(r).unwrap()));
    seen.recv_timeout(PATIENCE).unwrap();
    in_flight.abort();
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(300)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn the_system_resolver_reads_literals_and_refuses_impossible_names() {
    let ip: IpAddr = "127.0.0.1".parse().unwrap();
    assert_eq!(SystemResolver.resolve("127.0.0.1"), Ok(vec![ip]));
    assert!(matches!(
        SystemResolver.resolve("nul\0byte"),
        Err(ResolveError::Failed(_))
    ));
}
