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
            .decide_device(&principal, &started.user_code, false, None)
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
        world.market.count_write(&principal).unwrap();
    }
    assert_eq!(
        world.market.count_write(&principal),
        Err(Error::RateLimited)
    );
    // Another token of the same account has its own count.
    let other = world
        .principal(&world.session("ada@example.com").await)
        .await;
    world.market.count_write(&other).unwrap();
    world.clock.advance(60);
    world.market.count_write(&principal).unwrap();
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

#[test]
fn the_memory_limiter_counts_per_key_in_fixed_windows() {
    let clock = Arc::new(FakeClock::default());
    let limiter = MemoryLimiter::new(clock.clone());
    // START is a whole hour, so a window starts there.
    assert!(limiter.hit("a", 2, 60));
    assert!(limiter.hit("a", 2, 60));
    assert!(!limiter.hit("a", 2, 60));
    assert!(limiter.hit("b", 2, 60));
    // A key's window ends 60 seconds after it started, not 60 after the last hit.
    clock.advance(59);
    assert!(!limiter.hit("a", 2, 60));
    clock.advance(1);
    assert!(limiter.hit("a", 2, 60));
    assert!(limiter.hit("a", 2, 60));
    assert!(!limiter.hit("a", 2, 60));
}

#[test]
fn a_window_starts_on_a_whole_multiple_of_its_length() {
    let clock = Arc::new(FakeClock::default());
    let limiter = MemoryLimiter::new(clock.clone());
    // First hit half-way through a minute: that minute ends 30 seconds later.
    clock.advance(30);
    assert!(limiter.hit("a", 1, 60));
    assert!(!limiter.hit("a", 1, 60));
    clock.advance(30);
    assert!(limiter.hit("a", 1, 60));
}

#[test]
fn the_memory_limiter_forgets_ended_windows() {
    let clock = Arc::new(FakeClock::default());
    let limiter = MemoryLimiter::new(clock.clone());
    limiter.hit("short", 1, 60);
    limiter.hit("long", 1, 3600);
    assert_eq!(limiter.len(), 2);
    clock.advance(59);
    limiter.prune();
    assert_eq!(limiter.len(), 2);
    clock.advance(1);
    limiter.prune();
    assert_eq!(limiter.len(), 1);
    // A forgotten key starts over.
    assert!(limiter.hit("short", 1, 60));
    assert!(!limiter.hit("long", 1, 3600));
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
