//! The `reqwest` adapter's contract (spec §3.2, §13.3), against a loopback server that only this
//! test's resolver can reach: one exchange per send, no redirect followed, no proxy, the fixed
//! User-Agent, header values as byte strings, the resolver's refusal reported as blocked, timeouts,
//! aborts, and the two clients plugins' fetches go through.
#![cfg(not(loom))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use notcho_core::network::{
    FilteringResolver, HttpClient, HttpError, HttpRequest, HttpResponse, MAX_BODY, MemoryResolver,
    ResolveError, Resolver,
};
use notcho_network::{PluginClients, ReqwestClient, SystemResolver, USER_AGENT};
use url::Url;

/// Long enough for a slow CI machine; the exchanges themselves take milliseconds.
const PATIENCE: Duration = Duration::from_secs(60);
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

/// A one-connection HTTP/1.1 server on loopback. It answers `reply` (raw bytes), then holds the
/// connection open until the client goes away if `hold`, and reports what it read.
fn serve(reply: Vec<u8>, hold: bool) -> (u16, Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let seen = read_request(&stream);
        let _ = tx.send(seen);
        // The client may hang up before reading it all, as when a body is too large.
        let _ = (&stream).write_all(&reply);
        if hold {
            let _ = (&stream).read(&mut [0; 1]);
        }
    });
    (port, rx)
}

/// A line of the request head, its bytes read as Latin-1, as HTTP header bytes are.
fn read_line(reader: &mut impl BufRead) -> String {
    let mut bytes = Vec::new();
    reader.read_until(b'\n', &mut bytes).unwrap();
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn read_request(stream: &TcpStream) -> Seen {
    let mut reader = BufReader::new(stream);
    let line = read_line(&mut reader);
    let mut headers = Vec::new();
    loop {
        let header = read_line(&mut reader);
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
        max_body: MAX_BODY,
    }
}

fn exchange(client: &ReqwestClient, request: HttpRequest) -> Result<HttpResponse, HttpError> {
    let (tx, rx) = mpsc::channel();
    let _in_flight = client.send(request, Box::new(move |r| tx.send(r).unwrap()));
    rx.recv_timeout(PATIENCE).unwrap()
}

#[test]
fn a_get_returns_status_headers_and_body() {
    let (port, seen) = serve(
        b"HTTP/1.1 201 Created\r\nContent-Length: 5\r\nX-Reply: yes\r\n\r\nhello".to_vec(),
        false,
    );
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
fn a_cookie_a_response_sets_is_never_sent_back() {
    let client = client();
    let (port, _) = serve(
        b"HTTP/1.1 200 OK\r\nSet-Cookie: session=secret; Path=/\r\nContent-Length: 0\r\n\r\n"
            .to_vec(),
        false,
    );
    exchange(&client, request(port, "/")).unwrap();
    let (port, seen) = serve(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec(), false);
    exchange(&client, request(port, "/")).unwrap();
    let seen = seen.recv_timeout(PATIENCE).unwrap();
    assert_eq!(seen.header("cookie"), None, "there is no cookie jar");
}

#[test]
fn the_user_agent_is_notcho_its_version_and_the_os() {
    // ADR 0032 §7: what the marketplace reads for compatibility and limits; no user or device id.
    let os = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    };
    let expected = format!("notcho/{} ({os})", env!("CARGO_PKG_VERSION"));
    assert_eq!(USER_AGENT, expected);
}

#[test]
fn a_post_sends_its_body() {
    let (port, seen) = serve(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec(), false);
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
    let (port, _seen) = serve(b"HTTP/1.1 302 Found\r\nLocation: http://contract.test/elsewhere\r\nContent-Length: 0\r\n\r\n".to_vec(), false);
    let response = exchange(&client(), request(port, "/")).unwrap();
    assert_eq!(response.status, 302);
    assert!(response.headers.contains(&(
        "location".to_owned(),
        "http://contract.test/elsewhere".to_owned()
    )));
}

#[test]
fn an_address_the_filter_refuses_is_reported_as_blocked() {
    let (port, _seen) = serve(b"HTTP/1.1 200 OK\r\n\r\n".to_vec(), false);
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
fn header_values_are_byte_strings_both_ways() {
    let (port, seen) = serve(
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nX-Raw: \xff\x80caf\xc3\xa9\r\n\r\n".to_vec(),
        false,
    );
    let mut get = request(port, "/");
    get.headers.push(("x-latin".into(), "caf\u{e9}".into()));
    let response = exchange(&client(), get).unwrap();
    let raw = response.headers.iter().find(|(n, _)| n == "x-raw").unwrap();
    assert_eq!(
        raw.1, "\u{ff}\u{80}caf\u{c3}\u{a9}",
        "one character per byte"
    );

    let seen = seen.recv_timeout(PATIENCE).unwrap();
    assert_eq!(
        seen.header("x-latin"),
        Some("caf\u{e9}"),
        "sent as the byte 0xE9"
    );
}

#[test]
fn a_header_value_beyond_a_byte_fails_without_sending() {
    let mut get = request(1, "/");
    get.headers.push(("x-wide".into(), "\u{100}".into()));
    let Err(HttpError::Failed(why)) = exchange(&client(), get) else {
        panic!("expected a failure");
    };
    assert!(why.contains("x-wide"), "{why}");
}

#[test]
fn plugins_fetch_public_hosts_through_the_filter_and_localhost_only_in_developer_mode() {
    let clients = PluginClients::new().unwrap();
    let (port, seen) = serve(
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec(),
        false,
    );
    let mut local = request(port, "/dev");
    local.url = Url::parse(&format!("http://localhost:{port}/dev")).unwrap();
    assert!(matches!(
        exchange(&clients.public, local.clone()),
        Err(HttpError::Blocked { .. })
    ));
    assert_eq!(exchange(&clients.localhost, local).unwrap().body, b"ok");
    assert_eq!(
        seen.recv_timeout(PATIENCE).unwrap().line,
        "GET /dev HTTP/1.1"
    );
    assert!(matches!(
        exchange(&clients.localhost, request(port, "/")),
        Err(HttpError::Failed(_))
    ));
}

#[test]
fn a_silent_server_times_out() {
    let (port, _seen) = serve(Vec::new(), true);
    let mut slow = request(port, "/");
    slow.timeout = Duration::from_millis(200);
    assert_eq!(exchange(&client(), slow), Err(HttpError::TimedOut));
}

#[test]
fn an_aborted_exchange_is_never_answered() {
    let (port, seen) = serve(Vec::new(), true);
    let (tx, rx) = mpsc::channel();
    let client = client();
    let in_flight = client.send(request(port, "/"), Box::new(move |r| tx.send(r).unwrap()));
    seen.recv_timeout(PATIENCE).unwrap();
    in_flight.abort();
    // Aborting drops `done` unanswered, which disconnects the channel; an answer would arrive.
    assert!(matches!(
        rx.recv_timeout(PATIENCE),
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

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn with_body(head: &str, body: &[u8]) -> Vec<u8> {
    let mut reply = head.as_bytes().to_vec();
    reply.extend_from_slice(body);
    reply
}

#[test]
fn a_body_of_exactly_the_cap_arrives_whole() {
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {MAX_BODY}\r\n\r\n");
    let (port, _seen) = serve(with_body(&head, &vec![b'a'; MAX_BODY]), false);
    let response = exchange(&client(), request(port, "/")).unwrap();
    assert_eq!(response.body.len(), MAX_BODY);
}

#[test]
fn each_request_sets_its_own_cap() {
    let larger = MAX_BODY + 1;
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {larger}\r\n\r\n");
    let (port, _seen) = serve(with_body(&head, &vec![b'a'; larger]), false);
    let package = HttpRequest {
        max_body: larger,
        ..request(port, "/")
    };
    assert_eq!(exchange(&client(), package).unwrap().body.len(), larger);

    let head = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n";
    let (port, _seen) = serve(with_body(head, b"12345"), false);
    let small = HttpRequest {
        max_body: 4,
        ..request(port, "/")
    };
    assert_eq!(exchange(&client(), small), Err(HttpError::BodyTooLarge));
}

#[test]
fn a_chunked_body_without_a_length_is_cut_off_past_the_cap() {
    let chunk = vec![b'a'; 1024 * 1024];
    let mut reply = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
    for _ in 0..11 {
        reply.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
        reply.extend_from_slice(&chunk);
        reply.extend_from_slice(b"\r\n");
    }
    reply.extend_from_slice(b"0\r\n\r\n");
    let (port, _seen) = serve(reply, false);
    assert_eq!(
        exchange(&client(), request(port, "/")),
        Err(HttpError::BodyTooLarge)
    );
}

#[test]
fn gzip_is_asked_for_and_decompressed() {
    let body = gzip(b"hello");
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let (port, seen) = serve(with_body(&head, &body), false);
    let response = exchange(&client(), request(port, "/")).unwrap();
    assert_eq!(response.body, b"hello");
    let seen = seen.recv_timeout(PATIENCE).unwrap();
    assert_eq!(seen.header("accept-encoding"), Some("gzip"));
}

#[test]
fn a_gzip_bomb_is_cut_off_past_the_cap_after_decompression() {
    let bomb = gzip(&vec![0; MAX_BODY + 1]);
    assert!(bomb.len() < MAX_BODY / 100);
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        bomb.len()
    );
    let (port, _seen) = serve(with_body(&head, &bomb), false);
    assert_eq!(
        exchange(&client(), request(port, "/")),
        Err(HttpError::BodyTooLarge)
    );
}

#[test]
fn an_exchange_aborted_mid_body_is_never_answered() {
    let (port, seen) = serve(
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial...".to_vec(),
        true,
    );
    let (tx, rx) = mpsc::channel();
    let client = client();
    let in_flight = client.send(request(port, "/"), Box::new(move |r| tx.send(r).unwrap()));
    seen.recv_timeout(PATIENCE).unwrap();
    thread::sleep(Duration::from_millis(100));
    in_flight.abort();
    // Aborting drops `done` unanswered, which disconnects the channel; an answer would arrive.
    assert!(matches!(
        rx.recv_timeout(PATIENCE),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
}
