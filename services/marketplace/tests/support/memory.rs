//! The in-memory `Store` fake. It passes the same contract as the Postgres store (`contract.rs`).

use std::collections::HashMap;
use std::sync::Mutex;

use notcho_marketplace::community::{
    Action, CommunityStore, Moderation, Rating, Report, ReportState,
};
use notcho_marketplace::listings::{
    AppBuild, BlockEvent, Listing, ListingQuery, ListingStore, ListingVersion, Move, Published,
    State, VersionBlock, newer,
};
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
    /// TOTP recovery codes: the account and the code's hash.
    recovery: Vec<(String, String)>,
    listings: Vec<Listing>,
    versions: Vec<ListingVersion>,
    builds: Vec<AppBuild>,
    log: Vec<Move>,
    blocks: Vec<VersionBlock>,
    block_events: Vec<BlockEvent>,
    reminded: Vec<i64>,
    feeds: Vec<(String, String)>,
    /// Each pending file's check claim, by listing, version and OS, until when.
    claims: HashMap<(String, String, Option<String>), i64>,
    ratings: Vec<Rating>,
    reports: Vec<Report>,
    moderation: Vec<Moderation>,
}

#[derive(Default)]
pub struct MemoryStore {
    data: Mutex<Data>,
    /// Another request deleted each device grant first: `delete_device` finds nothing.
    pub lose_device_deletes: std::sync::atomic::AtomicBool,
    /// Another request wrote first, unseen: `listing` and `versions` find nothing.
    pub hide_listings: std::sync::atomic::AtomicBool,
    pub hide_versions: std::sync::atomic::AtomicBool,
    /// `builds` finds nothing.
    pub hide_builds: std::sync::atomic::AtomicBool,
    /// Another request changed the row first: each conditional change finds its condition gone.
    pub lose_races: std::sync::atomic::AtomicBool,
    /// [`Self::lose_races`] for review transitions only, so a reviewer's TOTP step still counts.
    pub lose_transitions: std::sync::atomic::AtomicBool,
    /// The database fails on each conditional change.
    pub fail_changes: std::sync::atomic::AtomicBool,
    /// The database fails on each ledger read.
    pub fail_ledger: std::sync::atomic::AtomicBool,
    /// The database fails on each activation.
    pub fail_activations: std::sync::atomic::AtomicBool,
    /// How many times every block was read.
    pub block_reads: std::sync::atomic::AtomicUsize,
    /// What the `PaymentStore` half keeps (`payments.rs`).
    pub payments: Mutex<super::payments::PaymentData>,
}

impl MemoryStore {
    fn lost(&self) -> bool {
        self.lose_races.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn failing(&self) -> bool {
        self.fail_changes.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Changes account `id` with `change` if `when` holds for it; whether it did. A change that
    /// would take another account's unique value is a conflict.
    fn change_account(
        &self,
        id: &str,
        when: impl Fn(&Account) -> bool,
        change: impl FnOnce(&mut Account),
    ) -> StoreResult<bool> {
        let mut data = self.data.lock().unwrap();
        let Some(index) = data.accounts.iter().position(|a| a.id == id && when(a)) else {
            return Ok(false);
        };
        let mut changed = data.accounts[index].clone();
        change(&mut changed);
        if data
            .accounts
            .iter()
            .any(|a| a.id != id && clashes(a, &changed))
        {
            return Err(StoreError::Conflict);
        }
        data.accounts[index] = changed;
        Ok(true)
    }
}

fn hidden(flag: &std::sync::atomic::AtomicBool) -> bool {
    flag.load(std::sync::atomic::Ordering::SeqCst)
}

fn ready<'a, T: Send + 'a>(value: T) -> BoxFuture<'a, T> {
    Box::pin(std::future::ready(value))
}

/// Whether `a` and `b` would share a unique column; a verified domain is unique too.
fn clashes(a: &Account, b: &Account) -> bool {
    (a.email.is_some() && a.email == b.email)
        || (a.github_id.is_some() && a.github_id == b.github_id)
        || (a.domain_verified && b.domain_verified && a.domain == b.domain)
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

    fn set_profile<'a>(
        &'a self,
        id: &'a str,
        display_name: Option<Option<&'a str>>,
        website: Option<Option<&'a str>>,
    ) -> BoxFuture<'a, StoreResult<()>> {
        let result = self.change_account(
            id,
            |_| true,
            |a| {
                if let Some(name) = display_name {
                    a.display_name = name.map(str::to_owned);
                }
                if let Some(url) = website {
                    a.website = url.map(str::to_owned);
                }
            },
        );
        ready(result.map(drop))
    }

    fn set_domain<'a>(
        &'a self,
        id: &'a str,
        domain: &'a str,
        token: &'a str,
    ) -> BoxFuture<'a, StoreResult<()>> {
        let result = self.change_account(
            id,
            |_| true,
            |a| {
                a.domain = Some(domain.to_owned());
                a.domain_token = Some(token.to_owned());
                a.domain_verified = false;
            },
        );
        ready(result.map(drop))
    }

    fn verify_domain<'a>(
        &'a self,
        id: &'a str,
        domain: &'a str,
        token: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        if self.failing() {
            return broken();
        }
        if self.lost() {
            return ready(Ok(false));
        }
        ready(self.change_account(
            id,
            |a| a.domain.as_deref() == Some(domain) && a.domain_token.as_deref() == Some(token),
            |a| a.domain_verified = true,
        ))
    }

    fn set_github<'a>(
        &'a self,
        id: &'a str,
        github_id: i64,
        login: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        if self.failing() {
            return broken();
        }
        if self.lost() {
            return ready(Ok(false));
        }
        ready(self.change_account(
            id,
            |a| a.github_id.is_none_or(|linked| linked == github_id),
            |a| {
                a.github_id = Some(github_id);
                a.github_login = Some(login.to_owned());
            },
        ))
    }

    fn set_totp_secret<'a>(
        &'a self,
        id: &'a str,
        secret: &'a [u8],
    ) -> BoxFuture<'a, StoreResult<bool>> {
        if self.failing() {
            return broken();
        }
        if self.lost() {
            return ready(Ok(false));
        }
        ready(self.change_account(
            id,
            |a| !a.totp_enabled,
            |a| {
                a.totp_secret = Some(secret.to_vec());
                a.totp_last_step = 0;
            },
        ))
    }

    fn use_totp_step<'a>(
        &'a self,
        id: &'a str,
        secret: &'a [u8],
        step: i64,
        enable: bool,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        if self.failing() {
            return broken();
        }
        if self.lost() {
            return ready(Ok(false));
        }
        ready(self.change_account(
            id,
            |a| a.totp_secret.as_deref() == Some(secret) && a.totp_last_step < step,
            |a| {
                a.totp_last_step = step;
                a.totp_enabled |= enable;
            },
        ))
    }

    fn set_recovery_codes<'a>(
        &'a self,
        id: &'a str,
        hashes: &'a [String],
    ) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        data.recovery.retain(|(account, _)| account != id);
        data.recovery
            .extend(hashes.iter().map(|h| (id.to_owned(), h.clone())));
        ready(Ok(()))
    }

    fn reset_totp<'a>(
        &'a self,
        id: &'a str,
        hash: &'a str,
        keep: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.data.lock().unwrap();
        let before = data.recovery.len();
        data.recovery
            .retain(|(account, h)| account != id || h != hash);
        if data.recovery.len() == before {
            return ready(Ok(false));
        }
        data.recovery.retain(|(account, _)| account != id);
        data.tokens.retain(|t| t.account_id != id || t.id == keep);
        let account = data.accounts.iter_mut().find(|a| a.id == id).unwrap();
        account.totp_secret = None;
        account.totp_enabled = false;
        account.totp_last_step = 0;
        ready(Ok(true))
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

    fn record_poll<'a>(
        &'a self,
        code_hash: &'a str,
        last_poll: i64,
        poll_every: i64,
    ) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        if let Some(slot) = data.devices.iter_mut().find(|d| d.code_hash == code_hash) {
            slot.last_poll = last_poll;
            slot.poll_every = poll_every;
        }
        ready(Ok(()))
    }

    fn decide_device<'a>(
        &'a self,
        code_hash: &'a str,
        account_id: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        if self.lost() {
            return ready(Ok(false));
        }
        let mut data = self.data.lock().unwrap();
        let undecided = data
            .devices
            .iter_mut()
            .find(|d| d.code_hash == code_hash && d.account_id.is_none() && !d.denied);
        ready(Ok(undecided.is_some_and(|grant| {
            grant.account_id = account_id.map(str::to_owned);
            grant.denied = account_id.is_none();
            true
        })))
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

    fn delete_expired(&self, now: i64) -> BoxFuture<'_, StoreResult<u64>> {
        let mut data = self.data.lock().unwrap();
        let before = data.secrets.len() + data.devices.len() + data.tokens.len();
        data.secrets.retain(|s| s.expires_at > now);
        data.devices.retain(|d| d.expires_at > now);
        data.tokens
            .retain(|t| t.expires_at.is_none_or(|at| at > now));
        let after = data.secrets.len() + data.devices.len() + data.tokens.len();
        ready(Ok((before - after) as u64))
    }
}

impl ListingStore for MemoryStore {
    fn insert_listing<'a>(&'a self, listing: &'a Listing) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        if data.listings.iter().any(|l| l.id == listing.id) {
            return ready(Err(StoreError::Conflict));
        }
        data.listings.push(listing.clone());
        ready(Ok(()))
    }

    fn update_listing<'a>(&'a self, listing: &'a Listing) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        if let Some(slot) = data.listings.iter_mut().find(|l| l.id == listing.id) {
            *slot = listing.clone();
        }
        ready(Ok(()))
    }

    fn listing<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Listing>>> {
        let data = self.data.lock().unwrap();
        let found = data.listings.iter().find(|l| l.id == id).cloned();
        ready(Ok(found.filter(|_| !hidden(&self.hide_listings))))
    }

    fn listings<'a>(&'a self, query: &'a ListingQuery) -> BoxFuture<'a, StoreResult<Vec<Listing>>> {
        let data = self.data.lock().unwrap();
        let published = |id: &str| {
            data.versions.iter().any(|v| {
                v.listing_id == id && v.state == notcho_marketplace::listings::State::Published
            })
        };
        let mut found: Vec<Listing> = data
            .listings
            .iter()
            .filter(|l| query.kinds.contains(&l.kind))
            .filter(|l| {
                query
                    .category
                    .as_ref()
                    .is_none_or(|c| l.categories.contains(c))
            })
            .filter(|l| published(&l.id))
            .filter(|l| {
                !data
                    .moderation
                    .iter()
                    .any(|m| m.action == Action::Delist && m.listing_id == l.id)
            })
            .cloned()
            .collect();
        found.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        let skip = usize::try_from(query.offset).unwrap_or(usize::MAX);
        let take = usize::try_from(query.limit).unwrap_or(0);
        ready(Ok(found.into_iter().skip(skip).take(take).collect()))
    }

    fn listings_of<'a>(&'a self, account: &'a str) -> BoxFuture<'a, StoreResult<Vec<Listing>>> {
        let data = self.data.lock().unwrap();
        let mut found: Vec<Listing> = data
            .listings
            .iter()
            .filter(|l| l.account_id == account)
            .cloned()
            .collect();
        found.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        ready(Ok(found))
    }

    fn verified_domain_owners<'a>(
        &'a self,
        domain: &'a str,
    ) -> BoxFuture<'a, StoreResult<Vec<String>>> {
        let data = self.data.lock().unwrap();
        let mut owners: Vec<String> = data
            .accounts
            .iter()
            .filter(|a| a.domain_verified && a.domain.as_deref() == Some(domain))
            .map(|a| a.id.clone())
            .collect();
        owners.sort();
        ready(Ok(owners))
    }

    fn insert_version<'a>(&'a self, version: &'a ListingVersion) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        let earlier = data
            .versions
            .iter()
            .filter(|v| v.listing_id == version.listing_id)
            .map(|v| v.version.as_str());
        if !newer(earlier, &version.version) {
            return ready(Err(StoreError::Conflict));
        }
        data.versions.push(version.clone());
        ready(Ok(()))
    }

    fn version<'a>(
        &'a self,
        listing: &'a str,
        version: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<ListingVersion>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data
            .versions
            .iter()
            .find(|v| v.listing_id == listing && v.version == version)
            .cloned()))
    }

    fn versions<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<ListingVersion>>> {
        let data = self.data.lock().unwrap();
        let mut versions: Vec<ListingVersion> = data
            .versions
            .iter()
            .filter(|v| v.listing_id == listing && !hidden(&self.hide_versions))
            .cloned()
            .collect();
        versions.sort_by(|a, b| (a.created_at, &a.version).cmp(&(b.created_at, &b.version)));
        ready(Ok(versions))
    }

    fn insert_build<'a>(&'a self, build: &'a AppBuild) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        let same = |b: &AppBuild| {
            b.listing_id == build.listing_id && b.version == build.version && b.os == build.os
        };
        if data
            .builds
            .iter()
            .any(|b| same(b) && b.state != State::Rejected)
        {
            return ready(Err(StoreError::Conflict));
        }
        data.builds.retain(|b| !same(b));
        let key = (
            build.listing_id.clone(),
            build.version.clone(),
            Some(build.os.clone()),
        );
        data.claims.remove(&key);
        data.builds.push(build.clone());
        ready(Ok(()))
    }

    fn builds<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<AppBuild>>> {
        let data = self.data.lock().unwrap();
        let mut builds: Vec<AppBuild> = data
            .builds
            .iter()
            .filter(|b| b.listing_id == listing && !hidden(&self.hide_builds))
            .cloned()
            .collect();
        builds.sort_by(|a, b| (&a.version, &a.os).cmp(&(&b.version, &b.os)));
        ready(Ok(builds))
    }

    fn versions_in(&self, state: State) -> BoxFuture<'_, StoreResult<Vec<ListingVersion>>> {
        let data = self.data.lock().unwrap();
        let mut found: Vec<ListingVersion> = data
            .versions
            .iter()
            .filter(|v| v.state == state)
            .cloned()
            .collect();
        found.sort_by(|a, b| {
            (a.created_at, &a.listing_id, &a.version).cmp(&(
                b.created_at,
                &b.listing_id,
                &b.version,
            ))
        });
        ready(Ok(found))
    }

    fn builds_in(&self, state: State) -> BoxFuture<'_, StoreResult<Vec<AppBuild>>> {
        let data = self.data.lock().unwrap();
        let mut found: Vec<AppBuild> = data
            .builds
            .iter()
            .filter(|b| b.state == state)
            .cloned()
            .collect();
        found.sort_by(|a, b| {
            (a.created_at, &a.listing_id, &a.version, &a.os).cmp(&(
                b.created_at,
                &b.listing_id,
                &b.version,
                &b.os,
            ))
        });
        ready(Ok(found))
    }

    fn transition<'a>(
        &'a self,
        change: &'a Move,
        report: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        if self.failing() {
            return ready(Err(StoreError::Backend("database down".to_owned())));
        }
        if self.lost()
            || self
                .lose_transitions
                .load(std::sync::atomic::Ordering::SeqCst)
        {
            return ready(Ok(false));
        }
        let mut data = self.data.lock().unwrap();
        let is = |listing: &str, version: &str, state: State| {
            listing == change.listing_id && version == change.version && state == change.from
        };
        let row = match &change.os {
            None => data
                .versions
                .iter_mut()
                .find(|v| is(&v.listing_id, &v.version, v.state))
                .map(|v| (&mut v.state, &mut v.report, &mut v.reason)),
            Some(os) => data
                .builds
                .iter_mut()
                .find(|b| is(&b.listing_id, &b.version, b.state) && &b.os == os)
                .map(|b| (&mut b.state, &mut b.report, &mut b.reason)),
        };
        let Some((state, kept, reason)) = row else {
            return ready(Ok(false));
        };
        *state = change.to;
        if let Some(report) = report {
            *kept = Some(report.to_owned());
        }
        reason.clone_from(&change.reason);
        data.log.push(change.clone());
        ready(Ok(true))
    }

    fn log<'a>(
        &'a self,
        listing: &'a str,
        version: &'a str,
    ) -> BoxFuture<'a, StoreResult<Vec<Move>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data
            .log
            .iter()
            .filter(|m| m.listing_id == listing && m.version == version)
            .cloned()
            .collect()))
    }

    fn publish<'a>(
        &'a self,
        change: &'a Move,
        file: &'a Published,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        if self.failing() {
            return ready(Err(StoreError::Backend("database down".to_owned())));
        }
        if self.lost() {
            return ready(Ok(false));
        }
        let mut data = self.data.lock().unwrap();
        let is = |listing: &str, version: &str, state: State| {
            listing == change.listing_id && version == change.version && state == change.from
        };
        let row = match &change.os {
            None => data
                .versions
                .iter_mut()
                .find(|v| is(&v.listing_id, &v.version, v.state))
                .map(|v| (&mut v.state, &mut v.sha256, &mut v.size, &mut v.blob)),
            Some(os) => data
                .builds
                .iter_mut()
                .find(|b| is(&b.listing_id, &b.version, b.state) && &b.os == os)
                .map(|b| (&mut b.state, &mut b.sha256, &mut b.size, &mut b.blob)),
        };
        let Some((state, sha256, size, blob)) = row else {
            return ready(Ok(false));
        };
        *state = change.to;
        sha256.clone_from(&file.sha256);
        *size = file.size;
        blob.clone_from(&file.blob);
        data.log.push(change.clone());
        ready(Ok(true))
    }

    fn insert_block<'a>(&'a self, block: &'a VersionBlock) -> BoxFuture<'a, StoreResult<i64>> {
        let mut data = self.data.lock().unwrap();
        let id = data.blocks.len() as i64 + 1;
        data.blocks.push(VersionBlock {
            id,
            ..block.clone()
        });
        ready(Ok(id))
    }

    fn blocks(&self) -> BoxFuture<'_, StoreResult<Vec<VersionBlock>>> {
        (self.block_reads).fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        ready(Ok(self.data.lock().unwrap().blocks.clone()))
    }

    fn block_event<'a>(&'a self, event: &'a BlockEvent) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.data.lock().unwrap();
        let taken =
            (data.block_events.iter()).any(|e| e.block == event.block && e.action == event.action);
        if !taken {
            data.block_events.push(event.clone());
        }
        ready(Ok(!taken))
    }

    fn block_events(&self) -> BoxFuture<'_, StoreResult<Vec<BlockEvent>>> {
        ready(Ok(self.data.lock().unwrap().block_events.clone()))
    }

    fn remind(&self, block: i64) -> BoxFuture<'_, StoreResult<bool>> {
        let mut data = self.data.lock().unwrap();
        let first = !data.reminded.contains(&block);
        if first {
            data.reminded.push(block);
        }
        ready(Ok(first))
    }

    fn generation(&self) -> BoxFuture<'_, StoreResult<i64>> {
        // Moves whenever what it covers changes, as the database's triggers move it.
        use std::hash::{Hash, Hasher};
        let licenses = self.license_state();
        let data = self.data.lock().unwrap();
        let versions: Vec<_> = (data.versions.iter())
            .map(|v| (&v.listing_id, &v.version, v.state, &v.sha256, &v.blob))
            .collect();
        let seen = format!(
            "{:?}",
            (
                &data.listings,
                versions,
                &data.blocks,
                &data.block_events,
                &data.moderation,
                licenses,
            )
        );
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        seen.hash(&mut hasher);
        ready(Ok(hasher.finish() as i64))
    }

    fn set_feed<'a>(
        &'a self,
        listing: &'a str,
        feed: &'a str,
        _: i64,
    ) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        data.feeds.retain(|(id, _)| id != listing);
        data.feeds.push((listing.to_owned(), feed.to_owned()));
        ready(Ok(()))
    }

    fn feed<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Option<String>>> {
        let data = self.data.lock().unwrap();
        let found = data.feeds.iter().find(|(id, _)| id == listing);
        ready(Ok(found.map(|(_, feed)| feed.clone())))
    }
    fn claim_check<'a>(
        &'a self,
        listing: &'a str,
        version: &'a str,
        os: Option<&'a str>,
        now: i64,
        until: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.data.lock().unwrap();
        let pending = match os {
            None => data.versions.iter().any(|v| {
                v.listing_id == listing && v.version == version && v.state == State::Pending
            }),
            Some(os) => data.builds.iter().any(|b| {
                b.listing_id == listing
                    && b.version == version
                    && b.os == os
                    && b.state == State::Pending
            }),
        };
        let key = (
            listing.to_owned(),
            version.to_owned(),
            os.map(str::to_owned),
        );
        let free = data.claims.get(&key).is_none_or(|&ends| ends <= now);
        if pending && free {
            data.claims.insert(key, until);
        }
        ready(Ok(pending && free))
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
    fn set_profile<'a>(
        &'a self,
        _: &'a str,
        _: Option<Option<&'a str>>,
        _: Option<Option<&'a str>>,
    ) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn set_domain<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn verify_domain<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn set_github<'a>(
        &'a self,
        _: &'a str,
        _: i64,
        _: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn set_totp_secret<'a>(&'a self, _: &'a str, _: &'a [u8]) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn use_totp_step<'a>(
        &'a self,
        _: &'a str,
        _: &'a [u8],
        _: i64,
        _: bool,
    ) -> BoxFuture<'a, StoreResult<bool>> {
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
    fn record_poll<'a>(&'a self, _: &'a str, _: i64, _: i64) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn decide_device<'a>(
        &'a self,
        _: &'a str,
        _: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn delete_device<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn insert_key<'a>(&'a self, _: &'a LinkedKey) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn set_recovery_codes<'a>(
        &'a self,
        _: &'a str,
        _: &'a [String],
    ) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn reset_totp<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn keys<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<LinkedKey>>> {
        broken()
    }
    fn delete_expired(&self, _: i64) -> BoxFuture<'_, StoreResult<u64>> {
        broken()
    }
}

impl ListingStore for BrokenStore {
    fn insert_listing<'a>(&'a self, _: &'a Listing) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn update_listing<'a>(&'a self, _: &'a Listing) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn listing<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<Listing>>> {
        broken()
    }
    fn listings<'a>(&'a self, _: &'a ListingQuery) -> BoxFuture<'a, StoreResult<Vec<Listing>>> {
        broken()
    }
    fn listings_of<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<Listing>>> {
        broken()
    }
    fn verified_domain_owners<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<String>>> {
        broken()
    }
    fn insert_version<'a>(&'a self, _: &'a ListingVersion) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn version<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<ListingVersion>>> {
        broken()
    }
    fn versions<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<ListingVersion>>> {
        broken()
    }
    fn insert_build<'a>(&'a self, _: &'a AppBuild) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn builds<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<AppBuild>>> {
        broken()
    }
    fn versions_in(&self, _: State) -> BoxFuture<'_, StoreResult<Vec<ListingVersion>>> {
        broken()
    }
    fn builds_in(&self, _: State) -> BoxFuture<'_, StoreResult<Vec<AppBuild>>> {
        broken()
    }
    fn transition<'a>(
        &'a self,
        _: &'a Move,
        _: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn log<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<Move>>> {
        broken()
    }
    fn publish<'a>(&'a self, _: &'a Move, _: &'a Published) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn insert_block<'a>(&'a self, _: &'a VersionBlock) -> BoxFuture<'a, StoreResult<i64>> {
        broken()
    }
    fn blocks(&self) -> BoxFuture<'_, StoreResult<Vec<VersionBlock>>> {
        broken()
    }
    fn block_event<'a>(&'a self, _: &'a BlockEvent) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn block_events(&self) -> BoxFuture<'_, StoreResult<Vec<BlockEvent>>> {
        broken()
    }
    fn remind(&self, _: i64) -> BoxFuture<'_, StoreResult<bool>> {
        broken()
    }
    fn generation(&self) -> BoxFuture<'_, StoreResult<i64>> {
        broken()
    }
    fn set_feed<'a>(&'a self, _: &'a str, _: &'a str, _: i64) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn feed<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<String>>> {
        broken()
    }
    fn claim_check<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: Option<&'a str>,
        _: i64,
        _: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
}

impl CommunityStore for MemoryStore {
    fn put_rating<'a>(&'a self, rating: &'a Rating) -> BoxFuture<'a, StoreResult<Rating>> {
        let mut data = self.data.lock().unwrap();
        let mine = |r: &&mut Rating| {
            r.listing_id == rating.listing_id && r.account_id == rating.account_id
        };
        let stored = if let Some(old) = data.ratings.iter_mut().find(mine) {
            old.stars = rating.stars;
            old.text.clone_from(&rating.text);
            old.updated_at = rating.updated_at;
            old.clone()
        } else {
            data.ratings.push(rating.clone());
            rating.clone()
        };
        ready(Ok(stored))
    }

    fn rating<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Rating>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data.ratings.iter().find(|r| r.id == id).cloned()))
    }

    fn ratings<'a>(
        &'a self,
        listing: &'a str,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'a, StoreResult<Vec<Rating>>> {
        let data = self.data.lock().unwrap();
        let mut found: Vec<Rating> = data
            .ratings
            .iter()
            .filter(|r| r.listing_id == listing && r.hidden_at.is_none())
            .cloned()
            .collect();
        found.sort_by(|a, b| (b.created_at, &a.id).cmp(&(a.created_at, &b.id)));
        let skip = usize::try_from(offset).unwrap_or(usize::MAX);
        let take = usize::try_from(limit).unwrap_or(0);
        ready(Ok(found.into_iter().skip(skip).take(take).collect()))
    }

    fn rating_totals<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<(i64, i64)>> {
        let data = self.data.lock().unwrap();
        let shown = data
            .ratings
            .iter()
            .filter(|r| r.listing_id == listing && r.hidden_at.is_none());
        let (count, sum) = shown.fold((0, 0), |(n, s), r| (n + 1, s + i64::from(r.stars)));
        ready(Ok((count, sum)))
    }

    fn delete_rating<'a>(
        &'a self,
        id: &'a str,
        account: &'a str,
    ) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.data.lock().unwrap();
        data.ratings
            .retain(|r| !(r.id == id && r.account_id == account));
        ready(Ok(()))
    }

    fn reply<'a>(
        &'a self,
        id: &'a str,
        text: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.data.lock().unwrap();
        let Some(rating) = data
            .ratings
            .iter_mut()
            .find(|r| r.id == id && r.reply.is_none())
        else {
            return ready(Ok(false));
        };
        rating.reply = Some(text.to_owned());
        rating.replied_at = Some(at);
        ready(Ok(true))
    }

    fn insert_report<'a>(&'a self, report: &'a Report) -> BoxFuture<'a, StoreResult<()>> {
        self.data.lock().unwrap().reports.push(report.clone());
        ready(Ok(()))
    }

    fn report<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Report>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data.reports.iter().find(|r| r.id == id).cloned()))
    }

    fn open_reports(&self) -> BoxFuture<'_, StoreResult<Vec<Report>>> {
        let data = self.data.lock().unwrap();
        let mut found: Vec<Report> = data
            .reports
            .iter()
            .filter(|r| r.state == ReportState::Open)
            .cloned()
            .collect();
        found.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        ready(Ok(found))
    }

    fn moderate<'a>(&'a self, m: &'a Moderation) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.data.lock().unwrap();
        let done = match m.action {
            Action::Delist => !data
                .moderation
                .iter()
                .any(|o| o.action == m.action && o.listing_id == m.listing_id),
            Action::Hide => data
                .ratings
                .iter_mut()
                .find(|r| {
                    Some(&r.id) == m.review_id.as_ref()
                        && r.listing_id == m.listing_id
                        && r.hidden_at.is_none()
                })
                .map(|r| r.hidden_at = Some(m.at))
                .is_some(),
            Action::Resolve | Action::Dismiss => data
                .reports
                .iter_mut()
                .find(|r| Some(&r.id) == m.report_id.as_ref() && r.state == ReportState::Open)
                .map(|r| {
                    r.state = if m.action == Action::Resolve {
                        ReportState::Resolved
                    } else {
                        ReportState::Dismissed
                    };
                    r.decided_at = Some(m.at);
                })
                .is_some(),
        };
        if done {
            data.moderation.push(m.clone());
        }
        ready(Ok(done))
    }

    fn takedowns<'a>(
        &'a self,
        listing: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<Vec<Moderation>>> {
        let data = self.data.lock().unwrap();
        ready(Ok(data
            .moderation
            .iter()
            .filter(|m| m.action.is_takedown())
            .filter(|m| listing.is_none_or(|l| m.listing_id == l))
            .cloned()
            .collect()))
    }

    fn delete_closed(&self, before: i64) -> BoxFuture<'_, StoreResult<u64>> {
        let mut data = self.data.lock().unwrap();
        let count = data.reports.len() + data.ratings.len();
        data.reports
            .retain(|r| r.state == ReportState::Open || r.decided_at.is_none_or(|at| at > before));
        data.ratings
            .retain(|r| r.hidden_at.is_none_or(|at| at > before));
        let left = data.reports.len() + data.ratings.len();
        ready(Ok((count - left) as u64))
    }
}

impl CommunityStore for BrokenStore {
    fn put_rating<'a>(&'a self, _: &'a Rating) -> BoxFuture<'a, StoreResult<Rating>> {
        broken()
    }
    fn rating<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<Rating>>> {
        broken()
    }
    fn ratings<'a>(
        &'a self,
        _: &'a str,
        _: i64,
        _: i64,
    ) -> BoxFuture<'a, StoreResult<Vec<Rating>>> {
        broken()
    }
    fn rating_totals<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<(i64, i64)>> {
        broken()
    }
    fn delete_rating<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn reply<'a>(&'a self, _: &'a str, _: &'a str, _: i64) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn insert_report<'a>(&'a self, _: &'a Report) -> BoxFuture<'a, StoreResult<()>> {
        broken()
    }
    fn report<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<Report>>> {
        broken()
    }
    fn open_reports(&self) -> BoxFuture<'_, StoreResult<Vec<Report>>> {
        broken()
    }
    fn moderate<'a>(&'a self, _: &'a Moderation) -> BoxFuture<'a, StoreResult<bool>> {
        broken()
    }
    fn takedowns<'a>(&'a self, _: Option<&'a str>) -> BoxFuture<'a, StoreResult<Vec<Moderation>>> {
        broken()
    }
    fn delete_closed(&self, _: i64) -> BoxFuture<'_, StoreResult<u64>> {
        broken()
    }
}
