//! Sign-in (ADR 0032 §2): emailed single-use links that expire, GitHub OAuth, and sessions.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use notcho_marketplace::accounts::Error;
use notcho_marketplace::store::SecretKind;
use support::{BrokenStore, IP, SITE, START, World};

#[tokio::test]
async fn a_mailed_link_signs_in_a_new_account_with_its_email_verified() {
    let world = World::new();
    world
        .market
        .request_sign_in("  Ada@Example.COM ", IP)
        .await
        .unwrap();
    let (to, link) = world.mailer.sent.lock().unwrap()[0].clone();
    assert_eq!(to, "ada@example.com");
    assert!(
        link.starts_with(&format!("{SITE}/sign-in?token=")),
        "{link}"
    );

    let session = world
        .market
        .sign_in_with_link(&world.mailer.last_token())
        .await
        .unwrap();
    let principal = world.principal(&session).await;
    assert_eq!(principal.account.email.as_deref(), Some("ada@example.com"));
    assert_eq!(principal.account.created_at, START);
    assert_eq!(principal.token.scopes, ["session"]);
    assert_eq!(principal.token.expires_at, Some(START + 30 * 86_400));
}

#[tokio::test]
async fn the_link_is_stored_only_as_its_hash() {
    let world = World::new();
    world
        .market
        .request_sign_in("ada@example.com", IP)
        .await
        .unwrap();
    let token = world.mailer.last_token();
    assert_eq!(
        world
            .store
            .take_secret(SecretKind::SignInLink, &token)
            .await
            .unwrap(),
        None
    );
    let hash = notcho_marketplace::accounts::hash(&token);
    let secret = world
        .store
        .take_secret(SecretKind::SignInLink, &hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(secret.subject, "ada@example.com");
    assert_eq!(secret.expires_at, START + 15 * 60);
}

#[tokio::test]
async fn signing_in_again_reaches_the_same_account() {
    let world = World::new();
    let first = world
        .principal(&world.session("ada@example.com").await)
        .await;
    let second = world
        .principal(&world.session("ADA@example.com").await)
        .await;
    assert_eq!(first.account.id, second.account.id);
    assert_ne!(first.token.id, second.token.id);
}

#[tokio::test]
async fn a_link_works_once() {
    let world = World::new();
    world
        .market
        .request_sign_in("ada@example.com", IP)
        .await
        .unwrap();
    let token = world.mailer.last_token();
    world.market.sign_in_with_link(&token).await.unwrap();
    assert_eq!(
        world.market.sign_in_with_link(&token).await,
        Err(Error::InvalidToken)
    );
}

#[tokio::test]
async fn a_link_expires_after_15_minutes() {
    let world = World::new();
    world
        .market
        .request_sign_in("ada@example.com", IP)
        .await
        .unwrap();
    let token = world.mailer.last_token();
    world.clock.advance(15 * 60);
    assert_eq!(
        world.market.sign_in_with_link(&token).await,
        Err(Error::InvalidToken)
    );

    world
        .market
        .request_sign_in("ada@example.com", IP)
        .await
        .unwrap();
    let token = world.mailer.last_token();
    world.clock.advance(15 * 60 - 1);
    assert!(world.market.sign_in_with_link(&token).await.is_ok());
}

#[tokio::test]
async fn an_unknown_link_is_refused() {
    let world = World::new();
    assert_eq!(
        world.market.sign_in_with_link("made-up").await,
        Err(Error::InvalidToken)
    );
}

#[tokio::test]
async fn a_malformed_email_gets_no_link() {
    let world = World::new();
    for email in [
        "",
        "ada",
        "@example.com",
        "ada@",
        "ada@example",
        "ada@@example.com",
        "a da@example.com",
        "ada@exa\u{7}mple.com",
        &format!("{}@example.com", "a".repeat(250)),
    ] {
        assert_eq!(
            world.market.request_sign_in(email, IP).await,
            Err(Error::InvalidEmail),
            "{email:?}"
        );
    }
    assert!(world.mailer.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_mail_failure_is_reported() {
    let world = World::new();
    world.mailer.down.store(true, Ordering::SeqCst);
    assert!(matches!(
        world.market.request_sign_in("ada@example.com", IP).await,
        Err(Error::Upstream(_))
    ));
}

#[tokio::test]
async fn a_database_failure_is_internal() {
    let world = World::with_store(Arc::new(BrokenStore));
    let error = world
        .market
        .request_sign_in("ada@example.com", IP)
        .await
        .unwrap_err();
    assert_eq!(error, Error::Internal("database down".to_owned()));
    assert_eq!(
        world.market.authenticate("x").await.unwrap_err(),
        Error::Internal("database down".to_owned())
    );
}

#[test]
fn store_failures_become_api_errors() {
    use notcho_marketplace::accounts::OAuthError;
    use notcho_marketplace::store::StoreError;
    assert_eq!(Error::from(StoreError::Conflict), Error::Conflict);
    assert_eq!(
        Error::from(StoreError::Backend("b".to_owned())),
        Error::Internal("b".to_owned())
    );
    assert_eq!(
        OAuthError::from(StoreError::Conflict),
        OAuthError::ServerError
    );
}

// ---- GitHub ----------------------------------------------------------------------------------

/// Starts GitHub sign-in; returns the state carried by the authorize URL.
async fn github_state(world: &World) -> String {
    let url = world.market.github_sign_in_url(support::IP).await.unwrap();
    url.split_once("state=").unwrap().1.to_owned()
}

#[tokio::test]
async fn github_signs_in_a_new_account_with_its_verified_email() {
    let world = World::new();
    world.github.add("c1", 7, "ada", Some("Ada@Example.com"));
    let state = github_state(&world).await;
    let session = world
        .market
        .sign_in_with_github("c1", &state)
        .await
        .unwrap();
    let account = world.principal(&session).await.account;
    assert_eq!(account.github_id, Some(7));
    assert_eq!(account.github_login.as_deref(), Some("ada"));
    assert_eq!(account.email.as_deref(), Some("ada@example.com"));
}

#[tokio::test]
async fn github_without_a_verified_email_signs_in_an_account_without_one() {
    let world = World::new();
    world.github.add("c1", 7, "ada", None);
    let state = github_state(&world).await;
    let session = world
        .market
        .sign_in_with_github("c1", &state)
        .await
        .unwrap();
    assert_eq!(world.principal(&session).await.account.email, None);
}

#[tokio::test]
async fn github_signs_in_its_account_again_and_follows_a_renamed_login() {
    let world = World::new();
    world.github.add("c1", 7, "ada", None);
    world.github.add("c2", 7, "ada-l", Some("ada@example.com"));
    let state = github_state(&world).await;
    let first = world
        .principal(
            &world
                .market
                .sign_in_with_github("c1", &state)
                .await
                .unwrap(),
        )
        .await;
    let state = github_state(&world).await;
    let second = world
        .principal(
            &world
                .market
                .sign_in_with_github("c2", &state)
                .await
                .unwrap(),
        )
        .await;
    assert_eq!(first.account.id, second.account.id);
    assert_eq!(second.account.github_login.as_deref(), Some("ada-l"));
    // The account's own email isn't replaced by GitHub's.
    assert_eq!(second.account.email, None);
}

#[tokio::test]
async fn github_joins_the_account_of_its_verified_email() {
    let world = World::new();
    let by_mail = world
        .principal(&world.session("ada@example.com").await)
        .await;
    world.github.add("c1", 7, "ada", Some("ada@example.com"));
    let state = github_state(&world).await;
    let by_github = world
        .principal(
            &world
                .market
                .sign_in_with_github("c1", &state)
                .await
                .unwrap(),
        )
        .await;
    assert_eq!(by_github.account.id, by_mail.account.id);
    assert_eq!(by_github.account.github_id, Some(7));
}

#[tokio::test]
async fn github_doesnt_take_over_an_email_linked_to_another_github_user() {
    let world = World::new();
    world.github.add("c1", 7, "ada", Some("ada@example.com"));
    world
        .github
        .add("c2", 8, "mallory", Some("ada@example.com"));
    let state = github_state(&world).await;
    world
        .market
        .sign_in_with_github("c1", &state)
        .await
        .unwrap();
    let state = github_state(&world).await;
    assert_eq!(
        world.market.sign_in_with_github("c2", &state).await,
        Err(Error::AccountConflict)
    );
}

#[tokio::test]
async fn a_github_state_works_once_and_expires_after_10_minutes() {
    let world = World::new();
    world.github.add("c1", 7, "ada", None);
    let state = github_state(&world).await;
    world
        .market
        .sign_in_with_github("c1", &state)
        .await
        .unwrap();
    assert_eq!(
        world.market.sign_in_with_github("c1", &state).await,
        Err(Error::InvalidToken)
    );
    assert_eq!(
        world.market.sign_in_with_github("c1", "made-up").await,
        Err(Error::InvalidToken)
    );

    let state = github_state(&world).await;
    world.clock.advance(10 * 60 - 1);
    assert!(world.market.sign_in_with_github("c1", &state).await.is_ok());
    let state = github_state(&world).await;
    world.clock.advance(10 * 60);
    assert_eq!(
        world.market.sign_in_with_github("c1", &state).await,
        Err(Error::InvalidToken)
    );
}

#[tokio::test]
async fn a_github_failure_is_reported() {
    let world = World::new();
    let state = github_state(&world).await;
    assert!(matches!(
        world.market.sign_in_with_github("bad", &state).await,
        Err(Error::Upstream(_))
    ));
}

// ---- Sessions --------------------------------------------------------------------------------

#[tokio::test]
async fn a_session_lasts_30_days() {
    let world = World::new();
    let session = world.session("ada@example.com").await;
    world.clock.advance(30 * 86_400 - 1);
    assert!(world.market.authenticate(&session).await.is_ok());
    world.clock.advance(1);
    assert_eq!(
        world.market.authenticate(&session).await.unwrap_err(),
        Error::Unauthorized
    );
}

#[tokio::test]
async fn an_unknown_token_is_unauthorized() {
    let world = World::new();
    assert_eq!(
        world.market.authenticate("").await.unwrap_err(),
        Error::Unauthorized
    );
    assert_eq!(
        world.market.authenticate("made-up").await.unwrap_err(),
        Error::Unauthorized
    );
}

#[tokio::test]
async fn signing_out_ends_the_session_only() {
    let world = World::new();
    let one = world.session("ada@example.com").await;
    let two = world.session("ada@example.com").await;
    world
        .market
        .sign_out(&world.principal(&one).await)
        .await
        .unwrap();
    assert_eq!(
        world.market.authenticate(&one).await.unwrap_err(),
        Error::Unauthorized
    );
    assert!(world.market.authenticate(&two).await.is_ok());
}
