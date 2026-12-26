//! Who may come in (spec §13.4): every request must name this server by a loopback `Host`, which
//! defeats DNS rebinding; the socket also needs our own `Origin`, which defeats cross-site
//! WebSocket hijacking, and the token from the URL the developer was given.

use std::io;

use tungstenite::handshake::derive_accept_key;

/// Largest request head read, in bytes.
pub const MAX_HEAD_BYTES: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
/// Where the simulator UI opens its socket.
pub const SOCKET_PATH: &str = "/ws";
/// Where image pixels are served: `/images/<n>.png?token=<token>`.
pub const IMAGES_PATH: &str = "/images/";
/// Where `notcho dev --app` opens the app's developer connection (spec §13.4).
pub const DEVELOPER_PATH: &str = "/developer";
/// Where a guest app opens the host's handoff channel (spec §15.8); its token comes in `hello`.
pub const HANDOFF_PATH: &str = "/handoff";

/// Why a request is turned away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    BadRequest,
    /// A wrong or missing token.
    BadToken,
    /// A `Host` that isn't this server on loopback, or none.
    ForeignHost,
    /// An `Origin` that isn't the UI this server serves, or none.
    ForeignOrigin,
    NotFound,
    MethodNotAllowed,
    /// A head over `MAX_HEAD_BYTES`.
    TooLarge,
}

impl Refusal {
    /// The HTTP status line's code and reason.
    pub fn status(self) -> &'static str {
        match self {
            Self::BadRequest => "400 Bad Request",
            Self::BadToken => "401 Unauthorized",
            Self::ForeignHost | Self::ForeignOrigin => "403 Forbidden",
            Self::NotFound => "404 Not Found",
            Self::MethodNotAllowed => "405 Method Not Allowed",
            Self::TooLarge => "431 Request Header Fields Too Large",
        }
    }
}

/// Where a let-in request goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// A file of the UI, relative to its folder, with `/` separators.
    Page(String),
    /// The WebSocket, with the `Sec-WebSocket-Accept` value to answer.
    Socket { accept: String },
    /// The PNG of the image the link offered as number `n`.
    Image(u64),
}

/// An HTTP request head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub method: String,
    pub target: String,
    headers: Vec<(String, Vec<u8>)>,
    /// Bytes the head took, its blank line included.
    pub length: usize,
}

impl Head {
    /// Reads the head at the start of `bytes`; `None` while it is incomplete.
    pub fn parse(bytes: &[u8]) -> Result<Option<Self>, Refusal> {
        let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
        let mut request = httparse::Request::new(&mut headers);
        let httparse::Status::Complete(length) =
            request.parse(bytes).map_err(|_| Refusal::BadRequest)?
        else {
            return Ok(None);
        };
        // A complete head always has a method and a target.
        Ok(Some(Self {
            method: request.method.unwrap_or_default().to_owned(),
            target: request.path.unwrap_or_default().to_owned(),
            headers: request
                .headers
                .iter()
                .map(|h| (h.name.to_ascii_lowercase(), h.value.to_vec()))
                .collect(),
            length,
        }))
    }

    /// The first header called `name` (lowercase), if it is text.
    fn header(&self, name: &str) -> Option<&str> {
        let (_, value) = self.headers.iter().find(|(n, _)| n == name)?;
        std::str::from_utf8(value).ok()
    }
}

/// Lets requests in or turns them away, for a server on loopback `port` with `token`.
pub struct Gate {
    port: u16,
    token: String,
}

impl Gate {
    pub fn new(port: u16, token: impl Into<String>) -> Self {
        Self {
            port,
            token: token.into(),
        }
    }

    pub fn route(&self, head: &Head) -> Result<Route, Refusal> {
        let (path, query) = self.get(head)?;
        if path == SOCKET_PATH {
            return self.socket(head, query);
        }
        if let Some(image) = path.strip_prefix(IMAGES_PATH) {
            let n = image.strip_suffix(".png").and_then(|n| n.parse().ok());
            let n = n.ok_or(Refusal::NotFound)?;
            return if self.has_token(query) {
                Ok(Route::Image(n))
            } else {
                Err(Refusal::BadToken)
            };
        }
        page(path).ok_or(Refusal::NotFound)
    }

    /// The app's developer connection (spec §13.4), with the `Sec-WebSocket-Accept` value to
    /// answer. `notcho dev --app` isn't a browser, so a request with any `Origin` is from one.
    pub fn developer(&self, head: &Head) -> Result<String, Refusal> {
        let (path, query) = self.get(head)?;
        if path != DEVELOPER_PATH {
            return Err(Refusal::NotFound);
        }
        if head.headers.iter().any(|(name, _)| name == "origin") {
            return Err(Refusal::ForeignOrigin);
        }
        self.upgrade(head, query)
    }

    /// The handoff channel (spec §15.8), with the `Sec-WebSocket-Accept` value to answer. Its
    /// token comes in `hello`, so only the path, the `Host` and the upgrade are checked here; a
    /// guest app isn't a browser, so a request with any `Origin` is from one.
    pub fn handoff(&self, head: &Head) -> Result<String, Refusal> {
        let (path, _) = self.get(head)?;
        if path != HANDOFF_PATH {
            return Err(Refusal::NotFound);
        }
        if head.headers.iter().any(|(name, _)| name == "origin") {
            return Err(Refusal::ForeignOrigin);
        }
        accept(head)
    }

    /// A `GET` naming this server by a loopback `Host`: its path and query.
    fn get<'a>(&self, head: &'a Head) -> Result<(&'a str, &'a str), Refusal> {
        if !head
            .header("host")
            .is_some_and(|host| self.is_loopback(host))
        {
            return Err(Refusal::ForeignHost);
        }
        if head.method != "GET" {
            return Err(Refusal::MethodNotAllowed);
        }
        Ok(head
            .target
            .split_once('?')
            .unwrap_or((head.target.as_str(), "")))
    }

    fn socket(&self, head: &Head, query: &str) -> Result<Route, Refusal> {
        let origin = head
            .header("origin")
            .and_then(|o| o.strip_prefix("http://"));
        if !origin.is_some_and(|host| self.is_loopback(host)) {
            return Err(Refusal::ForeignOrigin);
        }
        let accept = self.upgrade(head, query)?;
        Ok(Route::Socket { accept })
    }

    /// A WebSocket upgrade with the token: the `Sec-WebSocket-Accept` value to answer.
    fn upgrade(&self, head: &Head, query: &str) -> Result<String, Refusal> {
        if !self.has_token(query) {
            return Err(Refusal::BadToken);
        }
        accept(head)
    }

    /// Whether `authority` is this server: `127.0.0.1` or `localhost`, with our port.
    /// Whether `query` carries the token, compared in constant time.
    fn has_token(&self, query: &str) -> bool {
        let token = query
            .split('&')
            .find_map(|field| field.strip_prefix("token="));
        token.is_some_and(|token| same(token.as_bytes(), self.token.as_bytes()))
    }

    fn is_loopback(&self, authority: &str) -> bool {
        let Some((name, port)) = authority.rsplit_once(':') else {
            return false;
        };
        port == self.port.to_string()
            && (name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost"))
    }
}

/// A WebSocket upgrade: the `Sec-WebSocket-Accept` value to answer.
fn accept(head: &Head) -> Result<String, Refusal> {
    let upgrade = head
        .header("upgrade")
        .is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
    match head.header("sec-websocket-key") {
        Some(key) if upgrade => Ok(derive_accept_key(key.as_bytes())),
        _ => Err(Refusal::BadRequest),
    }
}

/// The UI file `path` names: plain segments only, never leaving the UI's folder. Nothing is
/// percent-decoded, so an encoded name just isn't found.
fn page(path: &str) -> Option<Route> {
    if path == "/" {
        return Some(Route::Page("index.html".into()));
    }
    let file = path.strip_prefix('/')?;
    let plain =
        |segment: &str| !matches!(segment, "" | "." | "..") && !segment.contains(['\\', ':', '%']);
    file.split('/').all(plain).then(|| Route::Page(file.into()))
}

/// Compares in time that depends only on the lengths, so the token can't be guessed byte by byte.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// A fresh 128-bit token, in hex, from the OS's secure random source.
pub fn random_token() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
