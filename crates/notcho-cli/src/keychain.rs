//! The [`Keychain`] fake.

use std::cell::RefCell;

use crate::{Keychain, KeychainError};

/// A keychain in memory; `failing` makes every call fail with that error.
#[derive(Default)]
pub struct MemoryKeychain {
    pub secret: RefCell<Option<String>>,
    pub failing: Option<KeychainError>,
}

impl Keychain for MemoryKeychain {
    fn load(&self) -> Result<Option<String>, KeychainError> {
        self.failing
            .clone()
            .map_or_else(|| Ok(self.secret.borrow().clone()), Err)
    }

    fn save(&self, secret: &str) -> Result<(), String> {
        if let Some(reason) = &self.failing {
            return Err(reason.to_string());
        }
        *self.secret.borrow_mut() = Some(secret.to_owned());
        Ok(())
    }

    fn delete(&self) -> Result<bool, String> {
        if let Some(reason) = &self.failing {
            return Err(reason.to_string());
        }
        Ok(self.secret.borrow_mut().take().is_some())
    }
}
