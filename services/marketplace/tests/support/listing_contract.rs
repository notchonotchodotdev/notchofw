//! The `ListingStore` contract (spec §3.2, Liskov): the in-memory fake and the Postgres store both
//! pass it.

use notcho_marketplace::listings::{
    AppBuild, Kind, Listing, ListingQuery, ListingStore, ListingVersion, State,
};
use notcho_marketplace::store::{Account, StoreError};

pub fn listing(id: &str, account: &str, kind: Kind, name: &str) -> Listing {
    Listing {
        id: id.to_owned(),
        account_id: account.to_owned(),
        kind,
        name: name.to_owned(),
        summary: "A summary".to_owned(),
        description: String::new(),
        categories: vec!["focus".to_owned()],
        homepage: None,
        source: None,
        support: None,
        icon: None,
        screenshots: vec![],
        created_at: 1,
        updated_at: 1,
    }
}

pub fn version(listing: &str, version: &str, state: State, at: i64) -> ListingVersion {
    ListingVersion {
        listing_id: listing.to_owned(),
        version: version.to_owned(),
        state,
        sha256: format!("sha256:{version}"),
        size: 10,
        blob: format!("quarantine/{version}"),
        developer: "ed25519:key".to_owned(),
        manifest: "{}".to_owned(),
        account_id: "l1".to_owned(),
        created_at: at,
    }
}

fn build(listing: &str, version: &str, os: &str) -> AppBuild {
    AppBuild {
        listing_id: listing.to_owned(),
        version: version.to_owned(),
        os: os.to_owned(),
        file: "Focus.dmg".to_owned(),
        state: State::Pending,
        sha256: "sha256:b".to_owned(),
        size: 20,
        blob: "quarantine/b".to_owned(),
        created_at: 3,
    }
}

fn query(kinds: &[Kind], category: Option<&str>, offset: i64, limit: i64) -> ListingQuery {
    ListingQuery {
        kinds: kinds.to_vec(),
        category: category.map(str::to_owned),
        offset,
        limit,
    }
}

fn ids(listings: &[Listing]) -> Vec<&str> {
    listings.iter().map(|l| l.id.as_str()).collect()
}

/// Runs every rule against a fresh `store`.
pub async fn contract(store: &dyn ListingStore) {
    for (id, domain, verified) in [
        ("l1", Some("example.com"), true),
        ("l2", Some("example.com"), false),
        // A domain is verified by one account at most (0003_hardening.sql).
        ("l3", Some("example.org"), true),
        ("l4", None, false),
    ] {
        let account = Account {
            id: id.to_owned(),
            domain: domain.map(str::to_owned),
            domain_verified: verified,
            created_at: 1,
            ..Account::default()
        };
        store.insert_account(&account).await.unwrap();
    }
    assert_eq!(
        store.verified_domain_owners("example.com").await.unwrap(),
        ["l1"]
    );
    assert_eq!(
        store.verified_domain_owners("example.org").await.unwrap(),
        ["l3"]
    );
    assert!(
        store
            .verified_domain_owners("other.com")
            .await
            .unwrap()
            .is_empty()
    );

    listings(store).await;
    versions(store).await;
    builds(store).await;
    search(store).await;
}

async fn listings(store: &dyn ListingStore) {
    let mut full = listing("com.example.focus", "l1", Kind::Both, "Focus");
    full.description = "Long\ntext".to_owned();
    full.categories = vec!["focus".to_owned(), "timers".to_owned()];
    full.homepage = Some("https://example.com".to_owned());
    full.source = Some("https://example.com/src".to_owned());
    full.support = Some("https://example.com/help".to_owned());
    full.icon = Some("https://example.com/icon.png".to_owned());
    full.screenshots = vec!["https://example.com/1.png".to_owned()];
    store.insert_listing(&full).await.unwrap();
    assert_eq!(
        store.listing("com.example.focus").await.unwrap(),
        Some(full.clone())
    );
    assert_eq!(store.listing("com.example.none").await.unwrap(), None);
    // An id is claimed once.
    assert_eq!(
        store
            .insert_listing(&listing("com.example.focus", "l2", Kind::App, "Other"))
            .await,
        Err(StoreError::Conflict)
    );

    let mut edited = full.clone();
    edited.kind = Kind::App;
    edited.name = "Focus 2".to_owned();
    edited.homepage = None;
    edited.screenshots = vec![];
    edited.updated_at = 9;
    store.update_listing(&edited).await.unwrap();
    assert_eq!(
        store.listing("com.example.focus").await.unwrap(),
        Some(edited)
    );
    // Restored for the searches below.
    store.update_listing(&full).await.unwrap();
}

async fn versions(store: &dyn ListingStore) {
    let id = "com.example.focus";
    assert!(store.versions(id).await.unwrap().is_empty());
    let later = version(id, "1.10.0", State::Pending, 5);
    let first = version(id, "1.2.0", State::Published, 2);
    let same_time = version(id, "1.9.0", State::Pending, 5);
    for v in [&later, &first, &same_time] {
        store.insert_version(v).await.unwrap();
    }
    assert_eq!(
        store
            .insert_version(&version(id, "1.2.0", State::Pending, 7))
            .await,
        Err(StoreError::Conflict)
    );
    assert_eq!(
        store.version(id, "1.2.0").await.unwrap(),
        Some(first.clone())
    );
    assert_eq!(store.version(id, "3.0.0").await.unwrap(), None);
    assert_eq!(
        store.version("com.example.none", "1.2.0").await.unwrap(),
        None
    );
    // Oldest first; the same time by version text.
    assert_eq!(
        store.versions(id).await.unwrap(),
        vec![first, later, same_time]
    );
}

async fn builds(store: &dyn ListingStore) {
    let id = "com.example.focus";
    assert!(store.builds(id).await.unwrap().is_empty());
    let mut published = build(id, "1.2.0", "windows");
    published.state = State::Published;
    for b in [
        &build(id, "1.9.0", "linux"),
        &published,
        &build(id, "1.2.0", "macos"),
    ] {
        store.insert_build(b).await.unwrap();
    }
    assert_eq!(
        store.insert_build(&build(id, "1.2.0", "macos")).await,
        Err(StoreError::Conflict)
    );
    let found = store.builds(id).await.unwrap();
    let keys: Vec<(&str, &str)> = found
        .iter()
        .map(|b| (b.version.as_str(), b.os.as_str()))
        .collect();
    assert_eq!(
        keys,
        [("1.2.0", "macos"), ("1.2.0", "windows"), ("1.9.0", "linux")]
    );
    assert_eq!(found[1], published);
    assert!(store.builds("com.example.none").await.unwrap().is_empty());
}

async fn search(store: &dyn ListingStore) {
    // com.example.focus (both, "Focus", focus and timers) has a published version.
    let mut alarm = listing("com.example.alarm", "l1", Kind::Plugin, "Alarm");
    alarm.categories = vec!["timers".to_owned()];
    let zen = listing("com.example.zen", "l1", Kind::App, "Zen");
    let draft = listing("com.example.draft", "l1", Kind::Plugin, "Draft");
    let twin = listing("com.example.aaa", "l1", Kind::Plugin, "Zen");
    for l in [&alarm, &zen, &draft, &twin] {
        store.insert_listing(l).await.unwrap();
    }
    for id in ["com.example.alarm", "com.example.zen", "com.example.aaa"] {
        store
            .insert_version(&version(id, "1.0.0", State::Published, 1))
            .await
            .unwrap();
    }
    // A listing with only a pending version isn't found.
    store
        .insert_version(&version("com.example.draft", "1.0.0", State::Pending, 1))
        .await
        .unwrap();

    let all = [Kind::Plugin, Kind::App, Kind::Both];
    let found = store.listings(&query(&all, None, 0, 10)).await.unwrap();
    // By name, then id.
    assert_eq!(
        ids(&found),
        [
            "com.example.alarm",
            "com.example.focus",
            "com.example.aaa",
            "com.example.zen"
        ]
    );
    assert_eq!(found[0], alarm);
    let plugins = store
        .listings(&query(&[Kind::Plugin], None, 0, 10))
        .await
        .unwrap();
    assert_eq!(ids(&plugins), ["com.example.alarm", "com.example.aaa"]);
    let timers = store
        .listings(&query(&all, Some("timers"), 0, 10))
        .await
        .unwrap();
    assert_eq!(ids(&timers), ["com.example.alarm", "com.example.focus"]);
    let page = store.listings(&query(&all, None, 1, 2)).await.unwrap();
    assert_eq!(ids(&page), ["com.example.focus", "com.example.aaa"]);
    let past = store.listings(&query(&all, None, 10, 2)).await.unwrap();
    assert!(past.is_empty());
}
