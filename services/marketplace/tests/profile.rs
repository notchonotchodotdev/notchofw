//! Developer profiles (ADR 0032 §2): a display name, the verified email, an optional website, an
//! optional domain proven by a DNS TXT record, and TOTP as the second factor.
#![cfg(not(loom))]

mod support;

use notcho_marketplace::accounts::{Error, ProfileChange};
use support::World;

fn change(display_name: Option<&str>, website: Option<&str>) -> ProfileChange {
    ProfileChange {
        display_name: display_name.map(str::to_owned),
        website: website.map(str::to_owned),
    }
}

#[tokio::test]
async fn a_new_profile_has_only_the_verified_email() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    let profile = world.market.profile(&principal).await.unwrap();
    assert_eq!(profile.id, principal.account.id);
    assert_eq!(profile.email.as_deref(), Some("ada@example.com"));
    assert_eq!(profile.display_name, None);
    assert_eq!(profile.website, None);
    assert_eq!(profile.github_login, None);
    assert_eq!(profile.domain, None);
    assert!(!profile.domain_verified);
    assert!(!profile.second_factor);
    assert!(profile.keys.is_empty());
}

#[tokio::test]
async fn the_display_name_and_website_are_set_trimmed_and_cleared() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    let profile = world
        .market
        .update_profile(
            &principal,
            &change(Some("  Ada Lovelace "), Some(" https://ada.example/notch ")),
        )
        .await
        .unwrap();
    assert_eq!(profile.display_name.as_deref(), Some("Ada Lovelace"));
    assert_eq!(
        profile.website.as_deref(),
        Some("https://ada.example/notch")
    );

    // A field left out stays; an empty one is cleared.
    let profile = world
        .market
        .update_profile(&principal, &change(None, Some("")))
        .await
        .unwrap();
    assert_eq!(profile.display_name.as_deref(), Some("Ada Lovelace"));
    assert_eq!(profile.website, None);
    let profile = world
        .market
        .update_profile(&principal, &change(Some(" "), None))
        .await
        .unwrap();
    assert_eq!(profile.display_name, None);
}

#[tokio::test]
async fn a_bad_display_name_or_website_is_refused() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    let long = "a".repeat(65);
    for name in [long.as_str(), "Ada\u{0}", "Ada\nLovelace"] {
        let error = world
            .market
            .update_profile(&principal, &change(Some(name), None))
            .await;
        assert!(
            matches!(error, Err(Error::InvalidInput("display_name", _))),
            "{name:?}"
        );
    }
    assert!(
        world
            .market
            .update_profile(&principal, &change(Some(&"é".repeat(64)), None))
            .await
            .is_ok()
    );
    let long = format!("https://ada.example/{}", "a".repeat(2048));
    for website in [
        "http://ada.example",
        "ada.example",
        "https://",
        "mailto:ada@example.com",
        long.as_str(),
    ] {
        let error = world
            .market
            .update_profile(&principal, &change(None, Some(website)))
            .await;
        assert!(
            matches!(error, Err(Error::InvalidInput("website", _))),
            "{website:?}"
        );
    }
}

#[tokio::test]
async fn only_a_session_manages_the_account() {
    let world = World::new();
    let (session, secret) = world.developer("ada@example.com").await;
    let code = world.code(&secret);
    let api = world
        .market
        .create_token(
            &world.principal(&session).await,
            "ci",
            &["publish:*".to_owned()],
            &code,
        )
        .await
        .unwrap();
    let principal = world.principal(&api.token).await;
    assert_eq!(
        world.market.profile(&principal).await,
        Err(Error::Forbidden)
    );
    assert_eq!(
        world
            .market
            .update_profile(&principal, &change(None, None))
            .await,
        Err(Error::Forbidden)
    );
    assert_eq!(
        world.market.set_domain(&principal, "example.com").await,
        Err(Error::Forbidden)
    );
    assert_eq!(
        world.market.verify_domain(&principal).await,
        Err(Error::Forbidden)
    );
    assert_eq!(
        world.market.begin_totp(&principal).await,
        Err(Error::Forbidden)
    );
    assert_eq!(
        world.market.confirm_totp(&principal, "000000").await,
        Err(Error::Forbidden)
    );
    assert_eq!(world.market.tokens(&principal).await, Err(Error::Forbidden));
    assert_eq!(
        world
            .market
            .create_token(&principal, "x", &["publish:*".to_owned()], "0")
            .await,
        Err(Error::Forbidden)
    );
    assert_eq!(
        world.market.revoke_token(&principal, &api.id).await,
        Err(Error::Forbidden)
    );
    assert_eq!(
        world
            .market
            .decide_device(&principal, "BCDF-GHJK", true, None)
            .await,
        Err(Error::Forbidden)
    );
    assert_eq!(
        world.market.key_challenge(&principal).await,
        Err(Error::Forbidden)
    );
    assert_eq!(
        world.market.link_key(&principal, "n", "k", "s").await,
        Err(Error::Forbidden)
    );
    // An API token signs nothing out but itself.
    world.market.sign_out(&principal).await.unwrap();
    assert_eq!(
        world.market.authenticate(&api.token).await.unwrap_err(),
        Error::Unauthorized
    );
}

// ---- Verified domain -----------------------------------------------------------------------

#[tokio::test]
async fn a_domain_is_verified_by_its_txt_record() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    let challenge = world
        .market
        .set_domain(&principal, " Example.COM ")
        .await
        .unwrap();
    assert_eq!(challenge.name, "_notcho-challenge.example.com");
    assert!(
        challenge.value.starts_with("notcho-verify="),
        "{}",
        challenge.value
    );
    let principal = world.principal_again(&principal).await;
    let profile = world.market.profile(&principal).await.unwrap();
    assert_eq!(profile.domain.as_deref(), Some("example.com"));
    assert!(!profile.domain_verified);

    // Without the record, it stays unverified.
    assert_eq!(
        world.market.verify_domain(&principal).await,
        Err(Error::DomainNotVerified)
    );
    world.dns.records.lock().unwrap().insert(
        challenge.name.clone(),
        vec!["v=spf1 -all".to_owned(), challenge.value.clone()],
    );
    world.market.verify_domain(&principal).await.unwrap();
    let principal = world.principal_again(&principal).await;
    assert!(
        world
            .market
            .profile(&principal)
            .await
            .unwrap()
            .domain_verified
    );
}

#[tokio::test]
async fn a_new_domain_needs_verifying_again_with_a_new_value() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    let first = world
        .market
        .set_domain(&principal, "example.com")
        .await
        .unwrap();
    world
        .dns
        .records
        .lock()
        .unwrap()
        .insert(first.name.clone(), vec![first.value.clone()]);
    world
        .market
        .verify_domain(&world.principal_again(&principal).await)
        .await
        .unwrap();

    let principal = world.principal_again(&principal).await;
    let second = world
        .market
        .set_domain(&principal, "ada.example.org")
        .await
        .unwrap();
    assert_ne!(second.value, first.value);
    let principal = world.principal_again(&principal).await;
    assert!(
        !world
            .market
            .profile(&principal)
            .await
            .unwrap()
            .domain_verified
    );
    // The old value under the new name doesn't verify it.
    world
        .dns
        .records
        .lock()
        .unwrap()
        .insert(second.name.clone(), vec![first.value]);
    assert_eq!(
        world.market.verify_domain(&principal).await,
        Err(Error::DomainNotVerified)
    );
}

#[tokio::test]
async fn a_malformed_domain_is_refused() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    let long_label = format!("{}.com", "a".repeat(64));
    let long_name = format!("{}com", "abcdefghi.".repeat(26));
    for domain in [
        "",
        "example",
        "-example.com",
        "example-.com",
        "exa_mple.com",
        "example..com",
        ".example.com",
        "example.com.",
        "https://example.com",
        long_label.as_str(),
        long_name.as_str(),
    ] {
        let error = world.market.set_domain(&principal, domain).await;
        assert!(
            matches!(error, Err(Error::InvalidInput("domain", _))),
            "{domain:?}"
        );
    }
    assert!(
        world
            .market
            .set_domain(&principal, &format!("{}.com", "a".repeat(63)))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn verifying_without_a_domain_or_with_dns_down_fails() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    assert!(matches!(
        world.market.verify_domain(&principal).await,
        Err(Error::InvalidInput("domain", _))
    ));
    let challenge = world
        .market
        .set_domain(&principal, "example.com")
        .await
        .unwrap();
    world.dns.failing.lock().unwrap().push(challenge.name);
    let principal = world.principal_again(&principal).await;
    assert!(matches!(
        world.market.verify_domain(&principal).await,
        Err(Error::Upstream(_))
    ));
}

// ---- TOTP ---------------------------------------------------------------------------------------

#[tokio::test]
async fn totp_is_set_up_by_confirming_a_code() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    let setup = world.market.begin_totp(&principal).await.unwrap();
    assert_eq!(setup.secret.len(), 32, "20 bytes in base32");
    assert_eq!(
        setup.uri,
        format!(
            "otpauth://totp/notcho:ada%40example.com?secret={}&issuer=notcho",
            setup.secret
        )
    );
    let secret = data_encoding::BASE32_NOPAD
        .decode(setup.secret.as_bytes())
        .unwrap();
    let principal = world.principal_again(&principal).await;
    assert!(
        !world
            .market
            .profile(&principal)
            .await
            .unwrap()
            .second_factor
    );

    assert_eq!(
        world.market.confirm_totp(&principal, "000000").await,
        Err(Error::InvalidCode)
    );
    world
        .market
        .confirm_totp(&principal, &world.code(&secret))
        .await
        .unwrap();
    let principal = world.principal_again(&principal).await;
    assert!(
        world
            .market
            .profile(&principal)
            .await
            .unwrap()
            .second_factor
    );
    // Once on, it can't be replaced by whoever holds a session.
    assert_eq!(
        world.market.begin_totp(&principal).await,
        Err(Error::SecondFactorEnabled)
    );
    assert_eq!(
        world
            .market
            .confirm_totp(&principal, &world.code(&secret))
            .await,
        Err(Error::SecondFactorEnabled)
    );
}

#[tokio::test]
async fn an_account_without_an_email_is_labelled_by_its_id() {
    let world = World::new();
    world.github.add("c1", 7, "ada", None);
    let url = world.market.github_sign_in_url().await.unwrap();
    let state = url.split_once("state=").unwrap().1;
    let principal = world
        .principal(&world.market.sign_in_with_github("c1", state).await.unwrap())
        .await;
    let setup = world.market.begin_totp(&principal).await.unwrap();
    assert!(
        setup
            .uri
            .starts_with(&format!("otpauth://totp/notcho:{}?", principal.account.id)),
        "{}",
        setup.uri
    );
}

#[tokio::test]
async fn confirming_totp_before_setting_it_up_fails() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    assert!(matches!(
        world.market.confirm_totp(&principal, "123456").await,
        Err(Error::InvalidInput("totp", _))
    ));
}
