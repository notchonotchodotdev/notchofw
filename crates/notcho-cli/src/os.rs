//! The OS adapters: its credential store as the [`Keychain`]s (the macOS Keychain, the Windows
//! Credential Manager or the Secret Service on Linux, through `keyring-core`'s stores) and its
//! random bytes. Raw calls only.

use keyring_core::api::CredentialStoreApi;
use keyring_core::{Entry, Error};

use crate::{Keychain, KeychainError};

const ACCOUNT: &str = "developer";

/// One entry of the OS's credential store, by its service name. Nothing is opened until a
/// command needs it.
pub struct OsKeychain(&'static str);

/// The developer's signing key.
pub const SIGNING_KEY: OsKeychain = OsKeychain("notcho signing key");
/// The marketplace API token `notcho login` got.
pub const MARKET_TOKEN: OsKeychain = OsKeychain("notcho marketplace token");

/// Whether the store can be out of reach while holding a key: the Secret Service (Linux and other
/// Unixes) may be absent (CI, a server, a container) or locked. A Mac's or Windows' always answers.
const MAY_BE_UNREACHABLE: bool = cfg!(all(unix, not(target_os = "macos")));

/// `e` as a [`KeychainError`]: on Linux, an absent or locked store is unreachable.
fn keychain_error(e: &Error) -> KeychainError {
    match e {
        Error::NoStorageAccess(_) | Error::PlatformFailure(_) if MAY_BE_UNREACHABLE => {
            KeychainError::Unreachable(e.to_string())
        }
        _ => KeychainError::Failed(e.to_string()),
    }
}

impl OsKeychain {
    fn entry(&self) -> Result<Entry, KeychainError> {
        #[cfg(target_os = "macos")]
        let store = apple_native_keyring_store::keychain::Store::new();
        #[cfg(windows)]
        let store = windows_native_keyring_store::Store::new();
        #[cfg(all(unix, not(target_os = "macos")))]
        let store = zbus_secret_service_keyring_store::Store::new();
        store
            .and_then(|store| store.build(self.0, ACCOUNT, None))
            .map_err(|e| keychain_error(&e))
    }
}

impl Keychain for OsKeychain {
    fn load(&self) -> Result<Option<String>, KeychainError> {
        match self.entry()?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error(&e)),
        }
    }

    fn save(&self, secret: &str) -> Result<(), String> {
        self.entry()
            .map_err(|e| e.to_string())?
            .set_password(secret)
            .map_err(|e| e.to_string())
    }

    fn delete(&self) -> Result<bool, String> {
        match self.entry().map_err(|e| e.to_string())?.delete_credential() {
            Ok(()) => Ok(true),
            Err(Error::NoEntry) => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Fills `buffer` with the OS's secure random bytes.
pub fn os_random(buffer: &mut [u8]) {
    getrandom::fill(buffer).expect("the OS gives random bytes");
}
