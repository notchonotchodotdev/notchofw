//! The ports the account logic depends on (spec §3.2): the clock, randomness, mail, GitHub, DNS,
//! rate limits, the malware scanner, app builds' code signatures and the marketplace's signing key. Real adapters are in [`crate::adapters`]; the tests use fakes.

use std::future::Future;
use std::pin::Pin;

use notcho_core::catalog::{Block, CatalogFile, Listing, Unblock};
use notcho_core::license::{License, LicenseFile, LicenseRevocation};
use notcho_core::signature::{Countersignature, SignatureFile};
use serde::Serialize;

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

/// Sends the marketplace's mail.
pub trait Mailer: Send + Sync {
    /// Mails `link`, a single-use sign-in link, to `to`.
    fn send_sign_in_link<'a>(
        &'a self,
        to: &'a str,
        link: &'a str,
    ) -> BoxFuture<'a, Result<(), PortError>>;
    /// Mails a notice to `to`: `subject` and a plain-text `body`.
    fn send_notice<'a>(
        &'a self,
        to: &'a str,
        subject: &'a str,
        body: &'a str,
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

/// Counts events for rate limits (ADR 0032 §7) in a sliding window: no fixed window's end lets
/// twice the limit through (NOT-543).
pub trait Limiter: Send + Sync {
    /// Counts one more event under `key`, unless `limit` were counted in the last `window` seconds:
    /// then false, and it isn't counted.
    fn hit<'a>(
        &'a self,
        key: &'a str,
        limit: u32,
        window: i64,
    ) -> BoxFuture<'a, Result<bool, PortError>>;
    /// Forgets the keys whose counted events all left their window.
    fn prune(&self) -> BoxFuture<'_, Result<(), PortError>>;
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

/// What can be told of an app build's code signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signing {
    /// Signed, as far as the check goes, and how.
    Signed(String),
    /// Unsigned, or the check can't tell: why, for the reviewer.
    Unverified(String),
}

/// Checks an app build's code signature: macOS's (and its notarization) or Windows' Authenticode
/// (NOT-532). [`crate::signing::SignatureShape`] only looks for one in pure Rust; a verifier
/// that validates the chains can take its place.
pub trait CodeSigning: Send + Sync {
    /// The build for `os` (`macos` or `windows`), its file's `bytes`.
    fn check<'a>(
        &'a self,
        os: &'a str,
        bytes: &'a [u8],
    ) -> BoxFuture<'a, Result<Signing, PortError>>;
}

/// A catalog listing with what the in-app store shows of it (`notcho_core::store::StoreListing`),
/// signed with the rest of the catalog. A field the listing lacks is left out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogListing {
    #[serde(flatten)]
    pub listing: Listing,
    pub name: String,
    pub summary: String,
    /// The listing's first category.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// The developer's verified domain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// The average rating, 1 to 5.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<f64>,
    /// The permissions its manifest asks for, by their manifest names.
    pub permissions: Vec<String>,
}

/// The marketplace's signing key (ADR 0032 §4 step 4, §5, §9), and its separate license key
/// (ADR 0033 §3): a KMS in production, so the private keys never leave it. Each method signs
/// through `notcho_core`, with its own prefix.
pub trait Signer: Send + Sync {
    /// The countersignature over `file`'s statement.
    fn countersign<'a>(
        &'a self,
        file: &'a SignatureFile,
    ) -> BoxFuture<'a, Result<Countersignature, PortError>>;
    /// The catalog of `listings` that `expires` (seconds since 1970, UTC).
    fn catalog<'a>(
        &'a self,
        listings: &'a [CatalogListing],
        expires: u64,
    ) -> BoxFuture<'a, Result<CatalogFile, PortError>>;
    /// A block of the `versions` (an npm range) of `plugin`, for `reason`.
    fn block<'a>(
        &'a self,
        plugin: &'a str,
        versions: &'a str,
        reason: &'a str,
        at: u64,
    ) -> BoxFuture<'a, Result<Block, PortError>>;
    /// The lift of `block` (`notcho_core::catalog::unblock`).
    fn unblock<'a>(&'a self, block: &'a Block) -> BoxFuture<'a, Result<Unblock, PortError>>;
    /// `license` as a token, signed by the license key (`notcho_core::license::issue`).
    fn license<'a>(&'a self, license: &'a License)
    -> BoxFuture<'a, Result<LicenseFile, PortError>>;
    /// The revocation of license `license` (its id) for `reason`, signed by the license key
    /// (`notcho_core::license::revoke_license`).
    fn revoke_license<'a>(
        &'a self,
        license: &'a str,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<LicenseRevocation, PortError>>;
}
