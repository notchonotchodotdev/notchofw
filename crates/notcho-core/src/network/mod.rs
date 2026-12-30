//! The network service (spec §3.2, §13.3). `Resolver` turns a hostname into addresses and
//! `HttpClient` sends one HTTP exchange; [`FilteringResolver`] refuses every address a plugin may
//! not reach, so a name that resolves (or rebinds) to one is blocked. [`Fetcher`] applies the
//! fetch policy on top: permission, allowlist, redirects, limits; [`Images`] loads remote
//! images through it. The real adapters live outside
//! the core (`notcho-network`); the in-memory fakes here serve the tests.

mod address;
mod fetch;
mod image;
mod memory;
mod policy;

use std::fmt;
use std::net::IpAddr;
use std::time::Duration;

use url::Url;

pub use address::{FilteringResolver, LocalhostResolver, is_public};
pub use fetch::{
    Caller, Deliver, Exchange, FetchRequest, FetchResponse, Fetcher, Finished, MAX_CONCURRENT,
    MAX_REDIRECTS, MAX_WAITING, Stopped, TOTAL_TIMEOUT,
};
pub use image::{
    DECODE_WORKERS, Decoded, Decoder, IMAGE_CACHE_BYTES, Image, ImageCache, ImageError, Images,
    InlineDecoder, MAX_IMAGE_CACHE_BYTES, MAX_IMAGE_FETCHES, MAX_IMAGE_SIDE, MAX_SHOWN_SIDE,
    Purpose, Read, ThreadDecoder, decode_image, image_cache_bytes, shown_side,
};
pub use memory::{MemoryHttpClient, MemoryResolver};
pub use policy::Scope;
pub use policy::allows;

/// The most body bytes a plugin's fetch may read, counted while it streams and after
/// decompression.
pub const MAX_BODY: usize = 10 * 1024 * 1024;

/// Turns a hostname into the addresses to connect to.
pub trait Resolver: Send + Sync {
    /// Every address of `host`. Blocks until the lookup is done.
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ResolveError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    /// `host` resolves to `address`, which plugins may not reach.
    Blocked { host: String, address: IpAddr },
    /// The lookup failed; the text says why.
    Failed(String),
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blocked { host, address } => blocked(f, host, *address),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ResolveError {}

fn blocked(f: &mut fmt::Formatter<'_>, host: &str, address: IpAddr) -> fmt::Result {
    write!(
        f,
        "`{host}` resolves to {address}, which plugins may not reach (loopback, private, \
         link-local, CGNAT, multicast or cloud-metadata)"
    )
}

/// One HTTP exchange: no redirect is followed, no cookie is kept, no proxy is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub url: Url,
    /// Name and value pairs, sent in order. Values are byte strings: one char per byte, so a
    /// char above U+00FF fails the exchange.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The whole exchange, body included, must finish within this.
    pub timeout: Duration,
    /// The most body bytes the response may have: [`MAX_BODY`] for a plugin's fetch, a package's
    /// own size for an update's download (§13.6).
    pub max_body: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    /// Values are byte strings, one char per byte, as the web's `Headers` reads them.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// The host resolved to an address plugins may not reach.
    Blocked { host: String, address: IpAddr },
    /// The request's timeout passed first.
    TimedOut,
    /// The body grew past the request's `max_body`.
    BodyTooLarge,
    /// Anything else (refused connection, TLS, malformed response); the text says what.
    Failed(String),
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blocked { host, address } => blocked(f, host, *address),
            Self::TimedOut => f.write_str("the request timed out"),
            Self::BodyTooLarge => f.write_str("the response body is over the request's size limit"),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for HttpError {}

/// Receives an exchange's outcome, once, on any thread.
pub type Done = Box<dyn FnOnce(Result<HttpResponse, HttpError>) + Send>;

/// Sends HTTP exchanges.
pub trait HttpClient: Send + Sync {
    /// Starts sending `request` and returns at once. `done` gets the outcome, at most once.
    fn send(&self, request: HttpRequest, done: Done) -> Box<dyn InFlight>;
}

/// An exchange still running.
pub trait InFlight: Send {
    /// Stops the exchange; its `done` is dropped unanswered, unless the outcome was already
    /// being delivered, so callers ignore answers to exchanges they aborted.
    fn abort(self: Box<Self>);
}
