//! Trusting a package's signature (ADR 0031, spec §13.6): trust on first use. A signed plugin's
//! developer key is pinned in its registry entry; an update must be signed by that key or by one
//! its rotations reach from it. An unsigned update of a pinned plugin, or one by another key, is
//! refused, as is anything a revoked key signed or a rotation relies on. An unsigned plugin may be
//! updated by a signed package, which pins it. The installer and a standalone app's hosting
//! handoff both call [`check_package`].

use std::collections::BTreeMap;
use std::fmt;

use crate::catalog::Block;
use crate::l10n::{self, Message};
use crate::package::Package;
use crate::signature::{self, PublicKey, SignatureError, Verified};

/// What the registry pins for the plugin a package installs or updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pin {
    /// A first install.
    NotInstalled,
    /// Installed from an unsigned package.
    Unsigned,
    /// Installed from a package signed by this key.
    Key(PublicKey),
    /// The stored key doesn't read (a registry edited by hand): nothing can match it.
    Unreadable(String),
}

impl Pin {
    /// The pin of an installed plugin whose registry entry holds `developer`.
    #[must_use]
    pub fn of(developer: Option<&str>) -> Self {
        match developer {
            None => Self::Unsigned,
            Some(key) => key
                .parse()
                .map_or_else(|_| Self::Unreadable(key.to_owned()), Self::Key),
        }
    }
}

/// What packages are checked against: each installed plugin's pinned key, as its registry entry
/// holds it (`None`: installed unsigned), the revoked keys and the marketplaces' version blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pins {
    pub developers: BTreeMap<String, Option<String>>,
    pub revoked: Vec<PublicKey>,
    pub blocks: Vec<Block>,
}

impl Pins {
    /// The pin of `plugin`; one the registry doesn't list installs as new.
    #[must_use]
    pub fn pin(&self, plugin: &str) -> Pin {
        self.developers
            .get(plugin)
            .map_or(Pin::NotInstalled, |developer| Pin::of(developer.as_deref()))
    }

    /// The block that withdraws `version` of `plugin`, if any.
    #[must_use]
    pub fn blocked(&self, plugin: &str, version: &str) -> Option<&Block> {
        self.blocks
            .iter()
            .find(|block| block.covers(plugin, version))
    }
}

/// A package whose signature is trusted, for the install prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    /// The key to pin.
    pub developer: PublicKey,
    /// The marketplace whose countersignature verified.
    pub marketplace: Option<String>,
    /// It updates a plugin installed unsigned: the prompt says the plugin is now signed.
    pub newly_signed: bool,
}

/// Why a package isn't trusted. Each leaves what is installed as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustError {
    Signature(SignatureError),
    /// An unsigned update of a plugin pinned to `pinned`.
    Unsigned {
        pinned: PublicKey,
    },
    /// Signed by `signer`, which no rotation reaches from `pinned`.
    KeyChanged {
        pinned: PublicKey,
        signer: PublicKey,
    },
    Revoked(PublicKey),
    UnreadablePin(String),
}

impl TrustError {
    /// What went wrong and what the user can do, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::Signature(e) => Message::new("package-signature").arg("error", e.message()),
            Self::Unsigned { pinned } => {
                Message::new("trust-unsigned").arg("pinned", pinned.fingerprint())
            }
            Self::KeyChanged { pinned, signer } => Message::new("trust-key-changed")
                .arg("pinned", pinned.fingerprint())
                .arg("signer", signer.fingerprint()),
            Self::Revoked(key) => Message::new("trust-revoked").arg("key", key.fingerprint()),
            Self::UnreadablePin(key) => {
                Message::new("trust-unreadable-pin").arg("key", key.as_str())
            }
        }
    }
}

impl fmt::Display for TrustError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for TrustError {}

impl From<SignatureError> for TrustError {
    fn from(error: SignatureError) -> Self {
        Self::Signature(error)
    }
}

/// Verifies `signature` (`notcho.sig`'s bytes, if the package has one) against `package`, then
/// applies [`check`]'s rules for a plugin pinned as `pin`, with `revoked` keys and the host's
/// `marketplaces`. `None` is an unsigned package that may install.
pub fn check_package(
    package: &Package,
    signature: Option<&[u8]>,
    pin: &Pin,
    revoked: &[PublicKey],
    marketplaces: &[(String, PublicKey)],
) -> Result<Option<Signed>, TrustError> {
    let verified = signature
        .map(|bytes| signature::verify(package, bytes, marketplaces))
        .transpose()?;
    check(verified.as_ref(), pin, revoked)
}

/// The trust rules for a package whose signature `verified` (`None`: unsigned), installing or
/// updating a plugin pinned as `pin`.
pub fn check(
    verified: Option<&Verified>,
    pin: &Pin,
    revoked: &[PublicKey],
) -> Result<Option<Signed>, TrustError> {
    let Some(verified) = verified else {
        return match pin {
            Pin::Key(pinned) => Err(TrustError::Unsigned { pinned: *pinned }),
            Pin::Unreadable(key) => Err(TrustError::UnreadablePin(key.clone())),
            Pin::NotInstalled | Pin::Unsigned => Ok(None),
        };
    };
    let developer = verified.developer;
    // The keys this package relies on: its signer, and on an update the rotations from the pin.
    let relied: &[PublicKey] = match pin {
        Pin::Key(pinned) => {
            let Some(from) = verified.chain.iter().position(|key| key == pinned) else {
                let pinned = *pinned;
                return Err(TrustError::KeyChanged {
                    pinned,
                    signer: developer,
                });
            };
            &verified.chain[from..]
        }
        Pin::Unreadable(key) => return Err(TrustError::UnreadablePin(key.clone())),
        Pin::NotInstalled | Pin::Unsigned => std::slice::from_ref(&verified.developer),
    };
    if let Some(key) = relied.iter().find(|key| revoked.contains(key)) {
        return Err(TrustError::Revoked(*key));
    }
    Ok(Some(Signed {
        developer,
        marketplace: verified.marketplace.clone(),
        newly_signed: *pin == Pin::Unsigned,
    }))
}
