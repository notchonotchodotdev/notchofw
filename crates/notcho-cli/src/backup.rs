//! A developer key's exported backup (ADR 0031): JSON holding the public key and the seed sealed
//! with XChaCha20-Poly1305 under a key Argon2id derives from the passphrase (its default cost:
//! 19 MiB, 2 passes, 1 lane). The public key is authenticated with it, so neither can be swapped.
//! A rotated key's chain of rotations rides beside it, in the backup and in the keychain: each
//! rotation is signed, and the chain must lead to the key.

use argon2::Argon2;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use notcho_core::signature::{DeveloperKey, Rotation, check_rotations};
use serde::{Deserialize, Serialize};

const VERSION: u64 = 1;
/// The salt's length, in bytes.
pub const SALT: usize = 16;

#[derive(Serialize, Deserialize)]
struct Backup {
    #[serde(rename = "notcho-key")]
    version: u64,
    public: String,
    salt: String,
    nonce: String,
    sealed: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rotations: Vec<Rotation>,
}

/// The developer's key and the rotations that hand over to it from their first key, oldest
/// first: every package and feed it signs carries them (`notcho keys rotate`).
pub struct Signer {
    pub key: DeveloperKey,
    pub rotations: Vec<Rotation>,
}

impl From<DeveloperKey> for Signer {
    fn from(key: DeveloperKey) -> Self {
        Self {
            key,
            rotations: Vec::new(),
        }
    }
}

impl Signer {
    /// `self` with its `rotations`, once they lead to its key.
    fn chained(key: DeveloperKey, rotations: Vec<Rotation>) -> Result<Self, String> {
        check_rotations(&rotations, key.public())
            .map_err(|_| "its rotations don't lead to it".to_owned())?;
        Ok(Self { key, rotations })
    }
}

/// How the keychain stores a rotated key: its seed and its chain.
#[derive(Serialize, Deserialize)]
struct Stored {
    seed: String,
    rotations: Vec<Rotation>,
}

/// `signer` as the keychain stores it: the seed alone, or with its chain as JSON.
pub(crate) fn encode(signer: &Signer) -> String {
    let seed = URL_SAFE_NO_PAD.encode(signer.key.seed());
    if signer.rotations.is_empty() {
        return seed;
    }
    let stored = Stored {
        seed,
        rotations: signer.rotations.clone(),
    };
    serde_json::to_string(&stored).expect("a stored key serialises")
}

/// The signer the keychain stored as `text`.
pub(crate) fn stored(text: &str) -> Result<Signer, String> {
    let (seed, rotations) = match serde_json::from_str::<Stored>(text) {
        Ok(stored) => (stored.seed, stored.rotations),
        Err(_) => (text.to_owned(), Vec::new()),
    };
    let seed = decode(&seed)
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .ok_or_else(|| "not a notcho key".to_owned())?;
    Signer::chained(DeveloperKey::from_seed(seed), rotations)
}

/// `signer` sealed with `passphrase`, under a random `salt` and `nonce`; its rotations beside it.
#[must_use]
pub fn export(signer: &Signer, passphrase: &str, salt: &[u8; SALT], nonce: &[u8; 24]) -> String {
    let key = &signer.key;
    let public = key.public().to_string();
    let sealed = cipher(passphrase, salt)
        .encrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: &key.seed(),
                aad: public.as_bytes(),
            },
        )
        .expect("sealing a 32-byte seed can't fail");
    let backup = Backup {
        version: VERSION,
        public,
        salt: URL_SAFE_NO_PAD.encode(salt),
        nonce: URL_SAFE_NO_PAD.encode(nonce),
        sealed: URL_SAFE_NO_PAD.encode(sealed),
        rotations: signer.rotations.clone(),
    };
    serde_json::to_string_pretty(&backup).expect("a backup serialises") + "\n"
}

/// The key `text` (an [`export`]ed backup) holds, opened with `passphrase`, and its rotations.
pub fn import(text: &str, passphrase: &str) -> Result<Signer, String> {
    let unreadable = || "not a notcho key backup".to_owned();
    let backup: Backup = serde_json::from_str(text).map_err(|_| unreadable())?;
    if backup.version != VERSION {
        return Err(format!(
            "a version {} key backup: a newer notcho is needed to read it",
            backup.version
        ));
    }
    let (Some(salt), Some(nonce), Some(sealed)) = (
        decode(&backup.salt).filter(|salt| salt.len() == SALT),
        decode(&backup.nonce).and_then(|nonce| <[u8; 24]>::try_from(nonce).ok()),
        decode(&backup.sealed),
    ) else {
        return Err(unreadable());
    };
    let opened = cipher(passphrase, &salt)
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &sealed,
                aad: backup.public.as_bytes(),
            },
        )
        .ok()
        .and_then(|seed| <[u8; 32]>::try_from(seed).ok())
        .ok_or_else(|| "the passphrase is wrong, or the backup is damaged".to_owned())?;
    Signer::chained(DeveloperKey::from_seed(opened), backup.rotations)
}

fn cipher(passphrase: &str, salt: &[u8]) -> XChaCha20Poly1305 {
    let mut key = [0; 32];
    Argon2::default()
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .expect("a 16-byte salt and a 32-byte key are within Argon2's limits");
    XChaCha20Poly1305::new(&key.into())
}

fn decode(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}
