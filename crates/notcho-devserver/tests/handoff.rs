//! The hosting handoff's channel (T-2304, spec §15.8) over real loopback sockets: the host's server
//! lets in only a `hello` with its token, and a guest's client elects through the shared folder,
//! registers, and registers again after a dropped connection, or hosts once the host is gone.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notcho_core::handoff::{App, HandoffFolder, HostLock};
use notcho_core::license::{prove_device, proven_device};
use notcho_core::signature::{DeveloperKey, PublicKey};
use notcho_devserver::handoff::{
    Client, FRAME_LIMIT, Guest, Host, PATIENCE, RETRY, Server, Side, ToGuest, new_token, proof,
};
use notcho_protocol::handoff::{
    DeviceProof, Grants, GuestApp, HostRecord, Join, LicensePage, MAX_REGISTER_BYTES, Register,
    Runtime, StorageWrite,
};
use notcho_protocol::permission::Permission;
use notcho_protocol::wire::{HostNotice, Severity};
use serde_json::{Map, Value as Json, json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;
const WAIT: Duration = Duration::from_secs(10);
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const NONCE: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

/// Records what the server hands the host, and what the client hands the guest app, in order.
struct Calls(Mutex<Sender<String>>);

impl Calls {
    fn record(&self, call: String) {
        _ = self.0.lock().unwrap().send(call);
    }
}

impl Host for Calls {
    fn register(&self, connection: u64, register: Register, device: Option<PublicKey>) {
        let grants = serde_json::to_string(&register.grants).unwrap();
        // The storage it hands over, when there is some.
        let storage = Some(Json::Object(register.storage))
            .filter(|s| s != &json!({}))
            .map(|s| format!(" {s}"))
            .unwrap_or_default();
        let license = (register.license.as_deref())
            .map(|l| format!(" license {l}"))
            .unwrap_or_default();
        // The device key the guest proved (NOT-543).
        let device = device
            .map(|key| format!(" device {}", key.fingerprint()))
            .unwrap_or_default();
        self.record(format!(
            "register {connection} {} {grants}{storage}{license}{device}",
            register.app.name
        ));
    }
    fn unregister(&self, connection: u64, plugin: String) {
        self.record(format!("unregister {connection} {plugin}"));
    }
    fn grants(&self, connection: u64, grants: Grants) {
        let granted = serde_json::to_string(&grants.granted).unwrap();
        let license = (grants.license.as_deref())
            .map(|l| format!(" license {l}"))
            .unwrap_or_default();
        self.record(format!(
            "grants {connection} {} {granted}{license}",
            grants.plugin
        ));
    }
    fn join(&self, connection: u64, join: Join) {
        self.record(format!(
            "join {connection} {} {}",
            join.app.name, join.runtime
        ));
    }
    fn disconnected(&self, connection: u64) {
        self.record(format!("disconnected {connection}"));
    }
}

impl Guest for Calls {
    fn hosting(&self, lock: HostLock) {
        self.record("hosting".into());
        // Held until the test is done with it, so the lock stays taken.
        HELD.lock().unwrap().push(lock);
    }
    fn storage(&self, write: StorageWrite) {
        self.record(format!(
            "storage {} {}",
            write.plugin,
            Json::Object(write.entries)
        ));
    }
    fn notice(&self, notice: HostNotice) {
        self.record(format!("notice {}", notice.message));
    }
    fn outdated(&self, notice: HostNotice) {
        self.record(format!("outdated {}", notice.message));
    }
    fn alone(&self, error: std::io::Error) {
        self.record(format!("alone {}", error.kind()));
    }
    fn reachable(&self, reachable: bool) {
        self.record(format!("reachable {reachable}"));
    }
    fn license(&self, page: LicensePage) {
        self.record(format!("license {} {}", page.plugin, page.restore));
    }
    fn device_proof(&self, nonce: &str) -> Option<DeviceProof> {
        Some(prove_device(&device(), nonce))
    }
}

/// The guest app's device key.
fn device() -> DeveloperKey {
    DeveloperKey::from_seed([4; 32])
}

/// How the host's record of a register ends when the guest proved [`device`].
fn proved() -> String {
    format!(" device {}", device().public().fingerprint())
}

static HELD: Mutex<Vec<HostLock>> = Mutex::new(Vec::new());

fn recorder() -> (Arc<Calls>, Receiver<String>) {
    let (sender, calls) = mpsc::channel();
    (Arc::new(Calls(Mutex::new(sender))), calls)
}

fn next(calls: &Receiver<String>) -> String {
    calls.recv_timeout(WAIT).expect("a call")
}

fn none(calls: &Receiver<String>) {
    let call = calls.recv_timeout(Duration::from_millis(400));
    assert!(call.is_err(), "unexpected {call:?}");
}

fn server() -> (Server, Receiver<String>) {
    let (host, calls) = recorder();
    (Server::start(TOKEN, host).unwrap(), calls)
}

fn connect(port: u16) -> Socket {
    let url = format!("ws://127.0.0.1:{port}/handoff");
    let (socket, _) = tungstenite::connect(url).unwrap();
    if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
        stream.set_read_timeout(Some(WAIT)).unwrap();
    }
    socket
}

fn send(socket: &mut Socket, kind: &str, payload: Json) {
    let text = json!({ "v": 1, "type": kind, "payload": payload }).to_string();
    socket.send(Message::text(text)).unwrap();
}

fn read(socket: &mut Socket) -> Json {
    loop {
        match socket.read().unwrap() {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Close(frame) => panic!("closed: {frame:?}"),
            _ => {}
        }
    }
}

/// The reason the socket closed with.
fn closed(socket: &mut Socket) -> String {
    loop {
        match socket.read() {
            Ok(Message::Close(frame)) => {
                return frame.map(|f| f.reason.to_string()).unwrap_or_default();
            }
            Ok(_) => {}
            Err(e) => return e.to_string(),
        }
    }
}

/// A guest's `hello`, proving it knows `token` for [`NONCE`].
fn hello(token: &str) -> Json {
    json!({ "versions": [1], "nonce": NONCE, "proof": proof(token, Side::Guest, NONCE) })
}

/// A guest connection past its `hello`.
fn greeted(port: u16) -> Socket {
    let mut socket = connect(port);
    send(&mut socket, "hello", hello(TOKEN));
    assert_eq!(read(&mut socket)["type"], "hello");
    socket
}

#[test]
fn a_proof_is_hmac_sha256_keyed_by_the_token_over_its_side_and_the_nonce() {
    // `printf 'notcho-handoff-guest\n<nonce>' | openssl dgst -sha256 -hmac <token>`
    assert_eq!(
        proof(TOKEN, Side::Guest, NONCE),
        "d5facdcc7c7f6ff0a136cb884af7a33fbfc99c611ecbb2b82876329fce286588"
    );
    assert_eq!(
        proof(TOKEN, Side::Host, NONCE),
        "61b7fac49effc071571cde779c8e62bdc26429b7127765dfe9c865d20c1199f9"
    );
}

#[test]
fn the_hosts_hello_proves_it_knows_the_token_for_the_guests_nonce() {
    let (server, _calls) = server();
    let mut socket = connect(server.port());
    send(&mut socket, "hello", hello(TOKEN));
    let reply = read(&mut socket);
    assert_eq!(reply["type"], "hello");
    assert_eq!(reply["payload"]["versions"], json!([1]));
    assert_eq!(
        reply["payload"]["proof"],
        json!(proof(TOKEN, Side::Host, NONCE))
    );
    // And a fresh nonce of its own, for the guest to prove its device key with (NOT-543).
    let nonce = reply["payload"]["nonce"].as_str().unwrap().to_owned();
    assert!(notcho_protocol::handoff::is_token(&nonce), "{nonce}");
    let mut again = connect(server.port());
    send(&mut again, "hello", hello(TOKEN));
    assert_ne!(read(&mut again)["payload"]["nonce"], json!(nonce));
}

#[test]
fn a_register_s_device_key_counts_only_when_proved_for_this_connection_s_nonce() {
    // NOT-543: a guest app's token runs on the host only for a device key the guest holds.
    let (server, calls) = server();
    let mut socket = connect(server.port());
    send(&mut socket, "hello", hello(TOKEN));
    let reply = read(&mut socket);
    let nonce = reply["payload"]["nonce"].as_str().unwrap().to_owned();
    let with = |device: Option<DeviceProof>| {
        let mut register = register("Pomodoro");
        register.device = device;
        serde_json::to_value(register).unwrap()
    };
    send(
        &mut socket,
        "handoff.register",
        with(Some(prove_device(&device(), &nonce))),
    );
    assert!(next(&calls).ends_with(&format!("[\"storage\"]{}", proved())));
    // A proof for another nonce (the guest's own, say, or an earlier connection's) is none.
    send(
        &mut socket,
        "handoff.register",
        with(Some(prove_device(&device(), NONCE))),
    );
    assert!(next(&calls).ends_with("[\"storage\"]"));
    // An older guest proves none.
    send(&mut socket, "handoff.register", with(None));
    assert!(next(&calls).ends_with("[\"storage\"]"));
    let key = proven_device(&prove_device(&device(), &nonce), &nonce);
    assert_eq!(key, Some(device().public()));
}

fn register(name: &str) -> Register {
    Register {
        package: "UEsFBg==".into(),
        grants: vec![Permission::Storage],
        storage: Map::new(),
        app: GuestApp {
            name: name.into(),
            bundle_id: format!("dev.example.{name}"),
            icon: None,
        },
        runtime: "1.0.0".into(),
        abi: 1,
        license: None,
        device: None,
    }
}

fn register_json(name: &str) -> Json {
    serde_json::to_value(register(name)).unwrap()
}

#[test]
fn a_guest_with_the_token_registers_unregisters_and_changes_grants_and_its_close_is_told() {
    let (server, calls) = server();
    let mut socket = greeted(server.port());
    send(&mut socket, "handoff.register", register_json("Pomodoro"));
    let registered = next(&calls);
    let connection = registered.split(' ').nth(1).unwrap().to_owned();
    assert_eq!(
        registered,
        format!("register {connection} Pomodoro [\"storage\"]")
    );
    send(
        &mut socket,
        "handoff.grants",
        json!({ "plugin": "dev.example.p", "granted": [] }),
    );
    assert_eq!(
        next(&calls),
        format!("grants {connection} dev.example.p []")
    );
    send(
        &mut socket,
        "handoff.unregister",
        json!({ "plugin": "dev.example.p" }),
    );
    assert_eq!(
        next(&calls),
        format!("unregister {connection} dev.example.p")
    );
    socket.close(None).unwrap();
    assert_eq!(next(&calls), format!("disconnected {connection}"));
}

#[test]
fn a_hello_with_a_wrong_or_missing_token_is_closed_and_the_host_hears_nothing() {
    let (server, calls) = server();
    let wrong = TOKEN.replace('0', "1");
    // The token itself, as a proof, proves nothing, and the host's proof isn't a guest's.
    for hello in [
        hello(&wrong),
        json!({ "versions": [1], "token": TOKEN }),
        json!({ "versions": [1], "nonce": NONCE, "proof": TOKEN }),
        json!({ "versions": [1], "nonce": NONCE, "proof": proof(TOKEN, Side::Host, NONCE) }),
        json!({ "versions": [1], "proof": proof(TOKEN, Side::Guest, NONCE) }),
        json!({ "versions": [1], "nonce": NONCE }),
    ] {
        let mut socket = connect(server.port());
        send(&mut socket, "hello", hello);
        assert_eq!(closed(&mut socket), "wrong token");
    }
    none(&calls);
}

#[test]
fn a_message_before_hello_or_a_hello_sharing_no_version_is_closed() {
    let (server, calls) = server();
    let mut socket = connect(server.port());
    send(&mut socket, "handoff.register", register_json("Pomodoro"));
    assert_eq!(closed(&mut socket), "hello first");
    let mut socket = connect(server.port());
    socket.send(Message::binary(vec![1])).unwrap();
    assert_eq!(closed(&mut socket), "hello first");
    let mut socket = connect(server.port());
    let mut versions = hello(TOKEN);
    versions["versions"] = json!([99]);
    send(&mut socket, "hello", versions);
    assert_eq!(closed(&mut socket), "no common version");
    none(&calls);
}

#[test]
fn the_socket_is_only_at_its_path_on_loopback_and_never_for_a_browser() {
    let (server, _calls) = server();
    let status = |target: &str, headers: &str| {
        let mut stream = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
        let request = format!(
            "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{headers}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
            server.port()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response.lines().next().unwrap_or_default().to_owned()
    };
    assert_eq!(status("/ws", ""), "HTTP/1.1 404 Not Found");
    assert_eq!(
        status("/handoff", "Origin: https://evil.example\r\n"),
        "HTTP/1.1 403 Forbidden"
    );
    // A connection that ends before its head, or before its hello, is just dropped.
    drop(TcpStream::connect(("127.0.0.1", server.port())).unwrap());
    drop(connect(server.port()));
    std::thread::sleep(Duration::from_millis(200));
}

#[test]
fn what_the_host_sends_reads_back_and_anything_else_is_nothing() {
    let notice = HostNotice {
        severity: Severity::Info,
        plugin: Some("p".into()),
        message: "m".into(),
    };
    let write = StorageWrite {
        plugin: "p".into(),
        entries: Map::new(),
    };
    let page = LicensePage {
        plugin: "p".into(),
        restore: true,
    };
    for message in [
        ToGuest::Yield,
        ToGuest::License(page),
        ToGuest::Outdated(notice.clone()),
        ToGuest::Notice(notice),
        ToGuest::Storage(write),
    ] {
        assert_eq!(ToGuest::parse(&message.envelope()), Some(message));
    }
    for text in [
        "{",
        r#"{"v":1,"type":"hello","payload":{"versions":[1]}}"#,
        r#"{"v":1,"type":"handoff.storage","payload":{}}"#,
        r#"{"v":1,"type":"handoff.notice","payload":{}}"#,
        r#"{"v":1,"type":"handoff.outdated","payload":{}}"#,
        r#"{"v":1,"type":"handoff.license","payload":{}}"#,
    ] {
        assert_eq!(ToGuest::parse(text), None, "{text}");
    }
}

#[test]
fn bad_payloads_and_unserved_requests_are_answered_and_the_connection_stays_open() {
    let (server, calls) = server();
    let mut socket = greeted(server.port());
    send(&mut socket, "handoff.register", json!({ "package": 1 }));
    assert_eq!(read(&mut socket)["payload"]["code"], "invalid-payload");
    send(&mut socket, "handoff.join", json!({ "runtime": 1 }));
    assert_eq!(read(&mut socket)["payload"]["code"], "invalid-payload");
    let request = json!({ "v": 1, "id": "7", "type": "dev.load", "payload": {} });
    socket.send(Message::text(request.to_string())).unwrap();
    let answer = read(&mut socket);
    assert_eq!(answer["payload"]["code"], "unserved-type");
    assert_eq!(answer["payload"]["requestId"], "7");
    send(&mut socket, "plugin.loaded", json!({}));
    send(&mut socket, "future.message", json!({}));
    send(&mut socket, "handoff.register", register_json("Again"));
    assert!(next(&calls).ends_with("Again [\"storage\"]"));
}

#[test]
fn malformed_json_and_binary_messages_close_the_connection() {
    let (server, _calls) = server();
    for message in [Message::text("{"), Message::binary(vec![1])] {
        let mut socket = greeted(server.port());
        socket.send(message).unwrap();
        assert_eq!(read(&mut socket)["payload"]["code"], "malformed");
        assert_eq!(closed(&mut socket), "malformed message");
    }
}

#[test]
fn a_register_over_its_cap_is_answered_too_large_and_one_over_the_frame_limit_closes() {
    let (server, calls) = server();
    let mut socket = greeted(server.port());
    let mut over = register_json("Big");
    over["package"] = "A".repeat(MAX_REGISTER_BYTES).into();
    send(&mut socket, "handoff.register", over);
    assert_eq!(read(&mut socket)["payload"]["code"], "too-large");
    let mut huge = register_json("Huge");
    huge["package"] = "A".repeat(FRAME_LIMIT).into();
    send(&mut socket, "handoff.register", huge);
    assert_eq!(closed(&mut socket), "message too large");
    let disconnected = next(&calls);
    assert!(disconnected.starts_with("disconnected"), "{disconnected}");
}

#[test]
fn the_host_sends_storage_notices_and_yield_to_one_connection() {
    let (server, calls) = server();
    let mut socket = greeted(server.port());
    send(&mut socket, "handoff.register", register_json("Pomodoro"));
    let connection: u64 = next(&calls).split(' ').nth(1).unwrap().parse().unwrap();
    let mut entries = Map::new();
    entries.insert("count".into(), json!(3));
    let write = StorageWrite {
        plugin: "dev.example.p".into(),
        entries,
    };
    server.send(connection, &ToGuest::Storage(write));
    let storage = read(&mut socket);
    assert_eq!(storage["type"], "handoff.storage");
    assert_eq!(storage["payload"]["entries"]["count"], 3);
    let notice = HostNotice {
        severity: Severity::Error,
        plugin: None,
        message: "no".into(),
    };
    server.send(connection, &ToGuest::Notice(notice.clone()));
    assert_eq!(read(&mut socket)["payload"]["message"], "no");
    server.send(connection, &ToGuest::Outdated(notice));
    assert_eq!(read(&mut socket)["type"], "handoff.outdated");
    server.send(connection, &ToGuest::Yield);
    assert_eq!(read(&mut socket)["type"], "handoff.yield");
    // One that closed ignores it.
    server.send(connection + 1000, &ToGuest::Yield);
}

#[test]
fn a_yield_sent_as_the_server_stops_still_reaches_the_guest() {
    let (server, calls) = server();
    let mut socket = greeted(server.port());
    send(&mut socket, "handoff.register", register_json("Pomodoro"));
    let connection: u64 = next(&calls).split(' ').nth(1).unwrap().parse().unwrap();
    // The host steps down: it tells the guest, then stops its server at once.
    server.send(connection, &ToGuest::Yield);
    drop(server);
    assert_eq!(read(&mut socket)["type"], "handoff.yield");
    assert_eq!(closed(&mut socket), "the host stopped");
}

#[test]
fn stopping_the_server_closes_every_connection() {
    let (server, calls) = server();
    let mut socket = greeted(server.port());
    drop(server);
    assert_eq!(closed(&mut socket), "the host stopped");
    assert!(next(&calls).starts_with("disconnected"));
}

/// The shared folder in a fresh temporary directory, and an app of runtime 1.0.0.
fn folder() -> (tempfile::TempDir, HandoffFolder) {
    let dir = tempfile::Builder::new()
        .prefix("notcho handoff")
        .tempdir()
        .unwrap();
    let folder = HandoffFolder::new(dir.path().join("dev.notchonotcho.handoff"));
    (dir, folder)
}

fn app(version: &str) -> App {
    App::new(Runtime::new(version, 1).unwrap(), "dev.example.guest")
}

/// A host holding the lock, with its server named in `host.json`.
fn host(folder: &HandoffFolder) -> (HostLock, Server, Receiver<String>) {
    let lock = folder.try_lock().unwrap().unwrap();
    let (server, calls) = server();
    write_record(folder, &lock, server.port(), TOKEN);
    (lock, server, calls)
}

fn write_record(folder: &HandoffFolder, lock: &HostLock, port: u16, token: &str) {
    let record = HostRecord {
        port,
        token: token.into(),
        runtime: "1.0.0".into(),
        abi: 1,
        bundle_id: "dev.example.host".into(),
        pid: 1,
    };
    folder.write_record(lock, &record).unwrap();
}

#[test]
fn an_app_that_wins_the_lock_hosts() {
    let (_dir, folder) = folder();
    let (guest, calls) = recorder();
    let _client = Client::start(folder.clone(), app("1.0.0"), guest);
    assert_eq!(next(&calls), "hosting");
    assert!(
        folder.try_lock().unwrap().is_none(),
        "the app holds the lock"
    );
    HELD.lock().unwrap().clear();
}

#[test]
fn a_guest_registers_hears_storage_and_notices_changes_grants_and_unregisters_on_stop() {
    let (_dir, folder) = folder();
    let (_lock, server, host_calls) = host(&folder);
    let (guest, calls) = recorder();
    let client = Client::start(folder.clone(), app("1.0.0"), guest);
    // Connected before it has a plugin to hand over: it registers once it has one.
    none(&host_calls);
    client.register("dev.example.p", register("Pomodoro"));
    let registered = next(&host_calls);
    let connection: u64 = registered.split(' ').nth(1).unwrap().parse().unwrap();
    // With its device key, proved for the host's nonce (NOT-543).
    assert_eq!(
        registered,
        format!("register {connection} Pomodoro [\"storage\"]{}", proved())
    );
    let mut entries = Map::new();
    entries.insert("count".into(), json!(1));
    let write = StorageWrite {
        plugin: "dev.example.p".into(),
        entries,
    };
    server.send(connection, &ToGuest::Storage(write));
    assert_eq!(next(&calls), r#"storage dev.example.p {"count":1}"#);
    let notice = HostNotice {
        severity: Severity::Error,
        plugin: None,
        message: "refused".into(),
    };
    server.send(connection, &ToGuest::Notice(notice));
    assert_eq!(next(&calls), "notice refused");
    // The user chose Buy… for the guest's plugin on the host (NOT-540).
    let page = LicensePage {
        plugin: "dev.example.p".into(),
        restore: false,
    };
    server.send(connection, &ToGuest::License(page));
    assert_eq!(next(&calls), "license dev.example.p false");
    // Another plugin's grants aren't this client's to send.
    client.grants(Grants {
        plugin: "dev.example.other".into(),
        granted: vec![],
        license: None,
    });
    client.grants(Grants {
        plugin: "dev.example.p".into(),
        granted: vec![],
        license: None,
    });
    assert_eq!(
        next(&host_calls),
        format!("grants {connection} dev.example.p []")
    );
    // A register again replaces the plugin: an update for the host.
    client.register("dev.example.p", register("Pomodoro2"));
    assert!(next(&host_calls).ends_with(&format!("Pomodoro2 [\"storage\"]{}", proved())));
    client.stop();
    assert_eq!(
        next(&host_calls),
        format!("unregister {connection} dev.example.p")
    );
    assert_eq!(next(&host_calls), format!("disconnected {connection}"));
    none(&calls);
}

#[test]
fn a_dropped_connection_reconnects_and_registers_again_with_the_latest_grants() {
    let (_dir, folder) = folder();
    let (lock, server, host_calls) = host(&folder);
    let (guest, calls) = recorder();
    let client = Client::start(folder.clone(), app("1.0.0"), guest);
    // Grants before any register are nothing to send.
    client.grants(Grants {
        plugin: "dev.example.p".into(),
        granted: vec![],
        license: None,
    });
    client.register("dev.example.p", register("Pomodoro"));
    let connection: u64 = next(&host_calls)
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    // Its license token came (NOT-537): told with the grants, and kept for the next register.
    client.grants(Grants {
        plugin: "dev.example.p".into(),
        granted: vec![],
        license: Some("{}".into()),
    });
    assert!(next(&host_calls).ends_with("[] license {}"));
    // The host commits a write, which the guest keeps; another plugin's isn't the guest's.
    let write = |plugin: &str, count: i32| {
        let mut entries = Map::new();
        entries.insert("count".into(), json!(count));
        ToGuest::Storage(StorageWrite {
            plugin: plugin.into(),
            entries,
        })
    };
    server.send(connection, &write("dev.example.p", 2));
    assert!(next(&calls).starts_with("storage dev.example.p"));
    server.send(connection, &write("dev.example.other", 9));
    assert!(next(&calls).starts_with("storage dev.example.other"));
    // The host's server restarts on another port while it keeps the lock.
    drop(server);
    assert!(next(&host_calls).starts_with("disconnected"));
    let (server, host_calls) = self::server();
    write_record(&folder, &lock, server.port(), TOKEN);
    // The register again carries the storage the guest has now, not what it first sent.
    // Its device key proved again, for the new connection's nonce.
    let again = format!(r#"Pomodoro [] {{"count":2}} license {{}}{}"#, proved());
    assert!(next(&host_calls).ends_with(&again));
    // Dropping the client takes the plugin back too.
    drop(client);
    assert!(next(&host_calls).starts_with("unregister"));
    none(&calls);
}

#[test]
fn a_guest_takes_over_when_the_host_dies_or_yields() {
    let (_dir, folder) = folder();
    let (lock, server, host_calls) = host(&folder);
    let (guest, calls) = recorder();
    let client = Client::start(folder.clone(), app("1.0.0"), guest);
    client.register("dev.example.p", register("Pomodoro"));
    let connection: u64 = next(&host_calls)
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    // The host yields: it tells the guest, then releases the lock.
    server.send(connection, &ToGuest::Yield);
    drop(lock);
    assert_eq!(next(&calls), "hosting");
    HELD.lock().unwrap().clear();
    // A second guest takes over from a host that crashed: the lock and the server go at once.
    let (lock, server, host_calls) = host(&folder);
    let (guest, calls) = recorder();
    let _client = Client::start(folder.clone(), app("1.0.0"), guest);
    _client.register("dev.example.q", register("Timer"));
    assert!(next(&host_calls).starts_with("register"));
    drop((lock, server));
    assert_eq!(next(&calls), "hosting");
    HELD.lock().unwrap().clear();
}

#[test]
fn a_guest_waits_for_a_record_and_keeps_trying_a_stale_token_until_it_is_right() {
    let (_dir, folder) = folder();
    let lock = folder.try_lock().unwrap().unwrap();
    let (server, host_calls) = server();
    let (guest, calls) = recorder();
    let client = Client::start(folder.clone(), app("1.0.0"), guest);
    // A host still starting has no record yet: the guest waits, and its grants wait with it.
    client.register("dev.example.p", register("Pomodoro"));
    client.grants(Grants {
        plugin: "dev.example.p".into(),
        granted: vec![],
        license: None,
    });
    none(&host_calls);
    write_record(&folder, &lock, server.port(), &TOKEN.replace('a', "b"));
    none(&host_calls);
    write_record(&folder, &lock, server.port(), TOKEN);
    assert!(next(&host_calls).ends_with(&format!("Pomodoro []{}", proved())));
    none(&calls);
}

#[test]
fn a_newer_major_host_tells_the_guest_to_update_once_and_a_stopped_client_never_hosts() {
    let (_dir, folder) = folder();
    let (lock, _server, host_calls) = host(&folder);
    let (guest, calls) = recorder();
    let client = Client::start(folder.clone(), app("0.9.0"), guest);
    assert_eq!(
        next(&calls),
        "outdated notcho 0.9.0 can't share the notch with notcho 1.0.0"
    );
    // A host it doesn't connect to, but one that draws: past its patience it isn't told it
    // reaches no host.
    std::thread::sleep(RETRY * PATIENCE);
    none(&calls);
    none(&host_calls);
    client.stop();
    drop(lock);
    none(&calls);
}

#[test]
fn a_guest_drawing_alone_stops_before_it_hears_a_newer_major_host_wants_it_to_update() {
    // Past its patience the guest draws alone; then a newer major version names itself.
    let (_dir, folder) = folder();
    let lock = folder.try_lock().unwrap().unwrap();
    let (guest, calls) = recorder();
    let client = Client::start(folder.clone(), app("0.9.0"), guest);
    assert_eq!(next(&calls), "reachable false");
    let (server, _host_calls) = server();
    write_record(&folder, &lock, server.port(), TOKEN);
    // It leaves the notch to the host first (an outdated app shows nothing), then is told.
    assert_eq!(next(&calls), "reachable true");
    assert_eq!(
        next(&calls),
        "outdated notcho 0.9.0 can't share the notch with notcho 1.0.0"
    );
    none(&calls);
    client.stop();
}

#[test]
fn a_guest_of_a_newer_major_version_still_registers_so_the_older_host_learns_to_update() {
    let (_dir, folder) = folder();
    let (_lock, _server, host_calls) = host(&folder);
    let (guest, _calls) = recorder();
    let client = Client::start(folder.clone(), app("2.0.0"), guest);
    client.register("dev.example.p", register("Pomodoro"));
    assert!(next(&host_calls).ends_with(&format!("Pomodoro [\"storage\"]{}", proved())));
}

fn join(name: &str) -> Join {
    Join {
        app: GuestApp {
            name: name.into(),
            bundle_id: "dev.example.notcho".into(),
            icon: None,
        },
        runtime: "1.3.0".into(),
        abi: 1,
    }
}

#[test]
fn notcho_app_joins_on_every_connection_and_hears_it_is_outdated() {
    let (_dir, folder) = folder();
    let (lock, server, host_calls) = host(&folder);
    let (guest, calls) = recorder();
    let client = Client::start(folder.clone(), app("1.3.0"), guest);
    client.join(join("notcho"));
    let joined = next(&host_calls);
    let connection: u64 = joined.split(' ').nth(1).unwrap().parse().unwrap();
    assert_eq!(joined, format!("join {connection} notcho 1.3.0"));
    // Joined again while connected (a later runtime): sent at once.
    client.join(join("notcho again"));
    assert_eq!(
        next(&host_calls),
        format!("join {connection} notcho again 1.3.0")
    );
    let notice = HostNotice {
        severity: Severity::Warning,
        plugin: None,
        message: "update notcho".into(),
    };
    server.send(connection, &ToGuest::Outdated(notice));
    assert_eq!(next(&calls), "outdated update notcho");
    // The host's server restarts: it joins again. With no plugin, stopping unregisters nothing.
    drop(server);
    assert!(next(&host_calls).starts_with("disconnected"));
    let (server, host_calls) = self::server();
    write_record(&folder, &lock, server.port(), TOKEN);
    assert!(next(&host_calls).ends_with("notcho again 1.3.0"));
    client.stop();
    assert!(next(&host_calls).starts_with("disconnected"));
}

/// A host at `host.json`'s port that answers each guest's `hello` with `reply` made from the
/// guest's nonce, and hands back what each guest sent, its `hello` first.
fn impostor(folder: &HandoffFolder, reply: fn(&str) -> Json) -> (HostLock, Receiver<Vec<Json>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let lock = folder.try_lock().unwrap().unwrap();
    write_record(folder, &lock, listener.local_addr().unwrap().port(), TOKEN);
    let (sender, heard) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_millis(600)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let mut sent = Vec::new();
            while let Ok(Message::Text(text)) = socket.read() {
                let message: Json = serde_json::from_str(&text).unwrap();
                if message["type"] == "hello" {
                    let nonce = message["payload"]["nonce"].as_str().unwrap_or_default();
                    let answer = json!({ "v": 1, "type": "hello", "payload": reply(nonce) });
                    socket.send(Message::text(answer.to_string())).unwrap();
                }
                sent.push(message);
            }
            if sender.send(sent).is_err() {
                return;
            }
        }
    });
    (lock, heard)
}

#[test]
fn a_guest_never_sends_the_token_and_refuses_a_host_that_cannot_prove_it() {
    let replies: [fn(&str) -> Json; 3] = [
        |_| json!({ "versions": [1] }),
        |nonce| json!({ "versions": [1], "proof": proof(&TOKEN.replace('0', "1"), Side::Host, nonce) }),
        // The guest's own proof, sent back, isn't the host's.
        |nonce| json!({ "versions": [1], "proof": proof(TOKEN, Side::Guest, nonce) }),
    ];
    for reply in replies {
        let (_dir, folder) = folder();
        let (_lock, heard) = impostor(&folder, reply);
        let (guest, calls) = recorder();
        let client = Client::start(folder.clone(), app("1.0.0"), guest);
        client.register("dev.example.p", register("Pomodoro"));
        // It tries again, and each time it sends its hello and nothing more.
        for _ in 0..2 {
            let sent = heard.recv_timeout(WAIT).unwrap();
            assert_eq!(sent.len(), 1, "{sent:?}");
            let hello = &sent[0]["payload"];
            assert!(hello.get("token").is_none(), "{hello}");
            let nonce = hello["nonce"].as_str().unwrap();
            assert!(notcho_protocol::handoff::is_token(nonce), "{nonce}");
            assert_eq!(hello["proof"], json!(proof(TOKEN, Side::Guest, nonce)));
        }
        client.stop();
        none(&calls);
    }
}

#[test]
fn a_guest_proves_its_device_key_only_to_a_host_that_sent_a_nonce() {
    // NOT-543: an older host sends none, and checks no device key.
    let replies: [fn(&str) -> Json; 2] = [
        |nonce| json!({ "versions": [1], "proof": proof(TOKEN, Side::Host, nonce) }),
        |nonce| json!({ "versions": [1], "proof": proof(TOKEN, Side::Host, nonce), "nonce": NONCE }),
    ];
    for (reply, proves) in replies.into_iter().zip([false, true]) {
        let (_dir, folder) = folder();
        let (_lock, heard) = impostor(&folder, reply);
        let (guest, _calls) = recorder();
        let client = Client::start(folder.clone(), app("1.0.0"), guest);
        client.register("dev.example.p", register("Pomodoro"));
        let sent = heard.recv_timeout(WAIT).unwrap();
        let register = &sent[1]["payload"];
        assert_eq!(sent[1]["type"], "handoff.register");
        let device = register.get("device").cloned();
        let device = device.map(|d| serde_json::from_value::<DeviceProof>(d).unwrap());
        assert_eq!(device.is_some(), proves, "{register}");
        if let Some(device) = device {
            assert_eq!(proven_device(&device, NONCE), Some(self::device().public()));
        }
        client.stop();
    }
}

#[test]
fn a_guest_that_keeps_failing_to_reach_its_host_says_so_once_a_streak() {
    let (_dir, folder) = folder();
    let (lock, heard) = impostor(&folder, |_| json!({ "versions": [1] }));
    let (guest, calls) = recorder();
    let client = Client::start(folder.clone(), app("1.0.0"), guest);
    client.register("dev.example.p", register("Pomodoro"));
    // Quiet through the tries before its patience runs out, told once, then quiet again however
    // long it keeps trying.
    for _ in 1..PATIENCE {
        heard.recv_timeout(WAIT).unwrap();
    }
    assert!(calls.try_recv().is_err(), "told too soon");
    for _ in 0..PATIENCE {
        heard.recv_timeout(WAIT).unwrap();
    }
    assert_eq!(next(&calls), "reachable false");
    none(&calls);
    // A host that proves it ends the streak, and is told: one that dies after it (its port
    // refuses) and isn't replaced starts a new one, told again.
    let (server, host_calls) = server();
    write_record(&folder, &lock, server.port(), TOKEN);
    assert!(next(&host_calls).starts_with("register"));
    assert_eq!(next(&calls), "reachable true");
    drop(server);
    assert_eq!(next(&calls), "reachable false");
    none(&calls);
    client.stop();
}

#[test]
fn a_guest_whose_lock_holder_never_writes_a_record_is_told_it_reaches_no_host() {
    // Another app holds the lock (stuck, or not one that writes `host.json`).
    let (_dir, folder) = folder();
    let lock = folder.try_lock().unwrap().unwrap();
    let (guest, calls) = recorder();
    let client = Client::start(folder.clone(), app("1.0.0"), guest);
    client.register("dev.example.p", register("Pomodoro"));
    // Not at once: a host that is starting writes its record within moments.
    none(&calls);
    assert_eq!(next(&calls), "reachable false");
    none(&calls);
    // The record comes after all: the guest reaches the host, and is told so once.
    let (server, host_calls) = server();
    write_record(&folder, &lock, server.port(), TOKEN);
    assert!(next(&host_calls).starts_with("register"));
    assert_eq!(next(&calls), "reachable true");
    none(&calls);
    client.stop();
}

#[test]
fn a_folder_that_cannot_be_used_is_told_and_the_app_hosts_alone() {
    // The folder can't be made: a file is where it goes.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("file"), "").unwrap();
    let folder = HandoffFolder::new(dir.path().join("file").join("handoff"));
    let (guest, calls) = recorder();
    let _client = Client::start(folder, app("1.0.0"), guest);
    assert!(next(&calls).starts_with("alone "));
    // It stops: it neither tells it again nor elects.
    none(&calls);
    // Another app holds the lock, but `host.json` can't be read.
    let (_dir, folder) = self::folder();
    let _lock = folder.try_lock().unwrap().unwrap();
    std::fs::create_dir(folder.dir().join("host.json")).unwrap();
    let (guest, calls) = recorder();
    let _client = Client::start(folder, app("1.0.0"), guest);
    assert!(next(&calls).starts_with("alone "));
    none(&calls);
}

#[test]
fn tokens_are_fresh_and_valid_for_host_json() {
    let (a, b) = (new_token().unwrap(), new_token().unwrap());
    assert!(notcho_protocol::handoff::is_token(&a), "{a}");
    assert_ne!(a, b);
}
