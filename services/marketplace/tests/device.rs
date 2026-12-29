//! The OAuth device authorization grant (RFC 8628) that `notcho login` uses: a code shown on the
//! terminal, approved in the browser with a second factor, then redeemed once by the CLI's poll.
#![cfg(not(loom))]

mod support;

use notcho_marketplace::accounts::{DEVICE_GRANT, DeviceStart, Error, OAuthError};
use support::{SITE, World};

async fn start(world: &World) -> DeviceStart {
    world
        .market
        .start_device("notcho-cli", "publish:*", support::IP)
        .await
        .unwrap()
}

async fn poll(
    world: &World,
    device_code: &str,
) -> Result<notcho_marketplace::accounts::Issued, OAuthError> {
    world
        .market
        .poll_device("notcho-cli", DEVICE_GRANT, device_code)
        .await
}

#[tokio::test]
async fn a_device_code_is_approved_in_the_browser_and_redeemed_by_the_cli() {
    let world = World::new();
    let started = start(&world).await;
    assert_eq!(started.verification_uri, format!("{SITE}/device"));
    assert_eq!(
        started.verification_uri_complete,
        format!("{SITE}/device?code={}", started.user_code)
    );
    assert_eq!(started.expires_in, 600);
    assert_eq!(started.interval, 5);
    assert_eq!(started.user_code.len(), 9);
    assert_eq!(&started.user_code[4..5], "-");
    assert!(
        started
            .user_code
            .chars()
            .all(|c| c == '-' || "BCDFGHJKLMNPQRSTVWXZ".contains(c)),
        "{}",
        started.user_code
    );

    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::AuthorizationPending
    );

    let (session, secret) = world.developer("ada@example.com").await;
    let principal = world.principal(&session).await;
    // The code as typed: lowercase, without the dash, with spaces.
    let typed = format!(" {} ", started.user_code.replace('-', "").to_lowercase());
    world
        .market
        .decide_device(
            &principal,
            support::IP,
            &typed,
            true,
            Some(&world.code(&secret)),
        )
        .await
        .unwrap();

    let issued = poll(&world, &started.device_code).await.unwrap();
    assert_eq!(issued.scope, "publish:*");
    let cli = world.principal(&issued.token).await;
    assert_eq!(cli.account.id, principal.account.id);
    assert_eq!(cli.token.scopes, ["publish:*"]);
    assert_eq!(cli.token.label, "notcho login");
    // Redeemed once only.
    world.clock.advance(5);
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::InvalidGrant
    );
}

#[tokio::test]
async fn a_denied_code_ends_with_access_denied_once() {
    let world = World::new();
    let started = start(&world).await;
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    // Denying needs no second factor.
    world
        .market
        .decide_device(&principal, support::IP, &started.user_code, false, None)
        .await
        .unwrap();
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::AccessDenied
    );
    world.clock.advance(5);
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::InvalidGrant
    );
}

#[tokio::test]
async fn approving_needs_totp_and_a_good_code() {
    let world = World::new();
    let started = start(&world).await;
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    assert_eq!(
        world
            .market
            .decide_device(
                &principal,
                support::IP,
                &started.user_code,
                true,
                Some("123456")
            )
            .await,
        Err(Error::SecondFactorRequired)
    );
    let (session, _) = world.developer("bob@example.com").await;
    let principal = world.principal(&session).await;
    assert_eq!(
        world
            .market
            .decide_device(&principal, support::IP, &started.user_code, true, None)
            .await,
        Err(Error::InvalidCode)
    );
    assert_eq!(
        world
            .market
            .decide_device(
                &principal,
                support::IP,
                &started.user_code,
                true,
                Some("000000")
            )
            .await,
        Err(Error::InvalidCode)
    );
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::AuthorizationPending
    );
}

#[tokio::test]
async fn a_code_is_decided_once_and_unknown_codes_are_refused() {
    let world = World::new();
    let started = start(&world).await;
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    world
        .market
        .decide_device(&principal, support::IP, &started.user_code, false, None)
        .await
        .unwrap();
    assert_eq!(
        world
            .market
            .decide_device(&principal, support::IP, &started.user_code, false, None)
            .await,
        Err(Error::InvalidToken)
    );
    assert_eq!(
        world
            .market
            .decide_device(&principal, support::IP, "BCDF-GHJK", false, None)
            .await,
        Err(Error::InvalidToken)
    );
    assert_eq!(
        world
            .market
            .decide_device(&principal, support::IP, "", false, None)
            .await,
        Err(Error::InvalidToken)
    );

    let (session, secret) = world.developer("bob@example.com").await;
    let principal = world.principal(&session).await;
    let approved = start(&world).await;
    world
        .market
        .decide_device(
            &principal,
            support::IP,
            &approved.user_code,
            true,
            Some(&world.code(&secret)),
        )
        .await
        .unwrap();
    assert_eq!(
        world
            .market
            .decide_device(&principal, support::IP, &approved.user_code, false, None)
            .await,
        Err(Error::InvalidToken)
    );
}

#[tokio::test]
async fn a_code_expires_after_10_minutes() {
    let world = World::new();
    let started = start(&world).await;
    world.clock.advance(600);
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    assert_eq!(
        world
            .market
            .decide_device(&principal, support::IP, &started.user_code, false, None)
            .await,
        Err(Error::InvalidToken)
    );
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::ExpiredToken
    );
    // An expired grant is gone.
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::InvalidGrant
    );
}

#[tokio::test]
async fn polling_faster_than_the_interval_slows_the_client_down() {
    let world = World::new();
    let started = start(&world).await;
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::AuthorizationPending
    );
    world.clock.advance(4);
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::SlowDown
    );
    // The interval is now 10 seconds (RFC 8628 §3.5), from the last poll.
    world.clock.advance(9);
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::SlowDown
    );
    world.clock.advance(15);
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::AuthorizationPending
    );
}

#[tokio::test]
async fn bad_device_requests_get_the_rfc_errors() {
    let world = World::new();
    assert_eq!(
        world
            .market
            .start_device("other", "publish:*", support::IP)
            .await
            .unwrap_err(),
        OAuthError::InvalidClient
    );
    for scope in ["", "session", "publish:Bad", "publish:* read"] {
        assert_eq!(
            world
                .market
                .start_device("notcho-cli", scope, support::IP)
                .await
                .unwrap_err(),
            OAuthError::InvalidScope,
            "{scope:?}"
        );
    }
    let started = world
        .market
        .start_device(
            "notcho-cli",
            " publish:com.example.focus  publish:* ",
            support::IP,
        )
        .await
        .unwrap();
    assert_eq!(
        world
            .market
            .poll_device("notcho-cli", "authorization_code", &started.device_code)
            .await
            .unwrap_err(),
        OAuthError::UnsupportedGrantType
    );
    assert_eq!(
        world
            .market
            .poll_device("other", DEVICE_GRANT, &started.device_code)
            .await
            .unwrap_err(),
        OAuthError::InvalidClient
    );
    assert_eq!(
        poll(&world, "made-up").await.unwrap_err(),
        OAuthError::InvalidGrant
    );

    let (session, secret) = world.developer("ada@example.com").await;
    world
        .market
        .decide_device(
            &world.principal(&session).await,
            support::IP,
            &started.user_code,
            true,
            Some(&world.code(&secret)),
        )
        .await
        .unwrap();
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap().scope,
        "publish:* publish:com.example.focus"
    );
}

#[tokio::test]
async fn a_grant_another_poll_redeemed_first_is_not_redeemed_again() {
    let store = std::sync::Arc::new(support::MemoryStore::default());
    let world = World::with_store(store.clone());
    let started = start(&world).await;
    let (session, secret) = world.developer("ada@example.com").await;
    world
        .market
        .decide_device(
            &world.principal(&session).await,
            support::IP,
            &started.user_code,
            true,
            Some(&world.code(&secret)),
        )
        .await
        .unwrap();
    store
        .lose_device_deletes
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        poll(&world, &started.device_code).await.unwrap_err(),
        OAuthError::InvalidGrant
    );
}

#[test]
fn oauth_errors_have_their_rfc_codes() {
    let cases = [
        (OAuthError::InvalidRequest, "invalid_request"),
        (OAuthError::InvalidClient, "invalid_client"),
        (OAuthError::InvalidScope, "invalid_scope"),
        (OAuthError::InvalidGrant, "invalid_grant"),
        (OAuthError::UnsupportedGrantType, "unsupported_grant_type"),
        (OAuthError::AuthorizationPending, "authorization_pending"),
        (OAuthError::SlowDown, "slow_down"),
        (OAuthError::AccessDenied, "access_denied"),
        (OAuthError::ExpiredToken, "expired_token"),
        (OAuthError::ServerError, "server_error"),
    ];
    for (error, code) in cases {
        assert_eq!(error.code(), code);
    }
}
