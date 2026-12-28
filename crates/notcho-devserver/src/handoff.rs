//! The hosting handoff's loopback channel (spec §15.8, ADR 0030). The host's [`Server`] listens on
//! `127.0.0.1` at [`HANDOFF_PATH`], lets in a guest app only once its `hello` proves it knows the
//! token `host.json` names, proves it knows it in return, and hands what it sends (`handoff.register`, `handoff.unregister`,
//! `handoff.grants`, `handoff.join`) to the [`Host`]; it sends back `handoff.storage`, `handoff.notice`,
//! `handoff.outdated`, `handoff.license` and `handoff.yield`. A guest's [`Client`] elects through the shared
//! [`HandoffFolder`]: it hosts once it wins `host.lock`, and otherwise registers its plugin (or
//! joins, as notcho.app) with the host `host.json` names, again after each dropped connection,
//! until it stops.

use std::collections::HashMap;
use std::io::{self, ErrorKind, Read};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use notcho_core::handoff::{App, HandoffFolder, HostLock, Step, elect, token};
use notcho_core::l10n;
use notcho_core::license::proven_device;
use notcho_core::signature::PublicKey;
use notcho_protocol::handoff::{
    DeviceProof, Grants, HandoffHello, HostRecord, Join, LicensePage, MAX_REGISTER_BYTES, Register,
    StorageWrite, Unregister, Yield,
};
use notcho_protocol::wire::{
    Envelope, HostNotice, Incoming, MAX_MESSAGE_BYTES, MessageType, PROTOCOL_VERSIONS, Severity,
    WireError, negotiate, request_id, unserved,
};
use serde::de::DeserializeOwned;
use serde_json::Value as Json;
use sha2::Sha256;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use crate::bind::bind_loopback;
use crate::gate::{Gate, HANDOFF_PATH, same};
use crate::inbound::{Answer, answer};
use crate::link::envelope;
use crate::pumped::Pumped;
use crate::server::{HEAD_TIMEOUT, POLL, close, read_head, respond, upgrade};

/// The most bytes a handoff socket reads as one message: a `handoff.register` at its cap and then
/// some, so one just over it is read and answered `too-large`.
pub const FRAME_LIMIT: usize = MAX_REGISTER_BYTES + MAX_MESSAGE_BYTES;

/// How long a guest waits before trying again: for a host that is starting, or after a connection
/// that failed or dropped.
pub const RETRY: Duration = Duration::from_millis(250);

/// How long a guest waits for the host's port to accept: Windows answers a refused loopback port
/// only after about 2 s of retries, which would stretch a guest's patience to some 16 s.
pub const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);

/// How many tries in a row a guest fails to reach the host `host.json` names (its port refuses, or
/// it can't prove the token) before it tells its app, once a streak.
pub const PATIENCE: u32 = 8;

/// How long a connection closed for an oversized message is read and dropped for, so the peer
/// gets the close frame rather than a reset.
const DRAIN: Duration = Duration::from_secs(1);

/// A fresh channel token: 32 bytes from the OS's secure random source (`host.json`'s `token`).
pub fn new_token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(token(bytes))
}

/// Which side of the channel proves it knows the token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Guest,
    Host,
}

/// `side`'s proof that it knows `token` for the guest's `nonce` (spec §15.8): HMAC-SHA256 keyed by
/// the token, over `notcho-handoff-guest` or `notcho-handoff-host`, a newline and the nonce, in
/// lowercase hex. Each side's own label keeps one side's proof from passing as the other's.
#[must_use]
pub fn proof(token: &str, side: Side, nonce: &str) -> String {
    let label = match side {
        Side::Guest => "guest",
        Side::Host => "host",
    };
    let mut mac =
        Hmac::<Sha256>::new_from_slice(token.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(format!("notcho-handoff-{label}\n{nonce}").as_bytes());
    notcho_core::handoff::token(mac.finalize().into_bytes().into())
}

/// What the host's server hands the app: what each guest connection sends once its `hello` had
/// the token. Called on the connection's thread.
pub trait Host: Send + Sync {
    /// `device` is the guest app's device key, when `register` proved it for this connection's
    /// nonce (NOT-543).
    fn register(&self, connection: u64, register: Register, device: Option<PublicKey>);
    fn unregister(&self, connection: u64, plugin: String);
    fn grants(&self, connection: u64, grants: Grants);
    /// notcho.app joins: it has no plugin to hand over.
    fn join(&self, connection: u64, join: Join);
    /// The connection closed, by either side; only one that sent the token is reported.
    fn disconnected(&self, connection: u64);
}

/// What the host sends a guest.
#[derive(Debug, Clone, PartialEq)]
pub enum ToGuest {
    Storage(StorageWrite),
    Notice(HostNotice),
    /// The guest's app is the older one: it is to update before its plugin is shown.
    Outdated(HostNotice),
    /// The guest is to open its paid plugin's buy or restore page (NOT-540).
    License(LicensePage),
    Yield,
}

impl ToGuest {
    /// The envelope that carries it.
    #[must_use]
    pub fn envelope(&self) -> String {
        match self {
            Self::Storage(write) => envelope("handoff.storage", None, write),
            Self::Notice(notice) => envelope("handoff.notice", None, notice),
            Self::Outdated(notice) => envelope("handoff.outdated", None, notice),
            Self::License(page) => envelope("handoff.license", None, page),
            Self::Yield => envelope("handoff.yield", None, Yield {}),
        }
    }

    /// Reads what the host sent; anything else, or a payload of the wrong shape, is `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let Ok(Incoming::Message(envelope)) = Envelope::parse(text) else {
            return None;
        };
        match envelope.kind {
            MessageType::HandoffStorage => serde_json::from_value(envelope.payload)
                .ok()
                .map(Self::Storage),
            MessageType::HandoffNotice => serde_json::from_value(envelope.payload)
                .ok()
                .map(Self::Notice),
            MessageType::HandoffOutdated => serde_json::from_value(envelope.payload)
                .ok()
                .map(Self::Outdated),
            MessageType::HandoffLicense => serde_json::from_value(envelope.payload)
                .ok()
                .map(Self::License),
            MessageType::HandoffYield => Some(Self::Yield),
            _ => None,
        }
    }
}

/// Connection ids are unique in the process, so a connection of an earlier server never names a
/// later one.
static CONNECTIONS: AtomicU64 = AtomicU64::new(1);

struct Shared {
    gate: Gate,
    token: String,
    host: Arc<dyn Host>,
    stopped: AtomicBool,
    /// Each guest connection past its `hello`, by id.
    guests: Mutex<HashMap<u64, Sender<String>>>,
}

/// The host's end of the channel. Stopping it, or dropping it, closes every connection.
pub struct Server {
    shared: Arc<Shared>,
    port: u16,
}

impl Server {
    /// Listens on `127.0.0.1`, on a port the OS picks, for guests sending `token`.
    pub fn start(token: &str, host: Arc<dyn Host>) -> io::Result<Self> {
        let listener = bind_loopback(0)?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared {
            gate: Gate::new(port, token),
            token: token.to_owned(),
            host,
            stopped: AtomicBool::new(false),
            guests: Mutex::new(HashMap::new()),
        });
        let accepting = Arc::clone(&shared);
        thread::spawn(move || accept(&listener, &accepting));
        Ok(Self { shared, port })
    }

    /// The port `host.json` names.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Sends `message` to `connection`; one that closed ignores it.
    pub fn send(&self, connection: u64, message: &ToGuest) {
        let guests = self.shared.guests.lock();
        let guests = guests.unwrap_or_else(PoisonError::into_inner);
        if let Some(guest) = guests.get(&connection) {
            _ = guest.send(message.envelope());
        }
    }

    /// Stops listening and closes every connection.
    pub fn stop(&self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

// shortcut: no cap on connections waiting for their `hello`, each a thread for at most
// HEAD_TIMEOUT twice; cap them as the developer connection does if a local flood ever matters.
fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    while !shared.stopped.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let shared = Arc::clone(shared);
                thread::spawn(move || _ = serve(stream, &shared));
            }
            Err(_) => thread::sleep(POLL),
        }
    }
}

fn serve(mut stream: TcpStream, shared: &Shared) -> io::Result<()> {
    // An accepted socket inherits the listener's non-blocking mode on some systems.
    stream.set_nonblocking(false)?;
    let Some(head) = read_head(&mut stream, HEAD_TIMEOUT)? else {
        return Ok(());
    };
    let accept = match head.and_then(|head| shared.gate.handoff(&head)) {
        Ok(accept) => accept,
        Err(refusal) => return respond(&mut stream, refusal.status(), "text/plain", &[]),
    };
    let mut socket = upgrade(stream, &accept, FRAME_LIMIT)?;
    let nonce = new_token()?;
    match hello(&mut socket, &shared.token, &nonce)? {
        Ok(reply) => socket
            .send(Message::text(reply))
            .map_err(io::Error::other)?,
        Err(reason) => return close(&mut socket, reason).map_err(io::Error::other),
    }
    let connection = CONNECTIONS.fetch_add(1, Ordering::SeqCst);
    let (sender, outbox) = mpsc::channel();
    let guests = || shared.guests.lock().unwrap_or_else(PoisonError::into_inner);
    guests().insert(connection, sender);
    let mut guest = Connection {
        id: connection,
        socket,
        shared,
        nonce,
    };
    let ended = guest.run(&outbox);
    guests().remove(&connection);
    shared.host.disconnected(connection);
    ended
}

/// Waits up to `HEAD_TIMEOUT` for the guest's `hello`: the reply, the host's own proof and its
/// `nonce` for the guest's device proof, when it proves it knows the token and shares a version,
/// else why the connection closes.
fn hello(
    socket: &mut WebSocket<Pumped>,
    token: &str,
    nonce: &str,
) -> io::Result<Result<String, &'static str>> {
    socket.get_mut().set_wait(HEAD_TIMEOUT);
    let read = socket.read().map_err(io::Error::other)?;
    socket.get_mut().set_wait(POLL);
    let hello = match read {
        Message::Text(text) => match Envelope::parse(&text) {
            Ok(Incoming::Message(Envelope {
                kind: MessageType::Hello,
                payload,
                ..
            })) => serde_json::from_value::<HandoffHello>(payload).ok(),
            _ => None,
        },
        _ => None,
    };
    let Some(hello) = hello else {
        return Ok(Err("hello first"));
    };
    let proved = (hello.nonce.as_deref().zip(hello.proof.as_deref()))
        .filter(|(nonce, sent)| same(sent.as_bytes(), proof(token, Side::Guest, nonce).as_bytes()));
    let Some((guest_nonce, _)) = proved else {
        return Ok(Err("wrong token"));
    };
    if negotiate(PROTOCOL_VERSIONS, &hello.versions).is_err() {
        return Ok(Err("no common version"));
    }
    let reply = HandoffHello {
        versions: PROTOCOL_VERSIONS.to_vec(),
        nonce: Some(nonce.to_owned()),
        proof: Some(proof(token, Side::Host, guest_nonce)),
    };
    Ok(Ok(envelope("hello", None, reply)))
}

/// Whether a read only found nothing to read within the stream's wait.
fn idle(error: &tungstenite::Error) -> bool {
    let kind = match error {
        tungstenite::Error::Io(e) => Some(e.kind()),
        _ => None,
    };
    kind == Some(ErrorKind::WouldBlock)
}

struct Connection<'a> {
    id: u64,
    socket: WebSocket<Pumped>,
    shared: &'a Shared,
    /// The host's hello nonce, which the guest's device proof signs.
    nonce: String,
}

impl Connection<'_> {
    fn run(&mut self, outbox: &Receiver<String>) -> io::Result<()> {
        loop {
            // Read before the outbox: a host that stops as it steps down sends its yield first.
            let stopping = self.shared.stopped.load(Ordering::SeqCst);
            for text in outbox.try_iter() {
                self.send(text)?;
            }
            if stopping {
                return close(&mut self.socket, "the host stopped").map_err(io::Error::other);
            }
            let answer = match self.socket.read() {
                Ok(Message::Text(text)) => self.receive(&text),
                Ok(Message::Binary(_)) => {
                    answer(&WireError::Malformed("a binary message".into()), None)
                }
                Ok(_) => Answer::None,
                Err(tungstenite::Error::Capacity(_)) => return self.drop_oversized(),
                Err(e) if idle(&e) => Answer::None,
                Err(error) => return Err(io::Error::other(error)),
            };
            match answer {
                Answer::None => {}
                Answer::Reply(text) => self.send(text)?,
                Answer::Close(text) => {
                    self.send(text)?;
                    return close(&mut self.socket, "malformed message").map_err(io::Error::other);
                }
            }
        }
    }

    fn receive(&self, text: &str) -> Answer {
        let envelope = match Envelope::parse(text) {
            Ok(Incoming::Message(envelope)) => envelope,
            Ok(Incoming::Ignored(_)) => return Answer::None,
            Err(error) => return answer(&error, request_id(text).as_deref()),
        };
        let id = envelope.id.as_deref();
        let host = &self.shared.host;
        let served = match envelope.kind {
            MessageType::HandoffRegister => payload(envelope.payload).map(|r: Register| {
                let device =
                    (r.device.as_ref()).and_then(|proof| proven_device(proof, &self.nonce));
                host.register(self.id, r, device);
            }),
            MessageType::HandoffUnregister => payload(envelope.payload)
                .map(|Unregister { plugin }| host.unregister(self.id, plugin)),
            MessageType::HandoffGrants => {
                payload(envelope.payload).map(|g| host.grants(self.id, g))
            }
            MessageType::HandoffJoin => payload(envelope.payload).map(|j| host.join(self.id, j)),
            other => return unserved(&other, id).map_or(Answer::None, |e| answer(&e, id)),
        };
        served.map_or_else(|error| answer(&error, id), |()| Answer::None)
    }

    fn send(&mut self, text: String) -> io::Result<()> {
        self.socket
            .send(Message::text(text))
            .map_err(io::Error::other)
    }

    /// Closes for a message over the socket's limit, then reads and drops what the peer still
    /// sends of it, so it reads the close frame: a socket closed with unread bytes is reset.
    fn drop_oversized(&mut self) -> io::Result<()> {
        close(&mut self.socket, "message too large").map_err(io::Error::other)?;
        let stream = self.socket.get_mut();
        stream.set_wait(DRAIN);
        io::copy(&mut stream.take(FRAME_LIMIT as u64), &mut io::sink()).map(drop)
    }
}

fn payload<T: DeserializeOwned>(payload: Json) -> Result<T, WireError> {
    serde_json::from_value(payload).map_err(|e| WireError::InvalidPayload(e.to_string()))
}

/// What a guest's client hands the app, on the client's thread.
pub trait Guest: Send + Sync {
    /// It won `host.lock`: the app hosts now, holding `lock`. The client has stopped.
    fn hosting(&self, lock: HostLock);
    /// The host committed a write to the guest's plugin's store: the guest keeps it.
    fn storage(&self, write: StorageWrite);
    /// The host refused the plugin: the guest shows it as its own.
    fn notice(&self, notice: HostNotice);
    /// The app is older than the host and is to update before its plugin is shown: it shows this
    /// and prompts its user to update (2026-12-26).
    fn outdated(&self, notice: HostNotice);
    /// The shared folder failed with `error`: the app hosts alone, without the lock, and says why.
    /// The client has stopped.
    fn alone(&self, error: io::Error);
    /// Whether the client reaches a host (NOT-512): `false` once `PATIENCE` tries in a row reach
    /// none (another app holds the lock but no `host.json` names it, its port refuses, or it can't
    /// prove the token), and `true` when that streak ends with a host that proves it, or with a
    /// newer major version's record, before `outdated`. The client keeps electing either way.
    fn reachable(&self, reachable: bool);
    /// The user chose Buy… or Restore Purchase… for the guest's paid plugin on the host
    /// (NOT-540): the app opens the page with its own device key.
    fn license(&self, page: LicensePage);
    /// The app's proof of its device key for the host's hello `nonce`, sent with its register
    /// (NOT-543); `None` without a device key.
    fn device_proof(&self, nonce: &str) -> Option<DeviceProof>;
}

/// What the client registers, and a message for the connection it is on.
#[derive(Default)]
struct Registered {
    /// The plugin id and the `handoff.register` that hands it over.
    plugin: Option<(String, Register)>,
    /// notcho.app's `handoff.join`.
    join: Option<Join>,
    /// The connection the client is on, while it has one.
    outbox: Option<Sender<String>>,
    /// The app's device proof for that connection's host, which sent a nonce (NOT-543).
    device: Option<DeviceProof>,
}

struct GuestShared {
    registered: Mutex<Registered>,
    stopped: AtomicBool,
}

impl GuestShared {
    fn registered(&self) -> std::sync::MutexGuard<'_, Registered> {
        self.registered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// A guest's end of the channel: it runs the election on its own thread until it hosts or stops.
pub struct Client(Arc<GuestShared>);

impl Client {
    /// Elects through `folder` as `me`, telling `guest` what happens.
    pub fn start(folder: HandoffFolder, me: App, guest: Arc<dyn Guest>) -> Self {
        let shared = Arc::new(GuestShared {
            registered: Mutex::new(Registered::default()),
            stopped: AtomicBool::new(false),
        });
        let running = Arc::clone(&shared);
        thread::spawn(move || elect_until_hosting(&folder, &me, &*guest, &running));
        Self(shared)
    }

    /// Hands `plugin` over with `register`, now if connected and again on every new connection; a
    /// later call replaces it, which the host takes as an update.
    pub fn register(&self, plugin: &str, mut register: Register) {
        let mut registered = self.0.registered();
        register.device.clone_from(&registered.device);
        let text = envelope("handoff.register", None, &register);
        registered.plugin = Some((plugin.to_owned(), register));
        if let Some(outbox) = &registered.outbox {
            _ = outbox.send(text);
        }
    }

    /// Joins as notcho.app with `join`, now if connected and again on every new connection.
    pub fn join(&self, join: Join) {
        let mut registered = self.0.registered();
        let text = envelope("handoff.join", None, &join);
        registered.join = Some(join);
        if let Some(outbox) = &registered.outbox {
            _ = outbox.send(text);
        }
    }

    /// The user changed the plugin's grants, or its license token changed: told to the host now,
    /// and sent with every later register.
    pub fn grants(&self, grants: Grants) {
        let mut registered = self.0.registered();
        let Some((plugin, register)) = &mut registered.plugin else {
            return;
        };
        if *plugin != grants.plugin {
            return;
        }
        register.grants.clone_from(&grants.granted);
        register.license.clone_from(&grants.license);
        if let Some(outbox) = &registered.outbox {
            _ = outbox.send(envelope("handoff.grants", None, &grants));
        }
    }

    /// Takes the plugin back (`handoff.unregister`) and closes the connection; the client stops.
    pub fn stop(&self) {
        let registered = self.0.registered();
        if let (Some(outbox), Some((plugin, _))) = (&registered.outbox, &registered.plugin) {
            let plugin = plugin.clone();
            _ = outbox.send(envelope("handoff.unregister", None, Unregister { plugin }));
        }
        self.0.stopped.store(true, Ordering::SeqCst);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Tries in a row that reached no host, and whether the app was told.
#[derive(Default)]
struct Streak {
    failed: u32,
    told: bool,
}

impl Streak {
    /// One more: the app is told once the streak is `PATIENCE` long.
    fn missed(&mut self, guest: &dyn Guest) {
        self.failed += 1;
        if self.failed == PATIENCE {
            self.told = true;
            guest.reachable(false);
        }
    }

    /// A host proved the token, or names a newer major version: the streak ends, told to an app
    /// that was told it began.
    fn reached(&mut self, guest: &dyn Guest) {
        if std::mem::take(self).told {
            guest.reachable(true);
        }
    }
}

fn elect_until_hosting(folder: &HandoffFolder, me: &App, guest: &dyn Guest, shared: &GuestShared) {
    let mut told = None;
    let mut streak = Streak::default();
    loop {
        // A folder that fails (no access, a file in its place) won't heal while the app runs, and
        // to elect again after hosting alone could make a second host: it stops trying.
        let (lock, record) = match folder.try_lock() {
            Ok(Some(lock)) => (Some(lock), None),
            Ok(None) => match folder.read_record() {
                Ok(record) => (None, record),
                Err(error) => return guest.alone(error),
            },
            Err(error) => return guest.alone(error),
        };
        // Checked once the lock is tried, so a client stopped before the lock came free never
        // hosts: it lets the lock go again.
        if shared.stopped.load(Ordering::SeqCst) {
            return;
        }
        match elect(me, lock.is_some(), record.as_deref()) {
            Step::Host => {
                guest.hosting(lock.expect("elected with the lock"));
                return;
            }
            Step::Register(record) => {
                told = None;
                match connect(&record) {
                    Ok((mut socket, nonce)) => {
                        streak.reached(guest);
                        let device = nonce.and_then(|nonce| guest.device_proof(&nonce));
                        _ = serve_guest(&mut socket, guest, shared, device);
                    }
                    Err(_) => streak.missed(guest),
                }
            }
            Step::Outdated(message) => {
                // An outdated app shows nothing until it updates (ADR 0030): one drawing alone
                // past its patience leaves the notch to the host before it is told.
                streak.reached(guest);
                let message = l10n::render(&message);
                if told.as_ref() != Some(&message) {
                    told = Some(message.clone());
                    let severity = Severity::Warning;
                    guest.outdated(HostNotice {
                        severity,
                        plugin: None,
                        message,
                    });
                }
            }
            // Another app holds the lock but no record names it: a host still starting, or one
            // that never says where it is.
            Step::Wait => streak.missed(guest),
        }
        thread::sleep(RETRY);
    }
}

/// Connects to the host `record` names, past a `hello` in which each side proves the token; with
/// the host's nonce, which an older host doesn't send.
fn connect(record: &HostRecord) -> io::Result<(WebSocket<Pumped>, Option<String>)> {
    let host = SocketAddr::from(([127, 0, 0, 1], record.port));
    let stream = TcpStream::connect_timeout(&host, CONNECT_TIMEOUT)?;
    let stream = Pumped::new(stream, HEAD_TIMEOUT)?;
    let url = format!("ws://127.0.0.1:{}{HANDOFF_PATH}", record.port);
    let config = WebSocketConfig::default()
        .max_message_size(Some(FRAME_LIMIT))
        .max_frame_size(Some(FRAME_LIMIT));
    let (mut socket, _) = tungstenite::client::client_with_config(url, stream, Some(config))
        .map_err(io::Error::other)?;
    // The token never crosses the channel: whoever holds the port learns nothing from the hello.
    let nonce = new_token()?;
    let hello = HandoffHello {
        versions: PROTOCOL_VERSIONS.to_vec(),
        proof: Some(proof(&record.token, Side::Guest, &nonce)),
        nonce: Some(nonce.clone()),
    };
    socket
        .send(Message::text(envelope("hello", None, hello)))
        .map_err(io::Error::other)?;
    let answered = match socket.read().map_err(io::Error::other)? {
        Message::Text(text) => Envelope::parse(&text).ok(),
        _ => None,
    };
    let host_hello = match answered {
        Some(Incoming::Message(Envelope {
            kind: MessageType::Hello,
            payload,
            ..
        })) => serde_json::from_value::<HandoffHello>(payload).ok(),
        _ => None,
    };
    let (host_proof, host_nonce) = host_hello.map_or((None, None), |h| (h.proof, h.nonce));
    // A host that can't prove the token (a stale `host.json`, another process on its port) gets
    // nothing: not the package, the grants or the storage.
    let expected = proof(&record.token, Side::Host, &nonce);
    if !host_proof.is_some_and(|sent| same(sent.as_bytes(), expected.as_bytes())) {
        return Err(io::Error::other("the host didn't prove it knows the token"));
    }
    socket.get_mut().set_wait(POLL);
    Ok((socket, host_nonce))
}

/// Serves the connection until it drops or the client stops, its registers proving `device`.
fn serve_guest(
    socket: &mut WebSocket<Pumped>,
    guest: &dyn Guest,
    shared: &GuestShared,
    device: Option<DeviceProof>,
) -> io::Result<()> {
    let (sender, outbox) = mpsc::channel();
    {
        let mut registered = shared.registered();
        if let Some((_, register)) = &mut registered.plugin {
            register.device.clone_from(&device);
            _ = sender.send(envelope("handoff.register", None, &*register));
        }
        registered.device = device;
        if let Some(join) = &registered.join {
            _ = sender.send(envelope("handoff.join", None, join));
        }
        registered.outbox = Some(sender);
    }
    let served = serve_connected(socket, &outbox, guest, shared);
    let mut registered = shared.registered();
    (registered.outbox, registered.device) = (None, None);
    served
}

fn serve_connected(
    socket: &mut WebSocket<Pumped>,
    outbox: &Receiver<String>,
    guest: &dyn Guest,
    shared: &GuestShared,
) -> io::Result<()> {
    loop {
        // Read before the outbox: `stop` queues the unregister before it sets `stopped`.
        let stopping = shared.stopped.load(Ordering::SeqCst);
        for text in outbox.try_iter() {
            socket.send(Message::text(text)).map_err(io::Error::other)?;
        }
        if stopping {
            _ = socket.close(None);
            _ = socket.flush();
            return Ok(());
        }
        let read = match socket.read() {
            Err(e) if idle(&e) => continue,
            read => read.map_err(io::Error::other)?,
        };
        match read.into_text().ok().as_deref().and_then(ToGuest::parse) {
            Some(ToGuest::Storage(write)) => {
                // A later register, to a host restarted or new, hands over what the guest has now.
                let mut registered = shared.registered();
                let own = registered.plugin.as_mut();
                if let Some((_, register)) = own.filter(|(plugin, _)| *plugin == write.plugin) {
                    register.storage.clone_from(&write.entries);
                }
                drop(registered);
                guest.storage(write);
            }
            Some(ToGuest::Notice(notice)) => guest.notice(notice),
            Some(ToGuest::Outdated(notice)) => guest.outdated(notice),
            Some(ToGuest::License(page)) => guest.license(page),
            // The host released the lock for this guest: the election runs again.
            Some(ToGuest::Yield) => return Ok(()),
            None => {}
        }
    }
}
