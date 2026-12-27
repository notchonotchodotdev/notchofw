//! Fakes for the ports (spec §3.1: no real clock, randomness, mail, network or database in unit
//! tests) and a `World` that wires them into a `Marketplace`.
#![allow(dead_code, unused_imports)] // Each test binary uses part of the support.

pub mod contract;
pub mod memory;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use notcho_marketplace::accounts::{Marketplace, Ports, Principal};
use notcho_marketplace::ports::{
    BoxFuture, Clock, Dns, GitHub, GitHubUser, Mailer, PortError, Random,
};
use notcho_marketplace::store::Store;

pub use memory::{BrokenStore, MemoryStore};

pub const SITE: &str = "https://market.example";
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

/// Records each mail; fails when `down`.
#[derive(Default)]
pub struct FakeMailer {
    pub sent: Mutex<Vec<(String, String)>>,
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

pub struct World {
    pub market: Arc<Marketplace>,
    pub store: Arc<dyn Store>,
    pub clock: Arc<FakeClock>,
    pub mailer: Arc<FakeMailer>,
    pub github: Arc<FakeGitHub>,
    pub dns: Arc<FakeDns>,
}

impl World {
    pub fn new() -> Self {
        Self::with_store(Arc::new(MemoryStore::default()))
    }

    pub fn with_store(store: Arc<dyn Store>) -> Self {
        let clock = Arc::new(FakeClock::default());
        let mailer = Arc::new(FakeMailer::default());
        let github = Arc::new(FakeGitHub::default());
        let dns = Arc::new(FakeDns::default());
        let ports = Ports {
            store: store.clone(),
            clock: clock.clone(),
            random: Arc::new(FakeRandom::default()),
            mailer: mailer.clone(),
            github: github.clone(),
            dns: dns.clone(),
        };
        Self {
            market: Arc::new(Marketplace::new(ports, SITE)),
            store,
            clock,
            mailer,
            github,
            dns,
        }
    }

    /// Signs in `email` through a mailed link; returns the session token.
    pub async fn session(&self, email: &str) -> String {
        self.market.request_sign_in(email).await.unwrap();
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
        self.market
            .confirm_totp(&self.principal(&session).await, &code)
            .await
            .unwrap();
        // The next code must come from a later time step.
        self.clock.advance(30);
        (session, secret)
    }

    /// The TOTP code for `secret` now.
    pub fn code(&self, secret: &[u8]) -> String {
        notcho_marketplace::totp::code(secret, self.clock.now() / 30)
    }
}
