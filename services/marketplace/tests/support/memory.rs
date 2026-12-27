//! The in-memory `Store` fake. It passes the same contract as the Postgres store (`contract.rs`).

use std::sync::Mutex;

use notcho_marketplace::ports::BoxFuture;
use notcho_marketplace::store::{
    Account, DeviceGrant, LinkedKey, Secret, SecretKind, Store, StoreError, StoreResult, Token,
};

#[derive(Default)]
struct Data {
    accounts: Vec<Account>,
    secrets: Vec<Secret>,
    tokens: Vec<Token>,
    devices: Vec<DeviceGrant>,
    keys: Vec<LinkedKey>,
}

#[derive(Default)]
pub struct MemoryStore {
    data: Mutex<Data>,
    /// Another request deleted each device grant first: `delete_device` finds nothing.
    pub lose_device_deletes: std::sync::atomic::AtomicBool,
}

fn ready<'a, T: Send + 'a>(value: T) -> BoxFuture<'a, T> {
    Box::pin(std::future::ready(value))
}

/// Whether `a` and `b` would share a unique column.
fn clashes(a: &Account, b: &Account) -> bool {
    (a.email.is_some() && a.email == b.email)
        || (a.github_id.is_some() && a.github_id == b.github_id)
}

impl Store for MemoryStore {
    fn insert_account<'a>(&'a self, account: &'a Account) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        if data
            .accounts
            .iter()
            .any(|a| a.id == account.id || clashes(a, account))
        {
            return ready(Err(StoreError::Conflict));
        }
        data.accounts.push(account.clone());
        ready(Ok(()))
    }

    fn update_account<'a>(&'a self, account: &'a Account) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        if data
            .accounts
            .iter()
            .any(|a| a.id != account.id && clashes(a, account))
        {
            return ready(Err(StoreError::Conflict));
        }
        if let Some(slot) = data.accounts.iter_mut().find(|a| a.id == account.id) {
            *slot = account.clone();
        }
        ready(Ok(()))
    }

    fn account<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Account>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data.accounts.iter().find(|a| a.id == id).cloned()))
    }

    fn account_by_email<'a>(
        &'a self,
        email: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<Account>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data
            .accounts
            .iter()
            .find(|a| a.email.as_deref() == Some(email))
            .cloned()))
    }

    fn account_by_github(&self, id: i64) -> BoxFuture<'_, StoreResult<Option<Account>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data
            .accounts
            .iter()
            .find(|a| a.github_id == Some(id))
            .cloned()))
    }

    fn put_secret<'a>(&'a self, secret: &'a Secret) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        if data
            .secrets
            .iter()
            .any(|s| s.kind == secret.kind && s.hash == secret.hash)
        {
            return ready(Err(StoreError::Conflict));
        }
        data.secrets.push(secret.clone());
        ready(Ok(()))
    }

    fn take_secret<'a>(
        &'a self,
        kind: SecretKind,
        hash: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<Secret>>> {
        let mut data = self.data.lock().unwrap();
        let index = data
            .secrets
            .iter()
            .position(|s| s.kind == kind && s.hash == hash);
        ready(Ok(index.map(|i| data.secrets.remove(i))))
    }

    fn insert_token<'a>(&'a self, token: &'a Token) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        if data
            .tokens
            .iter()
            .any(|t| t.id == token.id || t.hash == token.hash)
        {
            return ready(Err(StoreError::Conflict));
        }
        data.tokens.push(token.clone());
        ready(Ok(()))
    }

    fn token<'a>(&'a self, hash: &'a str) -> BoxFuture<'a, StoreResult<Option<Token>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data.tokens.iter().find(|t| t.hash == hash).cloned()))
    }

    fn tokens<'a>(&'a self, account_id: &'a str) -> BoxFuture<'a, StoreResult<Vec<Token>>> {
        let data = self.data.lock().unwrap();
        let mut tokens: Vec<Token> = data
            .tokens
            .iter()
            .filter(|t| t.account_id == account_id)
            .cloned()
            .collect();
        tokens.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        ready(Ok(tokens))
    }

    fn delete_token<'a>(
        &'a self,
        account_id: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.data.lock().unwrap();
        let before = data.tokens.len();
        data.tokens
            .retain(|t| !(t.account_id == account_id && t.id == id));
        ready(Ok(data.tokens.len() < before))
    }

    fn insert_device<'a>(&'a self, grant: &'a DeviceGrant) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        if data
            .devices
            .iter()
            .any(|d| d.code_hash == grant.code_hash || d.user_code == grant.user_code)
        {
            return ready(Err(StoreError::Conflict));
        }
        data.devices.push(grant.clone());
        ready(Ok(()))
    }

    fn device_by_user_code<'a>(
        &'a self,
        user_code: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<DeviceGrant>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data
            .devices
            .iter()
            .find(|d| d.user_code == user_code)
            .cloned()))
    }

    fn device<'a>(&'a self, code_hash: &'a str) -> BoxFuture<'a, StoreResult<Option<DeviceGrant>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data
            .devices
            .iter()
            .find(|d| d.code_hash == code_hash)
            .cloned()))
    }

    fn update_device<'a>(&'a self, grant: &'a DeviceGrant) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        if let Some(slot) = data
            .devices
            .iter_mut()
            .find(|d| d.code_hash == grant.code_hash)
        {
            *slot = grant.clone();
        }
        ready(Ok(()))
    }

    fn delete_device<'a>(&'a self, code_hash: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        if self
            .lose_device_deletes
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return ready(Ok(false));
        }
        let mut data = self.data.lock().unwrap();
        let before = data.devices.len();
        data.devices.retain(|d| d.code_hash != code_hash);
        ready(Ok(data.devices.len() < before))
    }

    fn insert_key<'a>(&'a self, key: &'a LinkedKey) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        if data.keys.iter().any(|k| k.key == key.key) {
            return ready(Err(StoreError::Conflict));
        }
        data.keys.push(key.clone());
        ready(Ok(()))
    }

    fn keys<'a>(&'a self, account_id: &'a str) -> BoxFuture<'a, StoreResult<Vec<LinkedKey>>> {
        let data = self.data.lock().unwrap();
        let mut keys: Vec<LinkedKey> = data
            .keys
            .iter()
            .filter(|k| k.account_id == account_id)
            .cloned()
            .collect();
        keys.sort_by(|a, b| (a.linked_at, &a.key).cmp(&(b.linked_at, &b.key)));
        ready(Ok(keys))
    }
}

/// A store whose database is down: every call fails.
pub struct BrokenStore;

fn broken<'a, T: Send + 'a>() -> BoxFuture<'a, StoreResult<T>> {
    ready(Err(StoreError::Backend("database down".to_owned())))
}

impl Store for BrokenStore {
    fn insert_account<'a>(&'a self, _: &'a Account) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn update_account<'a>(&'a self, _: &'a Account) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn account<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<Account>>> {
        broken()
    }
    fn account_by_email<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<Account>>> {
        broken()
    }
    fn account_by_github(&self, _: i64) -> BoxFuture<'_, StoreResult<Option<Account>>> {
        broken()
    }
    fn put_secret<'a>(&'a self, _: &'a Secret) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn take_secret<'a>(
        &'a self,
        _: SecretKind,
        _: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<Secret>>> {
        broken()
    }
    fn insert_token<'a>(&'a self, _: &'a Token) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn token<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<Token>>> {
        broken()
    }
    fn tokens<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<Token>>> {
        broken()
    }
    fn delete_token<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn insert_device<'a>(&'a self, _: &'a DeviceGrant) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn device_by_user_code<'a>(
        &'a self,
        _: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<DeviceGrant>>> {
        broken()
    }
    fn device<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<DeviceGrant>>> {
        broken()
    }
    fn update_device<'a>(&'a self, _: &'a DeviceGrant) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn delete_device<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn insert_key<'a>(&'a self, _: &'a LinkedKey) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn keys<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<LinkedKey>>> {
        broken()
    }
}
