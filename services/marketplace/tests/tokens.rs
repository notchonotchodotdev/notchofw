//! API tokens (ADR 0032 §2): scoped `publish:<listing>` or `publish:*`, stored hashed, revocable,
//! made only with a second factor; and what publishing needs.
#![cfg(not(loom))]

mod support;

use notcho_marketplace::accounts::{Error, hash};
use support::{START, World};

fn scopes(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[tokio::test]
async fn a_token_is_shown_once_stored_hashed_and_listed_without_its_value() {
    let world = World::new();
    let (session, secret) = world.developer("ada@example.com").await;
    let principal = world.principal(&session).await;
    let made = world
        .market
        .create_token(
            &principal,
            " laptop ",
            &scopes(&["publish:com.example.focus", "publish:*", "publish:*"]),
            &world.code(&secret),
        )
        .await
        .unwrap();
    assert!(made.token.starts_with("nmk_"), "{}", made.token);
    let stored = world
        .store
        .token(&hash(&made.token))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.id, made.id);
    assert_eq!(stored.expires_at, None);

    let listed = world.market.tokens(&principal).await.unwrap();
    assert_eq!(listed.len(), 1, "sessions aren't listed");
    assert_eq!(listed[0].id, made.id);
    assert_eq!(listed[0].label, "laptop");
    assert_eq!(listed[0].scopes, ["publish:*", "publish:com.example.focus"]);
    assert_eq!(listed[0].created_at, START + 30);

    let api = world.principal(&made.token).await;
    assert_eq!(api.account.id, principal.account.id);
}

#[tokio::test]
async fn a_token_needs_totp_and_a_fresh_code() {
    let world = World::new();
    let session = world.session("ada@example.com").await;
    let principal = world.principal(&session).await;
    let error = world
        .market
        .create_token(&principal, "ci", &scopes(&["publish:*"]), "123456")
        .await;
    assert_eq!(error, Err(Error::SecondFactorRequired));

    let (session, secret) = world.developer("bob@example.com").await;
    let principal = world.principal(&session).await;
    assert_eq!(
        world
            .market
            .create_token(&principal, "ci", &scopes(&["publish:*"]), "000000")
            .await,
        Err(Error::InvalidCode)
    );
    let code = world.code(&secret);
    world
        .market
        .create_token(&principal, "ci", &scopes(&["publish:*"]), &code)
        .await
        .unwrap();
    // The same code works once.
    let principal = world.principal_again(&principal).await;
    assert_eq!(
        world
            .market
            .create_token(&principal, "ci", &scopes(&["publish:*"]), &code)
            .await,
        Err(Error::InvalidCode)
    );
}

#[tokio::test]
async fn bad_scopes_or_labels_are_refused() {
    let world = World::new();
    let (session, secret) = world.developer("ada@example.com").await;
    let principal = world.principal(&session).await;
    let code = world.code(&secret);
    for bad in [
        &[][..],
        &["session"],
        &["publish:"],
        &["publish:Focus"],
        &["publish:com.example"],
        &["read:*"],
    ] {
        let error = world
            .market
            .create_token(&principal, "ci", &scopes(bad), &code)
            .await;
        assert!(
            matches!(error, Err(Error::InvalidInput("scopes", _))),
            "{bad:?}"
        );
    }
    let longest = "é".repeat(64);
    let made = world
        .market
        .create_token(&principal, &longest, &scopes(&["publish:*"]), &code)
        .await
        .unwrap();
    assert_eq!(
        world.market.tokens(&principal).await.unwrap()[0].label,
        longest,
        "{}",
        made.id
    );
    world.clock.advance(30);
    let code = world.code(&secret);
    let long = "a".repeat(65);
    for label in ["", "  ", long.as_str(), "c\ti"] {
        let error = world
            .market
            .create_token(&principal, label, &scopes(&["publish:*"]), &code)
            .await;
        assert!(
            matches!(error, Err(Error::InvalidInput("label", _))),
            "{label:?}"
        );
    }
}

#[tokio::test]
async fn a_revoked_token_stops_working_and_only_its_owner_revokes_it() {
    let world = World::new();
    let (session, secret) = world.developer("ada@example.com").await;
    let principal = world.principal(&session).await;
    let made = world
        .market
        .create_token(
            &principal,
            "ci",
            &scopes(&["publish:*"]),
            &world.code(&secret),
        )
        .await
        .unwrap();

    let other = world
        .principal(&world.session("bob@example.com").await)
        .await;
    assert_eq!(
        world.market.revoke_token(&other, &made.id).await,
        Err(Error::NotFound)
    );
    assert!(world.market.authenticate(&made.token).await.is_ok());

    world
        .market
        .revoke_token(&principal, &made.id)
        .await
        .unwrap();
    assert_eq!(
        world.market.authenticate(&made.token).await.unwrap_err(),
        Error::Unauthorized
    );
    assert_eq!(
        world.market.revoke_token(&principal, &made.id).await,
        Err(Error::NotFound)
    );
    assert!(world.market.tokens(&principal).await.unwrap().is_empty());
}

#[tokio::test]
async fn publishing_needs_a_matching_scope_and_totp() {
    let world = World::new();
    let (session, secret) = world.developer("ada@example.com").await;
    let principal = world.principal(&session).await;
    let one = world
        .market
        .create_token(
            &principal,
            "focus",
            &scopes(&["publish:com.example.focus"]),
            &world.code(&secret),
        )
        .await
        .unwrap();
    world.clock.advance(30);
    let all = world
        .market
        .create_token(
            &principal,
            "all",
            &scopes(&["publish:*"]),
            &world.code(&secret),
        )
        .await
        .unwrap();

    let one = world.principal(&one.token).await;
    assert_eq!(world.market.may_publish(&one, "com.example.focus"), Ok(()));
    assert_eq!(
        world.market.may_publish(&one, "com.example.other"),
        Err(Error::Forbidden)
    );
    let all = world.principal(&all.token).await;
    assert_eq!(world.market.may_publish(&all, "com.example.other"), Ok(()));
    // A browser session doesn't publish.
    assert_eq!(
        world.market.may_publish(&principal, "com.example.focus"),
        Err(Error::Forbidden)
    );

    // Without TOTP on the account, even a publish token doesn't.
    let mut lost = all.clone();
    lost.account.totp_enabled = false;
    assert_eq!(
        world.market.may_publish(&lost, "com.example.focus"),
        Err(Error::SecondFactorRequired)
    );
}
