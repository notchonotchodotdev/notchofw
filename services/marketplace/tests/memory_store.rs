//! The in-memory store fake passes the `Store` contract.
#![cfg(not(loom))]

mod support;

#[tokio::test]
async fn the_memory_store_passes_the_contract() {
    support::contract::contract(&support::MemoryStore::default()).await;
}
