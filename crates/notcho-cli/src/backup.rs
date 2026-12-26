//! A developer key's exported backup (ADR 0031): JSON holding the public key and the seed sealed
//! with XChaCha20-Poly1305 under a key Argon2id derives from the passphrase (its default cost:
//! 19 MiB, 2 passes, 1 lane). The public key is authenticated with it, so neither can be swapped.

use argon2::Argon2;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use notcho_core::signature::DeveloperKey;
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
}

/// `seed` as the keychain stores it.
pub(crate) fn encode(seed: &[u8; 32]) -> String {
    URL_SAFE_NO_PAD.encode(seed)
}

/// The seed the keychain stored as `text`.
pub(crate) fn seed(text: &str) -> Result<[u8; 32], String> {
    decode(text)
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .ok_or_else(|| "not a notcho key".to_owned())
}

/// `key` sealed with `passphrase`, under a random `salt` and `nonce`.
#[must_use]
pub fn export(key: &DeveloperKey, passphrase: &str, salt: &[u8; SALT], nonce: &[u8; 24]) -> String {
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
    };
    serde_json::to_string_pretty(&backup).expect("a backup serialises") + "\n"
}

/// The key `text` (an [`export`]ed backup) holds, opened with `passphrase`.
pub fn import(text: &str, passphrase: &str) -> Result<DeveloperKey, String> {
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
    Ok(DeveloperKey::from_seed(opened))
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
