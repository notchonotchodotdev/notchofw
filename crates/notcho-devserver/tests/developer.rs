//! The app's developer connection (T-1604a, spec §13.4) over real loopback sockets: the
//! `developer.json` it writes, who it lets in, the approval of each plugin a session loads, and
//! what a session's end, a disconnect and turning the connection off unload.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
#[cfg(unix)]
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notcho_devserver::developer::{App, Dev, FILE, Listener, MAX_CONNECTIONS, Report, dev_load};
use notcho_protocol::wire::{
    LogLevel, MAX_DEV_LOAD_BYTES, MAX_MESSAGE_BYTES, PluginError, PluginLoaded, PluginLog,
    PluginUnloaded,
};
use serde_json::{Value as Json, json};
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;
const WAIT: Duration = Duration::from_secs(10);

/// Lets the one load of a `hold` bundle return.
static RELEASED: AtomicBool = AtomicBool::new(false);

/// Records what the listener asks of the app, in order.
struct Fake(Mutex<Sender<String>>);

impl App for Fake {
    fn asked(&self, session: &str, plugin: &str, name: &str) {
        self.record(format!("asked {session} {plugin} {name}"));
    }
    fn ended(&self, session: &str) {
        self.record(format!("ended {session}"));
    }
    fn load(&self, dev: Dev) -> Result<(), String> {
        if dev.code.bundle == "refuse" {
            return Err("the bundle threw".into());
        }
        self.record(format!("load {}", dev.code.bundle));
        // The core is busy with it until the test releases it.
        while dev.code.bundle == "hold" && !RELEASED.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
    fn unload(&self, plugin: &str) {
        self.record(format!("unload {plugin}"));
    }
    fn host_version(&self) -> &str {
        "1.0.0"
    }
}

impl Fake {
    fn record(&self, call: String) {
        _ = self.0.lock().unwrap().send(call);
    }
}

struct Running {
    listener: Listener,
    calls: Receiver<String>,
    folder: tempfile::TempDir,
}

impl Running {
    fn file(&self) -> std::path::PathBuf {
        self.folder.path().join("Application Support").join(FILE)
    }

    fn next(&self) -> String {
        self.calls.recv_timeout(WAIT).expect("a call to the app")
    }

    fn none(&self) {
        let call = self.calls.recv_timeout(Duration::from_millis(200));
        assert!(call.is_err(), "unexpected {call:?}");
    }

    fn port(&self) -> u16 {
        self.listener.address().port()
    }

    fn token(&self) -> String {
        let file: Json = serde_json::from_str(&fs::read_to_string(self.file()).unwrap()).unwrap();
        file["token"].as_str().unwrap().to_owned()
    }

    fn connect(&self) -> Socket {
        let url = format!(
            "ws://127.0.0.1:{}/developer?token={}",
            self.port(),
            self.token()
        );
        let (socket, _) = tungstenite::connect(url.into_client_request().unwrap()).unwrap();
        if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
            stream.set_read_timeout(Some(WAIT)).unwrap();
        }
        socket
    }

    /// Sends a raw request and returns the status line.
    fn status(&self, target: &str, headers: &str) -> String {
        let mut stream = TcpStream::connect(self.listener.address()).unwrap();
        let request = format!(
            "GET {target} HTTP/1.1\r\n{headers}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response.lines().next().unwrap_or_default().to_owned()
    }
}

/// Starts in a folder that doesn't exist yet, as Application Support may not.
fn start() -> Running {
    let folder = tempfile::Builder::new()
        .prefix("notcho dev")
        .tempdir()
        .unwrap();
    let (sender, calls) = mpsc::channel();
    let app = Arc::new(Fake(Mutex::new(sender)));
    let listener = Listener::start(&folder.path().join("Application Support"), app).unwrap();
    Running {
        listener,
        calls,
        folder,
    }
}

fn manifest(id: &str, name: &str) -> Json {
    json!({
        "schemaVersion": 1, "id": id, "name": name, "version": "1.0.0",
        "category": "widget", "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" }, "permissions": []
    })
}

fn load(id: &str, plugin: &str, bundle: &str) -> Message {
    let payload = json!({ "manifest": manifest(plugin, "Hello"), "bundle": bundle });
    send(json!({ "v": 1, "id": id, "type": "dev.load", "payload": payload }))
}

fn send(envelope: Json) -> Message {
    Message::text(envelope.to_string())
}

fn read(socket: &mut Socket) -> Json {
    loop {
        match socket.read().expect("a message") {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Close(frame) => panic!("closed: {frame:?}"),
            _ => {}
        }
    }
}

/// Reads until the app closes the socket, returning the close reason.
fn closed(socket: &mut Socket) -> String {
    loop {
        match socket.read() {
            Ok(Message::Close(frame)) => {
                let frame = frame.expect("a reason");
                assert_eq!(frame.code, CloseCode::Policy);
                return frame.reason.to_string();
            }
            Ok(_) => {}
            Err(error) => panic!("no close frame: {error}"),
        }
    }
}

/// The session id the app was asked about.
fn asked(running: &Running) -> String {
    let call = running.next();
    let rest = call.strip_prefix("asked ").expect(&call);
    rest.split_once(' ').unwrap().0.to_owned()
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn start_writes_the_port_and_a_fresh_token_only_the_user_can_read_creating_the_folder() {
    let running = start();
    let file: Json = serde_json::from_str(&fs::read_to_string(running.file()).unwrap()).unwrap();
    assert_eq!(file["port"], running.port());
    let token = file["token"].as_str().unwrap();
    assert_eq!(token.len(), 32);
    assert_eq!(file.as_object().unwrap().len(), 2);
    #[cfg(unix)]
    assert_eq!(mode(&running.file()), 0o600);
    let again = start();
    assert_ne!(again.token(), token);
}

#[test]
fn a_developer_json_left_by_a_crash_is_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join(FILE);
    fs::write(&file, "{ \"port\": 1, \"token\": \"stale\" }").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    }
    let (sender, _calls) = mpsc::channel();
    let listener = Listener::start(folder.path(), Arc::new(Fake(Mutex::new(sender)))).unwrap();
    let written: Json = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(written["port"], listener.address().port());
    assert_ne!(written["token"], "stale");
    #[cfg(unix)]
    assert_eq!(mode(&file), 0o600);
}

#[test]
fn a_folder_that_cannot_be_made_fails_the_start() {
    let folder = tempfile::tempdir().unwrap();
    let blocker = folder.path().join("a file");
    fs::write(&blocker, "").unwrap();
    let (sender, _calls) = mpsc::channel();
    let started = Listener::start(&blocker.join("inside"), Arc::new(Fake(Mutex::new(sender))));
    assert!(started.is_err());
}

#[test]
fn a_wrong_token_a_browser_origin_and_a_rebinding_host_are_turned_away() {
    let running = start();
    let (port, token) = (running.port(), running.token());
    let host = format!("Host: 127.0.0.1:{port}\r\n");
    let ok = format!("/developer?token={token}");
    assert!(
        running
            .status("/developer?token=wrong", &host)
            .contains("401")
    );
    let browser = format!("{host}Origin: http://127.0.0.1:{port}\r\n");
    assert!(running.status(&ok, &browser).contains("403"));
    let rebound = format!("Host: evil.example:{port}\r\n");
    assert!(running.status(&ok, &rebound).contains("403"));
    running.none();
}

#[test]
fn a_connection_that_ends_before_its_head_is_dropped() {
    let running = start();
    drop(TcpStream::connect(running.listener.address()).unwrap());
    running.none();
}

#[test]
fn each_plugin_a_session_loads_asks_naming_its_id_and_waits_then_later_loads_go_straight_in() {
    let running = start();
    let mut socket = running.connect();
    socket.send(load("1", "com.example.hello", "a")).unwrap();
    let session = asked(&running);
    running.none();
    // Another plugin in the same session asks again: allowing one allows only that one.
    socket.send(load("2", "com.example.other", "b")).unwrap();
    assert_eq!(
        running.next(),
        format!("asked {session} com.example.other Hello")
    );
    running.listener.answer(&session, "com.example.hello", true);
    assert_eq!(running.next(), "load a");
    assert_eq!(
        read(&mut socket),
        json!({ "v": 1, "id": "1", "type": "dev.load", "payload": null })
    );
    running.none();
    socket.send(load("3", "com.example.hello", "c")).unwrap();
    assert_eq!(running.next(), "load c");
    assert_eq!(read(&mut socket)["id"], "3");
    // An answer for a plugin that isn't waiting allows nothing.
    running.listener.answer(&session, "com.example.third", true);
    running.listener.answer(&session, "com.example.other", true);
    assert_eq!(running.next(), "load b");
    assert_eq!(read(&mut socket)["id"], "2");
    socket.send(load("4", "com.example.third", "d")).unwrap();
    assert_eq!(
        running.next(),
        format!("asked {session} com.example.third Hello")
    );
    drop(socket);
    let mut unloads = [running.next(), running.next()];
    unloads.sort();
    assert_eq!(
        unloads,
        ["unload com.example.hello", "unload com.example.other"]
    );
    assert_eq!(running.next(), format!("ended {session}"));
}

#[test]
fn only_the_latest_load_of_a_plugin_waits_for_approval() {
    let running = start();
    let mut socket = running.connect();
    socket.send(load("1", "com.example.hello", "a")).unwrap();
    let session = asked(&running);
    socket.send(load("2", "com.example.hello", "b")).unwrap();
    let replaced = read(&mut socket);
    assert_eq!(replaced["payload"]["code"], "load-refused");
    assert_eq!(replaced["payload"]["requestId"], "1");
    assert_eq!(
        replaced["payload"]["message"],
        "replaced by a later load of com.example.hello"
    );
    running.none();
    running.listener.answer(&session, "com.example.hello", true);
    assert_eq!(running.next(), "load b");
    assert_eq!(read(&mut socket)["id"], "2");
    running.none();
}

#[test]
fn closing_a_session_unloads_only_the_plugins_it_loaded_last() {
    let running = start();
    let (mut one, mut two) = (running.connect(), running.connect());
    one.send(load("1", "com.example.hello", "a")).unwrap();
    let first = asked(&running);
    running.listener.answer(&first, "com.example.hello", true);
    assert_eq!(running.next(), "load a");
    assert_eq!(read(&mut one)["type"], "dev.load");
    two.send(load("1", "com.example.hello", "b")).unwrap();
    let second = asked(&running);
    running.listener.answer(&second, "com.example.hello", true);
    assert_eq!(running.next(), "load b");
    assert_eq!(read(&mut two)["type"], "dev.load");
    // The second session's build runs now, so closing the first leaves it.
    drop(one);
    assert_eq!(running.next(), format!("ended {first}"));
    running.none();
    drop(two);
    assert_eq!(running.next(), "unload com.example.hello");
    assert_eq!(running.next(), format!("ended {second}"));
}

#[test]
fn a_developer_socket_over_the_frame_limit_is_closed_with_a_reason() {
    let running = start();
    let mut socket = running.connect();
    let huge = "x".repeat(MAX_DEV_LOAD_BYTES + MAX_MESSAGE_BYTES + 1);
    socket.send(Message::text(huge)).unwrap();
    assert_eq!(closed(&mut socket), "message too large");
    assert!(running.next().starts_with("ended "));
}

#[test]
fn a_load_over_4_mb_carrying_images_goes_in() {
    let running = start();
    let mut socket = running.connect();
    let big = "x".repeat(5 * 1024 * 1024);
    socket.send(load("9", "com.example.hello", &big)).unwrap();
    let session = asked(&running);
    running.listener.answer(&session, "com.example.hello", true);
    assert!(running.next().starts_with("load xxx"));
    assert_eq!(read(&mut socket)["id"], "9");
}

#[test]
fn a_load_over_its_cap_but_under_the_frame_limit_is_answered_with_its_request_id() {
    let running = start();
    let mut socket = running.connect();
    let big = "x".repeat(MAX_DEV_LOAD_BYTES);
    socket.send(load("9", "com.example.hello", &big)).unwrap();
    let answer = read(&mut socket);
    assert_eq!(answer["payload"]["code"], "too-large");
    assert_eq!(answer["payload"]["requestId"], "9");
    // The session stays open, and asked the user nothing.
    socket.send(load("10", "com.example.hello", "a")).unwrap();
    assert!(running.next().starts_with("asked "));
}

#[test]
fn a_developer_socket_past_the_connection_limit_is_turned_away() {
    let running = start();
    let mut open: Vec<Socket> = (0..MAX_CONNECTIONS).map(|_| running.connect()).collect();
    let url = format!(
        "ws://127.0.0.1:{}/developer?token={}",
        running.port(),
        running.token()
    );
    // The request is read before the 503, so the client reads the answer rather than a reset.
    for _ in 0..5 {
        match tungstenite::connect(url.as_str()) {
            Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 503),
            other => panic!("not answered 503: {other:?}"),
        }
    }
    // Nothing is answered before the request comes, so none of it is left unread.
    let mut slow = TcpStream::connect(running.listener.address()).unwrap();
    slow.set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    assert!(
        slow.read(&mut [0u8; 64]).is_err(),
        "answered before the request"
    );
    let host = format!("Host: 127.0.0.1:{}\r\n", running.port());
    let request = format!(
        "GET /developer?token={} HTTP/1.1\r\n{host}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        running.token()
    );
    slow.write_all(request.as_bytes()).unwrap();
    slow.set_read_timeout(Some(WAIT)).unwrap();
    let mut answer = String::new();
    slow.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");
    // One that sends nothing is answered once the short wait for its head runs out.
    let mut silent = TcpStream::connect(running.listener.address()).unwrap();
    let mut answer = String::new();
    silent.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");
    running.none();
    open.pop();
    let deadline = Instant::now() + WAIT;
    while tungstenite::connect(url.as_str()).is_err() {
        assert!(Instant::now() < deadline, "still turned away");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn stopping_leaves_a_developer_json_another_listener_wrote() {
    let folder = tempfile::tempdir().unwrap();
    let app = || {
        let (sender, _calls) = mpsc::channel();
        Arc::new(Fake(Mutex::new(sender)))
    };
    let first = Listener::start(folder.path(), app()).unwrap();
    let second = Listener::start(folder.path(), app()).unwrap();
    first.stop();
    let file = folder.path().join(FILE);
    let written: Json = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(written["port"], second.address().port());
    second.stop();
    assert!(!file.exists());
}

#[test]
fn a_denied_session_is_closed_and_loads_nothing() {
    let running = start();
    let mut socket = running.connect();
    socket.send(load("1", "com.example.hello", "a")).unwrap();
    let session = asked(&running);
    running
        .listener
        .answer(&session, "com.example.hello", false);
    assert_eq!(closed(&mut socket), "denied");
    assert_eq!(running.next(), format!("ended {session}"));
    running.none();
}

#[test]
fn a_session_that_disconnects_while_asking_ends_and_loads_nothing() {
    let running = start();
    let mut socket = running.connect();
    socket.send(load("1", "com.example.hello", "a")).unwrap();
    let session = asked(&running);
    drop(socket);
    assert_eq!(running.next(), format!("ended {session}"));
    // Answering it afterwards does nothing.
    running.listener.answer(&session, "com.example.hello", true);
    running.none();
}

#[test]
fn a_session_whose_connection_is_reset_ends_and_loads_nothing() {
    let running = start();
    let mut socket = running.connect();
    socket.send(load("1", "com.example.hello", "a")).unwrap();
    let session = asked(&running);
    // Closing with no linger resets the connection, so the session's read fails.
    if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
        socket2::SockRef::from(stream)
            .set_linger(Some(Duration::ZERO))
            .unwrap();
    }
    drop(socket);
    assert_eq!(running.next(), format!("ended {session}"));
    running.none();
}

#[test]
fn sessions_are_told_apart() {
    let running = start();
    let (mut one, mut two) = (running.connect(), running.connect());
    one.send(load("1", "com.example.one", "a")).unwrap();
    let first = asked(&running);
    two.send(load("1", "com.example.two", "b")).unwrap();
    let second = asked(&running);
    assert_ne!(first, second);
    running.listener.answer(&second, "com.example.two", true);
    assert_eq!(running.next(), "load b");
    assert_eq!(read(&mut two)["type"], "dev.load");
    running.listener.disconnect(&second);
    assert_eq!(closed(&mut two), "disconnected");
    assert_eq!(running.next(), "unload com.example.two");
    assert_eq!(running.next(), format!("ended {second}"));
    running.listener.answer(&first, "com.example.one", true);
    assert_eq!(running.next(), "load a");
    assert_eq!(read(&mut one)["type"], "dev.load");
}

#[test]
fn turning_the_connection_off_mid_load_closes_every_session_unloads_and_deletes_the_file() {
    let running = start();
    let (mut loaded, mut asking) = (running.connect(), running.connect());
    loaded.send(load("1", "com.example.hello", "a")).unwrap();
    let session = asked(&running);
    running.listener.answer(&session, "com.example.hello", true);
    assert_eq!(running.next(), "load a");
    asking.send(load("1", "com.example.other", "b")).unwrap();
    let other = asked(&running);
    running.listener.stop();
    assert!(!running.file().exists());
    assert_eq!(closed(&mut asking), "the developer connection turned off");
    let mut calls = [running.next(), running.next(), running.next()];
    calls.sort();
    let mut expected = [
        format!("ended {session}"),
        format!("ended {other}"),
        "unload com.example.hello".to_owned(),
    ];
    expected.sort();
    assert_eq!(calls, expected);
    // Stopping again, or dropping it, does nothing more.
    running.listener.stop();
    let deadline = Instant::now() + WAIT;
    while TcpStream::connect(running.listener.address()).is_ok() {
        assert!(Instant::now() < deadline, "still listening");
        std::thread::sleep(Duration::from_millis(20));
    }
    // A later listener's file, in the same folder, survives this one being dropped.
    fs::write(running.file(), "{}").unwrap();
    let file = running.file();
    drop(running.listener);
    assert!(file.exists());
}

#[test]
fn dropping_the_listener_stops_it() {
    let running = start();
    let file = running.file();
    drop(running.listener);
    assert!(!file.exists());
}

#[test]
fn a_bad_load_is_answered_and_the_session_stays_open() {
    let running = start();
    let mut socket = running.connect();
    socket
        .send(send(
            json!({ "v": 1, "id": "1", "type": "dev.load", "payload": { "bundle": 1 } }),
        ))
        .unwrap();
    let answer = read(&mut socket);
    assert_eq!(answer["type"], "error");
    assert_eq!(answer["payload"]["code"], "invalid-payload");
    assert_eq!(answer["payload"]["requestId"], "1");
    let bad = json!({ "manifest": { "id": "x" }, "bundle": "a" });
    socket
        .send(send(
            json!({ "v": 1, "id": "2", "type": "dev.load", "payload": bad }),
        ))
        .unwrap();
    let answer = read(&mut socket);
    assert_eq!(answer["payload"]["code"], "load-refused");
    assert_eq!(answer["payload"]["requestId"], "2");
    // Neither asked the user.
    running.none();
    socket
        .send(load("3", "com.example.hello", "refuse"))
        .unwrap();
    let session = asked(&running);
    running.listener.answer(&session, "com.example.hello", true);
    let answer = read(&mut socket);
    assert_eq!(answer["payload"]["code"], "load-refused");
    assert_eq!(answer["payload"]["message"], "the bundle threw");
    drop(socket);
    // A refused load left nothing to unload.
    assert_eq!(running.next(), format!("ended {session}"));
}

#[test]
fn a_load_a_newer_notcho_needs_names_the_engines_mismatch_before_an_unknown_value() {
    let running = start();
    let mut socket = running.connect();
    let refused = |socket: &mut Socket, engines: Json| {
        let mut manifest = manifest("com.example.hello", "Hello");
        manifest["category"] = json!("hologram");
        manifest["engines"]["notcho"] = engines;
        let payload = json!({ "manifest": manifest, "bundle": "a" });
        socket
            .send(send(
                json!({ "v": 1, "id": "1", "type": "dev.load", "payload": payload }),
            ))
            .unwrap();
        let answer = read(socket);
        assert_eq!(answer["payload"]["code"], "load-refused");
        answer["payload"]["message"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        refused(&mut socket, json!("^99.0.0")),
        "the manifest: com.example.hello needs notcho ^99.0.0; this is notcho 1.0.0"
    );
    // A range that includes this version, or one that can't be read, keeps the value's error.
    for engines in [json!("^1.0.0"), json!("not a range")] {
        let why = refused(&mut socket, engines);
        assert!(why.contains("hologram"), "{why}");
    }
    running.none();
}

#[test]
fn hello_is_answered_unknown_requests_too_and_other_unknowns_ignored() {
    let running = start();
    let mut socket = running.connect();
    socket
        .send(send(json!({ "v": 1, "type": "whatever", "payload": null })))
        .unwrap();
    socket
        .send(send(
            json!({ "v": 1, "type": "host.event", "payload": null }),
        ))
        .unwrap();
    socket.send(Message::Ping(vec![].into())).unwrap();
    socket
        .send(send(
            json!({ "v": 1, "id": "5", "type": "dev.profile", "payload": null }),
        ))
        .unwrap();
    let unknown = read(&mut socket);
    assert_eq!(unknown["payload"]["code"], "unknown-type");
    assert_eq!(unknown["payload"]["requestId"], "5");
    // A request it knows but doesn't serve is answered too; `cancel` never is.
    for kind in ["cancel", "test.grant"] {
        socket
            .send(send(
                json!({ "v": 1, "id": "6", "type": kind, "payload": null }),
            ))
            .unwrap();
    }
    let unserved = read(&mut socket);
    assert_eq!(unserved["payload"]["code"], "unserved-type");
    assert_eq!(unserved["payload"]["requestId"], "6");
    socket
        .send(send(
            json!({ "v": 1, "type": "hello", "payload": { "versions": [1, 2] } }),
        ))
        .unwrap();
    assert_eq!(
        read(&mut socket),
        json!({ "v": 1, "type": "hello", "payload": { "versions": [1] } })
    );
    socket
        .send(send(
            json!({ "v": 1, "type": "hello", "payload": { "versions": "1" } }),
        ))
        .unwrap();
    assert_eq!(read(&mut socket)["payload"]["code"], "invalid-payload");
    socket
        .send(send(
            json!({ "v": 1, "type": "hello", "payload": { "versions": [9] } }),
        ))
        .unwrap();
    assert_eq!(read(&mut socket)["payload"]["code"], "no-common-version");
    assert_eq!(closed(&mut socket), "malformed message");
}

#[test]
fn malformed_json_and_binary_messages_close_the_session() {
    let running = start();
    let mut socket = running.connect();
    socket.send(Message::text("{")).unwrap();
    assert_eq!(read(&mut socket)["payload"]["code"], "malformed");
    assert_eq!(closed(&mut socket), "malformed message");
    let mut socket = running.connect();
    socket.send(Message::binary(vec![1u8])).unwrap();
    assert_eq!(read(&mut socket)["payload"]["code"], "malformed");
    assert_eq!(closed(&mut socket), "malformed message");
}

#[test]
fn a_load_s_payload_brings_the_manifest_bundle_source_map_and_images() {
    let payload = json!({
        "manifest": manifest("com.example.hello", "Hello"), "bundle": "b", "sourceMap": "m",
        "assets": { "assets/a.png": "AAE=" }
    });
    let dev = dev_load(payload).unwrap();
    assert_eq!(
        serde_json::from_str::<Json>(&dev.code.manifest).unwrap(),
        manifest("com.example.hello", "Hello")
    );
    assert_eq!(dev.code.bundle, "b");
    assert_eq!(dev.code.source_map.as_deref(), Some("m"));
    assert_eq!(
        dev.assets,
        BTreeMap::from([("assets/a.png".to_owned(), vec![0u8, 1])])
    );
    assert!(!dev.restart, "a reload unless it asks for a restart");
    let plain = dev_load(json!({ "manifest": {}, "bundle": "b" })).unwrap();
    assert_eq!((plain.code.source_map, plain.assets.len()), (None, 0));
    let restart = dev_load(json!({ "manifest": {}, "bundle": "b", "restart": true })).unwrap();
    assert!(restart.restart);
    let bad = dev_load(json!({ "manifest": {}, "bundle": "b", "assets": { "a.png": "%" } }));
    assert!(bad.unwrap_err().starts_with("assets: a.png is not base64"));
}

// ---- Reports to the session that loaded a plugin (T-1604b) ----------------------------------------

/// Connects, loads `plugin` and has the user allow it; returns the socket, answered, and the
/// session id.
fn loaded(running: &Running, plugin: &str, bundle: &str) -> (Socket, String) {
    let mut socket = running.connect();
    socket.send(load("1", plugin, bundle)).unwrap();
    let session = asked(running);
    running.listener.answer(&session, plugin, true);
    assert_eq!(running.next(), format!("load {bundle}"));
    assert_eq!(read(&mut socket)["type"], "dev.load");
    (socket, session)
}

/// Reports a line from `plugin` and checks it is the next message `socket` hears: the router
/// sends reports in order, so nothing reported before reached `socket` either.
fn hears_next(running: &Running, socket: &mut Socket, plugin: &str) {
    running.listener.reporter().report(log(plugin, "marker"));
    let heard = read(socket);
    assert_eq!(heard["payload"]["message"], "marker", "{heard}");
}

fn log(plugin: &str, message: &str) -> Report {
    Report::Log(PluginLog {
        plugin: plugin.into(),
        level: LogLevel::Info,
        message: message.into(),
    })
}

#[test]
fn what_a_plugin_does_reaches_only_the_session_that_loaded_it() {
    let running = start();
    let (mut one, _) = loaded(&running, "com.example.hello", "a");
    let (mut two, _) = loaded(&running, "com.example.other", "b");
    let reporter = running.listener.reporter();
    let plugin = || "com.example.hello".to_owned();
    reporter.report(Report::Loaded(PluginLoaded {
        plugin: plugin(),
        version: "1.0.0".into(),
    }));
    reporter.report(log("com.example.hello", "hi"));
    reporter.report(Report::Error(PluginError {
        plugin: plugin(),
        message: "it crashed".into(),
    }));
    reporter.report(Report::Unloaded(PluginUnloaded { plugin: plugin() }));
    let heard: Vec<Json> = (0..4).map(|_| read(&mut one)).collect();
    assert_eq!(
        heard,
        [
            json!({ "v": 1, "type": "plugin.loaded", "payload": { "plugin": plugin(), "version": "1.0.0" } }),
            json!({ "v": 1, "type": "plugin.log", "payload": { "plugin": plugin(), "level": "info", "message": "hi" } }),
            json!({ "v": 1, "type": "plugin.error", "payload": { "plugin": plugin(), "message": "it crashed" } }),
            json!({ "v": 1, "type": "plugin.unloaded", "payload": { "plugin": plugin() } }),
        ]
    );
    hears_next(&running, &mut two, "com.example.other");
}

#[test]
fn a_report_about_a_plugin_no_session_loaded_goes_nowhere() {
    let running = start();
    let (mut socket, _) = loaded(&running, "com.example.hello", "a");
    let mut waiting = running.connect();
    waiting.send(load("1", "com.example.other", "b")).unwrap();
    let session = asked(&running);
    let reporter = running.listener.reporter();
    reporter.report(log("com.example.installed", "an installed plugin's line"));
    reporter.report(log("com.example.other", "asked about, not loaded"));
    hears_next(&running, &mut socket, "com.example.hello");
    // Anything sent to the waiting session would have come before its load's answer.
    running.listener.answer(&session, "com.example.other", true);
    assert_eq!(running.next(), "load b");
    assert_eq!(read(&mut waiting)["type"], "dev.load");
}

#[test]
fn a_reload_the_core_refuses_leaves_the_reports_with_the_session_that_loaded_it() {
    let running = start();
    let (mut one, _) = loaded(&running, "com.example.hello", "a");
    let mut two = running.connect();
    two.send(load("1", "com.example.hello", "refuse")).unwrap();
    let second = asked(&running);
    running.listener.answer(&second, "com.example.hello", true);
    assert_eq!(read(&mut two)["payload"]["code"], "load-refused");
    hears_next(&running, &mut one, "com.example.hello");
    two.send(load("2", "com.example.other", "b")).unwrap();
    let asked_again = running.next();
    assert!(asked_again.contains("com.example.other"), "{asked_again}");
    running.listener.answer(&second, "com.example.other", true);
    assert_eq!(running.next(), "load b");
    assert_eq!(read(&mut two)["id"], "2", "it heard nothing of the plugin");
}

#[test]
fn a_session_closed_while_its_load_is_queued_unloads_what_the_load_ran() {
    let running = start();
    let mut socket = running.connect();
    socket.send(load("1", "com.example.hello", "hold")).unwrap();
    let session = asked(&running);
    running.listener.answer(&session, "com.example.hello", true);
    assert_eq!(running.next(), "load hold");
    drop(socket);
    RELEASED.store(true, Ordering::SeqCst);
    assert_eq!(running.next(), "unload com.example.hello");
    assert_eq!(running.next(), format!("ended {session}"));
    // Its plugin's reports have no session left to go to.
    running
        .listener
        .reporter()
        .report(log("com.example.hello", "after the end"));
    let (mut later, _) = loaded(&running, "com.example.other", "b");
    hears_next(&running, &mut later, "com.example.other");
}
