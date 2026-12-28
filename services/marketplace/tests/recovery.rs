//! TOTP recovery codes (NOT-529): ten shown once when TOTP is turned on, stored by their SHA-256,
//! each used once to turn TOTP off when the authenticator is lost, and replaced with a fresh TOTP
//! code.
#![cfg(not(loom))]

mod support;

use notcho_marketplace::accounts::{Error, hash};
use std::sync::atomic::Ordering;

use support::World;

/// A code as shown: four groups of four base32 letters and digits.
fn shown(code: &str) -> bool {
    code.len() == 19
        && code.split('-').count() == 4
        && code.split('-').all(|group| {
            group.len() == 4
                && group
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || (b'2'..=b'7').contains(&b))
        })
}

#[tokio::test]
async fn turning_totp_on_shows_ten_different_recovery_codes_stored_by_their_hash() {
    let world = World::new();
    let (session, _, codes) = world.developer_with_codes("ada@example.com").await;
    assert_eq!(codes.len(), 10);
    assert!(codes.iter().all(|c| shown(c)), "{codes:?}");
    let mut distinct = codes.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 10);
    // The store holds the SHA-256 of the code without its dashes, never the code.
    let account = world.principal(&session).await.account.id;
    let typed = codes[3].replace('-', "");
    assert!(!world.store.reset_totp(&account, &typed, "").await.unwrap());
    assert!(
        !world
            .store
            .reset_totp(&account, &codes[3], "")
            .await
            .unwrap()
    );
    assert!(
        world
            .store
            .reset_totp(&account, &hash(&typed), "")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_recovery_code_turns_totp_off_once_so_it_can_be_set_up_again() {
    let world = World::new();
    let (session, _, codes) = world.developer_with_codes("ada@example.com").await;
    let principal = world.principal(&session).await;
    world
        .market
        .reset_totp(&principal, &codes[0])
        .await
        .unwrap();
    let principal = world.principal_again(&principal).await;
    assert!(!principal.account.totp_enabled);
    assert_eq!(principal.account.totp_secret, None);
    assert!(
        !world
            .market
            .profile(&principal)
            .await
            .unwrap()
            .second_factor
    );
    // Off, there is nothing to reset.
    assert_eq!(
        world.market.reset_totp(&principal, &codes[1]).await,
        Err(Error::SecondFactorRequired)
    );
    // Set up again, the old codes (used or not) are gone and the new ones work.
    let setup = world.market.begin_totp(&principal).await.unwrap();
    let secret = data_encoding::BASE32_NOPAD
        .decode(setup.secret.as_bytes())
        .unwrap();
    let principal = world.principal_again(&principal).await;
    let fresh = world
        .market
        .confirm_totp(&principal, &world.code(&secret))
        .await
        .unwrap();
    let principal = world.principal_again(&principal).await;
    for old in &codes[..2] {
        assert_eq!(
            world.market.reset_totp(&principal, old).await,
            Err(Error::InvalidCode)
        );
    }
    world
        .market
        .reset_totp(&principal, &fresh[9])
        .await
        .unwrap();
}

#[tokio::test]
async fn a_recovery_code_is_read_without_its_dashes_spaces_or_case() {
    let world = World::new();
    let (session, _, codes) = world.developer_with_codes("ada@example.com").await;
    let principal = world.principal(&session).await;
    let typed = format!(" {} ", codes[4].replace('-', " ").to_lowercase());
    world.market.reset_totp(&principal, &typed).await.unwrap();
}

#[tokio::test]
async fn a_used_recovery_code_doesnt_work_again() {
    let world = World::new();
    let (session, _, codes) = world.developer_with_codes("ada@example.com").await;
    let account = world.principal(&session).await.account.id;
    let typed = hash(&codes[2].replace('-', ""));
    assert!(world.store.reset_totp(&account, &typed, "").await.unwrap());
    assert!(!world.store.reset_totp(&account, &typed, "").await.unwrap());
}

#[tokio::test]
async fn a_wrong_recovery_code_is_refused_and_counts_against_the_totp_tries() {
    let world = World::new();
    let (session, secret, codes) = world.developer_with_codes("ada@example.com").await;
    let principal = world.principal(&session).await;
    // Setting up TOTP took one try; nine wrong recovery codes use up the rest.
    for _ in 0..9 {
        assert_eq!(
            world
                .market
                .reset_totp(&principal, "AAAA-AAAA-AAAA-AAAA")
                .await,
            Err(Error::InvalidCode)
        );
    }
    assert_eq!(
        world.market.reset_totp(&principal, &codes[0]).await,
        Err(Error::RateLimited)
    );
    // TOTP codes share the count.
    assert_eq!(
        world
            .market
            .new_recovery_codes(&principal, &world.code(&secret))
            .await,
        Err(Error::RateLimited)
    );
    // The tries last the whole 15 minutes.
    world.clock.advance(60);
    assert_eq!(
        world.market.reset_totp(&principal, &codes[0]).await,
        Err(Error::RateLimited)
    );
    world.clock.advance(15 * 60);
    world
        .market
        .reset_totp(&principal, &codes[0])
        .await
        .unwrap();
}

#[tokio::test]
async fn another_accounts_recovery_code_doesnt_reset_this_one() {
    let world = World::new();
    let (_, _, ada) = world.developer_with_codes("ada@example.com").await;
    let (bea, _) = world.developer("bea@example.com").await;
    let bea = world.principal(&bea).await;
    assert_eq!(
        world.market.reset_totp(&bea, &ada[0]).await,
        Err(Error::InvalidCode)
    );
}

#[tokio::test]
async fn only_a_session_resets_totp_or_makes_new_codes() {
    let world = World::new();
    let (session, secret, codes) = world.developer_with_codes("ada@example.com").await;
    let mut token = world.principal(&session).await;
    token.token.scopes = vec!["publish:*".to_owned()];
    assert_eq!(
        world.market.reset_totp(&token, &codes[0]).await,
        Err(Error::Forbidden)
    );
    assert_eq!(
        world
            .market
            .new_recovery_codes(&token, &world.code(&secret))
            .await,
        Err(Error::Forbidden)
    );
}

#[tokio::test]
async fn new_recovery_codes_need_a_fresh_totp_code_and_replace_the_old_ones() {
    let world = World::new();
    let (session, secret, old) = world.developer_with_codes("ada@example.com").await;
    let principal = world.principal(&session).await;
    assert_eq!(
        world.market.new_recovery_codes(&principal, "000000").await,
        Err(Error::InvalidCode)
    );
    let code = world.code(&secret);
    let new = world
        .market
        .new_recovery_codes(&principal, &code)
        .await
        .unwrap();
    assert_eq!(new.len(), 10);
    assert!(new.iter().all(|c| !old.contains(c)));
    // The code's step is used.
    let principal = world.principal_again(&principal).await;
    assert_eq!(
        world.market.new_recovery_codes(&principal, &code).await,
        Err(Error::InvalidCode)
    );
    assert_eq!(
        world.market.reset_totp(&principal, &old[0]).await,
        Err(Error::InvalidCode)
    );
    world.market.reset_totp(&principal, &new[0]).await.unwrap();
}

#[tokio::test]
async fn new_recovery_codes_need_totp_on() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    assert_eq!(
        world.market.new_recovery_codes(&principal, "123456").await,
        Err(Error::SecondFactorRequired)
    );
}

#[tokio::test]
async fn two_resets_with_one_code_at_the_same_time_turn_totp_off_once() {
    let world = World::new();
    let (session, _, codes) = world.developer_with_codes("ada@example.com").await;
    let principal = world.principal(&session).await;
    let (first, second) = tokio::join!(
        world.market.reset_totp(&principal, &codes[0]),
        world.market.reset_totp(&principal, &codes[0]),
    );
    assert_eq!([first, second].iter().filter(|r| r.is_ok()).count(), 1);
}

#[tokio::test]
async fn a_reset_ends_the_accounts_other_sessions_and_api_tokens() {
    let world = World::new();
    let (session, secret, codes) = world.developer_with_codes("ada@example.com").await;
    let other_session = world.session("ada@example.com").await;
    let principal = world.principal(&session).await;
    let token = world
        .market
        .create_token(
            &principal,
            "ci",
            &["publish:*".to_owned()],
            &world.code(&secret),
        )
        .await
        .unwrap();
    let bea = world.session("bea@example.com").await;
    world
        .market
        .reset_totp(&principal, &codes[0])
        .await
        .unwrap();
    // The session that reset it stays; the account's others and its API tokens are gone.
    world.market.authenticate(&session).await.unwrap();
    for gone in [&other_session, &token.token] {
        assert_eq!(
            world.market.authenticate(gone).await,
            Err(Error::Unauthorized)
        );
    }
    // Another account's session stays.
    world.market.authenticate(&bea).await.unwrap();
}

#[tokio::test]
async fn a_reset_mails_the_account_a_notice() {
    let world = World::new();
    let (session, _, codes) = world.developer_with_codes("ada@example.com").await;
    let principal = world.principal(&session).await;
    // A wrong code sends nothing.
    world
        .market
        .reset_totp(&principal, "AAAA-AAAA-AAAA-AAAA")
        .await
        .unwrap_err();
    assert!(world.mailer.notices.lock().unwrap().is_empty());
    world
        .market
        .reset_totp(&principal, &codes[0])
        .await
        .unwrap();
    let notices = world.mailer.notices.lock().unwrap().clone();
    assert_eq!(notices.len(), 1);
    let (to, subject, body) = &notices[0];
    assert_eq!(to, "ada@example.com");
    assert!(subject.contains("TOTP"), "{subject}");
    assert!(body.contains("recovery code"), "{body}");
    assert!(body.contains("signed out"), "{body}");
}

#[tokio::test]
async fn a_reset_still_holds_when_the_notice_cant_be_mailed() {
    let world = World::new();
    let (session, _, codes) = world.developer_with_codes("ada@example.com").await;
    let principal = world.principal(&session).await;
    world.mailer.down.store(true, Ordering::SeqCst);
    world
        .market
        .reset_totp(&principal, &codes[0])
        .await
        .unwrap();
    assert!(!world.principal_again(&principal).await.account.totp_enabled);
    assert!(world.mailer.notices.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_account_without_an_email_gets_no_notice() {
    let world = World::new();
    world.github.add("c1", 7, "ada", None);
    let state = world.market.github_sign_in_url(support::IP).await.unwrap();
    let state = state.split_once("state=").unwrap().1.to_owned();
    let session = world
        .market
        .sign_in_with_github("c1", &state)
        .await
        .unwrap();
    let principal = world.principal(&session).await;
    let setup = world.market.begin_totp(&principal).await.unwrap();
    let secret = data_encoding::BASE32_NOPAD
        .decode(setup.secret.as_bytes())
        .unwrap();
    let codes = world
        .market
        .confirm_totp(&world.principal(&session).await, &world.code(&secret))
        .await
        .unwrap();
    world
        .market
        .reset_totp(&world.principal(&session).await, &codes[0])
        .await
        .unwrap();
    assert!(world.mailer.notices.lock().unwrap().is_empty());
}
