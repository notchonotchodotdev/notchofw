//! Fakes for the ports (spec §3.1: no real clock, randomness, mail, network or database in unit
//! tests) and a `World` that wires them into a `Marketplace`.
#![allow(dead_code, unused_imports)] // Each test binary uses part of the support.

pub mod api;
pub mod community_contract;
pub mod contract;
pub mod limiter_contract;
pub mod listing_contract;
pub mod memory;
pub mod packages;
pub mod payment_contract;
pub mod payments;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use notcho_core::signature::{DeveloperKey, sign_account_link};
use notcho_marketplace::accounts::{Marketplace, Ports, Principal};
use notcho_marketplace::adapters::{KeySigner, MemoryLimiter};
use notcho_marketplace::community::{Community, CommunityPorts, CommunityStore};
use notcho_marketplace::listings::{ListingPorts, ListingStore, Listings};
use notcho_marketplace::ports::{
    Blobs, BoxFuture, Clock, CodeSigning, Dns, GitHub, GitHubUser, Limiter, Mailer, PortError,
    Random, Scanner, Signer, Signing, Verdict,
};
use notcho_marketplace::store::{Account, Store};

pub use memory::{BrokenStore, MemoryStore};

pub const SITE: &str = "https://market.example";
/// Where reviewers are mailed of what waits for them.
pub const REVIEWERS: &str = "reviewers@example.com";
/// The address requests come from, unless a test says otherwise.
pub const IP: &str = "192.0.2.1";
/// Where the fake clock starts: 2026-12-27T00:00:00Z.
pub const START: i64 = 1_798_329_600;

#[derive(Default)]
pub struct FakeClock(AtomicI64);

impl FakeClock {
    pub fn advance(&self, seconds: i64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> i64 {
        START + self.0.load(Ordering::SeqCst)
    }
}

/// Each call fills its bytes with the next counter value, so tokens differ and are predictable.
#[derive(Default)]
pub struct FakeRandom(AtomicU8);

impl Random for FakeRandom {
    fn bytes(&self, len: usize) -> Vec<u8> {
        vec![self.0.fetch_add(1, Ordering::SeqCst).wrapping_add(1); len]
    }
}

/// Records each mail: sign-in links in `sent`, notices (to, subject, body) in `notices`; fails
/// when `down`.
#[derive(Default)]
pub struct FakeMailer {
    pub sent: Mutex<Vec<(String, String)>>,
    pub notices: Mutex<Vec<(String, String, String)>>,
    pub down: std::sync::atomic::AtomicBool,
}

impl FakeMailer {
    /// The last link mailed.
    pub fn last_link(&self) -> String {
        self.sent.lock().unwrap().last().unwrap().1.clone()
    }

    /// The token in the last link mailed.
    pub fn last_token(&self) -> String {
        let link = self.last_link();
        link.split_once("token=").unwrap().1.to_owned()
    }
}

impl Mailer for FakeMailer {
    fn send_sign_in_link<'a>(
        &'a self,
        to: &'a str,
        link: &'a str,
    ) -> BoxFuture<'a, Result<(), PortError>> {
        if self.down.load(Ordering::SeqCst) {
            return Box::pin(std::future::ready(Err(PortError("mail down".to_owned()))));
        }
        self.sent
            .lock()
            .unwrap()
            .push((to.to_owned(), link.to_owned()));
        Box::pin(std::future::ready(Ok(())))
    }

    fn send_notice<'a>(
        &'a self,
        to: &'a str,
        subject: &'a str,
        body: &'a str,
    ) -> BoxFuture<'a, Result<(), PortError>> {
        if self.down.load(Ordering::SeqCst) {
            return Box::pin(std::future::ready(Err(PortError("mail down".to_owned()))));
        }
        self.notices
            .lock()
            .unwrap()
            .push((to.to_owned(), subject.to_owned(), body.to_owned()));
        Box::pin(std::future::ready(Ok(())))
    }
}

/// The in-memory limiter, failing when `down`.
pub struct FakeLimiter {
    pub memory: MemoryLimiter,
    pub down: std::sync::atomic::AtomicBool,
}

impl FakeLimiter {
    pub fn len(&self) -> usize {
        self.memory.len()
    }

    pub fn is_empty(&self) -> bool {
        self.memory.is_empty()
    }

    fn check(&self) -> Result<(), PortError> {
        if self.down.load(Ordering::SeqCst) {
            Err(PortError("limiter down".to_owned()))
        } else {
            Ok(())
        }
    }
}

impl Limiter for FakeLimiter {
    fn hit<'a>(
        &'a self,
        key: &'a str,
        limit: u32,
        window: i64,
    ) -> BoxFuture<'a, Result<bool, PortError>> {
        Box::pin(async move {
            self.check()?;
            self.memory.hit(key, limit, window).await
        })
    }

    fn prune(&self) -> BoxFuture<'_, Result<(), PortError>> {
        Box::pin(async move {
            self.check()?;
            self.memory.prune().await
        })
    }
}

/// GitHub users by OAuth code; an unknown code fails.
#[derive(Default)]
pub struct FakeGitHub(pub Mutex<HashMap<String, GitHubUser>>);

impl FakeGitHub {
    pub fn add(&self, code: &str, id: i64, login: &str, email: Option<&str>) {
        let user = GitHubUser {
            id,
            login: login.to_owned(),
            email: email.map(str::to_owned),
        };
        self.0.lock().unwrap().insert(code.to_owned(), user);
    }
}

impl GitHub for FakeGitHub {
    fn authorize_url(&self, state: &str) -> String {
        format!("https://github.test/authorize?state={state}")
    }

    fn user<'a>(&'a self, code: &'a str) -> BoxFuture<'a, Result<GitHubUser, PortError>> {
        let user = self.0.lock().unwrap().get(code).cloned();
        Box::pin(std::future::ready(
            user.ok_or_else(|| PortError("bad code".to_owned())),
        ))
    }
}

/// TXT records by name; a name in `failing` fails.
#[derive(Default)]
pub struct FakeDns {
    pub records: Mutex<HashMap<String, Vec<String>>>,
    pub failing: Mutex<Vec<String>>,
}

impl Dns for FakeDns {
    fn txt<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Vec<String>, PortError>> {
        let result = if self.failing.lock().unwrap().iter().any(|n| n == name) {
            Err(PortError("dns down".to_owned()))
        } else {
            Ok(self
                .records
                .lock()
                .unwrap()
                .get(name)
                .cloned()
                .unwrap_or_default())
        };
        Box::pin(std::future::ready(result))
    }
}

/// Blobs in memory; every call fails when `down`.
#[derive(Default)]
pub struct MemoryBlobs {
    pub files: Mutex<HashMap<String, Vec<u8>>>,
    pub down: std::sync::atomic::AtomicBool,
}

impl MemoryBlobs {
    fn failing<T>(&self) -> Option<Result<T, PortError>> {
        self.down
            .load(Ordering::SeqCst)
            .then(|| Err(PortError("blobs down".to_owned())))
    }
}

impl Blobs for MemoryBlobs {
    fn put<'a>(&'a self, path: &'a str, bytes: &'a [u8]) -> BoxFuture<'a, Result<(), PortError>> {
        let result = self.failing().unwrap_or_else(|| {
            let mut files = self.files.lock().unwrap();
            files
                .entry(path.to_owned())
                .or_insert_with(|| bytes.to_vec());
            Ok(())
        });
        Box::pin(std::future::ready(result))
    }

    fn get<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>, PortError>> {
        let result = self
            .failing()
            .unwrap_or_else(|| Ok(self.files.lock().unwrap().get(path).cloned()));
        Box::pin(std::future::ready(result))
    }
}

/// Finds `EICAR` in a file, or a file named in `infected` (by its `sha256:` hash), as the malware
/// `Eicar-Test-Signature`; fails when `down`.
#[derive(Default)]
pub struct FakeScanner {
    pub down: std::sync::atomic::AtomicBool,
    pub infected: Mutex<Vec<String>>,
    /// How many files it scanned.
    pub scans: std::sync::atomic::AtomicUsize,
}

impl Scanner for FakeScanner {
    fn scan<'a>(&'a self, bytes: &'a [u8]) -> BoxFuture<'a, Result<Verdict, PortError>> {
        self.scans.fetch_add(1, Ordering::SeqCst);
        let result = if self.down.load(Ordering::SeqCst) {
            Err(PortError("scanner down".to_owned()))
        } else if bytes.windows(5).any(|w| w == b"EICAR")
            || self
                .infected
                .lock()
                .unwrap()
                .contains(&notcho_core::signature::hash(bytes))
        {
            Ok(Verdict::Infected("Eicar-Test-Signature".to_owned()))
        } else {
            Ok(Verdict::Clean)
        };
        Box::pin(std::future::ready(result))
    }
}

/// Answers each signature check with `answer` (signed, unless a test sets another), counting them.
pub struct FakeSigning {
    answer: Mutex<Result<Signing, PortError>>,
    pub calls: std::sync::atomic::AtomicUsize,
}

impl Default for FakeSigning {
    fn default() -> Self {
        Self {
            answer: Mutex::new(Ok(Signing::Signed("signed".to_owned()))),
            calls: std::sync::atomic::AtomicUsize::default(),
        }
    }
}

impl FakeSigning {
    pub fn answer(&self, answer: Result<Signing, PortError>) {
        *self.answer.lock().unwrap() = answer;
    }
}

impl CodeSigning for FakeSigning {
    fn check<'a>(&'a self, _: &'a str, _: &'a [u8]) -> BoxFuture<'a, Result<Signing, PortError>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(self.answer.lock().unwrap().clone()))
    }
}

/// The marketplace key (seed 77) and license key (seed 78), in memory; every call fails when
/// `down`.
pub struct FakeSigner {
    pub key: KeySigner,
    pub down: std::sync::atomic::AtomicBool,
}

impl Default for FakeSigner {
    fn default() -> Self {
        Self {
            key: KeySigner(
                DeveloperKey::from_seed([77; 32]),
                DeveloperKey::from_seed([78; 32]),
            ),
            down: std::sync::atomic::AtomicBool::default(),
        }
    }
}

impl FakeSigner {
    /// The marketplace key's public half, as a host ships it.
    pub fn public(&self) -> notcho_core::signature::PublicKey {
        self.key.0.public()
    }

    /// The license key's public half, as a host ships it.
    pub fn license_key(&self) -> notcho_core::signature::PublicKey {
        self.key.1.public()
    }

    fn check(&self) -> Result<(), PortError> {
        if self.down.load(Ordering::SeqCst) {
            Err(PortError("kms down".to_owned()))
        } else {
            Ok(())
        }
    }
}

impl Signer for FakeSigner {
    fn countersign<'a>(
        &'a self,
        file: &'a notcho_core::signature::SignatureFile,
    ) -> BoxFuture<'a, Result<notcho_core::signature::Countersignature, PortError>> {
        Box::pin(async move {
            self.check()?;
            self.key.countersign(file).await
        })
    }

    fn catalog<'a>(
        &'a self,
        listings: &'a [notcho_marketplace::ports::CatalogListing],
        expires: u64,
    ) -> BoxFuture<'a, Result<notcho_core::catalog::CatalogFile, PortError>> {
        Box::pin(async move {
            self.check()?;
            self.key.catalog(listings, expires).await
        })
    }

    fn block<'a>(
        &'a self,
        plugin: &'a str,
        versions: &'a str,
        reason: &'a str,
        at: u64,
    ) -> BoxFuture<'a, Result<notcho_core::catalog::Block, PortError>> {
        Box::pin(async move {
            self.check()?;
            self.key.block(plugin, versions, reason, at).await
        })
    }

    fn unblock<'a>(
        &'a self,
        block: &'a notcho_core::catalog::Block,
    ) -> BoxFuture<'a, Result<notcho_core::catalog::Unblock, PortError>> {
        Box::pin(async move {
            self.check()?;
            self.key.unblock(block).await
        })
    }

    fn license<'a>(
        &'a self,
        license: &'a notcho_core::license::License,
    ) -> BoxFuture<'a, Result<notcho_core::license::LicenseFile, PortError>> {
        Box::pin(async move {
            self.check()?;
            self.key.license(license).await
        })
    }

    fn revoke_license<'a>(
        &'a self,
        license: &'a str,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<notcho_core::license::LicenseRevocation, PortError>> {
        Box::pin(async move {
            self.check()?;
            self.key.revoke_license(license, reason).await
        })
    }
}

pub struct World {
    pub market: Arc<Marketplace>,
    pub listings: Arc<Listings>,
    pub community: Arc<Community>,
    pub blobs: Arc<MemoryBlobs>,
    pub scanner: Arc<FakeScanner>,
    pub signing: Arc<FakeSigning>,
    pub signer: Arc<FakeSigner>,
    pub store: Arc<dyn CommunityStore>,
    pub clock: Arc<FakeClock>,
    pub mailer: Arc<FakeMailer>,
    pub github: Arc<FakeGitHub>,
    pub dns: Arc<FakeDns>,
    pub limiter: Arc<FakeLimiter>,
}

impl World {
    pub fn new() -> Self {
        Self::with_store(Arc::new(MemoryStore::default()))
    }

    pub fn with_store(store: Arc<dyn CommunityStore>) -> Self {
        Self::build(store, vec![])
    }

    /// A world whose checks reject the files with these hashes (`sha256:<hex>`).
    pub fn with_known_bad(known_bad: Vec<String>) -> Self {
        Self::build(Arc::new(MemoryStore::default()), known_bad)
    }

    fn build(store: Arc<dyn CommunityStore>, known_bad: Vec<String>) -> Self {
        let clock = Arc::new(FakeClock::default());
        let mailer = Arc::new(FakeMailer::default());
        let github = Arc::new(FakeGitHub::default());
        let dns = Arc::new(FakeDns::default());
        let blobs = Arc::new(MemoryBlobs::default());
        let scanner = Arc::new(FakeScanner::default());
        let signing = Arc::new(FakeSigning::default());
        let signer = Arc::new(FakeSigner::default());
        let limiter = Arc::new(FakeLimiter {
            memory: MemoryLimiter::new(clock.clone()),
            down: std::sync::atomic::AtomicBool::default(),
        });
        let random = Arc::new(FakeRandom::default());
        let ports = Ports {
            store: store.clone(),
            clock: clock.clone(),
            random: random.clone(),
            mailer: mailer.clone(),
            github: github.clone(),
            dns: dns.clone(),
            limiter: limiter.clone(),
        };
        let market = Arc::new(Marketplace::new(ports, SITE));
        let listings = ListingPorts {
            store: store.clone(),
            blobs: blobs.clone(),
            scanner: scanner.clone(),
            signing: signing.clone(),
            known_bad,
            reviewers: Some(REVIEWERS.to_owned()),
            clock: clock.clone(),
            signer: signer.clone(),
        };
        let listings = Arc::new(Listings::new(listings, market.clone()));
        let community = CommunityPorts {
            store: store.clone(),
            clock: clock.clone(),
            random,
        };
        Self {
            community: Arc::new(Community::new(community, listings.clone())),
            listings,
            market,
            blobs,
            scanner,
            signing,
            signer,
            store,
            clock,
            mailer,
            github,
            dns,
            limiter,
        }
    }

    /// The signed catalog as served, read.
    pub async fn catalog_file(&self) -> notcho_core::catalog::CatalogFile {
        let text = self.listings.catalog().await.unwrap();
        notcho_core::catalog::CatalogFile::parse(&text).unwrap()
    }

    /// Signs in `email` through a mailed link; returns the session token.
    pub async fn session(&self, email: &str) -> String {
        self.market.request_sign_in(email, IP).await.unwrap();
        self.market
            .sign_in_with_link(&self.mailer.last_token())
            .await
            .unwrap()
    }

    pub async fn principal(&self, token: &str) -> Principal {
        self.market.authenticate(token).await.unwrap()
    }

    /// `principal` re-read, after a change to its account.
    pub async fn principal_again(&self, principal: &Principal) -> Principal {
        let mut fresh = principal.clone();
        fresh.account = self
            .store
            .account(&principal.account.id)
            .await
            .unwrap()
            .unwrap();
        fresh
    }

    /// Signs in `email` with TOTP set up; returns the session token and the TOTP secret.
    pub async fn developer(&self, email: &str) -> (String, Vec<u8>) {
        let (session, secret, _) = self.developer_with_codes(email).await;
        (session, secret)
    }

    /// [`Self::developer`], with the recovery codes setting up TOTP showed.
    pub async fn developer_with_codes(&self, email: &str) -> (String, Vec<u8>, Vec<String>) {
        let session = self.session(email).await;
        let setup = self
            .market
            .begin_totp(&self.principal(&session).await)
            .await
            .unwrap();
        let secret = data_encoding::BASE32_NOPAD
            .decode(setup.secret.as_bytes())
            .unwrap();
        let code = self.code(&secret);
        let codes = self
            .market
            .confirm_totp(&self.principal(&session).await, &code)
            .await
            .unwrap();
        // The next code must come from a later time step.
        self.clock.advance(30);
        (session, secret, codes)
    }

    /// A developer (`email`, TOTP on) with a `publish:*` token and `key` linked; returns the
    /// token's principal.
    pub async fn publisher(&self, email: &str, key: &DeveloperKey) -> Principal {
        let token = self.publisher_token(email, key).await;
        self.principal(&token).await
    }

    /// [`Self::publisher`]'s token.
    pub async fn publisher_token(&self, email: &str, key: &DeveloperKey) -> String {
        let (session, secret) = self.developer(email).await;
        let principal = self.principal(&session).await;
        let challenge = self.market.key_challenge(&principal).await.unwrap();
        let signature = sign_account_link(key, &challenge.account, &challenge.nonce);
        self.market
            .link_key(
                &principal,
                &challenge.nonce,
                &key.public().to_string(),
                &signature,
                None,
            )
            .await
            .unwrap();
        let made = self
            .market
            .create_token(
                &principal,
                "cli",
                &["publish:*".to_owned()],
                &self.code(&secret),
            )
            .await
            .unwrap();
        self.clock.advance(30);
        made.token
    }

    /// A reviewer (`email`, TOTP on), granted as an admin would, in the database; returns the
    /// session's principal.
    pub async fn reviewer(&self, email: &str) -> Principal {
        let account = Account {
            id: format!("reviewer-{email}"),
            email: Some(email.to_owned()),
            reviewer: true,
            created_at: START,
            ..Account::default()
        };
        self.store.insert_account(&account).await.unwrap();
        let (session, _) = self.developer(email).await;
        self.principal(&session).await
    }

    /// Marks `account` as having verified `domain`.
    pub async fn verify_domain(&self, account: &str, domain: &str) {
        self.store.set_domain(account, domain, "t").await.unwrap();
        assert!(
            self.store
                .verify_domain(account, domain, "t")
                .await
                .unwrap()
        );
    }

    /// A fresh TOTP code of `who`'s, as a reviewer's or moderator's action takes: from 90 seconds
    /// on, so a later time step than any used, and no more than 10 in 15 minutes.
    pub async fn fresh_code(&self, who: &Principal) -> Option<String> {
        self.clock.advance(90);
        let account = self.store.account(&who.account.id).await.unwrap().unwrap();
        Some(self.code(&account.totp_secret.unwrap()))
    }

    /// The TOTP code for `secret` now.
    pub fn code(&self, secret: &[u8]) -> String {
        notcho_marketplace::totp::code(secret, self.clock.now() / 30)
    }
}
