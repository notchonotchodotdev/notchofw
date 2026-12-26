//! The [`Keychain`] fake.

use std::cell::RefCell;

use crate::Keychain;

/// A keychain in memory; `failing` makes every call fail with that reason.
#[derive(Default)]
pub struct MemoryKeychain {
    pub secret: RefCell<Option<String>>,
    pub failing: Option<String>,
}

impl Keychain for MemoryKeychain {
    fn load(&self) -> Result<Option<String>, String> {
        self.failing
            .clone()
            .map_or_else(|| Ok(self.secret.borrow().clone()), Err)
    }

    fn save(&self, secret: &str) -> Result<(), String> {
        if let Some(reason) = &self.failing {
            return Err(reason.clone());
        }
        *self.secret.borrow_mut() = Some(secret.to_owned());
        Ok(())
    }
}
