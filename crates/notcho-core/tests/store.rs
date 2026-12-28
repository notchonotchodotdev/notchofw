//! The in-app store's decisions (ADR 0032 §8): the catalog it trusts, its listings' store fields,
//! search and category filters, the button each listing gets, and what the hosts are shown.

use std::time::{Duration, SystemTime};

use notcho_core::catalog::{CatalogError, Listing, Unread, sign_catalog};
use notcho_core::feed::Release;
use notcho_core::l10n::Message;
use notcho_core::signature::{DeveloperKey, PublicKey, canonical};
use notcho_core::store::{
    MARKETPLACE_KEYS, Shelf, Store, StoreAction, StoreError, StoreListing, StoreState, StoreView,
    marketplaces,
};
use notcho_protocol::manifest::Version;
use serde_json::{Value, json};

const MARKET: &str = "notcho marketplace";
const EXPIRES: u64 = 2_000_000_000;
const HOST: &str = "1.0.0";

fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

fn key(n: u8) -> DeveloperKey {
    DeveloperKey::from_seed([n; 32])
}

fn markets() -> Vec<(String, PublicKey)> {
    vec![(MARKET.to_owned(), key(9).public())]
}

fn listing(id: &str, version: &str) -> Listing {
    Listing {
        id: id.to_owned(),
        developer: key(1).public().fingerprint(),
        release: Release {
            version: version.to_owned(),
            notcho: "^1.0.0".to_owned(),
            url: format!("https://market.example.com/p/{id}-{version}.notchoplugin"),
            sha256: format!("sha256:{}", "a".repeat(64)),
            size: 1000,
        },
    }
}

/// A catalog of `listings` (JSON objects), signed by key `n`.
fn catalog(listings: &Value, n: u8) -> Vec<u8> {
    let mut file = sign_catalog::<Listing>(&[], EXPIRES, &key(n));
    file.catalog["listings"] = listings.clone();
    let message = format!("notcho-catalog-v1\n{}", canonical(&file.catalog));
    file.signature = key(n).sign_raw(message.as_bytes());
    file.to_json().into_bytes()
}

/// `listing` as the catalog's JSON, with `extra` fields.
fn entry(id: &str, version: &str, extra: &Value) -> Value {
    let mut entry = serde_json::to_value(listing(id, version)).unwrap();
    entry
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    entry
}

fn shelf(listings: &Value) -> Shelf {
    Shelf::read(&catalog(listings, 9), &markets(), at(EXPIRES - 1)).unwrap()
}

fn three() -> Shelf {
    shelf(&json!([
        entry(
            "com.example.focus",
            "1.2.0",
            &json!({
                "name": "Focus", "summary": "A pomodoro timer", "category": "productivity",
                "domain": "example.com", "rating": 4.5, "permissions": ["notifications"]
            })
        ),
        entry(
            "com.example.weather",
            "2.0.0",
            &json!({
                "name": "Weather", "summary": "The FORECAST in the notch", "category": "widgets"
            })
        ),
        entry("com.example.bare", "0.1.0", &json!({})),
    ]))
}

fn ids(found: &[&StoreListing]) -> Vec<String> {
    found.iter().map(|l| l.listing.id.clone()).collect()
}

#[test]
fn a_verified_catalog_reads_with_its_store_fields() {
    let shelf = three();
    assert_eq!(shelf.marketplace, MARKET);
    assert_eq!(shelf.expires, EXPIRES);
    let focus = &shelf.listings[0];
    assert_eq!(focus.listing, listing("com.example.focus", "1.2.0"));
    assert_eq!(focus.name.as_deref(), Some("Focus"));
    assert_eq!(focus.summary.as_deref(), Some("A pomodoro timer"));
    assert_eq!(focus.category.as_deref(), Some("productivity"));
    assert_eq!(focus.domain.as_deref(), Some("example.com"));
    assert_eq!(focus.rating, Some(4.5));
    assert_eq!(focus.permissions, ["notifications"]);
    let bare = &shelf.listings[2];
    assert_eq!(
        (&bare.name, &bare.summary, &bare.category, &bare.domain),
        (&None, &None, &None, &None)
    );
    assert_eq!(bare.rating, None);
    assert!(bare.permissions.is_empty());
}

#[test]
fn a_catalog_no_shipped_key_signed_is_refused() {
    let bytes = catalog(&json!([entry("com.example.a", "1.0.0", &json!({}))]), 7);
    let refused = Shelf::read(&bytes, &markets(), at(0));
    assert!(matches!(refused, Err(CatalogError::UnknownKey(_))));
    // A host that ships no key trusts no catalog.
    let refused = Shelf::read(&bytes, &[], at(0));
    assert!(matches!(refused, Err(CatalogError::UnknownKey(_))));
}

#[test]
fn an_expired_or_unreadable_catalog_is_refused() {
    let bytes = catalog(&json!([]), 9);
    assert_eq!(
        Shelf::read(&bytes, &markets(), at(EXPIRES)),
        Err(CatalogError::Expired(EXPIRES))
    );
    assert!(matches!(
        Shelf::read(b"{", &markets(), at(0)),
        Err(CatalogError::Unread(Unread::Malformed(_)))
    ));
}

#[test]
fn a_store_field_of_the_wrong_type_refuses_the_catalog() {
    let bytes = catalog(
        &json!([entry(
            "com.example.a",
            "1.0.0",
            &json!({ "rating": "five" })
        )]),
        9,
    );
    let Err(CatalogError::Unread(Unread::Malformed(why))) = Shelf::read(&bytes, &markets(), at(0))
    else {
        panic!("a rating that isn't a number is refused");
    };
    assert!(why.starts_with("listings: "), "{why}");
}

#[test]
fn a_shelf_is_fresh_until_it_expires() {
    let shelf = three();
    assert!(shelf.fresh(at(EXPIRES - 1)));
    assert!(!shelf.fresh(at(EXPIRES)));
}

#[test]
fn an_empty_search_finds_every_listing_in_order() {
    let shelf = three();
    let all = [
        "com.example.focus",
        "com.example.weather",
        "com.example.bare",
    ];
    assert_eq!(ids(&shelf.search("", None, HOST)), all);
    assert_eq!(ids(&shelf.search("   ", None, HOST)), all);
}

#[test]
fn search_matches_the_id_name_or_summary_in_any_case() {
    let shelf = three();
    assert_eq!(
        ids(&shelf.search("FOCUS", None, HOST)),
        ["com.example.focus"]
    );
    assert_eq!(
        ids(&shelf.search("pomodoro", None, HOST)),
        ["com.example.focus"]
    );
    assert_eq!(
        ids(&shelf.search(" forecast ", None, HOST)),
        ["com.example.weather"]
    );
    assert_eq!(ids(&shelf.search("bare", None, HOST)), ["com.example.bare"]);
    assert!(shelf.search("nothing like it", None, HOST).is_empty());
}

#[test]
fn a_category_filter_keeps_only_its_listings() {
    let shelf = three();
    let found = shelf.search("", Some("widgets"), HOST);
    assert_eq!(ids(&found), ["com.example.weather"]);
    assert!(shelf.search("focus", Some("widgets"), HOST).is_empty());
    assert!(shelf.search("", Some("games"), HOST).is_empty());
}

#[test]
fn listings_this_notcho_can_t_run_are_left_out() {
    let mut later = entry("com.example.later", "1.0.0", &json!({}));
    later["notcho"] = json!("^2.0.0");
    let shelf = shelf(&json!([
        later,
        entry("com.example.now", "1.0.0", &json!({}))
    ]));
    assert_eq!(ids(&shelf.search("", None, HOST)), ["com.example.now"]);
    assert_eq!(ids(&shelf.search("", None, "2.1.0")), ["com.example.later"]);
}

#[test]
fn categories_are_sorted_and_named_once() {
    let shelf = shelf(&json!([
        entry("com.example.a", "1.0.0", &json!({ "category": "widgets" })),
        entry("com.example.b", "1.0.0", &json!({ "category": "games" })),
        entry("com.example.c", "1.0.0", &json!({ "category": "widgets" })),
        entry("com.example.d", "1.0.0", &json!({})),
    ]));
    assert_eq!(shelf.categories(), ["games", "widgets"]);
}

#[test]
fn a_listing_is_found_by_its_id() {
    let shelf = three();
    let found = shelf.find("com.example.weather").unwrap();
    assert_eq!(found.listing.id, "com.example.weather");
    assert!(shelf.find("com.example.missing").is_none());
}

#[test]
fn the_button_is_install_update_or_none() {
    let v = |text: &str| Version::parse(text).unwrap();
    assert_eq!(StoreAction::of("1.2.0", None), StoreAction::Install);
    assert_eq!(
        StoreAction::of("1.2.0", Some(&v("1.1.9"))),
        StoreAction::Update
    );
    assert_eq!(
        StoreAction::of("1.2.0", Some(&v("1.2.0"))),
        StoreAction::Installed
    );
    assert_eq!(
        StoreAction::of("1.2.0", Some(&v("1.3.0"))),
        StoreAction::Installed
    );
}

#[test]
fn the_shipped_marketplace_keys_read() {
    let keys = marketplaces(MARKETPLACE_KEYS);
    assert_eq!(keys.len(), MARKETPLACE_KEYS.len());
    let text = key(9).public().to_string();
    assert_eq!(
        marketplaces(&[(MARKET, text.as_str())]),
        [(MARKET.to_owned(), key(9).public())]
    );
}

#[test]
#[should_panic(expected = "a marketplace key")]
fn a_shipped_key_that_doesn_t_read_is_a_mistake() {
    let _ = marketplaces(&[(MARKET, "ed25519:nope")]);
}

fn none(_: &str) -> Option<Version> {
    None
}

fn view(store: &Store) -> StoreView {
    store.view(HOST, &none)
}

#[test]
fn a_new_store_is_closed_and_wants_the_catalog() {
    let store = Store::default();
    assert!(store.wants_catalog(at(0)));
    assert_eq!(
        view(&store),
        StoreView {
            state: StoreState::Closed,
            error: None,
            marketplace: None,
            query: String::new(),
            category: None,
            categories: Vec::new(),
            listings: Vec::new(),
        }
    );
}

#[test]
fn a_loading_store_doesn_t_fetch_again() {
    let mut store = Store::default();
    store.loading();
    assert!(!store.wants_catalog(at(0)));
    assert_eq!(view(&store).state, StoreState::Loading);
}

#[test]
fn an_unavailable_or_failed_store_fetches_again_when_opened() {
    let mut store = Store::default();
    store.unavailable();
    assert!(store.wants_catalog(at(0)));
    assert_eq!(view(&store).state, StoreState::Unavailable);
    store.failed(Message::new("catalog-bad-signature"));
    assert!(store.wants_catalog(at(0)));
    let failed = view(&store);
    assert_eq!(failed.state, StoreState::Failed);
    assert_eq!(
        failed.error.as_deref(),
        Some("the marketplace's signature doesn't match the catalog")
    );
    store.arrived(Err(Message::new("catalog-bad-signature")));
    assert_eq!(view(&store).state, StoreState::Failed);
}

#[test]
fn a_catalog_is_kept_until_it_expires() {
    let mut store = Store::default();
    store.arrived(Ok(three()));
    assert!(!store.wants_catalog(at(EXPIRES - 1)));
    assert!(store.wants_catalog(at(EXPIRES)));
}

#[test]
fn a_ready_store_shows_its_listings_with_their_buttons() {
    let mut store = Store::default();
    store.arrived(Ok(three()));
    let installed = |id: &str| match id {
        "com.example.focus" => Version::parse("1.0.0").ok(),
        "com.example.weather" => Version::parse("2.0.0").ok(),
        _ => None,
    };
    let shown = store.view(HOST, &installed);
    assert_eq!(shown.state, StoreState::Ready);
    assert_eq!(shown.marketplace.as_deref(), Some(MARKET));
    assert_eq!(shown.categories, ["productivity", "widgets"]);
    let json = serde_json::to_value(&shown).unwrap();
    assert_eq!(
        json["listings"][0],
        json!({
            "id": "com.example.focus", "name": "Focus", "summary": "A pomodoro timer",
            "category": "productivity", "domain": "example.com", "rating": 4.5,
            "version": "1.2.0", "permissions": ["notifications"], "installed": "1.0.0",
            "action": "update"
        })
    );
    assert_eq!(json["listings"][1]["action"], "installed");
    assert_eq!(json["listings"][2]["name"], "com.example.bare");
    assert_eq!(json["listings"][2]["action"], "install");
    assert_eq!(json["listings"][2]["installed"], Value::Null);
    assert_eq!(json["state"], "ready");
}

#[test]
fn a_search_narrows_what_the_store_shows() {
    let mut store = Store::default();
    store.arrived(Ok(three()));
    let before = store.revision();
    store.search("weather".to_owned(), Some("widgets".to_owned()));
    assert!(store.revision() > before);
    let shown = view(&store);
    assert_eq!(shown.query, "weather");
    assert_eq!(shown.category.as_deref(), Some("widgets"));
    assert_eq!(shown.listings.len(), 1);
    assert_eq!(shown.listings[0].id, "com.example.weather");
}

#[test]
fn a_listing_is_found_only_while_a_catalog_is_shown() {
    let mut store = Store::default();
    assert!(store.listing("com.example.focus").is_none());
    store.arrived(Ok(three()));
    assert!(store.listing("com.example.focus").is_some());
    assert!(store.listing("com.example.missing").is_none());
}

#[test]
fn downloads_are_kept_until_their_answer_or_forgotten() {
    let mut store = Store::default();
    let release = listing("com.example.a", "1.0.0").release;
    store.downloading("com.example.a", release.clone());
    assert_eq!(store.downloaded("com.example.a"), Some(release.clone()));
    assert_eq!(store.downloaded("com.example.a"), None);
    store.downloading("com.example.a", release);
    store.forget();
    assert_eq!(store.downloaded("com.example.a"), None);
}

#[test]
fn forgetting_a_catalog_in_flight_closes_the_store() {
    let mut store = Store::default();
    store.loading();
    let before = store.revision();
    store.forget();
    assert_eq!(view(&store).state, StoreState::Closed);
    assert!(store.revision() > before);
    store.arrived(Ok(three()));
    let before = store.revision();
    store.forget();
    assert_eq!(view(&store).state, StoreState::Ready);
    assert_eq!(store.revision(), before);
}

#[test]
fn every_change_moves_the_revision() {
    let mut store = Store::default();
    let mut last = store.revision();
    let mut moved = |store: &Store| {
        assert!(store.revision() > last);
        last = store.revision();
    };
    store.loading();
    moved(&store);
    store.unavailable();
    moved(&store);
    store.failed(Message::new("catalog-bad-signature"));
    moved(&store);
    store.arrived(Ok(three()));
    moved(&store);
}

#[test]
fn not_listed_says_which_plugin() {
    let error = StoreError::NotListed("com.example.a".to_owned());
    assert_eq!(
        error.message(),
        Message::new("store-not-listed").arg("plugin", "com.example.a")
    );
}
