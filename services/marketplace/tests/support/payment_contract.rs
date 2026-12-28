//! The `PaymentStore` contract (spec §3.2, Liskov): the in-memory fake and the Postgres store
//! both pass it.

use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::task::Poll;

use notcho_core::license::{Kind, LicenseRevocation};
use notcho_marketplace::listings::Kind as ListingKind;
use notcho_marketplace::payments::{
    Cutover, Device, Entitlement, Entry, LedgerEntry, Model, Order, PaymentStore, Period, Price,
    Pricing, kind_str, parse_kind,
};
use notcho_marketplace::store::Account;

use super::listing_contract::listing;

pub fn license(id: &str, account: &str, order: Option<&str>, kind: Kind) -> Entitlement {
    Entitlement {
        id: id.to_owned(),
        account_id: account.to_owned(),
        listing_id: "x.one".to_owned(),
        order_id: order.map(str::to_owned),
        kind,
        versions: None,
        period_end: None,
        revoked_at: None,
        revoke_reason: None,
        revoke_signature: None,
        created_at: 10,
    }
}

fn order(id: &str, price: Price) -> Order {
    Order {
        id: id.to_owned(),
        account_id: "p2".to_owned(),
        listing_id: "x.one".to_owned(),
        price,
        // The device notcho's Buy… opened the page with (NOT-540), on one order of two.
        device: (id == "o2").then(|| "ed25519:device".to_owned()),
        created_at: 5,
    }
}

/// Runs every rule against a fresh `store`.
pub async fn contract(store: &dyn PaymentStore) {
    for id in ["p1", "p2", "p3"] {
        let account = Account {
            id: id.to_owned(),
            created_at: 1,
            ..Account::default()
        };
        store.insert_account(&account).await.unwrap();
    }
    for id in ["x.one", "x.two"] {
        store
            .insert_listing(&listing(id, "p1", ListingKind::Plugin, id))
            .await
            .unwrap();
    }
    prices(store).await;
    orders_and_licenses(store).await;
    activations(store).await;
    racing_activations(store).await;
    events_and_nonces(store).await;
    ledger(store).await;
}

async fn prices(store: &dyn PaymentStore) {
    assert_eq!(store.price("x.one").await.unwrap(), None);
    let mut pricing = Pricing {
        listing_id: "x.one".to_owned(),
        price: Price {
            model: Model::OneTime,
            cents: 499,
            versions: Some("1.x".to_owned()),
            period: None,
            trial_days: Some(7),
        },
        cutover: Some(Cutover {
            at: 3,
            version: Some("1.2.0".to_owned()),
        }),
        updated_at: 3,
    };
    // Only when the model is still the one read: none kept yet, then one-time.
    assert!(store.set_price(&pricing, None).await.unwrap());
    let stored = store.price("x.one").await.unwrap();
    assert_eq!(stored, Some(pricing.clone()));
    assert!(!store.set_price(&pricing, None).await.unwrap());
    pricing.price = Price {
        model: Model::Subscription,
        cents: 999,
        versions: None,
        period: Some(Period::Yearly),
        trial_days: None,
    };
    pricing.updated_at = 4;
    assert!(
        !store
            .set_price(&pricing, Some(Model::Subscription))
            .await
            .unwrap()
    );
    assert!(
        store
            .set_price(&pricing, Some(Model::OneTime))
            .await
            .unwrap()
    );
    assert_eq!(store.price("x.one").await.unwrap(), Some(pricing));
    // A price set from free, without a cutover.
    let free = Pricing {
        listing_id: "x.two".to_owned(),
        price: Price::FREE,
        cutover: None,
        updated_at: 5,
    };
    assert!(store.set_price(&free, None).await.unwrap());
    assert_eq!(store.price("x.two").await.unwrap(), Some(free));
}

async fn orders_and_licenses(store: &dyn PaymentStore) {
    let monthly = Price {
        model: Model::Subscription,
        cents: 299,
        versions: None,
        period: Some(Period::Monthly),
        trial_days: None,
    };
    let once = Price {
        model: Model::OneTime,
        cents: 199,
        versions: Some("2.x".to_owned()),
        period: None,
        trial_days: None,
    };
    store
        .insert_order(&order("o1", monthly.clone()))
        .await
        .unwrap();
    store
        .insert_order(&order("o2", once.clone()))
        .await
        .unwrap();
    assert_eq!(store.order("o1").await.unwrap(), Some(order("o1", monthly)));
    assert_eq!(
        store.order("o2").await.unwrap(),
        Some(order("o2", once.clone()))
    );
    assert_eq!(store.order("o9").await.unwrap(), None);
    // An account's unpaid orders of a listing made since a time, newest first, then by id.
    let ids = |orders: Vec<Order>| orders.into_iter().map(|o| o.id).collect::<Vec<_>>();
    assert_eq!(
        ids(store.unpaid_orders("p2", "x.one", 5).await.unwrap()),
        ["o2", "o1"]
    );
    let mut newer = order("o3", once);
    newer.created_at = 6;
    store.insert_order(&newer).await.unwrap();
    assert_eq!(
        ids(store.unpaid_orders("p2", "x.one", 5).await.unwrap()),
        ["o3", "o2", "o1"]
    );
    assert_eq!(
        ids(store.unpaid_orders("p2", "x.one", 6).await.unwrap()),
        ["o3"]
    );
    assert!(
        store
            .unpaid_orders("p2", "x.one", 7)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .unpaid_orders("p3", "x.one", 0)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .unpaid_orders("p2", "x.two", 0)
            .await
            .unwrap()
            .is_empty()
    );

    // One license per order, and one trial per account and listing.
    let mut paid = license("l1", "p2", Some("o1"), Kind::Subscription);
    paid.period_end = Some(100);
    assert!(store.insert_license(&paid).await.unwrap());
    let again = license("l2", "p2", Some("o1"), Kind::Subscription);
    assert!(!store.insert_license(&again).await.unwrap());
    let mut bought = license("l3", "p2", Some("o2"), Kind::Purchase);
    bought.versions = Some("2.x".to_owned());
    bought.created_at = 10;
    assert!(store.insert_license(&bought).await.unwrap());
    let mut trial = license("l0", "p2", None, Kind::Trial);
    trial.period_end = Some(50);
    trial.created_at = 20;
    assert!(store.insert_license(&trial).await.unwrap());
    assert!(
        !store
            .insert_license(&license("l4", "p2", None, Kind::Trial))
            .await
            .unwrap()
    );
    // Another account's trial of the same listing.
    assert!(
        store
            .insert_license(&license("l5", "p3", None, Kind::Trial))
            .await
            .unwrap()
    );
    assert_eq!(store.license("l1").await.unwrap(), Some(paid.clone()));
    assert_eq!(store.license("l9").await.unwrap(), None);
    // Oldest first, then by id.
    let held = store.licenses_of("p2").await.unwrap();
    let ids: Vec<&str> = held.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids, ["l1", "l3", "l0"]);
    assert_eq!(held[2], trial);
    // A paid order is unpaid no more.
    let orders = store.unpaid_orders("p2", "x.one", 0).await.unwrap();
    assert_eq!(orders.into_iter().map(|o| o.id).collect::<Vec<_>>(), ["o3"]);

    // Renewing moves the period end, never back.
    assert!(store.renew("o1", 200).await.unwrap());
    assert!(store.renew("o1", 150).await.unwrap());
    let renewed = store.license("l1").await.unwrap().unwrap();
    assert_eq!(renewed.period_end, Some(200));
    assert!(!store.renew("o9", 300).await.unwrap());
    // Only a subscription renews: a purchase keeps no period end.
    assert!(!store.renew("o2", 300).await.unwrap());
    assert_eq!(store.license("l3").await.unwrap().unwrap().period_end, None);

    // Revoking once keeps the first reason, signature and time.
    assert!(store.revoked().await.unwrap().is_empty());
    let revocation = |id: &str, reason: &str| LicenseRevocation {
        license: id.to_owned(),
        reason: reason.to_owned(),
        signature: format!("sig-{reason}"),
    };
    // Revoking moves the generation (the revocation list carries it).
    let before = store.generation().await.unwrap();
    assert!(store.revoke(&revocation("l3", "refund"), 30).await.unwrap());
    assert_ne!(store.generation().await.unwrap(), before);
    assert!(
        !store
            .revoke(&revocation("l3", "chargeback"), 40)
            .await
            .unwrap()
    );
    assert!(!store.revoke(&revocation("l9", "refund"), 40).await.unwrap());
    let revoked = store.license("l3").await.unwrap().unwrap();
    assert_eq!(
        (
            revoked.revoked_at,
            revoked.revoke_reason.as_deref(),
            revoked.revoke_signature.as_deref()
        ),
        (Some(30), Some("refund"), Some("sig-refund"))
    );
    // The revoked licenses, by when they were revoked, then by id.
    assert!(
        store
            .revoke(&revocation("l1", "chargeback"), 20)
            .await
            .unwrap()
    );
    assert!(store.revoke(&revocation("l0", "refund"), 30).await.unwrap());
    let ids: Vec<String> = store
        .revoked()
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.id)
        .collect();
    assert_eq!(ids, ["l1", "l0", "l3"]);

    // A chargeback's dispute holds the order's account until it closes.
    assert!(!store.disputed("p2").await.unwrap());
    assert!(store.dispute("o1", true).await.unwrap());
    assert!(store.dispute("o1", true).await.unwrap());
    assert!(!store.dispute("o9", true).await.unwrap());
    assert!(store.disputed("p2").await.unwrap());
    assert!(!store.disputed("p3").await.unwrap());
    assert!(store.dispute("o2", true).await.unwrap());
    assert!(store.dispute("o1", false).await.unwrap());
    assert!(store.disputed("p2").await.unwrap());
    assert!(store.dispute("o2", false).await.unwrap());
    assert!(!store.disputed("p2").await.unwrap());
    // A closed dispute stays closed.
    assert!(store.dispute("o1", true).await.unwrap());
    assert!(!store.disputed("p2").await.unwrap());

    // An order has one live license: a revoked one makes room for another (a won dispute's).
    assert!(
        store
            .insert_license(&license("l6", "p2", Some("o1"), Kind::Subscription))
            .await
            .unwrap()
    );
    assert!(
        !store
            .insert_license(&license("l7", "p2", Some("o1"), Kind::Subscription))
            .await
            .unwrap()
    );

    for kind in [Kind::Purchase, Kind::Subscription, Kind::Trial] {
        assert_eq!(parse_kind(kind_str(kind)), Some(kind));
    }
    assert_eq!(parse_kind("gift"), None);
    for model in [Model::Free, Model::OneTime, Model::Subscription] {
        assert_eq!(Model::parse(model.as_str()), Some(model));
    }
    assert_eq!(Model::parse("pwyw"), None);
    for period in [Period::Monthly, Period::Yearly] {
        assert_eq!(Period::parse(period.as_str()), Some(period));
    }
    assert_eq!(Period::parse("weekly"), None);
}

async fn activations(store: &dyn PaymentStore) {
    assert!(store.devices("l1").await.unwrap().is_empty());
    assert!(store.activate("l1", "d2", 1, 2).await.unwrap());
    assert!(store.activate("l1", "d1", 1, 2).await.unwrap());
    // At the limit: a new device is refused, one activated again isn't.
    assert!(!store.activate("l1", "d3", 1, 2).await.unwrap());
    assert!(store.activate("l1", "d2", 2, 2).await.unwrap());
    let keys = |devices: Vec<Device>| devices.into_iter().map(|d| d.key).collect::<Vec<_>>();
    assert_eq!(keys(store.devices("l1").await.unwrap()), ["d1", "d2"]);
    // Per license.
    assert!(store.activate("l0", "d3", 1, 2).await.unwrap());
    assert_eq!(keys(store.devices("l0").await.unwrap()), ["d3"]);

    // A refresh is recorded per license and device; activating again keeps the first time.
    store.refreshed("l1", "d2", 7).await.unwrap();
    store.refreshed("l1", "d9", 7).await.unwrap();
    let device = |key: &str, refreshed_at| Device {
        key: key.to_owned(),
        activated_at: 1,
        refreshed_at,
    };
    assert_eq!(
        store.devices("l1").await.unwrap(),
        [device("d1", None), device("d2", Some(7))]
    );
    assert_eq!(store.devices("l0").await.unwrap(), [device("d3", None)]);

    // Deactivating frees the slot, once.
    assert!(store.deactivate("l1", "d2").await.unwrap());
    assert!(!store.deactivate("l1", "d2").await.unwrap());
    assert!(!store.deactivate("l0", "d1").await.unwrap());
    assert_eq!(keys(store.devices("l1").await.unwrap()), ["d1"]);
    assert!(store.activate("l1", "d3", 8, 2).await.unwrap());
    assert_eq!(keys(store.devices("l0").await.unwrap()), ["d3"]);

    // A device's licenses, oldest first, revoked ones too (NOT-537).
    let ids = |held: Vec<Entitlement>| held.into_iter().map(|l| l.id).collect::<Vec<_>>();
    assert_eq!(ids(store.activated("d3").await.unwrap()), ["l1", "l0"]);
    assert_eq!(ids(store.activated("d1").await.unwrap()), ["l1"]);
    assert!(
        store.activated("d2").await.unwrap().is_empty(),
        "deactivated"
    );
    let held = store.activated("d1").await.unwrap();
    assert_eq!(held[0], store.license("l1").await.unwrap().unwrap());
}

/// Polls every future together on this task, so their store calls overlap; their outputs in order.
async fn all<T>(mut futures: Vec<Pin<Box<dyn Future<Output = T> + Send + '_>>>) -> Vec<T> {
    let mut done: Vec<Option<T>> = futures.iter().map(|_| None).collect();
    poll_fn(|cx| {
        for (future, slot) in futures.iter_mut().zip(&mut done) {
            if slot.is_none()
                && let Poll::Ready(value) = future.as_mut().poll(cx)
            {
                *slot = Some(value);
            }
        }
        if done.iter().all(Option::is_some) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    done.into_iter().map(Option::unwrap).collect()
}

/// Activations sent at the same time never pass the limit together; several rounds, so the
/// Postgres pool has its connections open and the statements overlap.
async fn racing_activations(store: &dyn PaymentStore) {
    for round in 0..5 {
        let id = format!("race{round}");
        store
            .insert_license(&license(&id, "p3", None, Kind::Purchase))
            .await
            .unwrap();
        let devices: Vec<String> = (0..20).map(|n| format!("d{n}")).collect();
        let racing = devices
            .iter()
            .map(|d| store.activate(&id, d, 1, 5))
            .collect();
        let won = all(racing).await;
        assert_eq!(won.iter().filter(|w| *w.as_ref().unwrap()).count(), 5);
        assert_eq!(store.devices(&id).await.unwrap().len(), 5);
    }
}

async fn events_and_nonces(store: &dyn PaymentStore) {
    assert!(!store.seen_event("e1").await.unwrap());
    store.record_event("e1", "paid", 1).await.unwrap();
    store.record_event("e1", "paid", 2).await.unwrap();
    assert!(store.seen_event("e1").await.unwrap());
    assert!(!store.seen_event("e2").await.unwrap());

    assert!(store.use_nonce("d1", "n1", 10).await.unwrap());
    assert!(!store.use_nonce("d1", "n1", 11).await.unwrap());
    // A nonce is per device.
    assert!(store.use_nonce("d2", "n1", 20).await.unwrap());
    assert_eq!(store.delete_nonces(10).await.unwrap(), 1);
    assert_eq!(store.delete_nonces(10).await.unwrap(), 0);
    assert!(store.use_nonce("d1", "n1", 30).await.unwrap());
    assert!(!store.use_nonce("d2", "n1", 30).await.unwrap());
}

async fn ledger(store: &dyn PaymentStore) {
    let entry = |id: &str, listing: &str, kind: Entry, net: i64, at: i64| LedgerEntry {
        id: id.to_owned(),
        listing_id: listing.to_owned(),
        order_id: "o1".to_owned(),
        kind,
        net,
        fee: net * 15 / 100,
        at,
    };
    assert!(store.ledger("x.one").await.unwrap().is_empty());
    let sale = entry("paid:o1", "x.one", Entry::Sale, 1000, 50);
    assert!(store.record(&sale).await.unwrap());
    // Once per id.
    let again = entry("paid:o1", "x.one", Entry::Sale, 9999, 60);
    assert!(!store.record(&again).await.unwrap());
    let refund = entry("refunded:e2", "x.one", Entry::Refund, -400, 40);
    assert!(store.record(&refund).await.unwrap());
    let back = entry("chargeback:e3", "x.one", Entry::Chargeback, -600, 50);
    assert!(store.record(&back).await.unwrap());
    let other = entry("renewed:e4", "x.two", Entry::Sale, 700, 10);
    assert!(store.record(&other).await.unwrap());
    // A listing's, by time, then by id.
    assert_eq!(store.ledger("x.one").await.unwrap(), [refund, back, sale]);
    assert_eq!(store.ledger("x.two").await.unwrap(), [other]);
    for kind in [
        Entry::Sale,
        Entry::Refund,
        Entry::Chargeback,
        Entry::Adjustment,
    ] {
        assert_eq!(Entry::parse(kind.as_str()), Some(kind));
    }
    assert_eq!(Entry::parse("gift"), None);

    // A listing's licenses, oldest first, then by id.
    let ids = |held: Vec<Entitlement>| held.into_iter().map(|l| l.id).collect::<Vec<_>>();
    let mut later = license("l8", "p3", None, Kind::Purchase);
    later.listing_id = "x.two".to_owned();
    later.created_at = 1;
    assert!(store.insert_license(&later).await.unwrap());
    assert_eq!(ids(store.licenses_for("x.two").await.unwrap()), ["l8"]);
    assert_eq!(
        ids(store.licenses_for("x.one").await.unwrap()),
        [
            "l1", "l3", "l5", "l6", "race0", "race1", "race2", "race3", "race4", "l0"
        ]
    );
    assert!(store.licenses_for("x.none").await.unwrap().is_empty());
}
