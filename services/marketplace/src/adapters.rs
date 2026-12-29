//! The real adapters behind [`crate::ports`]: the system clock, the OS's randomness, GitHub's OAuth
//! API, DNS over HTTPS, the blob store's folder, rate limits in memory (for tests) and what `clamscan` answers
//! (the process itself is run by [`crate::clamav`]), the marketplace and license keys from files,
//! and no payment vendor yet. The HTTP ones take their base URLs, so the tests point them at a local
//! server.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Client;
use rustls_platform_verifier::BuilderVerifierExt;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use notcho_core::catalog::{self, Block, CatalogFile, Unblock};
use notcho_core::license::{self, License, LicenseFile, LicenseRevocation};
use notcho_core::signature::{self, Countersignature, DeveloperKey, SignatureFile};

use crate::payments::{Order, PaymentVendor, VendorEvent, VendorPayout};
use crate::ports::{
    Blobs, BoxFuture, CatalogListing, Clock, Dns, GitHub, GitHubUser, Limiter, Mailer, PortError,
    Random, Signer, Verdict,
};

/// Sent with every request (ADR 0032 §7 names clients `notcho/<version>`).
pub const USER_AGENT: &str = concat!("notcho-marketplace/", env!("CARGO_PKG_VERSION"));
const TIMEOUT: Duration = Duration::from_secs(10);

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> i64 {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
    }
}

pub struct OsRandom;

impl Random for OsRandom {
    fn bytes(&self, len: usize) -> Vec<u8> {
        let mut bytes = vec![0; len];
        getrandom::fill(&mut bytes).expect("the OS has randomness");
        bytes
    }
}

/// HTTPS over rustls (aws-lc-rs, the OS trust store), as notcho-network does (ADR 0010).
pub fn http_client() -> Result<Client, Box<dyn std::error::Error + Send + Sync>> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .and_then(BuilderVerifierExt::with_platform_verifier)?
        .with_no_client_auth();
    Ok(Client::builder()
        .tls_backend_preconfigured(tls)
        .user_agent(USER_AGENT)
        .timeout(TIMEOUT)
        .build()?)
}

fn port_error(error: impl std::fmt::Display) -> PortError {
    PortError(error.to_string())
}

/// Sends `request` and reads a JSON body from a 2xx answer.
async fn json<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T, PortError> {
    let response = request.send().await.map_err(port_error)?;
    let status = response.status();
    let body = response.bytes().await.map_err(port_error)?;
    if !status.is_success() {
        return Err(PortError(format!("HTTP {status}")));
    }
    serde_json::from_slice(&body).map_err(port_error)
}

/// GitHub's OAuth web flow for an OAuth app.
pub struct GitHubOAuth {
    pub client: Client,
    pub client_id: String,
    pub client_secret: String,
    /// `https://github.com`
    pub web: String,
    /// `https://api.github.com`
    pub api: String,
}

#[derive(Deserialize)]
struct AccessToken {
    access_token: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct User {
    id: i64,
    login: String,
}

#[derive(Deserialize)]
struct Email {
    email: String,
    primary: bool,
    verified: bool,
}

impl GitHub for GitHubOAuth {
    fn authorize_url(&self, state: &str) -> String {
        let query: String = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", &self.client_id)
            .append_pair("scope", "user:email")
            .append_pair("state", state)
            .finish();
        format!("{}/login/oauth/authorize?{query}", self.web)
    }

    fn user<'a>(&'a self, code: &'a str) -> BoxFuture<'a, Result<GitHubUser, PortError>> {
        Box::pin(async move {
            let exchange = self
                .client
                .post(format!("{}/login/oauth/access_token", self.web))
                .header("Accept", "application/json")
                .header("Content-Type", "application/json")
                .body(
                    serde_json::json!({
                        "client_id": self.client_id,
                        "client_secret": self.client_secret,
                        "code": code,
                    })
                    .to_string(),
                );
            let answer: AccessToken = json(exchange).await?;
            let token = answer.access_token.ok_or_else(|| {
                PortError(format!(
                    "GitHub refused the code: {}",
                    answer.error.unwrap_or_default()
                ))
            })?;
            let get = |path: &str| {
                self.client
                    .get(format!("{}{path}", self.api))
                    .header("Accept", "application/vnd.github+json")
                    .bearer_auth(&token)
            };
            let user: User = json(get("/user")).await?;
            let emails: Vec<Email> = json(get("/user/emails")).await?;
            let email = emails
                .into_iter()
                .find(|e| e.primary && e.verified)
                .map(|e| e.email);
            Ok(GitHubUser {
                id: user.id,
                login: user.login,
                email,
            })
        })
    }
}

/// DNS over HTTPS, in the JSON form Cloudflare and Google serve.
pub struct DohDns {
    pub client: Client,
    /// e.g. `https://cloudflare-dns.com/dns-query`
    pub endpoint: String,
}

#[derive(Deserialize)]
struct DnsAnswer {
    #[serde(rename = "Status")]
    status: u32,
    #[serde(rename = "Answer", default)]
    answer: Vec<DnsRecord>,
}

#[derive(Deserialize)]
struct DnsRecord {
    #[serde(rename = "type")]
    kind: u16,
    data: String,
}

const TXT: u16 = 16;
const NOERROR: u32 = 0;
const NXDOMAIN: u32 = 3;

/// A TXT record's text: its quoted strings joined, as RFC 7208 §3.3 reads them.
// shortcut: escapes inside the strings (`\"`, `\DDD`) aren't decoded; a verification value never has them.
fn txt_text(data: &str) -> String {
    data.trim().trim_matches('"').split("\" \"").collect()
}

impl Dns for DohDns {
    fn txt<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Vec<String>, PortError>> {
        Box::pin(async move {
            let url =
                url::Url::parse_with_params(&self.endpoint, [("name", name), ("type", "TXT")])
                    .map_err(port_error)?;
            let request = self
                .client
                .get(url)
                .header("Accept", "application/dns-json");
            let answer: DnsAnswer = json(request).await?;
            match answer.status {
                NOERROR | NXDOMAIN => Ok(answer
                    .answer
                    .iter()
                    .filter(|r| r.kind == TXT)
                    .map(|r| txt_text(&r.data))
                    .collect()),
                status => Err(PortError(format!("DNS status {status}"))),
            }
        })
    }
}

/// Writes sign-in links to standard error, for running the service locally.
// shortcut: no mail is sent; add the transactional email vendor's adapter when it is chosen (ADR 0032 §12).
pub struct StderrMailer;

impl Mailer for StderrMailer {
    fn send_sign_in_link<'a>(
        &'a self,
        to: &'a str,
        link: &'a str,
    ) -> BoxFuture<'a, Result<(), PortError>> {
        eprintln!("sign-in link for {to}: {link}");
        Box::pin(std::future::ready(Ok(())))
    }

    fn send_notice<'a>(
        &'a self,
        to: &'a str,
        subject: &'a str,
        body: &'a str,
    ) -> BoxFuture<'a, Result<(), PortError>> {
        eprintln!("notice for {to}: {subject}\n{body}");
        Box::pin(std::future::ready(Ok(())))
    }
}

/// The blob store as files under a folder (ADR 0032 §3), until the R2 adapter replaces it.
// shortcut: writes and reads block the runtime thread while they run, and the files live on
// one machine; fine for one instance with a volume, upgrade to the R2 adapter before scaling out.
pub struct FsBlobs {
    root: std::path::PathBuf,
}

impl FsBlobs {
    #[must_use]
    pub fn new(root: impl Into<std::path::PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Writes beside the target, then renames, so a reader never sees half a file.
    fn write(&self, path: &str, bytes: &[u8]) -> std::io::Result<()> {
        let target = self.root.join(path);
        if target.exists() {
            return Ok(());
        }
        let folder = target.parent().unwrap_or(&self.root);
        std::fs::create_dir_all(folder)?;
        // Each writer its own, so one can't rename another's half-written file into place.
        let mut tag = [0; 8];
        getrandom::fill(&mut tag).expect("the OS has randomness");
        let tag = data_encoding::HEXLOWER.encode(&tag);
        let partial = folder.join(format!(".{}.{tag}.part", path.replace('/', "_")));
        std::fs::write(&partial, bytes)?;
        std::fs::rename(&partial, &target)
    }
}

fn io_error(error: std::io::Error) -> PortError {
    PortError(format!("blob store: {error}"))
}

impl Blobs for FsBlobs {
    fn put<'a>(&'a self, path: &'a str, bytes: &'a [u8]) -> BoxFuture<'a, Result<(), PortError>> {
        Box::pin(std::future::ready(
            self.write(path, bytes).map_err(io_error),
        ))
    }

    fn get<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>, PortError>> {
        let read = match std::fs::read(self.root.join(path)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            other => other.map(Some).map_err(io_error),
        };
        Box::pin(std::future::ready(read))
    }
}

/// Rate limits counted in this process's memory, for tests and tools; the service counts in
/// Postgres ([`crate::postgres::PgLimiter`]).
pub struct MemoryLimiter {
    clock: Arc<dyn Clock>,
    /// Each key's counted events' times, and when the last leaves its window.
    counts: Mutex<HashMap<String, (Vec<i64>, i64)>>,
}

impl MemoryLimiter {
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            counts: Mutex::default(),
        }
    }

    /// How many keys it counts.
    #[must_use]
    pub fn len(&self) -> usize {
        self.counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Limiter for MemoryLimiter {
    fn hit<'a>(
        &'a self,
        key: &'a str,
        limit: u32,
        window: i64,
    ) -> BoxFuture<'a, Result<bool, PortError>> {
        let now = self.clock.now();
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let (hits, ends) = counts.entry(key.to_owned()).or_default();
        hits.retain(|&at| at > now - window);
        let counted = hits.len() < limit as usize;
        if counted {
            hits.push(now);
            *ends = now + window;
        }
        Box::pin(std::future::ready(Ok(counted)))
    }

    fn prune(&self) -> BoxFuture<'_, Result<(), PortError>> {
        let now = self.clock.now();
        self.counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, (_, ends)| *ends > now);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// What `clamscan`'s exit code and output mean: 0 clean, 1 infected (named on its
/// `stdin: <name> FOUND` line), anything else (2, or killed) a failure.
pub fn clamscan_verdict(code: Option<i32>, stdout: &str) -> Result<Verdict, PortError> {
    match code {
        Some(0) => Ok(Verdict::Clean),
        Some(1) => {
            let line = stdout.lines().next().unwrap_or_default();
            let name = line.strip_prefix("stdin: ").unwrap_or(line);
            let name = name.strip_suffix(" FOUND").unwrap_or(name);
            Ok(Verdict::Infected(name.to_owned()))
        }
        other => {
            let code = other.map_or_else(|| "none".to_owned(), |c| c.to_string());
            Err(PortError(format!("clamscan failed (exit {code})")))
        }
    }
}

/// The marketplace key and its separate license key (ADR 0033 §3) held in this process, each read
/// from a file of its 32-byte seed.
// shortcut: the private keys sit on the service's disk and in its memory; replace them with a KMS
// adapter (ADR 0032, Decisions 4) before the marketplace opens.
pub struct KeySigner(pub DeveloperKey, pub DeveloperKey);

/// The key whose seed is the file at `path`; `name` says which, in errors.
fn seed(path: &std::path::Path, name: &str) -> Result<DeveloperKey, PortError> {
    let bytes = std::fs::read(path).map_err(|e| PortError(format!("{name}: {e}")))?;
    let seed = <[u8; 32]>::try_from(bytes.as_slice())
        .map_err(|_| PortError(format!("{name}: the file isn't a 32-byte seed")))?;
    Ok(DeveloperKey::from_seed(seed))
}

impl KeySigner {
    /// The marketplace key whose seed is the file at `signing`, and the license key at `license`.
    pub fn load(
        signing: impl AsRef<std::path::Path>,
        license: impl AsRef<std::path::Path>,
    ) -> Result<Self, PortError> {
        Ok(Self(
            seed(signing.as_ref(), "signing key")?,
            seed(license.as_ref(), "license key")?,
        ))
    }
}

impl Signer for KeySigner {
    fn countersign<'a>(
        &'a self,
        file: &'a SignatureFile,
    ) -> BoxFuture<'a, Result<Countersignature, PortError>> {
        Box::pin(std::future::ready(Ok(signature::countersign(
            file, &self.0,
        ))))
    }

    fn catalog<'a>(
        &'a self,
        listings: &'a [CatalogListing],
        expires: u64,
    ) -> BoxFuture<'a, Result<CatalogFile, PortError>> {
        let signed = catalog::sign_catalog(listings, expires, &self.0);
        Box::pin(std::future::ready(Ok(signed)))
    }

    fn block<'a>(
        &'a self,
        plugin: &'a str,
        versions: &'a str,
        reason: &'a str,
        at: u64,
    ) -> BoxFuture<'a, Result<Block, PortError>> {
        let block = catalog::block(&self.0, plugin, versions, reason, at);
        Box::pin(std::future::ready(Ok(block)))
    }

    fn unblock<'a>(&'a self, block: &'a Block) -> BoxFuture<'a, Result<Unblock, PortError>> {
        Box::pin(std::future::ready(Ok(catalog::unblock(&self.0, block))))
    }

    fn license<'a>(
        &'a self,
        license: &'a License,
    ) -> BoxFuture<'a, Result<LicenseFile, PortError>> {
        Box::pin(std::future::ready(Ok(license::issue(license, &self.1))))
    }

    fn revoke_license<'a>(
        &'a self,
        license: &'a str,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<LicenseRevocation, PortError>> {
        let revocation = license::revoke_license(&self.1, license, reason);
        Box::pin(std::future::ready(Ok(revocation)))
    }
}

/// No merchant of record yet: the owner picks one (ADR 0033, Decisions 1; NOT-486), and its
/// adapter replaces this. Until then checkout, the webhook and the payout schedule refuse.
pub struct NoVendor;

const NO_VENDOR: &str = "no payment vendor configured";

impl PaymentVendor for NoVendor {
    fn checkout<'a>(&'a self, _: &'a Order) -> BoxFuture<'a, Result<String, PortError>> {
        Box::pin(std::future::ready(Err(PortError(NO_VENDOR.to_owned()))))
    }

    fn event(&self, _: &axum::http::HeaderMap, _: &[u8]) -> Result<VendorEvent, PortError> {
        Err(PortError(NO_VENDOR.to_owned()))
    }

    fn cancel<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<(), PortError>> {
        Box::pin(std::future::ready(Err(PortError(NO_VENDOR.to_owned()))))
    }

    fn payouts(&self) -> BoxFuture<'_, Result<Vec<VendorPayout>, PortError>> {
        Box::pin(std::future::ready(Err(PortError(NO_VENDOR.to_owned()))))
    }
}
