//! Security hardening before launch (NOT-529): rate limits, no lost updates, a domain held by the
//! first account to verify it, and the clean-up of expired secrets, grants and sessions.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use notcho_marketplace::accounts::{DEVICE_GRANT, Error, OAuthError};
use notcho_marketplace::adapters::MemoryLimiter;
use notcho_marketplace::ports::Limiter;
use support::{FakeClock, IP, MemoryStore, World};

// Magic links.

#[tokio::test]
async fn an_address_gets_5_sign_in_links_an_hour() {
    let world = World::new();
    for _ in 0..5 {
        world
            .market
            .request_sign_in("ada@example.com", IP)
            .await
            .unwrap();
    }
    // The address is normalized before it is counted.
    assert_eq!(
        world
            .market
            .request_sign_in(" ADA@example.com", "192.0.2.2")
            .await,
        Err(Error::RateLimited)
    );
    assert_eq!(world.mailer.sent.lock().unwrap().len(), 5);
    // Another address from the same place still gets one.
    world
        .market
        .request_sign_in("bea@example.com", IP)
        .await
        .unwrap();
    world.clock.advance(3600);
    world
        .market
        .request_sign_in("ada@example.com", IP)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_ip_gets_20_sign_in_links_an_hour() {
    let world = World::new();
    for n in 0..20 {
        world
            .market
            .request_sign_in(&format!("user{n}@example.com"), IP)
            .await
            .unwrap();
    }
    assert_eq!(
        world.market.request_sign_in("ada@example.com", IP).await,
        Err(Error::RateLimited)
    );
    // That refusal didn't count against the address: from elsewhere it gets its 5.
    for _ in 0..5 {
        world
            .market
            .request_sign_in("ada@example.com", "192.0.2.2")
            .await
            .unwrap();
    }
    world.clock.advance(3600);
    world
        .market
        .request_sign_in("bea@example.com", IP)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_malformed_address_counts_against_nothing() {
    let world = World::new();
    for _ in 0..25 {
        assert_eq!(
            world.market.request_sign_in("nope", IP).await,
            Err(Error::InvalidEmail)
        );
    }
    world
        .market
        .request_sign_in("ada@example.com", IP)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_ipv6_client_is_counted_by_its_64() {
    // NOT-543: one host's /64 holds as many addresses as it likes.
    let world = World::new();
    for n in 0..20 {
        let ip = format!("2001:db8:0:1::{n:x}");
        let email = format!("user{n}@example.com");
        world.market.request_sign_in(&email, &ip).await.unwrap();
    }
    let elsewhere = |ip: &'static str| world.market.request_sign_in("ada@example.com", ip);
    assert_eq!(
        elsewhere("2001:db8:0:1:ffff:ffff:ffff:ffff").await,
        Err(Error::RateLimited)
    );
    elsewhere("2001:db8:0:2::1").await.unwrap();
    // An IPv4 address is its own.
    elsewhere("192.0.2.9").await.unwrap();
}

// Sign-in starts that need no account: device grants and GitHub states.

/// Starts a device grant from `ip`, then drops it, so the fake's few user codes don't run out.
async fn start_device(world: &World, ip: &str) -> Result<(), OAuthError> {
    let started = world
        .market
        .start_device("notcho-cli", "publish:*", ip)
        .await?;
    let code_hash = notcho_marketplace::accounts::hash(&started.device_code);
    assert!(world.store.delete_device(&code_hash).await.unwrap());
    Ok(())
}

#[tokio::test]
async fn an_ip_starts_30_device_grants_an_hour() {
    let world = World::new();
    for _ in 0..30 {
        start_device(&world, IP).await.unwrap();
    }
    assert_eq!(start_device(&world, IP).await, Err(OAuthError::RateLimited));
    assert_eq!(OAuthError::RateLimited.code(), "rate_limited");
    // Another IP isn't held back, and the hour ends.
    start_device(&world, "192.0.2.2").await.unwrap();
    world.clock.advance(3600);
    start_device(&world, IP).await.unwrap();
}

#[tokio::test]
async fn a_refused_device_request_counts_against_nothing() {
    let world = World::new();
    for _ in 0..40 {
        let _ = world.market.start_device("other", "publish:*", IP).await;
        let _ = world.market.start_device("notcho-cli", "read", IP).await;
    }
    start_device(&world, IP).await.unwrap();
}

#[tokio::test]
async fn an_ip_starts_30_github_sign_ins_an_hour() {
    let world = World::new();
    for _ in 0..30 {
        world.market.github_sign_in_url(IP).await.unwrap();
    }
    assert_eq!(
        world.market.github_sign_in_url(IP).await,
        Err(Error::RateLimited)
    );
    // Device grants are counted apart.
    start_device(&world, IP).await.unwrap();
    world.market.github_sign_in_url("192.0.2.2").await.unwrap();
    world.clock.advance(3600);
    world.market.github_sign_in_url(IP).await.unwrap();
}

// Device code lookups (NOT-552): a signed-in user can't probe user codes for others' requests.

#[tokio::test]
async fn an_account_looks_up_20_device_codes_an_hour() {
    let world = World::new();
    let started = (world.market)
        .start_device("notcho-cli", "publish:*", IP)
        .await
        .unwrap();
    let ada = world
        .principal(&world.session("ada@example.com").await)
        .await;
    let look = |principal, ip: &'static str, code: &str| {
        let code = code.to_owned();
        let market = &world.market;
        async move { market.device_request(principal, ip, &code).await }
    };
    // Every lookup counts, of a code that names a request or not.
    for n in 0..19 {
        let ip = if n % 2 == 0 { IP } else { "192.0.2.2" };
        assert_eq!(look(&ada, ip, "ABCD-EFGH").await, Ok(None));
    }
    assert!(look(&ada, IP, &started.user_code).await.unwrap().is_some());
    // Past the limit even a real code's request isn't shown.
    assert_eq!(
        look(&ada, "192.0.2.3", &started.user_code).await,
        Err(Error::RateLimited)
    );
    // Another account isn't held back, and the hour ends.
    let bea = world
        .principal(&world.session("bea@example.com").await)
        .await;
    assert!(look(&bea, IP, &started.user_code).await.unwrap().is_some());
    world.clock.advance(3600);
    assert_eq!(look(&ada, IP, "ABCD-EFGH").await, Ok(None));
}

#[tokio::test]
async fn a_network_looks_up_60_device_codes_an_hour() {
    let world = World::new();
    let mut accounts = Vec::new();
    for n in 0..4 {
        let session = world.session(&format!("user{n}@example.com")).await;
        accounts.push(world.principal(&session).await);
    }
    // Three accounts on one /64 use up its lookups between them.
    for n in 0..60 {
        let ip = format!("2001:db8:0:1::{n:x}");
        let who = &accounts[n / 20];
        let found = world.market.device_request(who, &ip, "ABCD-EFGH").await;
        assert_eq!(found, Ok(None));
    }
    let market = &world.market;
    let fourth = |ip: &'static str| market.device_request(&accounts[3], ip, "ABCD-EFGH");
    assert_eq!(
        fourth("2001:db8:0:1:ffff:ffff:ffff:ffff").await,
        Err(Error::RateLimited)
    );
    // A refused network didn't use up the account's lookups.
    assert_eq!(fourth("2001:db8:0:2::1").await, Ok(None));
    world.clock.advance(3600);
    assert_eq!(fourth("2001:db8:0:1::1").await, Ok(None));
}

#[tokio::test]
async fn deciding_a_device_code_counts_as_a_lookup() {
    // NOT-554: denying needs no TOTP code, so guessed codes must count, or anyone signed in could
    // cancel others' `notcho login` requests.
    let world = World::new();
    let started = (world.market)
        .start_device("notcho-cli", "publish:*", IP)
        .await
        .unwrap();
    let (session, secret) = world.developer("ada@example.com").await;
    let ada = world.principal(&session).await;
    let market = &world.market;
    for _ in 0..19 {
        let guess = market.decide_device(&ada, IP, "BCDF-GHJK", false, None);
        assert_eq!(guess.await, Err(Error::InvalidToken));
    }
    assert_eq!(market.device_request(&ada, IP, "BCDF-GHJK").await, Ok(None));
    // Past the limit neither deny nor approve decides, and the request still waits.
    let deny = market.decide_device(&ada, IP, &started.user_code, false, None);
    assert_eq!(deny.await, Err(Error::RateLimited));
    let code = world.code(&secret);
    let approve = market.decide_device(&ada, IP, &started.user_code, true, Some(&code));
    assert_eq!(approve.await, Err(Error::RateLimited));
    let bea = world
        .principal(&world.session("bea@example.com").await)
        .await;
    let waiting = market.device_request(&bea, IP, &started.user_code).await;
    assert!(waiting.unwrap().is_some());

    // The connecting network's lookups count too.
    let mut others = Vec::new();
    for n in 0..3 {
        let session = world.session(&format!("user{n}@example.com")).await;
        others.push(world.principal(&session).await);
    }
    for n in 0..60 {
        let guess = market.decide_device(&others[n / 20], "198.51.100.1", "BCDF-GHJK", false, None);
        assert_eq!(guess.await, Err(Error::InvalidToken));
    }
    let deny = market.decide_device(&bea, "198.51.100.1", &started.user_code, false, None);
    assert_eq!(deny.await, Err(Error::RateLimited));
    assert!(
        market
            .device_request(&bea, IP, &started.user_code)
            .await
            .unwrap()
            .is_some()
    );
}

// TOTP.

#[tokio::test]
async fn an_account_gets_10_totp_tries_in_15_minutes() {
    let world = World::new();
    let (session, secret) = world.developer("ada@example.com").await;
    let principal = world.principal(&session).await;
    let scopes = ["publish:*".to_owned()];
    // Setting up TOTP took one try; nine wrong codes use up the rest.
    for _ in 0..9 {
        assert_eq!(
            world
                .market
                .create_token(&principal, "ci", &scopes, "000000")
                .await,
            Err(Error::InvalidCode)
        );
    }
    // Then even the right code is refused, so guessing can't go on.
    let right = world.code(&secret);
    assert_eq!(
        world
            .market
            .create_token(&principal, "ci", &scopes, &right)
            .await,
        Err(Error::RateLimited)
    );
    world.clock.advance(15 * 60);
    let right = world.code(&secret);
    world
        .market
        .create_token(&principal, "ci", &scopes, &right)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_totp_tries_are_per_account() {
    let world = World::new();
    let (ada, _) = world.developer("ada@example.com").await;
    let ada = world.principal(&ada).await;
    for _ in 0..10 {
        let _ = world
            .market
            .create_token(&ada, "ci", &["publish:*".to_owned()], "000000")
            .await;
    }
    // Bea's setup isn't held back by Ada's guesses.
    world.developer("bea@example.com").await;
}

#[tokio::test]
async fn a_totp_step_used_by_a_simultaneous_request_is_refused() {
    let store = Arc::new(MemoryStore::default());
    let world = World::with_store(store.clone());
    let (session, secret) = world.developer("ada@example.com").await;
    let principal = world.principal(&session).await;
    // The code checks against what this request read, but another request used its step first.
    store.lose_races.store(true, Ordering::SeqCst);
    assert_eq!(
        world
            .market
            .create_token(
                &principal,
                "ci",
                &["publish:*".to_owned()],
                &world.code(&secret)
            )
            .await,
        Err(Error::InvalidCode)
    );
}

#[tokio::test]
async fn totp_set_up_meanwhile_by_another_request_isnt_replaced() {
    let store = Arc::new(MemoryStore::default());
    let world = World::with_store(store.clone());
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    store.lose_races.store(true, Ordering::SeqCst);
    assert_eq!(
        world.market.begin_totp(&principal).await,
        Err(Error::SecondFactorEnabled)
    );
}

// Device grants.

#[tokio::test]
async fn a_grant_decided_meanwhile_by_another_request_isnt_decided_again() {
    let store = Arc::new(MemoryStore::default());
    let world = World::with_store(store.clone());
    let started = world
        .market
        .start_device("notcho-cli", "publish:*", support::IP)
        .await
        .unwrap();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    store.lose_races.store(true, Ordering::SeqCst);
    assert_eq!(
        world
            .market
            .decide_device(&principal, support::IP, &started.user_code, false, None)
            .await,
        Err(Error::InvalidToken)
    );
}

// Domains.

async fn verify(world: &World, email: &str, domain: &str) -> Result<(), Error> {
    let principal = world.principal(&world.session(email).await).await;
    let challenge = world.market.set_domain(&principal, domain).await.unwrap();
    world
        .dns
        .records
        .lock()
        .unwrap()
        .entry(challenge.name)
        .or_default()
        .push(challenge.value);
    let principal = world.principal_again(&principal).await;
    world.market.verify_domain(&principal).await
}

#[tokio::test]
async fn the_first_account_to_verify_a_domain_holds_it() {
    let world = World::new();
    verify(&world, "ada@example.com", "example.com")
        .await
        .unwrap();
    // Bea can put her own record there too, but the domain is Ada's.
    assert_eq!(
        verify(&world, "bea@example.com", "example.com").await,
        Err(Error::DomainTaken)
    );
    verify(&world, "bea@example.com", "bea.example")
        .await
        .unwrap();
}

#[tokio::test]
async fn a_domain_changed_while_its_record_was_checked_isnt_verified() {
    let store = Arc::new(MemoryStore::default());
    let world = World::with_store(store.clone());
    store.lose_races.store(true, Ordering::SeqCst);
    assert_eq!(
        verify(&world, "ada@example.com", "example.com").await,
        Err(Error::Conflict)
    );
}

#[tokio::test]
async fn a_database_failure_while_verifying_a_domain_is_internal() {
    let store = Arc::new(MemoryStore::default());
    let world = World::with_store(store.clone());
    store.fail_changes.store(true, Ordering::SeqCst);
    assert!(matches!(
        verify(&world, "ada@example.com", "example.com").await,
        Err(Error::Internal(_))
    ));
}

// Token-authenticated writes.

#[tokio::test]
async fn a_token_makes_60_writes_a_minute() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    for _ in 0..60 {
        world.market.count_write(&principal).await.unwrap();
    }
    assert_eq!(
        world.market.count_write(&principal).await,
        Err(Error::RateLimited)
    );
    // Another token of the same account has its own count.
    let other = world
        .principal(&world.session("ada@example.com").await)
        .await;
    world.market.count_write(&other).await.unwrap();
    world.clock.advance(60);
    world.market.count_write(&principal).await.unwrap();
}

// Clean-up.

#[tokio::test]
async fn clean_up_deletes_expired_links_grants_and_sessions() {
    let world = World::new();
    world
        .market
        .request_sign_in("ada@example.com", IP)
        .await
        .unwrap();
    let session = world.session("bea@example.com").await;
    let started = world
        .market
        .start_device("notcho-cli", "publish:*", support::IP)
        .await
        .unwrap();
    assert_eq!(world.market.clean_up().await, Ok(0));
    // The link and the grant are gone after 15 minutes; the session after 30 days.
    world.clock.advance(15 * 60);
    assert_eq!(world.market.clean_up().await, Ok(2));
    assert_eq!(
        world
            .market
            .poll_device("notcho-cli", DEVICE_GRANT, &started.device_code)
            .await,
        Err(OAuthError::InvalidGrant)
    );
    world.market.authenticate(&session).await.unwrap();
    world.clock.advance(30 * 86_400);
    assert_eq!(world.market.clean_up().await, Ok(1));
    assert_eq!(
        world.market.authenticate(&session).await,
        Err(Error::Unauthorized)
    );
}

#[tokio::test]
async fn clean_up_reports_a_database_failure() {
    let world = World::with_store(Arc::new(support::BrokenStore));
    assert!(matches!(
        world.market.clean_up().await,
        Err(Error::Internal(_))
    ));
}

// The limiter.

#[tokio::test]
async fn the_memory_limiter_passes_the_contract() {
    let clock = Arc::new(FakeClock::default());
    support::limiter_contract::contract(&MemoryLimiter::new(clock.clone()), &clock).await;
}

#[tokio::test]
async fn the_memory_limiter_forgets_ended_windows() {
    let clock = Arc::new(FakeClock::default());
    let limiter = MemoryLimiter::new(clock.clone());
    limiter.hit("short", 1, 60).await.unwrap();
    limiter.hit("long", 1, 3600).await.unwrap();
    assert_eq!(limiter.len(), 2);
    clock.advance(60);
    limiter.prune().await.unwrap();
    assert_eq!(limiter.len(), 1);
}

#[tokio::test]
async fn clean_up_also_prunes_the_limiter() {
    let world = World::new();
    world
        .market
        .request_sign_in("ada@example.com", IP)
        .await
        .unwrap();
    assert_eq!(world.limiter.len(), 2);
    assert!(!world.limiter.is_empty());
    world.clock.advance(3600);
    world.market.clean_up().await.unwrap();
    assert!(world.limiter.is_empty());
}

#[tokio::test]
async fn a_limiter_that_fails_fails_the_request() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    world.limiter.down.store(true, Ordering::SeqCst);
    assert!(matches!(
        world.market.request_sign_in("bea@example.com", IP).await,
        Err(Error::Upstream(_))
    ));
    assert!(matches!(
        world.market.count_write(&principal).await,
        Err(Error::Upstream(_))
    ));
    assert!(matches!(
        world.market.clean_up().await,
        Err(Error::Upstream(_))
    ));
    // The device grant's own error: a server error, not a rate limit.
    assert_eq!(
        world
            .market
            .start_device("notcho-cli", "publish:*", IP)
            .await,
        Err(OAuthError::ServerError)
    );
}
