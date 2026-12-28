//! The ports the account logic depends on (spec §3.2): the clock, randomness, mail, GitHub, DNS,
//! rate limits and the malware scanner. Real adapters are in [`crate::adapters`]; the tests use fakes.

use std::future::Future;
use std::pin::Pin;

/// A boxed future, so ports stay object-safe.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A port's failure, with a message for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortError(pub String);

/// Wall-clock time.
pub trait Clock: Send + Sync {
    /// Seconds since the Unix epoch.
    fn now(&self) -> i64;
}

/// Unpredictable bytes, for tokens, codes and ids.
pub trait Random: Send + Sync {
    fn bytes(&self, len: usize) -> Vec<u8>;
}

/// Sends the mail sign-in needs.
pub trait Mailer: Send + Sync {
    /// Mails `link`, a single-use sign-in link, to `to`.
    fn send_sign_in_link<'a>(
        &'a self,
        to: &'a str,
        link: &'a str,
    ) -> BoxFuture<'a, Result<(), PortError>>;
}

/// A GitHub user, as GitHub's OAuth app sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubUser {
    pub id: i64,
    pub login: String,
    /// Their primary email, only if GitHub has verified it.
    pub email: Option<String>,
}

/// GitHub's OAuth web flow.
pub trait GitHub: Send + Sync {
    /// Where to send the browser to sign in, carrying `state` back.
    fn authorize_url(&self, state: &str) -> String;
    /// The user who signed in, from the callback's `code`.
    fn user<'a>(&'a self, code: &'a str) -> BoxFuture<'a, Result<GitHubUser, PortError>>;
}

/// DNS lookups.
pub trait Dns: Send + Sync {
    /// The TXT records of `name`, each as one string; none when the name has none.
    fn txt<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Vec<String>, PortError>>;
}

/// Where uploaded files are kept: a folder here, Cloudflare R2 later (ADR 0032 §3). Paths name
/// their content by hash, so a file is written once and never changes.
pub trait Blobs: Send + Sync {
    /// Stores `bytes` at `path`; a path already stored keeps what it holds.
    fn put<'a>(&'a self, path: &'a str, bytes: &'a [u8]) -> BoxFuture<'a, Result<(), PortError>>;
    /// The bytes at `path`, if any.
    fn get<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>, PortError>>;
}

/// Counts events for rate limits (ADR 0032 §7).
pub trait Limiter: Send + Sync {
    /// Counts one more event under `key`; false once that makes more than `limit` in the current
    /// window of `window` seconds.
    fn hit(&self, key: &str, limit: u32, window: i64) -> bool;
    /// Forgets the counts whose window has ended.
    fn prune(&self);
}

/// What a malware scan found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    /// Malware, by the scanner's name for it.
    Infected(String),
}

/// Scans a file for malware: ClamAV (ADR 0032, Decisions 11).
pub trait Scanner: Send + Sync {
    fn scan<'a>(&'a self, bytes: &'a [u8]) -> BoxFuture<'a, Result<Verdict, PortError>>;
}
