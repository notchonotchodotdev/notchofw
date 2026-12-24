//! The app's developer connection (spec §13.4, ADR 0012): `notcho dev --app` side-loads plugins
//! into the running app over a WebSocket on loopback. The listener writes `developer.json` with its
//! port and a fresh token, lets in only `GET /developer?token=<token>` with a loopback `Host` and
//! no `Origin` (the gate), and speaks §14.2: `hello` is answered, and `dev.load` side-loads. A
//! session is one connection; its first `dev.load` asks the user, and every load waits until they
//! allow it. Closing the session, by either side, unloads what it loaded.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use notcho_core::installer::Code;
use notcho_protocol::manifest::Manifest;
use notcho_protocol::wire::{
    Envelope, Hello, Incoming, MessageType, PROTOCOL_VERSIONS, WireError, negotiate,
};
use serde::Deserialize;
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

/// What the listener drives in the app: the user's approval, and the core.
pub trait App: Send + Sync {
    /// A session's first `dev.load`: ask the user, then `Listener::answer`. `name` is the plugin's.
    fn asked(&self, session: &str, name: &str);
    /// The session closed, by either side.
    fn ended(&self, session: &str);
    /// Side-loads, or reloads, `dev`; an error is why it was refused.
    fn load(&self, dev: Dev) -> Result<(), String>;
    fn unload(&self, plugin: &str);
}

/// A plugin's code and its package images by their paths in the package, as `dev.load` brings them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dev {
    pub code: Code,
    pub assets: BTreeMap<String, Vec<u8>>,
}

/// `dev.load`'s payload: the manifest (`notcho.json`), the bundle, and the package images in
/// base64 by their paths in the package (spec §13.4).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DevLoad {
    manifest: Json,
    bundle: String,
    #[serde(default)]
    source_map: Option<String>,
    #[serde(default)]
    assets: BTreeMap<String, String>,
}

/// Reads a `dev.load` payload; an error says what is wrong with it.
pub fn dev_load(payload: Json) -> Result<Dev, String> {
    let load: DevLoad = serde_json::from_value(payload).map_err(|e| e.to_string())?;
    let mut assets = BTreeMap::new();
    for (path, base64) in load.assets {
        let bytes = STANDARD
            .decode(base64)
            .map_err(|e| format!("assets: {path} is not base64: {e}"))?;
        assets.insert(path, bytes);
    }
    let code = Code {
        manifest: load.manifest.to_string(),
        bundle: load.bundle,
        source_map: load.source_map,
    };
    Ok(Dev { code, assets })
}

/// What the app tells a session.
enum Control {
    Answer(bool),
    Disconnect,
}

/// Session ids are unique in the process, so a session of an earlier run never names a later one.
static SESSIONS: AtomicU64 = AtomicU64::new(1);

struct Shared {
    gate: Gate,
    app: Arc<dyn App>,
    stopped: AtomicBool,
    sessions: Mutex<HashMap<String, Sender<Control>>>,
}

impl Shared {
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
    address: SocketAddr,
    file: PathBuf,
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
            gate: Gate::new(address.port(), token),
            app,
            stopped: AtomicBool::new(false),
            sessions: Mutex::new(HashMap::new()),
        });
        let accepting = Arc::clone(&shared);
        thread::spawn(move || accept(&listener, &accepting));
        Ok(Self {
            shared,
            address,
            file,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The user's answer for `session`; a session that already ended ignores it.
    pub fn answer(&self, session: &str, approved: bool) {
        self.shared.tell(session, Control::Answer(approved));
    }

    /// Closes `session`, unloading what it loaded.
    pub fn disconnect(&self, session: &str) {
        self.shared.tell(session, Control::Disconnect);
    }

    /// Stops listening, closes every session and deletes `developer.json`. Only the first stop
    /// deletes it, so a later listener's file survives this one being dropped.
    pub fn stop(&self) {
        if !self.shared.stopped.swap(true, Ordering::SeqCst) {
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
    fs::rename(&fresh, &file)?;
    Ok(file)
}

/// Accepts until stopped, polling so a stop is noticed; dropping the socket frees the port.
fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    while !shared.stopped.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let shared = Arc::clone(shared);
                thread::spawn(move || serve(stream, &shared));
            }
            Err(_) => thread::sleep(POLL),
        }
    }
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
    let socket = upgrade(stream, &accept)?;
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
        app: Arc::clone(&shared.app),
        asked: false,
        approved: false,
        waiting: Vec::new(),
        loaded: BTreeSet::new(),
    };
    let ended = session.run(&control, &shared.stopped);
    sessions().remove(&session.id);
    for plugin in &session.loaded {
        shared.app.unload(plugin);
    }
    shared.app.ended(&session.id);
    ended
}

/// A `dev.load` read, waiting for the user's approval: its request id, the plugin's id, the code.
type Waiting = (String, String, Dev);

struct Session {
    id: String,
    socket: WebSocket<TcpStream>,
    app: Arc<dyn App>,
    asked: bool,
    approved: bool,
    waiting: Vec<Waiting>,
    /// The plugins it side-loaded, unloaded when it closes.
    loaded: BTreeSet<String>,
}

impl Session {
    /// Serves the session until either side closes it.
    fn run(&mut self, control: &Receiver<Control>, stopped: &AtomicBool) -> io::Result<()> {
        loop {
            if stopped.load(Ordering::SeqCst) {
                return self.close("the developer connection turned off");
            }
            for control in control.try_iter() {
                match control {
                    Control::Answer(true) => {
                        self.approved = true;
                        for (id, plugin, dev) in std::mem::take(&mut self.waiting) {
                            self.load(&id, plugin, dev)?;
                        }
                    }
                    Control::Answer(false) => return self.close("denied"),
                    Control::Disconnect => return self.close("disconnected"),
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
            Err(error) => return answer(&error, None),
        };
        match envelope.kind {
            MessageType::Hello => hello(envelope.payload),
            // `dev.load` needs an id, so `Envelope::parse` has checked there is one.
            MessageType::DevLoad => {
                self.dev_load(envelope.id.unwrap_or_default(), envelope.payload)
            }
            _ => Answer::None,
        }
    }

    /// Loads at once once the user allowed the session; the first asks them, and every load waits.
    fn dev_load(&mut self, id: String, payload: Json) -> Answer {
        let dev = match dev_load(payload) {
            Ok(dev) => dev,
            Err(why) => return answer(&WireError::InvalidPayload(why), Some(&id)),
        };
        let manifest = match Manifest::parse(&dev.code.manifest) {
            Ok((manifest, _)) => manifest,
            Err(why) => return refused(&id, &format!("the manifest: {why}")),
        };
        let plugin = manifest.id().to_owned();
        if self.approved {
            return Answer::Reply(self.loaded(&id, plugin, dev));
        }
        if !self.asked {
            self.asked = true;
            self.app.asked(&self.id, manifest.name());
        }
        self.waiting.push((id, plugin, dev));
        Answer::None
    }

    fn load(&mut self, id: &str, plugin: String, dev: Dev) -> io::Result<()> {
        let answer = self.loaded(id, plugin, dev);
        self.send(answer)
    }

    /// Side-loads `dev`: the answer, a `dev.load` of the same id or an `error` `load-refused`.
    fn loaded(&mut self, id: &str, plugin: String, dev: Dev) -> String {
        match self.app.load(dev) {
            Ok(()) => {
                self.loaded.insert(plugin);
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
