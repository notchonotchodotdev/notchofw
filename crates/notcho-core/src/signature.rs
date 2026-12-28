//! Package signatures (ADR 0031, spec §13.6). `notcho.sig` holds a statement (the plugin, its
//! version, the developer's Ed25519 key and the SHA-256 of every other file), the developer's
//! signature over it, optional key rotations and a marketplace countersignature. Each kind of
//! signature signs its own prefix and then RFC 8785 canonical JSON, so one can't be replayed as
//! another. [`sign`] is what `notcho pack` writes; [`verify`] is what the core checks.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::l10n::{self, Message};
use crate::package::{Package, files};

/// The largest `notcho.sig`, in bytes.
pub const SIGNATURE_LIMIT: usize = 64 * 1024;
const VERSION: u64 = 1;
const KEY_PREFIX: &str = "ed25519:";
const HASH_PREFIX: &str = "sha256:";
const PACKAGE: &str = "notcho-package-v1\n";
const MARKETPLACE: &str = "notcho-marketplace-v1\n";
const ROTATE: &str = "notcho-rotate-v1\n";
const REVOKE: &str = "notcho-revoke-v1\n";
const ACCOUNT: &str = "notcho-account-v1\n";

/// A developer's or a marketplace's public key, written `ed25519:<base64url>`: 32 bytes that
/// [`FromStr`] has checked are a point on the curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    /// The first 8 bytes of the key's SHA-256 in hex, as four groups: `3f2a 91c0 7be4 05d1`. The
    /// buy and restore pages show a device key's, and so does notcho's Settings (NOT-543).
    #[must_use]
    pub fn fingerprint(&self) -> String {
        let digest = Sha256::digest(self.0);
        digest[..8]
            .chunks(2)
            .map(|pair| format!("{:02x}{:02x}", pair[0], pair[1]))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Whether `signature` is this key's [`sign_account_link`] for `account` and `nonce`.
    #[must_use]
    pub fn verifies_account_link(&self, account: &str, nonce: &str, signature: &str) -> bool {
        self.verifies(
            ACCOUNT,
            &canonical(&json!({ "account": account, "nonce": nonce })),
            signature,
        )
    }

    /// Whether `signature` (base64url) signs `prefix` and then `message` with this key.
    pub(crate) fn verifies(&self, prefix: &str, message: &str, signature: &str) -> bool {
        let signature = URL_SAFE_NO_PAD
            .decode(signature)
            .ok()
            .and_then(|bytes| Signature::from_slice(&bytes).ok());
        VerifyingKey::from_bytes(&self.0)
            .ok()
            .zip(signature)
            .is_some_and(|(key, signature)| {
                key.verify_strict(format!("{prefix}{message}").as_bytes(), &signature)
                    .is_ok()
            })
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{KEY_PREFIX}{}", URL_SAFE_NO_PAD.encode(self.0))
    }
}

impl FromStr for PublicKey {
    type Err = SignatureError;

    /// Only a point on the curve reads, so a key that can never verify is refused as unreadable.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.strip_prefix(KEY_PREFIX)
            .and_then(|encoded| URL_SAFE_NO_PAD.decode(encoded).ok())
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
            .filter(|bytes| VerifyingKey::from_bytes(bytes).is_ok())
            .map(Self)
            .ok_or_else(|| SignatureError::BadKey(text.to_owned()))
    }
}

/// A private signing key, from its 32-byte seed.
pub struct DeveloperKey(SigningKey);

impl DeveloperKey {
    #[must_use]
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&seed))
    }

    #[must_use]
    pub fn seed(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    #[must_use]
    pub fn public(&self) -> PublicKey {
        PublicKey(self.0.verifying_key().to_bytes())
    }

    /// Signs `bytes` as they are, in base64url. Every signature of the format goes through
    /// [`sign`], [`rotate`], [`countersign`] or [`revoke`], which add their prefix.
    #[must_use]
    pub fn sign_raw(&self, bytes: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(self.0.sign(bytes).to_bytes())
    }

    pub(crate) fn sign_as(&self, prefix: &str, value: &Value) -> String {
        self.sign_raw(format!("{prefix}{}", canonical(value)).as_bytes())
    }
}

/// One key handing over to the next, signed by the old one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rotation {
    pub from: String,
    pub to: String,
    pub signature: String,
}

/// A marketplace vouching for a package's statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Countersignature {
    pub key: String,
    pub signature: String,
}

/// A key withdrawn, signed by that key itself or by a marketplace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revocation {
    pub revoked: String,
    pub signature: String,
}

impl Revocation {
    /// Whether `key` signed this revocation.
    #[must_use]
    pub fn verify_by(&self, key: &PublicKey) -> bool {
        key.verifies(
            REVOKE,
            &canonical(&json!({ "revoked": self.revoked })),
            &self.signature,
        )
    }
}

/// `notcho.sig`. The statement is kept as it was read, so every byte of it is what is checked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignatureFile {
    pub v: u64,
    pub statement: Value,
    pub signature: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotations: Vec<Rotation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countersignature: Option<Countersignature>,
}

impl SignatureFile {
    /// Reads `notcho.sig`: at most [`SIGNATURE_LIMIT`] bytes, of version 1.
    pub fn parse(bytes: &[u8]) -> Result<Self, SignatureError> {
        #[derive(Deserialize)]
        struct Versioned {
            v: Value,
        }
        if bytes.len() > SIGNATURE_LIMIT {
            return Err(SignatureError::TooLarge);
        }
        let malformed = |e: serde_json::Error| SignatureError::Malformed(e.to_string());
        let versioned: Versioned = serde_json::from_slice(bytes).map_err(malformed)?;
        match versioned.v.as_u64() {
            Some(VERSION) => serde_json::from_slice(bytes).map_err(malformed),
            Some(newer) => Err(SignatureError::Newer(newer)),
            None => Err(SignatureError::Malformed(format!(
                "`v` is {}, not a version number",
                versioned.v
            ))),
        }
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a signature file serialises")
    }
}

/// What the statement says, read from it.
#[derive(Deserialize)]
struct Statement {
    plugin: String,
    version: String,
    developer: String,
    files: BTreeMap<String, String>,
}

/// Signs `package` as plugin `plugin` at `version` with `key`: every file is listed by its SHA-256.
#[must_use]
pub fn sign(package: &Package, plugin: &str, version: &str, key: &DeveloperKey) -> SignatureFile {
    let hashes: BTreeMap<&str, String> = files(package)
        .into_iter()
        .map(|(path, data)| (path, hash(data)))
        .collect();
    let statement = json!({
        "plugin": plugin,
        "version": version,
        "developer": key.public().to_string(),
        "files": hashes,
    });
    SignatureFile {
        v: VERSION,
        signature: key.sign_as(PACKAGE, &statement),
        statement,
        rotations: Vec::new(),
        countersignature: None,
    }
}

/// `from` hands over to `to`: later packages signed by `to` carry this, so a host that pinned
/// `from` accepts them.
#[must_use]
pub fn rotate(from: &DeveloperKey, to: &PublicKey) -> Rotation {
    let (from_key, to) = (from.public().to_string(), to.to_string());
    let signature = from.sign_as(ROTATE, &json!({ "from": from_key, "to": to }));
    Rotation {
        from: from_key,
        to,
        signature,
    }
}

/// A marketplace's countersignature over `file`'s statement.
#[must_use]
pub fn countersign(file: &SignatureFile, marketplace: &DeveloperKey) -> Countersignature {
    Countersignature {
        key: marketplace.public().to_string(),
        signature: marketplace.sign_as(MARKETPLACE, &file.statement),
    }
}

/// Withdraws `revoked`, signed by `key`: the revoked key itself, or a marketplace's.
#[must_use]
pub fn revoke(key: &DeveloperKey, revoked: &PublicKey) -> Revocation {
    let revoked = revoked.to_string();
    let signature = key.sign_as(REVOKE, &json!({ "revoked": revoked }));
    Revocation { revoked, signature }
}

/// Links `key` to a marketplace `account` (ADR 0032 §2): its signature over the server's `nonce`.
#[must_use]
pub fn sign_account_link(key: &DeveloperKey, account: &str, nonce: &str) -> String {
    key.sign_as(ACCOUNT, &json!({ "account": account, "nonce": nonce }))
}

/// A package whose signature verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    /// The key that signed it.
    pub developer: PublicKey,
    /// The keys its rotations go through, oldest first, ending at `developer`.
    pub chain: Vec<PublicKey>,
    /// The marketplace whose countersignature verified.
    pub marketplace: Option<String>,
    /// The key of a countersignature by no marketplace this host knows, ignored: it may be a
    /// newer marketplace key. The caller logs it.
    pub unknown_countersigner: Option<String>,
}

/// Checks `signature` (`notcho.sig`'s bytes) against `package`, in ADR 0031's order: it parses,
/// lists exactly the package's files with their hashes, names the manifest's id and version, is
/// signed by its developer key, its rotations chain to that key, and a countersignature by one of
/// `marketplaces` (by name) verifies.
pub fn verify(
    package: &Package,
    signature: &[u8],
    marketplaces: &[(String, PublicKey)],
) -> Result<Verified, SignatureError> {
    let file = SignatureFile::parse(signature)?;
    let statement: Statement = serde_json::from_value(file.statement.clone())
        .map_err(|e| SignatureError::Malformed(format!("statement: {e}")))?;
    check_files(package, &statement.files)?;
    check_manifest(package, &statement)?;
    let developer: PublicKey = statement.developer.parse()?;
    let message = canonical(&file.statement);
    if !developer.verifies(PACKAGE, &message, &file.signature) {
        return Err(SignatureError::BadSignature);
    }
    let chain = check_rotations(&file.rotations, developer)?;
    let mut verified = Verified {
        developer,
        chain,
        marketplace: None,
        unknown_countersigner: None,
    };
    if let Some(counter) = &file.countersignature {
        let known = marketplaces
            .iter()
            .find(|(_, key)| key.to_string() == counter.key);
        match known {
            Some((name, key)) if key.verifies(MARKETPLACE, &message, &counter.signature) => {
                verified.marketplace = Some(name.clone());
            }
            Some((name, _)) => return Err(SignatureError::BadCountersignature(name.clone())),
            None => verified.unknown_countersigner = Some(counter.key.clone()),
        }
    }
    Ok(verified)
}

fn check_files(package: &Package, listed: &BTreeMap<String, String>) -> Result<(), SignatureError> {
    let held = files(package);
    if let Some(path) = held.keys().find(|path| !listed.contains_key(**path)) {
        return Err(SignatureError::Unlisted((*path).to_owned()));
    }
    for (path, expected) in listed {
        let data = held
            .get(path.as_str())
            .ok_or_else(|| SignatureError::Missing(path.clone()))?;
        if hash(data) != *expected {
            return Err(SignatureError::Tampered(path.clone()));
        }
    }
    Ok(())
}

/// The manifest isn't validated yet, so only its `id` and `version` are read, leniently.
fn check_manifest(package: &Package, statement: &Statement) -> Result<(), SignatureError> {
    let manifest: Value = serde_json::from_str(&package.manifest).unwrap_or(Value::Null);
    let field = |name| manifest[name].as_str().unwrap_or_default().to_owned();
    let (id, version) = (field("id"), field("version"));
    if statement.plugin != id {
        return Err(SignatureError::OtherPlugin {
            signed: statement.plugin.clone(),
            manifest: id,
        });
    }
    if statement.version != version {
        return Err(SignatureError::OtherVersion {
            signed: statement.version.clone(),
            manifest: version,
        });
    }
    Ok(())
}

/// The keys `rotations` go through to `developer`, oldest first.
pub fn check_rotations(
    rotations: &[Rotation],
    developer: PublicKey,
) -> Result<Vec<PublicKey>, SignatureError> {
    let mut chain = Vec::new();
    for (index, rotation) in rotations.iter().enumerate() {
        let (from, to): (PublicKey, PublicKey) = (rotation.from.parse()?, rotation.to.parse()?);
        let message = canonical(&json!({ "from": rotation.from, "to": rotation.to }));
        let follows = chain.last().is_none_or(|last| *last == from);
        let reaches = index + 1 < rotations.len() || to == developer;
        if !follows || !reaches || !from.verifies(ROTATE, &message, &rotation.signature) {
            return Err(SignatureError::BrokenRotation(index));
        }
        if chain.is_empty() {
            chain.push(from);
        }
        chain.push(to);
    }
    if chain.is_empty() {
        chain.push(developer);
    }
    Ok(chain)
}

/// `sha256:` and the hex SHA-256 of `data`, as `notcho.sig` and update feeds list files.
#[must_use]
pub fn hash(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{HASH_PREFIX}{hex}")
}

/// `value` in the JSON Canonicalization Scheme (RFC 8785): object keys sorted by their UTF-16
/// code units, no whitespace, strings escaped as ECMAScript's `JSON.stringify` does.
// shortcut: numbers are written as serde_json writes them, which matches RFC 8785 for integers
// only; the format signs no other numbers. Implement ECMAScript's number form if one ever does.
#[must_use]
pub fn canonical(value: &Value) -> String {
    match value {
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", items.join(","))
        }
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
            let entries: Vec<String> = entries
                .into_iter()
                .map(|(key, value)| format!("{}:{}", Value::from(key.as_str()), canonical(value)))
                .collect();
            format!("{{{}}}", entries.join(","))
        }
        scalar => scalar.to_string(),
    }
}

/// Why a package's signature was refused: which check failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureError {
    TooLarge,
    Malformed(String),
    /// `v` is a later version of the format.
    Newer(u64),
    /// Listed, but not in the package.
    Missing(String),
    /// In the package, but not listed.
    Unlisted(String),
    /// Its hash isn't the one signed.
    Tampered(String),
    OtherPlugin {
        signed: String,
        manifest: String,
    },
    OtherVersion {
        signed: String,
        manifest: String,
    },
    /// Not `ed25519:` and 32 bytes of a valid key.
    BadKey(String),
    BadSignature,
    /// The rotation at this index doesn't verify or doesn't chain.
    BrokenRotation(usize),
    BadCountersignature(String),
}

impl SignatureError {
    /// Which check failed, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        let named = |message: Message, name: &str| message.arg("name", name);
        let differs = |message: Message, signed: &str, manifest: &str| {
            message.arg("signed", signed).arg("manifest", manifest)
        };
        match self {
            Self::TooLarge => Message::new("signature-too-large"),
            Self::Malformed(e) => Message::new("signature-malformed").arg("error", e.as_str()),
            Self::Newer(v) => Message::new("signature-newer").arg("version", *v),
            Self::Missing(name) => named(Message::new("signature-missing"), name),
            Self::Unlisted(name) => named(Message::new("signature-unlisted"), name),
            Self::Tampered(name) => named(Message::new("signature-tampered"), name),
            Self::OtherPlugin { signed, manifest } => {
                differs(Message::new("signature-other-plugin"), signed, manifest)
            }
            Self::OtherVersion { signed, manifest } => {
                differs(Message::new("signature-other-version"), signed, manifest)
            }
            Self::BadKey(key) => Message::new("signature-bad-key").arg("key", key.as_str()),
            Self::BadSignature => Message::new("signature-bad-signature"),
            Self::BrokenRotation(index) => {
                Message::new("signature-broken-rotation").arg("number", *index as u64 + 1)
            }
            Self::BadCountersignature(name) => {
                Message::new("signature-bad-countersignature").arg("marketplace", name.as_str())
            }
        }
    }
}

impl fmt::Display for SignatureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for SignatureError {}
