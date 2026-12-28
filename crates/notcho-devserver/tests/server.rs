//! The devserver over real loopback sockets (T-1101): it serves the UI, refuses what the gate
//! refuses, speaks §14.2 on `/ws`, and a second tab takes over from the first.

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notcho_core::host::Presenter;
use notcho_core::log::{CapturingLogger, Level};
use notcho_devserver::gate::MAX_HEAD_BYTES;
use notcho_devserver::inbound::Inbound;
use notcho_devserver::server::{Config, DevServer, HEAD_TIMEOUT};
use notcho_protocol::event::HostEvent;
use notcho_protocol::frame::{RenderFrame, Seq};
use notcho_protocol::wire::MAX_MESSAGE_BYTES;
use serde_json::Value as Json;
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

struct Running {
    server: DevServer,
    events: Receiver<HostEvent>,
    _ui: tempfile::TempDir,
}

fn start() -> Running {
    let ui = tempfile::Builder::new()
        .prefix("simulator ui")
        .tempdir()
        .unwrap();
    fs::write(ui.path().join("index.html"), "<!doctype html><p>hi</p>").unwrap();
    fs::create_dir(ui.path().join("assets")).unwrap();
    fs::write(ui.path().join("assets/app.js"), "export {};").unwrap();
    fs::write(ui.path().join("assets/app.css"), "p {}").unwrap();
    fs::write(ui.path().join("assets/data.bin"), [0u8, 1]).unwrap();
    let (sender, events) = mpsc::channel();
    let sender = Mutex::new(sender);
    let inbound = Inbound::new(
        Arc::new(move |event| _ = sender.lock().unwrap().send(event)),
        Arc::new(CapturingLogger::new(Level::Debug)),
    );
    let config = Config {
        port: 0,
        token: "t0ken".into(),
        ui: PathBuf::from(ui.path()),
    };
    let server = DevServer::start(config, inbound).unwrap();
    Running {
        server,
        events,
        _ui: ui,
    }
}

/// Sends `request` raw and returns the whole response.
fn http(server: &DevServer, request: &str) -> String {
    let mut stream = TcpStream::connect(server.address()).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    String::from_utf8_lossy(&response).into_owned()
}

fn get(server: &DevServer, path: &str) -> String {
    let port = server.address().port();
    http(
        server,
        &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
    )
}

fn connect(server: &DevServer, token: &str, origin: &str) -> Result<Socket, tungstenite::Error> {
    let port = server.address().port();
    let mut request = format!("ws://127.0.0.1:{port}/ws?token={token}")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("Origin", origin.parse().unwrap());
    tungstenite::connect(request).map(|(socket, _)| socket)
}

fn open(server: &DevServer) -> Socket {
    let origin = format!("http://127.0.0.1:{}", server.address().port());
    let socket = connect(server, "t0ken", &origin).unwrap();
    if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
    }
    socket
}

fn next_json(socket: &mut Socket) -> Json {
    loop {
        match socket.read().unwrap() {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            _ => continue,
        }
    }
}

/// Says `hello` and waits for the answer, so the server has attached this tab.
fn greet(socket: &mut Socket) {
    socket
        .send(Message::text(
            r#"{"v":1,"type":"hello","payload":{"versions":[1]}}"#,
        ))
        .unwrap();
    assert_eq!(next_json(socket)["type"], "hello");
}

fn render(seq: u64) -> RenderFrame {
    RenderFrame {
        seq: Seq::new(seq),
        plugin: "dev.notcho.demo".into(),
        revision: 1,
        slots: Default::default(),
    }
}

#[test]
fn the_url_names_the_loopback_port_and_token() {
    let running = start();
    let port = running.server.address().port();
    assert_eq!(
        running.server.url(),
        format!("http://127.0.0.1:{port}/?token=t0ken")
    );
}

#[test]
fn the_ui_is_served_from_its_folder() {
    let running = start();
    let index = get(&running.server, "/");
    assert!(index.starts_with("HTTP/1.1 200 OK\r\n"), "{index}");
    assert!(index.contains("Content-Type: text/html; charset=utf-8\r\n"));
    assert!(index.contains("Cache-Control: no-store\r\n"));
    assert!(index.ends_with("<p>hi</p>"));
    let script = get(&running.server, "/assets/app.js");
    assert!(script.contains("Content-Type: text/javascript; charset=utf-8\r\n"));
    let style = get(&running.server, "/assets/app.css");
    assert!(style.contains("Content-Type: text/css; charset=utf-8\r\n"));
    let other = get(&running.server, "/assets/data.bin");
    assert!(other.contains("Content-Type: application/octet-stream\r\n"));
}

#[test]
fn image_pixels_are_served_as_png_with_the_token() {
    let running = start();
    let image = notcho_core::network::Image {
        width: 1,
        height: 1,
        rgba: vec![1, 2, 3, 4].into(),
    };
    running.server.link().image("p", "a.png", &image);
    let png = get(&running.server, "/images/1.png?token=t0ken");
    assert!(png.starts_with("HTTP/1.1 200 OK\r\n"), "{png}");
    assert!(png.contains("Content-Type: image/png\r\n"));
    assert!(png.contains("PNG\r\n"), "a PNG signature");
    let refused = get(&running.server, "/images/1.png?token=wrong");
    assert!(refused.starts_with("HTTP/1.1 401 Unauthorized\r\n"));
    let gone = get(&running.server, "/images/2.png?token=t0ken");
    assert!(gone.starts_with("HTTP/1.1 404 Not Found\r\n"));
}

#[test]
fn a_missing_file_is_not_found() {
    let running = start();
    assert!(get(&running.server, "/nope.js").starts_with("HTTP/1.1 404 Not Found\r\n"));
    assert!(get(&running.server, "/assets").starts_with("HTTP/1.1 404 Not Found\r\n"));
}

#[test]
fn refused_requests_get_their_status() {
    let running = start();
    let foreign = http(
        &running.server,
        "GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n",
    );
    assert!(
        foreign.starts_with("HTTP/1.1 403 Forbidden\r\n"),
        "{foreign}"
    );
    let garbled = http(&running.server, "\x00\x01\r\n\r\n");
    assert!(
        garbled.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{garbled}"
    );
}

#[test]
fn an_endless_head_is_refused() {
    let running = start();
    // One byte over the limit, so the server has read all of it and closes without a reset.
    let start = "GET / HTTP/1.1\r\nX: ";
    let request = format!("{start}{}", "a".repeat(MAX_HEAD_BYTES + 1 - start.len()));
    let response = http(&running.server, &request);
    assert!(
        response.starts_with("HTTP/1.1 431 Request Header Fields Too Large\r\n"),
        "{response}"
    );
}

#[test]
fn a_long_head_within_the_limit_is_served() {
    let running = start();
    let port = running.server.address().port();
    let request = format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX: {}\r\n\r\n",
        "a".repeat(10_000)
    );
    assert!(http(&running.server, &request).starts_with("HTTP/1.1 200 OK\r\n"));
}

#[test]
fn a_message_over_the_limit_is_refused_and_the_tab_stays() {
    let running = start();
    let mut tab = open(&running.server);
    tab.send(Message::text("x".repeat(MAX_MESSAGE_BYTES + 1024)))
        .unwrap();
    assert_eq!(next_json(&mut tab)["payload"]["code"], "too-large");
    greet(&mut tab);
}

#[test]
fn a_connection_closed_before_its_head_ends_is_dropped() {
    let running = start();
    let mut stream = TcpStream::connect(running.server.address()).unwrap();
    stream.write_all(b"GET / HTTP/1.1\r\n").unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    assert!(response.is_empty());
}

#[test]
fn a_wrong_or_missing_token_is_refused() {
    let running = start();
    let origin = format!("http://127.0.0.1:{}", running.server.address().port());
    for token in ["nope", ""] {
        match connect(&running.server, token, &origin) {
            Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 401),
            other => panic!("expected a refusal, got {:?}", other.map(|_| ())),
        }
    }
}

#[test]
fn a_foreign_origin_is_refused() {
    let running = start();
    match connect(&running.server, "t0ken", "http://evil.example") {
        Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 403),
        other => panic!("expected a refusal, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn a_tab_speaks_the_protocol() {
    let running = start();
    let mut tab = open(&running.server);
    greet(&mut tab);
    tab.send(Message::text(
        r#"{"v":1,"type":"host.event","payload":{"type":"focus","value":true}}"#,
    ))
    .unwrap();
    assert_eq!(
        running
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap(),
        HostEvent::Focus(true)
    );
    running.server.link().render(render(1));
    assert_eq!(next_json(&mut tab)["type"], "render.frame");
    tab.send(Message::Ping(Default::default())).unwrap();
    tab.send(Message::text(r#"{"v":9,"type":"hello","payload":{}}"#))
        .unwrap();
    assert_eq!(
        next_json(&mut tab)["payload"]["code"],
        "unsupported-version"
    );
}

#[test]
fn malformed_text_gets_an_error_then_the_close() {
    let running = start();
    let mut tab = open(&running.server);
    tab.send(Message::text("nope")).unwrap();
    assert_eq!(next_json(&mut tab)["payload"]["code"], "malformed");
    assert!(matches!(tab.read(), Ok(Message::Close(_))));
}

#[test]
fn binary_messages_are_malformed() {
    let running = start();
    let mut tab = open(&running.server);
    tab.send(Message::binary(vec![1u8, 2])).unwrap();
    assert_eq!(next_json(&mut tab)["payload"]["code"], "malformed");
    assert!(matches!(tab.read(), Ok(Message::Close(_))));
}

#[test]
fn a_second_tab_takes_over() {
    let running = start();
    let mut first = open(&running.server);
    greet(&mut first);
    let mut second = open(&running.server);
    greet(&mut second);
    match first.read() {
        Ok(Message::Close(Some(frame))) => assert_eq!(frame.reason, "another tab took over"),
        other => panic!("expected the first tab closed, got {other:?}"),
    }
    running.server.link().render(render(1));
    assert_eq!(next_json(&mut second)["type"], "render.frame");
}

#[test]
fn a_tab_that_vanishes_is_let_go() {
    let running = start();
    let mut tab = open(&running.server);
    // Attached first: a tab dropped before the server attaches it could attach after the next
    // one and take over from it.
    greet(&mut tab);
    drop(tab);
    // A frame sent after it vanished goes nowhere, and a new tab still connects and gets the
    // current picture as it attaches, before its hello is answered.
    running.server.link().render(render(1));
    let mut next = open(&running.server);
    assert_eq!(next_json(&mut next)["payload"]["seq"], 1);
    greet(&mut next);
    running.server.link().render(render(2));
    assert_eq!(next_json(&mut next)["payload"]["seq"], 2);
}

#[test]
fn a_tab_whose_connection_is_reset_is_let_go() {
    let running = start();
    let mut tab = open(&running.server);
    greet(&mut tab);
    // Closing with no linger resets the connection, so the server's read fails rather than
    // ending.
    if let MaybeTlsStream::Plain(stream) = tab.get_ref() {
        socket2::SockRef::from(stream)
            .set_linger(Some(Duration::ZERO))
            .unwrap();
    }
    drop(tab);
    let mut next = open(&running.server);
    greet(&mut next);
    running.server.link().render(render(1));
    assert_eq!(next_json(&mut next)["payload"]["seq"], 1);
}

#[test]
fn a_tab_that_closes_is_let_go() {
    let running = start();
    let mut tab = open(&running.server);
    greet(&mut tab);
    tab.close(None).unwrap();
    loop {
        match tab.read() {
            Err(tungstenite::Error::ConnectionClosed) => break,
            Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::ConnectionReset => break,
            Ok(_) => continue,
            Err(other) => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_connection_that_sends_no_request_is_closed_after_the_head_timeout() {
    let running = start();
    let mut stream = TcpStream::connect(running.server.address()).unwrap();
    stream.write_all(b"GET / HT").unwrap();
    // Long enough for the server's timeout, short enough to fail if it never comes.
    stream
        .set_read_timeout(Some(HEAD_TIMEOUT + Duration::from_secs(5)))
        .unwrap();
    let mut rest = Vec::new();
    let closed = stream.read_to_end(&mut rest);
    assert!(
        matches!(closed, Ok(0))
            || matches!(&closed, Err(e) if e.kind() == ErrorKind::ConnectionReset),
        "{closed:?}"
    );
}
