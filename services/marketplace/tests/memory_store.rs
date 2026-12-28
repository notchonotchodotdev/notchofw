//! The in-memory store fake passes the `Store` contract.
#![cfg(not(loom))]

mod support;

#[tokio::test]
async fn the_memory_store_passes_the_contract() {
    support::contract::contract(&support::MemoryStore::default()).await;
}

#[test]
fn each_secret_kind_is_stored_under_its_own_name() {
    use notcho_marketplace::store::SecretKind;
    assert_eq!(SecretKind::SignInLink.as_str(), "sign-in-link");
    assert_eq!(SecretKind::OAuthState.as_str(), "oauth-state");
    assert_eq!(SecretKind::KeyChallenge.as_str(), "key-challenge");
}

#[tokio::test]
async fn the_memory_store_passes_the_listing_contract() {
    support::listing_contract::contract(&support::MemoryStore::default()).await;
}

#[tokio::test]
async fn the_memory_store_passes_the_community_contract() {
    support::community_contract::contract(&support::MemoryStore::default()).await;
}

#[tokio::test]
async fn the_memory_store_passes_the_payment_contract() {
    support::payment_contract::contract(&support::MemoryStore::default()).await;
}
