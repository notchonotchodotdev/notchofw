//! License tokens (ADR 0033 §3 to §5, ADR 0031's 2026-12-27 amendment). A paid plugin runs only
//! with a token the marketplace's license key signed over `notcho-license-v1\n` and the `license`
//! object in RFC 8785 canonical JSON, for this plugin, this device and this version, and not
//! expired or revoked. The check is offline and pure ([`LicenseState::of`]); the time it checks
//! against never goes back ([`latest`]). A license revocation is signed by a license key over
//! `notcho-license-revoke-v1\n`; a refresh request by the app's [`DeviceKey`] over
//! `notcho-device-v1\n`, and a guest app's proof of that key to its host over
//! `notcho-handoff-device-v1\n` ([`prove_device`]). [`issue`] and [`revoke_license`] are the marketplace's side. Hosts
//! refresh due tokens ([`due`], [`RefreshAnswer`]) with a [`device_key`] kept in their data, and
//! claim the tokens of paid plugins activated on that key since (`Refresh::plugins`).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use notcho_protocol::handoff::DeviceProof;
use notcho_protocol::manifest::{engines_include, is_semver_range};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::catalog::{Unread, read_versioned, seconds};
use crate::clock::Clock;
use crate::kv::{KvError, KvStore};
use crate::l10n::{self, Message};
use crate::signature::{DeveloperKey, PublicKey, canonical};

/// The largest license token, in bytes.
pub const LICENSE_LIMIT: usize = 4 * 1024;
/// A subscription's grace past the end of the period paid for, which the server adds to its
/// `expires`, so a user offline at renewal keeps working while the host retries (ADR 0033 §4).
pub const GRACE: u64 = 14 * 24 * 60 * 60;
/// The largest refresh answer, in bytes: a token for each of the 100 licenses one asks for.
pub const REFRESH_LIMIT: usize = 100 * LICENSE_LIMIT + 64 * 1024;
/// Each marketplace's license keys this notcho ships, by the name manifests give it and key
/// (`ed25519:` and base64url). Added with the marketplace key ([`crate::store::MARKETPLACE_KEYS`])
/// once its KMS key exists; until then no paid plugin runs.
pub const LICENSE_KEYS: &[(&str, &str)] = &[];
const VERSION: u64 = 1;
const DAY: u64 = 24 * 60 * 60;
const LICENSE: &str = "notcho-license-v1\n";
const LICENSE_REVOKE: &str = "notcho-license-revoke-v1\n";
const DEVICE: &str = "notcho-device-v1\n";
const HANDOFF_DEVICE: &str = "notcho-handoff-device-v1\n";

/// The device key port: the Ed25519 key each notcho app makes once and keeps in the OS keychain
/// (ADR 0033 §3). It identifies nothing about the person or the machine.
pub trait DeviceKey: Send + Sync {
    fn public(&self) -> PublicKey;
    /// Signs `bytes` as they are, in base64url.
    fn sign_raw(&self, bytes: &[u8]) -> String;
}

/// `keys` by marketplace, as [`Licenses::keys`] takes them.
///
/// # Panics
///
/// If one of `keys` isn't a key: a mistake in [`LICENSE_KEYS`] a test catches.
#[must_use]
pub fn license_keys(keys: &[(&str, &str)]) -> BTreeMap<String, Vec<PublicKey>> {
    let mut by_market = BTreeMap::<String, Vec<PublicKey>>::new();
    for (market, key) in crate::store::marketplaces(keys) {
        by_market.entry(market).or_default().push(key);
    }
    by_market
}

/// This app's device key, from `store`: made from `seed` the first time, or when the one kept
/// doesn't read, and saved before it is used. A token bound to a lost key is restored on the new
/// one (ADR 0033 §4).
pub fn device_key(
    store: &dyn KvStore,
    seed: impl FnOnce() -> [u8; 32],
) -> Result<DeveloperKey, KvError> {
    let mut entries = store.load()?;
    let kept = (entries.get("seed").and_then(Value::as_str))
        .and_then(|seed| URL_SAFE_NO_PAD.decode(seed).ok())
        .and_then(|seed| <[u8; 32]>::try_from(seed).ok());
    if let Some(seed) = kept {
        return Ok(DeveloperKey::from_seed(seed));
    }
    let seed = seed();
    entries.insert("seed".to_owned(), json!(URL_SAFE_NO_PAD.encode(seed)));
    store.flush(&entries)?;
    Ok(DeveloperKey::from_seed(seed))
}

/// What the manager checks paid plugins' licenses with (`Manager::with_licenses`).
pub struct Licenses {
    /// This app's device key.
    pub device: Arc<dyn DeviceKey>,
    /// Its wall clock.
    pub clock: Arc<dyn Clock>,
    /// Each marketplace's license keys, by the name manifests give it (`license.marketplace`).
    pub keys: BTreeMap<String, Vec<PublicKey>>,
}

/// A key held in memory: the fake for tests, and a host's until it keeps one in its keychain.
impl DeviceKey for DeveloperKey {
    fn public(&self) -> PublicKey {
        Self::public(self)
    }

    fn sign_raw(&self, bytes: &[u8]) -> String {
        Self::sign_raw(self, bytes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// One-time: never expires.
    Purchase,
    /// Expires at the period's end plus [`GRACE`], renewed while paid.
    Subscription,
    Trial,
}

/// What a license token's `license` object says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct License {
    /// Random: the server maps it to the account, the host learns nothing.
    pub id: String,
    pub plugin: String,
    pub kind: Kind,
    /// An npm range of the versions it covers; every version when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versions: Option<String>,
    /// The device key it is bound to.
    pub device: String,
    /// Seconds since 1970 (UTC), as the times below.
    pub issued: u64,
    /// Required for subscriptions and trials, absent for purchases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<u64>,
    /// When the host should next ask the server for a fresh token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<u64>,
}

impl License {
    fn check(&self) -> Result<(), String> {
        let needs = match self.kind {
            Kind::Purchase if self.expires.is_some() => {
                return Err("a purchase never expires".into());
            }
            Kind::Purchase => None,
            Kind::Subscription => Some("a subscription"),
            Kind::Trial => Some("a trial"),
        };
        if let Some(kind) = needs.filter(|_| self.expires.is_none()) {
            return Err(format!("{kind} needs `expires`"));
        }
        match &self.versions {
            Some(range) if !is_semver_range(range) => {
                Err(format!("`{range}` is not a semver range"))
            }
            _ => Ok(()),
        }
    }
}

/// A license token as stored. `license` is kept as it was read, so every byte of it is checked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LicenseFile {
    pub v: u64,
    pub license: Value,
    /// The license key that signed it.
    pub key: String,
    pub signature: String,
}

impl LicenseFile {
    /// Reads a token: at most [`LICENSE_LIMIT`] bytes, of version 1.
    pub fn parse(bytes: &[u8]) -> Result<Self, LicenseError> {
        read_versioned(bytes, LICENSE_LIMIT).map_err(LicenseError::Unread)
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a license serialises")
    }

    /// The license, once its `key` is one of `keys` and signed it, and its fields fit its kind.
    pub fn verify(&self, keys: &[PublicKey]) -> Result<License, LicenseError> {
        let malformed = |e: String| LicenseError::Unread(Unread::Malformed(e));
        let license: License = serde_json::from_value(self.license.clone())
            .map_err(|e| malformed(format!("license: {e}")))?;
        let key = keys
            .iter()
            .find(|key| key.to_string() == self.key)
            .ok_or_else(|| LicenseError::UnknownKey(self.key.clone()))?;
        if !key.verifies(LICENSE, &canonical(&self.license), &self.signature) {
            return Err(LicenseError::BadSignature);
        }
        license.check().map_err(malformed)?;
        Ok(license)
    }
}

/// `license` as a token signed by the marketplace's license `key`.
#[must_use]
pub fn issue(license: &License, key: &DeveloperKey) -> LicenseFile {
    let license = serde_json::to_value(license).expect("a license serialises");
    LicenseFile {
        v: VERSION,
        signature: key.sign_as(LICENSE, &license),
        license,
        key: key.public().to_string(),
    }
}

/// What a license check is made against.
pub struct Check<'a> {
    pub plugin: &'a str,
    /// The plugin's version.
    pub version: &'a str,
    /// The device key the token must be bound to: this app's, or the one a guest app proved for
    /// its token (NOT-543); `None`, a guest that proved none, lets no token run.
    pub device: Option<&'a PublicKey>,
    /// Seconds since 1970 (UTC): the later of the clock and the latest time seen ([`latest`]).
    pub now: u64,
    /// The license keys of the marketplace the plugin's manifest names.
    pub keys: &'a [PublicKey],
    /// The ids of the licenses revoked.
    pub revoked: &'a [String],
}

/// What a paid plugin's license allows (ADR 0033 §4): it runs in the first three, and the host
/// shows the buy state for the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LicenseState {
    /// A trial, until this time.
    Trial {
        until: u64,
    },
    /// Licensed: a purchase (`None`, never ends) or a subscription paid until this time.
    Licensed {
        until: Option<u64>,
    },
    /// A subscription past its period, renewal pending, running until this time.
    Grace {
        until: u64,
    },
    Missing,
    Expired,
    Revoked,
    WrongDevice,
    /// The plugin's version is outside the license's `versions`.
    OutOfRange,
    /// The token doesn't read, isn't signed by a license key, or is for another plugin.
    Invalid(LicenseError),
}

impl LicenseState {
    /// The state `token` (a license token's JSON, if the plugin has one) gives against `check`:
    /// it must verify and name the plugin, not be revoked, be bound to this device, cover the
    /// version, and not have expired.
    #[must_use]
    pub fn of(token: Option<&str>, check: &Check) -> Self {
        let Some(token) = token else {
            return Self::Missing;
        };
        let license =
            match LicenseFile::parse(token.as_bytes()).and_then(|file| file.verify(check.keys)) {
                Ok(license) if license.plugin != check.plugin => {
                    return Self::Invalid(LicenseError::OtherPlugin(license.plugin));
                }
                Ok(license) => license,
                Err(e) => return Self::Invalid(e),
            };
        if check.revoked.contains(&license.id) {
            return Self::Revoked;
        }
        if (check.device).is_none_or(|device| license.device != device.to_string()) {
            return Self::WrongDevice;
        }
        if (license.versions.as_deref()).is_some_and(|range| !engines_include(range, check.version))
        {
            return Self::OutOfRange;
        }
        let now = check.now;
        match (license.kind, license.expires) {
            (_, Some(expires)) if now >= expires => Self::Expired,
            (Kind::Trial, Some(until)) => Self::Trial { until },
            (Kind::Subscription, Some(until)) if now >= until.saturating_sub(GRACE) => {
                Self::Grace { until }
            }
            (_, until) => Self::Licensed {
                until: until.map(|until| until - GRACE),
            },
        }
    }

    /// Its name in the plugin list hosts show (Settings, spec §15.6).
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Trial { .. } => "trial",
            Self::Licensed { .. } => "licensed",
            Self::Grace { .. } => "grace",
            Self::Missing => "missing",
            Self::Expired => "expired",
            Self::Revoked => "revoked",
            Self::WrongDevice => "wrong-device",
            Self::OutOfRange => "out-of-range",
            Self::Invalid(_) => "invalid",
        }
    }

    /// The days a trial has left at `now`, a part day counting as one; `None` for other states.
    #[must_use]
    pub fn days_left(&self, now: u64) -> Option<u64> {
        match self {
            Self::Trial { until } => Some(until.saturating_sub(now).div_ceil(DAY)),
            _ => None,
        }
    }

    /// Whether the plugin may run.
    #[must_use]
    pub fn runs(&self) -> bool {
        matches!(
            self,
            Self::Trial { .. } | Self::Licensed { .. } | Self::Grace { .. }
        )
    }

    /// Why the plugin doesn't run, for the user (ADR 0021); `None` when it runs.
    #[must_use]
    pub fn refusal(&self) -> Option<Message> {
        Some(match self {
            Self::Trial { .. } | Self::Licensed { .. } | Self::Grace { .. } => return None,
            Self::Missing => Message::new("license-missing"),
            Self::Expired => Message::new("license-expired"),
            Self::Revoked => Message::new("license-revoked"),
            Self::WrongDevice => Message::new("license-wrong-device"),
            Self::OutOfRange => Message::new("license-out-of-range"),
            Self::Invalid(e) => Message::new("license-invalid").arg("error", e.message()),
        })
    }
}

/// The time licenses are checked against, in seconds since 1970 (UTC): the later of `now` and the
/// latest time `seen`, so winding the clock back doesn't extend a trial or a subscription.
#[must_use]
pub fn latest(seen: u64, now: SystemTime) -> u64 {
    seconds(now).max(seen)
}

/// A license withdrawn (a refund or a chargeback, ADR 0033 §5), signed by a license key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenseRevocation {
    /// The token's `id`.
    pub license: String,
    pub reason: String,
    pub signature: String,
}

impl LicenseRevocation {
    /// Whether `key` signed this revocation.
    #[must_use]
    pub fn verify_by(&self, key: &PublicKey) -> bool {
        key.verifies(LICENSE_REVOKE, &canonical(&self.signed()), &self.signature)
    }

    fn signed(&self) -> Value {
        json!({ "license": self.license, "reason": self.reason })
    }
}

/// Revokes the license `license` (its id) for `reason`, signed by the license `key`.
#[must_use]
pub fn revoke_license(key: &DeveloperKey, license: &str, reason: &str) -> LicenseRevocation {
    let mut revocation = LicenseRevocation {
        license: license.to_owned(),
        reason: reason.to_owned(),
        signature: String::new(),
    };
    revocation.signature = key.sign_as(LICENSE_REVOKE, &revocation.signed());
    revocation
}

/// A request for fresh tokens, signed by the device key they are bound to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RefreshRequest {
    pub v: u64,
    /// `{ device, licenses, plugins, nonce, time }`.
    pub request: Value,
    pub signature: String,
}

/// What a refresh request asks, once verified.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Refresh {
    #[serde(deserialize_with = "key")]
    pub device: PublicKey,
    /// The tokens' ids.
    pub licenses: Vec<String>,
    /// Paid plugins without a token that runs: the server sends a token for a live license of
    /// each that the device was activated on since (restoring and buying, NOT-537).
    #[serde(default)]
    pub plugins: Vec<String>,
    pub nonce: String,
    /// Seconds since 1970 (UTC).
    pub time: u64,
}

fn key<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<PublicKey, D::Error> {
    let text = String::deserialize(deserializer)?;
    text.parse().map_err(serde::de::Error::custom)
}

impl RefreshRequest {
    /// What it asks, once its `device` key signed it. The server also checks `nonce` and `time`.
    pub fn verify(&self) -> Result<Refresh, LicenseError> {
        let refresh: Refresh = serde_json::from_value(self.request.clone())
            .map_err(|e| LicenseError::Unread(Unread::Malformed(format!("request: {e}"))))?;
        if !(refresh.device).verifies(DEVICE, &canonical(&self.request), &self.signature) {
            return Err(LicenseError::BadSignature);
        }
        Ok(refresh)
    }
}

/// Asks for fresh `licenses` (their ids), and tokens for `plugins` activated on this device, at
/// `time` (seconds since 1970, UTC) with a random `nonce`, signed by `device`.
#[must_use]
pub fn refresh_request(
    device: &dyn DeviceKey,
    licenses: &[String],
    plugins: &[String],
    nonce: &str,
    time: u64,
) -> RefreshRequest {
    let request = json!({
        "device": device.public().to_string(),
        "licenses": licenses,
        "plugins": plugins,
        "nonce": nonce,
        "time": time,
    });
    RefreshRequest {
        v: VERSION,
        signature: device.sign_raw(format!("{DEVICE}{}", canonical(&request)).as_bytes()),
        request,
    }
}

/// A guest app's proof to its host that it holds `device`: its signature over the host's hello
/// `nonce` (the handoff, NOT-543).
#[must_use]
pub fn prove_device(device: &dyn DeviceKey, nonce: &str) -> DeviceProof {
    DeviceProof {
        key: device.public().to_string(),
        signature: device.sign_raw(format!("{HANDOFF_DEVICE}{nonce}").as_bytes()),
    }
}

/// The device key `proof` proves for the host's `nonce`; `None` when it doesn't.
#[must_use]
pub fn proven_device(proof: &DeviceProof, nonce: &str) -> Option<PublicKey> {
    let key: PublicKey = proof.key.parse().ok()?;
    key.verifies(HANDOFF_DEVICE, nonce, &proof.signature)
        .then_some(key)
}

/// The id of `token` (a license token's JSON) once its `refresh` time has come at `now`; `None`
/// for one not due, a trial (which never refreshes) and one that doesn't read. The server checks
/// the rest, so a token is read here without its signature being checked.
#[must_use]
pub fn due(token: &str, now: u64) -> Option<String> {
    let file = LicenseFile::parse(token.as_bytes()).ok()?;
    let license: License = serde_json::from_value(file.license).ok()?;
    license.refresh.filter(|&at| at <= now).map(|_| license.id)
}

/// A license a refresh gives no token for, and why: `not_activated` (deactivated, or unknown),
/// `revoked` or `expired`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Ended {
    pub license: String,
    pub reason: String,
}

/// The marketplace's answer to a [`RefreshRequest`]: fresh tokens, and the licenses that ended.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RefreshAnswer {
    pub tokens: Vec<LicenseFile>,
    pub ended: Vec<Ended>,
}

impl RefreshAnswer {
    /// Reads an answer of at most [`REFRESH_LIMIT`] bytes.
    pub fn parse(bytes: &[u8]) -> Result<Self, Unread> {
        if bytes.len() > REFRESH_LIMIT {
            return Err(Unread::TooLarge);
        }
        serde_json::from_slice(bytes).map_err(|e| Unread::Malformed(e.to_string()))
    }
}

/// Why a license ended, by the refresh's `reason`, for the user (ADR 0021). A reason this notcho
/// doesn't know reads as the device no longer being activated.
#[must_use]
pub fn ended(reason: &str) -> Message {
    match reason {
        "revoked" => Message::new("license-revoked"),
        "expired" => Message::new("license-expired"),
        _ => Message::new("license-not-activated"),
    }
}

/// Why a license token or a refresh request was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LicenseError {
    Unread(Unread),
    /// Signed by this key, which isn't a license key of the marketplace.
    UnknownKey(String),
    BadSignature,
    /// The token is for this plugin.
    OtherPlugin(String),
}

impl LicenseError {
    /// What went wrong, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::Unread(e) => e.message(),
            Self::UnknownKey(key) => Message::new("license-unknown-key").arg("key", key.as_str()),
            Self::BadSignature => Message::new("license-bad-signature"),
            Self::OtherPlugin(plugin) => {
                Message::new("license-other-plugin").arg("plugin", plugin.as_str())
            }
        }
    }
}

impl fmt::Display for LicenseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for LicenseError {}
