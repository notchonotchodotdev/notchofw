//! Linking a signing key (ADR 0032 §2): the developer's key signs `notcho-account-v1\n` and
//! `{account, nonce}` over a single-use server nonce.
#![cfg(not(loom))]

mod support;

use notcho_core::signature::{DeveloperKey, sign_account_link};
use notcho_marketplace::accounts::{Error, Principal};
use support::World;

fn key(n: u8) -> DeveloperKey {
    DeveloperKey::from_seed([n; 32])
}

async fn link(world: &World, principal: &Principal, key: &DeveloperKey) -> Result<(), Error> {
    let challenge = world.market.key_challenge(principal).await.unwrap();
    assert_eq!(challenge.account, principal.account.id);
    let signature = sign_account_link(key, &challenge.account, &challenge.nonce);
    world
        .market
        .link_key(
            principal,
            &challenge.nonce,
            &key.public().to_string(),
            &signature,
        )
        .await
}

#[tokio::test]
async fn a_signed_challenge_links_the_key() {
    let world = World::new();
    let principal = world
        .principal(&world.session("ada@example.com").await)
        .await;
    link(&world, &principal, &key(1)).await.unwrap();
    world.clock.advance(1);
    link(&world, &principal, &key(2)).await.unwrap();
    // Oldest first.
    let profile = world.market.profile(&principal).await.unwrap();
    assert_eq!(
        profile.keys,
        [key(1).public().to_string(), key(2).public().to_string()]
    );
}

#[tokio::test]
async fn linking_the_same_key_again_is_fine_but_another_account_cant_take_it() {
    let world = World::new();
    let ada = world
        .principal(&world.session("ada@example.com").await)
        .await;
    link(&world, &ada, &key(1)).await.unwrap();
    link(&world, &ada, &key(1)).await.unwrap();
    let bob = world
        .principal(&world.session("bob@example.com").await)
        .await;
    assert_eq!(link(&world, &bob, &key(1)).await, Err(Error::KeyTaken));
}

#[tokio::test]
async fn a_challenge_works_once_for_its_account_and_expires_after_10_minutes() {
    let world = World::new();
    let ada = world
        .principal(&world.session("ada@example.com").await)
        .await;
    let bob = world
        .principal(&world.session("bob@example.com").await)
        .await;
    let public = key(1).public().to_string();

    let challenge = world.market.key_challenge(&ada).await.unwrap();
    let signature = sign_account_link(&key(1), &challenge.account, &challenge.nonce);
    assert_eq!(
        world
            .market
            .link_key(&bob, &challenge.nonce, &public, &signature)
            .await,
        Err(Error::InvalidToken)
    );
    // Bob's try used it up.
    assert_eq!(
        world
            .market
            .link_key(&ada, &challenge.nonce, &public, &signature)
            .await,
        Err(Error::InvalidToken)
    );

    let challenge = world.market.key_challenge(&ada).await.unwrap();
    let signature = sign_account_link(&key(1), &challenge.account, &challenge.nonce);
    world
        .market
        .link_key(&ada, &challenge.nonce, &public, &signature)
        .await
        .unwrap();
    assert_eq!(
        world
            .market
            .link_key(&ada, &challenge.nonce, &public, &signature)
            .await,
        Err(Error::InvalidToken)
    );

    let challenge = world.market.key_challenge(&ada).await.unwrap();
    let signature = sign_account_link(&key(3), &challenge.account, &challenge.nonce);
    world.clock.advance(599);
    let public3 = key(3).public().to_string();
    world
        .market
        .link_key(&ada, &challenge.nonce, &public3, &signature)
        .await
        .unwrap();

    let challenge = world.market.key_challenge(&ada).await.unwrap();
    let signature = sign_account_link(&key(2), &challenge.account, &challenge.nonce);
    world.clock.advance(600);
    let error = world
        .market
        .link_key(
            &ada,
            &challenge.nonce,
            &key(2).public().to_string(),
            &signature,
        )
        .await;
    assert_eq!(error, Err(Error::InvalidToken));
    assert_eq!(
        world
            .market
            .link_key(&ada, "made-up", &public, &signature)
            .await,
        Err(Error::InvalidToken)
    );
}

#[tokio::test]
async fn a_wrong_signature_or_key_is_refused() {
    let world = World::new();
    let ada = world
        .principal(&world.session("ada@example.com").await)
        .await;

    let challenge = world.market.key_challenge(&ada).await.unwrap();
    let by_other_key = sign_account_link(&key(2), &challenge.account, &challenge.nonce);
    let error = world
        .market
        .link_key(
            &ada,
            &challenge.nonce,
            &key(1).public().to_string(),
            &by_other_key,
        )
        .await;
    assert_eq!(error, Err(Error::BadSignature));

    let challenge = world.market.key_challenge(&ada).await.unwrap();
    let for_other_account = sign_account_link(&key(1), "someone-else", &challenge.nonce);
    let error = world
        .market
        .link_key(
            &ada,
            &challenge.nonce,
            &key(1).public().to_string(),
            &for_other_account,
        )
        .await;
    assert_eq!(error, Err(Error::BadSignature));

    let challenge = world.market.key_challenge(&ada).await.unwrap();
    let error = world
        .market
        .link_key(&ada, &challenge.nonce, "ed25519:nope", "sig")
        .await;
    assert!(matches!(error, Err(Error::InvalidInput("key", _))));
    assert!(world.market.profile(&ada).await.unwrap().keys.is_empty());
}
