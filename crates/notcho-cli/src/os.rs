//! The OS adapters: its credential store as the [`Keychain`] (the macOS Keychain, the Windows
//! Credential Manager or the Secret Service on Linux, through `keyring-core`'s stores) and its
//! random bytes. Raw calls only.

use keyring_core::api::CredentialStoreApi;
use keyring_core::{Entry, Error};

use crate::Keychain;

const SERVICE: &str = "notcho signing key";
const ACCOUNT: &str = "developer";

/// The OS's credential store. Nothing is opened until a command needs the key.
pub struct OsKeychain;

impl OsKeychain {
    fn entry() -> Result<Entry, String> {
        #[cfg(target_os = "macos")]
        let store = apple_native_keyring_store::keychain::Store::new();
        #[cfg(windows)]
        let store = windows_native_keyring_store::Store::new();
        #[cfg(all(unix, not(target_os = "macos")))]
        let store = zbus_secret_service_keyring_store::Store::new();
        store
            .and_then(|store| store.build(SERVICE, ACCOUNT, None))
            .map_err(|e| e.to_string())
    }
}

/// Whether an unreachable keychain means there is none: true where it is the Secret Service (Linux and other Unixes).
const NO_SECRET_SERVICE_IS_NO_KEY: bool = cfg!(all(unix, not(target_os = "macos")));

impl Keychain for OsKeychain {
    fn load(&self) -> Result<Option<String>, String> {
        let entry = match Self::entry() {
            Ok(entry) => entry,
            Err(_) if NO_SECRET_SERVICE_IS_NO_KEY => return Ok(None),
            Err(e) => return Err(e),
        };
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(Error::NoEntry) => Ok(None),
            // A Linux machine without a Secret Service (CI, a server, a container) has no keychain, so no key: pack
            // stays unsigned and `--sign` says there is no key. A Mac's or Windows' keychain failing stays an error,
            // so a locked keychain never silently packs unsigned.
            Err(Error::NoStorageAccess(_) | Error::PlatformFailure(_))
                if NO_SECRET_SERVICE_IS_NO_KEY =>
            {
                Ok(None)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    fn save(&self, secret: &str) -> Result<(), String> {
        Self::entry()?
            .set_password(secret)
            .map_err(|e| e.to_string())
    }
}

/// Fills `buffer` with the OS's secure random bytes.
pub fn os_random(buffer: &mut [u8]) {
    getrandom::fill(buffer).expect("the OS gives random bytes");
}
