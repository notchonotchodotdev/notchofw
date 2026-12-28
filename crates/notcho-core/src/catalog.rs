//! The marketplace's signed catalog and its revocation list (ADR 0031's 2026-12-27 amendment,
//! ADR 0032 §5 and §9). The catalog lists each plugin's newest version, signed by a marketplace
//! key the host ships over `notcho-catalog-v1\n` and the `catalog` object in RFC 8785 canonical
//! JSON, and expires a week after it is signed. The revocation list isn't signed itself: each
//! entry is. A [`Block`] withdraws some versions of one plugin without revoking its developer's
//! key, and an [`Unblock`] lifts one block. [`sign_catalog`], [`block`] and [`unblock`] are what
//! the marketplace writes; [`CatalogFile::verify`], [`RevocationList::parse`],
//! [`Block::verify_by`] and [`Unblock::verify_by`] are what the core checks.

use std::fmt;
use std::time::SystemTime;

use notcho_protocol::manifest::{check_id, engines_include};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::feed::{Release, check_release};
use crate::l10n::{self, Message};
use crate::license::LicenseRevocation;
use crate::signature::{DeveloperKey, PublicKey, Revocation, canonical};

/// The largest catalog, in bytes.
pub const CATALOG_LIMIT: usize = 16 * 1024 * 1024;
/// The largest revocation list, in bytes.
pub const REVOCATIONS_LIMIT: usize = 4 * 1024 * 1024;
const VERSION: u64 = 1;
const CATALOG: &str = "notcho-catalog-v1\n";
const BLOCK: &str = "notcho-block-v1\n";
const UNBLOCK: &str = "notcho-unblock-v1\n";

/// Why a versioned document (a catalog, a revocation list, a license token) wasn't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unread {
    TooLarge,
    Malformed(String),
    /// `v` is a later version of the format.
    Newer(u64),
}

impl Unread {
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::TooLarge => Message::new("document-too-large"),
            Self::Malformed(e) => Message::new("document-malformed").arg("error", e.as_str()),
            Self::Newer(v) => Message::new("document-newer").arg("version", *v),
        }
    }
}

/// Reads `bytes` as `T` once they are at most `limit` bytes and their `v` is 1.
pub(crate) fn read_versioned<T: DeserializeOwned>(bytes: &[u8], limit: usize) -> Result<T, Unread> {
    #[derive(Deserialize)]
    struct Versioned {
        v: Value,
    }
    if bytes.len() > limit {
        return Err(Unread::TooLarge);
    }
    let malformed = |e: serde_json::Error| Unread::Malformed(e.to_string());
    let versioned: Versioned = serde_json::from_slice(bytes).map_err(malformed)?;
    match versioned.v.as_u64() {
        Some(VERSION) => serde_json::from_slice(bytes).map_err(malformed),
        Some(newer) => Err(Unread::Newer(newer)),
        None => Err(Unread::Malformed(format!(
            "`v` is {}, not a version number",
            versioned.v
        ))),
    }
}

/// Seconds since 1970 (UTC) at `now`; a clock before 1970 reads as 1970.
pub(crate) fn seconds(now: SystemTime) -> u64 {
    now.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// A plugin's newest version in the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    pub id: String,
    /// The developer key's fingerprint.
    pub developer: String,
    #[serde(flatten)]
    pub release: Release,
}

/// What the `catalog` object says, read from it. Other fields are signed but not read.
#[derive(Deserialize)]
struct Body {
    expires: u64,
    listings: Vec<Listing>,
}

/// A verified catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    /// The name of the marketplace whose key signed it.
    pub marketplace: String,
    /// When it stops being trusted, in seconds since 1970 (UTC).
    pub expires: u64,
    pub listings: Vec<Listing>,
}

/// A catalog as served. `catalog` is kept as it was read, so every byte of it is what is checked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogFile {
    pub v: u64,
    pub catalog: Value,
    /// The marketplace key that signed it.
    pub key: String,
    pub signature: String,
}

impl CatalogFile {
    /// Reads a catalog: at most [`CATALOG_LIMIT`] bytes, of version 1.
    pub fn parse(bytes: &[u8]) -> Result<Self, CatalogError> {
        read_versioned(bytes, CATALOG_LIMIT).map_err(CatalogError::Unread)
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a catalog serialises")
    }

    /// The catalog, once its `key` is one of the host's `marketplaces` and signed it, it hasn't
    /// expired by `now`, and every listing reads.
    pub fn verify(
        &self,
        marketplaces: &[(String, PublicKey)],
        now: SystemTime,
    ) -> Result<Catalog, CatalogError> {
        let malformed = |e: String| CatalogError::Unread(Unread::Malformed(e));
        let body: Body = serde_json::from_value(self.catalog.clone())
            .map_err(|e| malformed(format!("catalog: {e}")))?;
        let (marketplace, key) = marketplaces
            .iter()
            .find(|(_, key)| key.to_string() == self.key)
            .ok_or_else(|| CatalogError::UnknownKey(self.key.clone()))?;
        if !key.verifies(CATALOG, &canonical(&self.catalog), &self.signature) {
            return Err(CatalogError::BadSignature);
        }
        if seconds(now) >= body.expires {
            return Err(CatalogError::Expired(body.expires));
        }
        for (index, listing) in body.listings.iter().enumerate() {
            check_id(&listing.id)
                .map_err(|e| e.to_string())
                .and_then(|()| check_release(&listing.release))
                .map_err(|why| malformed(format!("listings[{index}]: {why}")))?;
        }
        Ok(Catalog {
            marketplace: marketplace.clone(),
            expires: body.expires,
            listings: body.listings,
        })
    }
}

/// A catalog of `listings` that `expires` (seconds since 1970, UTC), signed by the marketplace's
/// `key`. Each listing is a [`Listing`] or any type that serialises as one with more fields (what
/// a store shows of it): the extra fields are signed but not read.
#[must_use]
pub fn sign_catalog<L: Serialize>(listings: &[L], expires: u64, key: &DeveloperKey) -> CatalogFile {
    let catalog = json!({ "expires": expires, "listings": listings });
    CatalogFile {
        v: VERSION,
        signature: key.sign_as(CATALOG, &catalog),
        catalog,
        key: key.public().to_string(),
    }
}

/// Some versions of one plugin withdrawn by a marketplace (ADR 0032 §9's third level): they don't
/// install, and an installed one is disabled once, without revoking its developer's key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub plugin: String,
    /// An npm range of the versions blocked.
    pub versions: String,
    /// Why, for the user.
    pub reason: String,
    /// When it was made (seconds since 1970, UTC), so the same block made again after an
    /// [`Unblock`] lifted it is another block.
    pub at: u64,
    pub signature: String,
}

impl Block {
    /// Whether `key` signed this block.
    #[must_use]
    pub fn verify_by(&self, key: &PublicKey) -> bool {
        key.verifies(BLOCK, &canonical(&self.signed()), &self.signature)
    }

    /// Whether it blocks `version` of `plugin`.
    #[must_use]
    pub fn covers(&self, plugin: &str, version: &str) -> bool {
        self.plugin == plugin && engines_include(&self.versions, version)
    }

    fn signed(&self) -> Value {
        json!({
            "plugin": self.plugin,
            "versions": self.versions,
            "reason": self.reason,
            "at": self.at,
        })
    }
}

/// Blocks the `versions` (an npm range) of `plugin` for `reason` at time `at`, signed by the
/// marketplace's `key`.
#[must_use]
pub fn block(key: &DeveloperKey, plugin: &str, versions: &str, reason: &str, at: u64) -> Block {
    let mut block = Block {
        plugin: plugin.to_owned(),
        versions: versions.to_owned(),
        reason: reason.to_owned(),
        at,
        signature: String::new(),
    };
    block.signature = key.sign_as(BLOCK, &block.signed());
    block
}

/// A marketplace's lift of one [`Block`] of `plugin`, named by the block's signature: hosts drop
/// that block and never keep it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unblock {
    pub plugin: String,
    /// The signature of the block it lifts.
    pub block: String,
    pub signature: String,
}

impl Unblock {
    /// Whether `key` signed this unblock.
    #[must_use]
    pub fn verify_by(&self, key: &PublicKey) -> bool {
        key.verifies(UNBLOCK, &canonical(&self.signed()), &self.signature)
    }

    /// Whether it lifts `block`.
    #[must_use]
    pub fn names(&self, block: &Block) -> bool {
        self.block == block.signature
    }

    fn signed(&self) -> Value {
        json!({ "plugin": self.plugin, "block": self.block })
    }
}

/// Lifts `block`, signed by the marketplace's `key`.
#[must_use]
pub fn unblock(key: &DeveloperKey, block: &Block) -> Unblock {
    let mut unblock = Unblock {
        plugin: block.plugin.clone(),
        block: block.signature.clone(),
        signature: String::new(),
    };
    unblock.signature = key.sign_as(UNBLOCK, &unblock.signed());
    unblock
}

/// The marketplace's revocation list: revoked keys, version blocks, the lifts of blocks and
/// revoked licenses. Each entry carries its own signature, which the registry checks as it keeps
/// it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevocationList {
    pub v: u64,
    #[serde(default)]
    pub revocations: Vec<Revocation>,
    #[serde(default)]
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub unblocks: Vec<Unblock>,
    #[serde(default)]
    pub licenses: Vec<LicenseRevocation>,
}

impl RevocationList {
    /// Reads a revocation list: at most [`REVOCATIONS_LIMIT`] bytes, of version 1.
    pub fn parse(bytes: &[u8]) -> Result<Self, Unread> {
        read_versioned(bytes, REVOCATIONS_LIMIT)
    }
}

/// Why a catalog was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    Unread(Unread),
    /// Signed by this key, which isn't a marketplace key the host ships.
    UnknownKey(String),
    BadSignature,
    /// It expired at this time, in seconds since 1970 (UTC).
    Expired(u64),
}

impl CatalogError {
    /// What went wrong, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::Unread(e) => e.message(),
            Self::UnknownKey(key) => Message::new("catalog-unknown-key").arg("key", key.as_str()),
            Self::BadSignature => Message::new("catalog-bad-signature"),
            Self::Expired(at) => Message::new("catalog-expired").arg("expires", at.to_string()),
        }
    }
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for CatalogError {}
