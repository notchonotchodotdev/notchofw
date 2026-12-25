//! The app's developer connection (spec §13.4, ADR 0012): `notcho dev --app` side-loads plugins
//! into the running app over a WebSocket on loopback. The listener writes `developer.json` with its
//! port and a fresh token, lets in only `GET /developer?token=<token>` with a loopback `Host` and
//! no `Origin` (the gate), and speaks §14.2: `hello` is answered, and `dev.load` side-loads. A
//! session is one connection; its first `dev.load` of each plugin id asks the user, and the
//! plugin's loads wait until they allow it. Closing the session, by either side, unloads what it
//! loaded last. What a plugin does once it runs (it joins or leaves the stage, logs, crashes)
//! reaches the session that loaded it last, through a [`Reporter`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use notcho_core::installer::{Code, parse_for_host};
use notcho_protocol::wire::{
    DevLoad, Envelope, Hello, Incoming, MAX_DEV_LOAD_BYTES, MAX_MESSAGE_BYTES, MessageType,
    PROTOCOL_VERSIONS, PluginError, PluginLoaded, PluginLog, PluginUnloaded, WireError, negotiate,
    request_id, unserved,
};
use serde_json::{Value as Json, json};
use tungstenite::{Message, WebSocket};

use crate::bind::bind_loopback;
use crate::gate::{Gate, random_token};
use crate::inbound::{Answer, answer};
use crate::link::envelope;
use crate::server::{HEAD_TIMEOUT, POLL, close, read_head, respond, upgrade};

/// The file the app writes in its Application Support folder, which `notcho dev --app` and
/// `notcho doctor` read: `{ "port", "token" }`.
pub const FILE: &str = "developer.json";

/// The connections served at once, each on its own thread; more are answered 503.
pub const MAX_CONNECTIONS: usize = 8;

/// How long the accept thread waits for the head of a connection past `MAX_CONNECTIONS` before
/// answering it 503: a client sends it at once, and nothing else is accepted meanwhile.
const BUSY_HEAD: Duration = Duration::from_millis(250);

/// The most bytes a developer socket reads as one message: a `dev.load` at its cap and then some,
/// so one just over it is read and answered `too-large`.
const FRAME_LIMIT: usize = MAX_DEV_LOAD_BYTES + MAX_MESSAGE_BYTES;

/// How long a socket closed for an oversized message is read and dropped for, so the peer gets the
/// close frame rather than a reset.
const DRAIN: Duration = Duration::from_secs(1);

/// What the listener drives in the app: the user's approval, and the core.
pub trait App: Send + Sync {
    /// A session's first `dev.load` of `plugin` (its id): ask the user, then `Listener::answer`.
    /// `name` is the one its manifest gives.
    fn asked(&self, session: &str, plugin: &str, name: &str);
    /// The session closed, by either side.
    fn ended(&self, session: &str);
    /// Side-loads, or reloads, `dev`, returning once the core has run it; an error is why it was
    /// refused, and leaves the plugin to whichever session loaded it before.
    fn load(&self, dev: Dev) -> Result<(), String>;
    /// Unloads `plugin`, if the core side-loaded it: its load may have been refused there.
    fn unload(&self, plugin: &str);
    /// The app's version, which a manifest's `engines.notcho` is read against first (§11.7).
    fn host_version(&self) -> &str;
}

/// A plugin's code and its package images by their paths in the package, as `dev.load` brings them,
/// and whether its load is a hot restart (ADR 0029).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dev {
    pub code: Code,
    pub assets: BTreeMap<String, Vec<u8>>,
    pub restart: bool,
}

/// Reads a `dev.load` payload; an error says what is wrong with it.
pub fn dev_load(payload: Json) -> Result<Dev, String> {
    let load: DevLoad = serde_json::from_value(payload).map_err(|e| e.to_string())?;
    let assets = load.images()?;
    let code = Code {
        manifest: Json::Object(load.manifest).to_string(),
        bundle: load.bundle,
        source_map: load.source_map,
    };
    Ok(Dev {
        code,
        assets,
        restart: load.restart,
    })
}

/// What a side-loaded plugin did, for the session that loaded it (§13.4): the messages the dev
/// host sends the simulator's tab (§16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    Loaded(PluginLoaded),
    Unloaded(PluginUnloaded),
    Log(PluginLog),
    /// It crashed, or a job of it failed: what the app's error notice says.
    Error(PluginError),
}

impl Report {
    fn plugin(&self) -> &str {
        match self {
            Self::Loaded(PluginLoaded { plugin, .. })
            | Self::Unloaded(PluginUnloaded { plugin })
            | Self::Log(PluginLog { plugin, .. })
            | Self::Error(PluginError { plugin, .. }) => plugin,
        }
    }

    fn envelope(&self) -> String {
        match self {
            Self::Loaded(loaded) => envelope("plugin.loaded", None, loaded),
            Self::Unloaded(unloaded) => envelope("plugin.unloaded", None, unloaded),
            Self::Log(log) => envelope("plugin.log", None, log),
            Self::Error(error) => envelope("plugin.error", None, error),
        }
    }
}

/// Hands reports to the listener, which sends each to the session that loaded its plugin last;
/// one about a plugin no session owns is dropped. It never waits, so the core's thread can report
/// while a session waits for the core.
#[derive(Clone)]
pub struct Reporter(Sender<Report>);

impl Reporter {
    pub fn report(&self, report: Report) {
        // The listener's router outlives every reporter, so the channel is open.
        _ = self.0.send(report);
    }
}

/// What the app tells a session.
enum Control {
    /// The user's answer for a plugin id.
    Answer(String, bool),
    Disconnect,
    /// A report about a plugin the session loaded, as its envelope.
    Report(String),
}

/// Session ids are unique in the process, so a session of an earlier run never names a later one.
static SESSIONS: AtomicU64 = AtomicU64::new(1);

struct Shared {
    gate: Gate,
    app: Arc<dyn App>,
    stopped: AtomicBool,
    sessions: Mutex<HashMap<String, Sender<Control>>>,
    connections: AtomicUsize,
    /// The session that side-loaded each plugin last, which alone unloads it when it closes.
    owners: Mutex<BTreeMap<String, String>>,
}

impl Shared {
    fn owners(&self) -> MutexGuard<'_, BTreeMap<String, String>> {
        self.owners.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tell(&self, session: &str, control: Control) {
        let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(session) = sessions.get(session) {
            _ = session.send(control);
        }
    }
}

/// The running developer connection. Stopping it, or dropping it, closes every session and
/// deletes `developer.json`.
pub struct Listener {
    shared: Arc<Shared>,
    reports: Sender<Report>,
    address: SocketAddr,
    file: PathBuf,
    token: String,
}

impl Listener {
    /// Listens on `127.0.0.1`, on a port the OS picks, and writes `developer.json` in `folder`,
    /// made if missing; one left by a crash is replaced.
    pub fn start(folder: &Path, app: Arc<dyn App>) -> io::Result<Self> {
        let listener = bind_loopback(0)?;
        let address = listener.local_addr()?;
        let token = random_token()?;
        let file = write(folder, address.port(), &token)?;
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared {
            gate: Gate::new(address.port(), token.clone()),
            app,
            stopped: AtomicBool::new(false),
            sessions: Mutex::new(HashMap::new()),
            connections: AtomicUsize::new(0),
            owners: Mutex::new(BTreeMap::new()),
        });
        let accepting = Arc::clone(&shared);
        thread::spawn(move || accept(&listener, &accepting));
        let (reports, received) = mpsc::channel();
        let routing = Arc::clone(&shared);
        thread::spawn(move || route(&received, &routing));
        Ok(Self {
            shared,
            reports,
            address,
            file,
            token,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The user's answer for `plugin` in `session`; a session that already ended, or a plugin not
    /// waiting, ignores it.
    pub fn answer(&self, session: &str, plugin: &str, approved: bool) {
        self.shared
            .tell(session, Control::Answer(plugin.to_owned(), approved));
    }

    /// What the core reports about plugins goes through this to their sessions.
    pub fn reporter(&self) -> Reporter {
        Reporter(self.reports.clone())
    }

    /// Closes `session`, unloading what it loaded.
    pub fn disconnect(&self, session: &str) {
        self.shared.tell(session, Control::Disconnect);
    }

    /// Stops listening, closes every session and deletes `developer.json`. Only the first stop
    /// deletes it, and only while it holds this listener's token, so a later listener's file
    /// survives this one stopping.
    pub fn stop(&self) {
        let first = !self.shared.stopped.swap(true, Ordering::SeqCst);
        if first && fs::read_to_string(&self.file).is_ok_and(|text| text.contains(&self.token)) {
            _ = fs::remove_file(&self.file);
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Writes `developer.json` only the user can read, whole: to a fresh file renamed over the old.
fn write(folder: &Path, port: u16, token: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let file = folder.join(FILE);
    let fresh = folder.join(format!(".{FILE}.new"));
    _ = fs::remove_file(&fresh);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut out = options.open(&fresh)?;
    out.write_all(
        json!({ "port": port, "token": token })
            .to_string()
            .as_bytes(),
    )?;
    out.sync_all()?;
    fs::rename(&fresh, &file)?;
    Ok(file)
}

/// Accepts until stopped, polling so a stop is noticed; dropping the socket frees the port. Past
/// `MAX_CONNECTIONS` a connection is answered 503 without a thread.
fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    while !shared.stopped.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((mut stream, _)) if shared.connections.load(Ordering::SeqCst) >= MAX_CONNECTIONS => {
                _ = busy(&mut stream);
            }
            Ok((stream, _)) => {
                shared.connections.fetch_add(1, Ordering::SeqCst);
                let shared = Arc::clone(shared);
                thread::spawn(move || {
                    _ = serve(stream, &shared);
                    shared.connections.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(_) => thread::sleep(POLL),
        }
    }
}

/// Sends each report to the session that loaded its plugin last, until every reporter is gone.
/// Waiting for the owners is safe here: a session holds them only while the core runs its load.
fn route(reports: &Receiver<Report>, shared: &Shared) {
    for report in reports {
        let owner = shared.owners().get(report.plugin()).cloned();
        if let Some(owner) = owner {
            shared.tell(&owner, Control::Report(report.envelope()));
        }
    }
}

/// Answers 503 once the request head is read, or `BUSY_HEAD` runs out: a socket closed with
/// unread bytes is reset, and a client reads a reset as a refusal of its token.
fn busy(stream: &mut TcpStream) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    _ = read_head(stream, BUSY_HEAD);
    respond(stream, "503 Service Unavailable", "text/plain", &[])
}

/// Serves one connection; any I/O failure just drops it.
fn serve(mut stream: TcpStream, shared: &Shared) -> io::Result<()> {
    // An accepted socket inherits the listener's non-blocking mode on some systems.
    stream.set_nonblocking(false)?;
    let Some(head) = read_head(&mut stream, HEAD_TIMEOUT)? else {
        return Ok(());
    };
    let accept = match head.and_then(|head| shared.gate.developer(&head)) {
        Ok(accept) => accept,
        Err(refusal) => return respond(&mut stream, refusal.status(), "text/plain", &[]),
    };
    let socket = upgrade(stream, &accept, FRAME_LIMIT)?;
    let id = SESSIONS.fetch_add(1, Ordering::SeqCst).to_string();
    let (sender, control) = mpsc::channel();
    let sessions = || {
        shared
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    };
    sessions().insert(id.clone(), sender);
    let mut session = Session {
        id,
        socket,
        shared,
        approved: BTreeSet::new(),
        waiting: BTreeMap::new(),
    };
    let ended = session.run(&control);
    sessions().remove(&session.id);
    shared.owners().retain(|plugin, owner| {
        let mine = *owner == session.id;
        if mine {
            shared.app.unload(plugin);
        }
        !mine
    });
    shared.app.ended(&session.id);
    ended
}

struct Session<'a> {
    id: String,
    socket: WebSocket<TcpStream>,
    shared: &'a Shared,
    /// The plugin ids the user allowed.
    approved: BTreeSet<String>,
    /// The latest `dev.load` of each plugin id the user is asked about: its request id and code.
    waiting: BTreeMap<String, (String, Dev)>,
}

impl Session<'_> {
    /// Serves the session until either side closes it.
    fn run(&mut self, control: &Receiver<Control>) -> io::Result<()> {
        loop {
            if self.shared.stopped.load(Ordering::SeqCst) {
                return self.close("the developer connection turned off");
            }
            for control in control.try_iter() {
                match control {
                    Control::Answer(plugin, true) => {
                        if let Some((id, dev)) = self.waiting.remove(&plugin) {
                            self.approved.insert(plugin.clone());
                            self.load(&id, plugin, dev)?;
                        }
                    }
                    Control::Answer(_, false) => return self.close("denied"),
                    Control::Disconnect => return self.close("disconnected"),
                    Control::Report(text) => self.send(text)?,
                }
            }
            let answer = match self.socket.read() {
                Ok(Message::Text(text)) => self.receive(&text),
                Ok(Message::Binary(_)) => {
                    answer(&WireError::Malformed("a binary message".into()), None)
                }
                Ok(_) => Answer::None,
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    Answer::None
                }
                Err(tungstenite::Error::Capacity(_)) => return self.drop_oversized(),
                Err(error) => return Err(io::Error::other(error)),
            };
            match answer {
                Answer::None => {}
                Answer::Reply(text) => self.send(text)?,
                Answer::Close(text) => {
                    self.send(text)?;
                    return self.close("malformed message");
                }
            }
        }
    }

    fn receive(&mut self, text: &str) -> Answer {
        let envelope = match Envelope::parse(text) {
            Ok(Incoming::Message(envelope)) => envelope,
            Ok(Incoming::Ignored(_)) => return Answer::None,
            Err(error) => return answer(&error, request_id(text).as_deref()),
        };
        match envelope.kind {
            MessageType::Hello => hello(envelope.payload),
            // `dev.load` needs an id, so `Envelope::parse` has checked there is one.
            MessageType::DevLoad => {
                self.dev_load(envelope.id.unwrap_or_default(), envelope.payload)
            }
            other => unserved(&other, envelope.id.as_deref())
                .map_or(Answer::None, |error| answer(&error, envelope.id.as_deref())),
        }
    }

    /// Loads at once once the user allowed the plugin; its first load asks them, and the latest
    /// waits, answering the one it replaces.
    fn dev_load(&mut self, id: String, payload: Json) -> Answer {
        let dev = match dev_load(payload) {
            Ok(dev) => dev,
            Err(why) => return answer(&WireError::InvalidPayload(why), Some(&id)),
        };
        let manifest = match parse_for_host(&dev.code.manifest, self.shared.app.host_version()) {
            Ok((manifest, _)) => manifest,
            Err(why) => return refused(&id, &format!("the manifest: {why}")),
        };
        let plugin = manifest.id().to_owned();
        if self.approved.contains(&plugin) {
            return Answer::Reply(self.loaded(&id, plugin, dev));
        }
        match self.waiting.insert(plugin.clone(), (id, dev)) {
            Some((replaced, _)) => {
                refused(&replaced, &format!("replaced by a later load of {plugin}"))
            }
            None => {
                self.shared.app.asked(&self.id, &plugin, manifest.name());
                Answer::None
            }
        }
    }

    fn load(&mut self, id: &str, plugin: String, dev: Dev) -> io::Result<()> {
        let answer = self.loaded(id, plugin, dev);
        self.send(answer)
    }

    /// Side-loads `dev`: the answer, a `dev.load` of the same id or an `error` `load-refused`.
    fn loaded(&self, id: &str, plugin: String, dev: Dev) -> String {
        // Under the lock, so a session closing meanwhile sees who loaded the plugin last.
        let mut owners = self.shared.owners();
        match self.shared.app.load(dev) {
            Ok(()) => {
                owners.insert(plugin, self.id.clone());
                envelope("dev.load", Some(id), Json::Null)
            }
            Err(why) => refused_text(id, &why),
        }
    }

    fn send(&mut self, text: String) -> io::Result<()> {
        self.socket
            .send(Message::text(text))
            .map_err(io::Error::other)
    }

    fn close(&mut self, reason: &str) -> io::Result<()> {
        close(&mut self.socket, reason).map_err(io::Error::other)
    }

    /// Closes for a message over the socket's limit, then reads and drops what the peer still
    /// sends of it, so it reads the close frame: a socket closed with unread bytes is reset.
    fn drop_oversized(&mut self) -> io::Result<()> {
        self.close("message too large")?;
        let stream = self.socket.get_mut();
        stream.set_read_timeout(Some(DRAIN))?;
        let most = FRAME_LIMIT as u64;
        io::copy(&mut stream.take(most), &mut io::sink()).map(drop)
    }
}

fn hello(payload: Json) -> Answer {
    let checked = serde_json::from_value::<Hello>(payload)
        .map_err(|e| WireError::InvalidPayload(e.to_string()))
        .and_then(|hello| negotiate(PROTOCOL_VERSIONS, &hello.versions));
    match checked {
        Ok(_) => {
            let versions = PROTOCOL_VERSIONS.to_vec();
            Answer::Reply(envelope("hello", None, Hello { versions }))
        }
        Err(error) => answer(&error, None),
    }
}

fn refused(id: &str, why: &str) -> Answer {
    Answer::Reply(refused_text(id, why))
}

fn refused_text(id: &str, why: &str) -> String {
    let payload = json!({ "code": "load-refused", "message": why, "requestId": id });
    envelope("error", None, payload)
}
