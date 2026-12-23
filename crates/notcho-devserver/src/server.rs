//! The real adapter: a loopback TCP listener that serves the UI and the socket, one thread per
//! connection.

use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use notcho_protocol::wire::MAX_MESSAGE_BYTES;
use tungstenite::protocol::frame::CloseFrame;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{Role, WebSocketConfig};
use tungstenite::{Message, WebSocket};

use crate::bind::bind_loopback;
use crate::gate::{Gate, Head, MAX_HEAD_BYTES, Refusal, Route};
use crate::inbound::{Answer, Inbound};
use crate::link::{Link, Peer};

/// How long a connection's thread waits for the tab before sending what the core queued.
// shortcut: polling adds up to this much latency to frames; split the socket's reads and writes
// across threads if 5 ms ever shows in the simulator.
const POLL: Duration = Duration::from_millis(5);

/// How long a connection may take to send its request head, so a silent one doesn't hold a
/// thread forever.
pub const HEAD_TIMEOUT: Duration = Duration::from_secs(5);

/// What the devserver needs.
pub struct Config {
    /// The port to try first; another is picked when it is taken. 0 lets the OS choose.
    pub port: u16,
    pub token: String,
    /// The folder holding the built simulator UI.
    pub ui: PathBuf,
}

/// A running devserver. Its threads run until the process ends.
pub struct DevServer {
    address: SocketAddr,
    token: String,
    link: Arc<Link>,
}

impl DevServer {
    /// Starts listening; tabs' messages go to `inbound`.
    pub fn start(config: Config, inbound: Inbound) -> io::Result<Self> {
        let listener = bind_loopback(config.port)?;
        let address = listener.local_addr()?;
        let link = Arc::new(Link::new(config.token.clone()));
        let shared = Arc::new(Shared {
            gate: Gate::new(address.port(), config.token.clone()),
            ui: config.ui,
            link: Arc::clone(&link),
            inbound: inbound.observing(Arc::clone(&link)),
        });
        thread::spawn(move || accept(&listener, &shared));
        Ok(Self {
            address,
            token: config.token,
            link,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The URL to open the simulator at.
    pub fn url(&self) -> String {
        format!("http://{}/?token={}", self.address, self.token)
    }

    /// The `Presenter` host port: frames for the open tab.
    pub fn link(&self) -> Arc<Link> {
        Arc::clone(&self.link)
    }
}

struct Shared {
    gate: Gate,
    ui: PathBuf,
    link: Arc<Link>,
    inbound: Inbound,
}

fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    for stream in listener.incoming().flatten() {
        let shared = Arc::clone(shared);
        thread::spawn(move || serve(stream, &shared));
    }
}

/// Serves one connection; any I/O failure just drops it.
fn serve(mut stream: TcpStream, shared: &Shared) -> io::Result<()> {
    stream.set_read_timeout(Some(HEAD_TIMEOUT))?;
    let Some(head) = read_head(&mut stream)? else {
        return Ok(());
    };
    match head.and_then(|head| shared.gate.route(&head)) {
        Err(refusal) => respond(&mut stream, refusal.status(), "text/plain", &[]),
        Ok(Route::Page(file)) => match fs::read(shared.ui.join(&file)) {
            Ok(body) => respond(&mut stream, "200 OK", content_type(&file), &body),
            Err(_) => respond(&mut stream, Refusal::NotFound.status(), "text/plain", &[]),
        },
        Ok(Route::Socket { accept }) => socket(stream, &accept, shared),
        Ok(Route::Image(n)) => match shared.link.png(n) {
            Some(png) => respond(&mut stream, "200 OK", "image/png", &png),
            None => respond(&mut stream, Refusal::NotFound.status(), "text/plain", &[]),
        },
    }
}

/// Reads the request head; `None` when the connection ends first.
fn read_head(stream: &mut TcpStream) -> io::Result<Option<Result<Head, Refusal>>> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Ok(None);
        }
        buffer.extend_from_slice(&chunk[..read]);
        match Head::parse(&buffer) {
            Ok(None) if buffer.len() > MAX_HEAD_BYTES => return Ok(Some(Err(Refusal::TooLarge))),
            Ok(None) => {}
            parsed => return Ok(parsed.transpose()),
        }
    }
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8]) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)
}

fn content_type(file: &str) -> &'static str {
    match file.rsplit_once('.').map(|(_, extension)| extension) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// What the core queued for a tab.
enum Out {
    Text(String),
    Close(String),
}

struct Queued(Sender<Out>);

impl Peer for Queued {
    fn send(&self, text: String) {
        _ = self.0.send(Out::Text(text));
    }

    fn close(&self, reason: &str) {
        _ = self.0.send(Out::Close(reason.to_owned()));
    }
}

fn socket(mut stream: TcpStream, accept: &str, shared: &Shared) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(head.as_bytes())?;
    stream.set_read_timeout(Some(POLL))?;
    // Twice the protocol's limit, so a message just over it is read and answered `too-large`.
    let limit = Some(2 * MAX_MESSAGE_BYTES);
    let config = WebSocketConfig::default()
        .max_message_size(limit)
        .max_frame_size(limit);
    let mut socket = WebSocket::from_raw_socket(stream, Role::Server, Some(config));
    let (sender, queued) = mpsc::channel();
    let ticket = shared.link.attach(Box::new(Queued(sender)));
    let ended = talk(&mut socket, &queued, &shared.inbound);
    shared.link.detach(ticket);
    ended
}

/// Relays between the tab and the core until the connection ends.
fn talk(
    socket: &mut WebSocket<TcpStream>,
    queued: &Receiver<Out>,
    inbound: &Inbound,
) -> io::Result<()> {
    loop {
        for out in queued.try_iter() {
            match out {
                Out::Text(text) => socket.send(Message::text(text)),
                Out::Close(reason) => close(socket, &reason),
            }
            .map_err(io::Error::other)?;
        }
        let answer = match socket.read() {
            Ok(Message::Text(text)) => inbound.receive(&text),
            Ok(Message::Binary(_)) => inbound.receive_binary(),
            Ok(_) => Answer::None,
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                Answer::None
            }
            Err(error) => return Err(io::Error::other(error)),
        };
        match answer {
            Answer::None => Ok(()),
            Answer::Reply(text) => socket.send(Message::text(text)),
            Answer::Close(text) => socket
                .send(Message::text(text))
                .and_then(|()| close(socket, "malformed message")),
        }
        .map_err(io::Error::other)?;
    }
}

fn close(socket: &mut WebSocket<TcpStream>, reason: &str) -> tungstenite::Result<()> {
    socket.close(Some(CloseFrame {
        code: CloseCode::Policy,
        reason: reason.into(),
    }))
}
