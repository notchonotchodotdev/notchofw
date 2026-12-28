//! Update feeds (ADR 0031's amendment, spec §13.6). A plugin's manifest names its feed's URL; the
//! feed lists its released versions, each with where to download it and the package's size and
//! SHA-256, signed by the developer's key over `notcho-feed-v1\n` and the `feed` object in RFC 8785
//! canonical JSON. It is trusted by the plugin's pin, as an update's package is. Revocations travel
//! beside it, each signed on its own. [`sign_feed`] is what `notcho feed` writes; [`FeedFile::verify`],
//! [`newest`] and [`check_download`] are what the core checks.

use std::fmt;
use std::time::SystemTime;

use notcho_protocol::manifest::{Version, engines_include, is_semver_range};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::l10n::{self, Message};
use crate::package::{MAX_COMPRESSED, PackageError, read_package_file};
use crate::signature::{
    self, DeveloperKey, PublicKey, Revocation, Rotation, SignatureError, Verified, canonical,
};
use crate::trust::{self, Pin, TrustError};
use crate::updates::reachable;

/// The largest feed, in bytes.
pub const FEED_LIMIT: usize = 256 * 1024;
const VERSION: u64 = 1;
const FEED: &str = "notcho-feed-v1\n";

/// One released version: what it runs on and where its package is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    /// Its manifest's `engines.notcho`.
    pub notcho: String,
    /// The package's `https://` URL.
    pub url: String,
    /// `sha256:` and the package's hex SHA-256.
    pub sha256: String,
    /// The package's size in bytes.
    pub size: u64,
}

/// What the `feed` object says, read from it.
#[derive(Deserialize)]
struct Body {
    plugin: String,
    developer: String,
    /// When the feed stops being trusted, in seconds since 1970 (UTC): an old copy served to hold
    /// a plugin back (TUF's freeze attack) is refused once it expires.
    expires: u64,
    versions: Vec<Release>,
}

/// A feed as served. `feed` is kept as it was read, so every byte of it is what is checked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeedFile {
    pub v: u64,
    pub feed: Value,
    pub signature: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotations: Vec<Rotation>,
    /// Outside the signature: each verifies on its own, so a mirror may add one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revocations: Vec<Revocation>,
}

impl FeedFile {
    /// Reads a feed: at most [`FEED_LIMIT`] bytes, of version 1.
    pub fn parse(bytes: &[u8]) -> Result<Self, FeedError> {
        #[derive(Deserialize)]
        struct Versioned {
            v: Value,
        }
        if bytes.len() > FEED_LIMIT {
            return Err(FeedError::TooLarge);
        }
        let malformed = |e: serde_json::Error| FeedError::Malformed(e.to_string());
        let versioned: Versioned = serde_json::from_slice(bytes).map_err(malformed)?;
        match versioned.v.as_u64() {
            Some(VERSION) => serde_json::from_slice(bytes).map_err(malformed),
            Some(newer) => Err(FeedError::Newer(newer)),
            None => Err(FeedError::Malformed(format!(
                "`v` is {}, not a version number",
                versioned.v
            ))),
        }
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a feed serialises") + "\n"
    }

    /// The versions of `plugin` this feed releases, once it names `plugin`, is signed by its
    /// `developer` key, its rotations chain to that key, the trust rules accept it for a plugin
    /// pinned as `pin` with `revoked` keys, it hasn't expired by `now`, and every version reads.
    pub fn verify(
        &self,
        plugin: &str,
        pin: &Pin,
        revoked: &[PublicKey],
        now: SystemTime,
    ) -> Result<Vec<Release>, FeedError> {
        let body: Body = serde_json::from_value(self.feed.clone())
            .map_err(|e| FeedError::Malformed(format!("feed: {e}")))?;
        if body.plugin != plugin {
            return Err(FeedError::OtherPlugin(body.plugin));
        }
        let developer: PublicKey = body.developer.parse().map_err(FeedError::Signature)?;
        if !developer.verifies(FEED, &canonical(&self.feed), &self.signature) {
            return Err(FeedError::BadSignature);
        }
        let chain =
            signature::check_rotations(&self.rotations, developer).map_err(FeedError::Signature)?;
        let verified = Verified {
            developer,
            chain,
            marketplace: None,
            unknown_countersigner: None,
        };
        trust::check(Some(&verified), pin, revoked).map_err(FeedError::Untrusted)?;
        let now = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        if now >= body.expires {
            return Err(FeedError::Expired(body.expires));
        }
        for (index, release) in body.versions.iter().enumerate() {
            check_release(release)
                .map_err(|why| FeedError::Malformed(format!("versions[{index}]: {why}")))?;
        }
        Ok(body.versions)
    }
}

pub(crate) fn check_release(release: &Release) -> Result<(), String> {
    if parse_version(&release.version).is_none() {
        return Err(format!("`{}` is not a semver version", release.version));
    }
    if !is_semver_range(&release.notcho) {
        return Err(format!("`{}` is not a semver range", release.notcho));
    }
    // An address would bypass the network port's filtering resolver: refused here, before any
    // download is tried, as [`crate::updates`] refuses it.
    if !Url::parse(&release.url).is_ok_and(|url| reachable(&url)) {
        return Err(format!(
            "`{}` is not an https URL with a host name",
            release.url
        ));
    }
    let hex = release.sha256.strip_prefix("sha256:").unwrap_or_default();
    if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(format!("`{}` is not a sha256: hash", release.sha256));
    }
    if release.size == 0 || release.size > MAX_COMPRESSED {
        return Err(format!("{} bytes is not a package's size", release.size));
    }
    Ok(())
}

fn parse_version(text: &str) -> Option<Version> {
    Version::parse(text).ok().filter(|v| v.to_string() == text)
}

/// The newest of `releases` above `installed` that notcho `host` runs: a pre-release only when
/// `installed` is one.
#[must_use]
pub fn newest<'a>(releases: &'a [Release], installed: &Version, host: &str) -> Option<&'a Release> {
    let pre = installed.is_prerelease();
    releases
        .iter()
        .filter_map(|release| Some((parse_version(&release.version)?, release)))
        .filter(|(version, release)| {
            version > installed
                && (pre || !version.is_prerelease())
                && engines_include(&release.notcho, host)
        })
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, release)| release)
}

/// Where a [`Release`] came from: a plugin's feed, or the marketplace's store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Feed,
    Store,
}

impl Source {
    /// Its name in messages, which word each refusal for it.
    const fn name(self) -> &'static str {
        match self {
            Self::Feed => "feed",
            Self::Store => "store",
        }
    }
}

/// Checks a downloaded package against the `release` of `plugin` it was fetched for, `from` a
/// feed or the store: its size, its hash, and its manifest's `id` and `version`.
pub fn check_download(
    release: &Release,
    plugin: &str,
    bytes: &[u8],
    from: Source,
) -> Result<(), FeedError> {
    if bytes.len() as u64 != release.size {
        return Err(FeedError::WrongSize {
            expected: release.size,
            got: bytes.len() as u64,
            from,
        });
    }
    if signature::hash(bytes) != release.sha256 {
        return Err(FeedError::WrongHash(from));
    }
    let package = read_package_file(&mut &*bytes).map_err(FeedError::Package)?;
    let manifest: Value = serde_json::from_str(&package.manifest).unwrap_or(Value::Null);
    let field = |name| manifest[name].as_str().unwrap_or_default().to_owned();
    let (id, version) = (field("id"), field("version"));
    if id != plugin || version != release.version {
        return Err(FeedError::OtherPackage { id, version, from });
    }
    Ok(())
}

/// A feed of `plugin`'s `versions` that `expires` (seconds since 1970, UTC), signed by `key`
/// (`notcho feed`).
#[must_use]
pub fn sign_feed(plugin: &str, versions: &[Release], expires: u64, key: &DeveloperKey) -> FeedFile {
    let feed = json!({
        "plugin": plugin,
        "developer": key.public().to_string(),
        "expires": expires,
        "versions": versions,
    });
    FeedFile {
        v: VERSION,
        signature: key.sign_as(FEED, &feed),
        feed,
        rotations: Vec::new(),
        revocations: Vec::new(),
    }
}

/// Why a feed or what it pointed to was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedError {
    TooLarge,
    Malformed(String),
    /// `v` is a later version of the format.
    Newer(u64),
    /// The feed is for this plugin.
    OtherPlugin(String),
    /// Its developer key or a rotation doesn't read or verify.
    Signature(SignatureError),
    BadSignature,
    Untrusted(TrustError),
    /// It expired at this time, in seconds since 1970 (UTC).
    Expired(u64),
    WrongSize {
        expected: u64,
        got: u64,
        from: Source,
    },
    WrongHash(Source),
    Package(PackageError),
    /// The package downloaded is this plugin and version.
    OtherPackage {
        id: String,
        version: String,
        from: Source,
    },
}

impl FeedError {
    /// What went wrong, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::TooLarge => Message::new("feed-too-large"),
            Self::Malformed(e) => Message::new("feed-malformed").arg("error", e.as_str()),
            Self::Newer(v) => Message::new("feed-newer").arg("version", *v),
            Self::OtherPlugin(plugin) => {
                Message::new("feed-other-plugin").arg("plugin", plugin.as_str())
            }
            Self::Signature(e) => Message::new("feed-signature").arg("error", e.message()),
            Self::BadSignature => Message::new("feed-bad-signature"),
            Self::Untrusted(e) => Message::new("feed-untrusted").arg("error", e.message()),
            Self::Expired(at) => Message::new("feed-expired").arg("expires", at.to_string()),
            Self::WrongSize {
                expected,
                got,
                from,
            } => Message::new("feed-wrong-size")
                .arg("expected", *expected)
                .arg("got", *got)
                .arg("source", from.name()),
            Self::WrongHash(from) => Message::new("feed-wrong-hash").arg("source", from.name()),
            Self::Package(e) => Message::new("feed-package").arg("error", e.message()),
            Self::OtherPackage { id, version, from } => Message::new("feed-other-package")
                .arg("id", id.as_str())
                .arg("version", version.as_str())
                .arg("source", from.name()),
        }
    }
}

impl fmt::Display for FeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for FeedError {}
