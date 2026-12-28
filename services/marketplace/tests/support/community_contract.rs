//! The `CommunityStore` contract (spec §3.2, Liskov): the in-memory fake and the Postgres store
//! both pass it.

use notcho_marketplace::community::{
    Action, Category, CommunityStore, Moderation, Rating, Report, ReportState,
};
use notcho_marketplace::listings::{Kind, ListingQuery, State};
use notcho_marketplace::store::Account;

use super::listing_contract::{listing, version};

pub fn rating(id: &str, listing: &str, account: &str, stars: i32, at: i64) -> Rating {
    Rating {
        id: id.to_owned(),
        listing_id: listing.to_owned(),
        account_id: account.to_owned(),
        stars,
        text: format!("review {id}"),
        reply: None,
        replied_at: None,
        hidden_at: None,
        created_at: at,
        updated_at: at,
    }
}

pub fn report(id: &str, listing: &str, at: i64) -> Report {
    Report {
        id: id.to_owned(),
        account_id: "c2".to_owned(),
        listing_id: listing.to_owned(),
        version: None,
        review_id: None,
        category: Category::Spam,
        text: "spam".to_owned(),
        state: ReportState::Open,
        created_at: at,
        decided_at: None,
    }
}

pub fn action(action: Action, listing: &str, at: i64) -> Moderation {
    Moderation {
        action,
        listing_id: listing.to_owned(),
        version: None,
        review_id: None,
        report_id: None,
        actor: "mod".to_owned(),
        reason: format!("{} it", action.as_str()),
        at,
    }
}

fn ids(ratings: &[Rating]) -> Vec<&str> {
    ratings.iter().map(|r| r.id.as_str()).collect()
}

/// Runs every rule against a fresh `store`.
pub async fn contract(store: &dyn CommunityStore) {
    for id in ["c1", "c2", "c3", "c4"] {
        let account = Account {
            id: id.to_owned(),
            created_at: 1,
            ..Account::default()
        };
        store.insert_account(&account).await.unwrap();
    }
    for id in ["x.one", "x.two"] {
        store
            .insert_listing(&listing(id, "c1", Kind::Plugin, id))
            .await
            .unwrap();
        let mut published = version(id, "1.0.0", State::Published, 1);
        published.account_id = "c1".to_owned();
        store.insert_version(&published).await.unwrap();
    }
    ratings(store).await;
    reports(store).await;
    moderation(store).await;
    retention(store).await;
}

async fn ratings(store: &dyn CommunityStore) {
    assert_eq!(store.rating_totals("x.one").await.unwrap(), (0, 0));
    let first = rating("r1", "x.one", "c2", 4, 10);
    assert_eq!(store.put_rating(&first).await.unwrap(), first);
    // Rating again replaces the stars, the text and the time edited, and keeps the rest.
    let mut again = rating("r9", "x.one", "c2", 2, 20);
    again.text = "changed".to_owned();
    let stored = store.put_rating(&again).await.unwrap();
    assert_eq!(
        (stored.id.as_str(), stored.stars, stored.text.as_str()),
        ("r1", 2, "changed")
    );
    assert_eq!((stored.created_at, stored.updated_at), (10, 20));
    assert_eq!(store.rating("r1").await.unwrap(), Some(stored));
    assert_eq!(store.rating("r9").await.unwrap(), None);
    store
        .put_rating(&rating("r2", "x.one", "c3", 5, 30))
        .await
        .unwrap();
    store
        .put_rating(&rating("r3", "x.one", "c4", 3, 30))
        .await
        .unwrap();
    store
        .put_rating(&rating("r4", "x.two", "c2", 1, 40))
        .await
        .unwrap();
    // Newest first, then by id.
    let page = store.ratings("x.one", 0, 10).await.unwrap();
    assert_eq!(ids(&page), ["r2", "r3", "r1"]);
    assert_eq!(ids(&store.ratings("x.one", 1, 1).await.unwrap()), ["r3"]);
    assert!(store.ratings("x.one", 3, 10).await.unwrap().is_empty());
    assert_eq!(store.rating_totals("x.one").await.unwrap(), (3, 10));
    assert_eq!(store.rating_totals("x.two").await.unwrap(), (1, 1));

    // Only its author deletes a rating.
    store.delete_rating("r4", "c3").await.unwrap();
    assert!(store.rating("r4").await.unwrap().is_some());
    store.delete_rating("r4", "c2").await.unwrap();
    assert_eq!(store.rating("r4").await.unwrap(), None);

    // One reply per rating.
    assert!(store.reply("r2", "Thanks", 50).await.unwrap());
    assert!(!store.reply("r2", "Again", 60).await.unwrap());
    assert!(!store.reply("nope", "Hi", 60).await.unwrap());
    let replied = store.rating("r2").await.unwrap().unwrap();
    assert_eq!(
        (replied.reply.as_deref(), replied.replied_at),
        (Some("Thanks"), Some(50))
    );
    // Rating again keeps the reply.
    let kept = store
        .put_rating(&rating("r8", "x.one", "c3", 4, 70))
        .await
        .unwrap();
    assert_eq!(
        (kept.id.as_str(), kept.reply.as_deref()),
        ("r2", Some("Thanks"))
    );
}

async fn reports(store: &dyn CommunityStore) {
    let mut full = report("p2", "x.one", 5);
    full.version = Some("1.0.0".to_owned());
    full.review_id = Some("r1".to_owned());
    full.category = Category::Copyright;
    store.insert_report(&full).await.unwrap();
    store
        .insert_report(&report("p3", "x.one", 5))
        .await
        .unwrap();
    store
        .insert_report(&report("p1", "x.two", 9))
        .await
        .unwrap();
    assert_eq!(store.report("p2").await.unwrap(), Some(full));
    assert_eq!(store.report("nope").await.unwrap(), None);
    // Oldest first, then by id.
    let open: Vec<String> = store
        .open_reports()
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(open, ["p2", "p3", "p1"]);
}

async fn moderation(store: &dyn CommunityStore) {
    // A listing is delisted once.
    assert!(
        store
            .moderate(&action(Action::Delist, "x.two", 100))
            .await
            .unwrap()
    );
    assert!(
        !store
            .moderate(&action(Action::Delist, "x.two", 101))
            .await
            .unwrap()
    );
    // A delisted listing leaves search.
    let query = ListingQuery {
        kinds: vec![Kind::Plugin],
        category: None,
        offset: 0,
        limit: 10,
    };
    let found: Vec<String> = store
        .listings(&query)
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.id)
        .collect();
    assert_eq!(found, ["x.one"]);

    // A version is blocked once; another version on its own.
    let mut block = action(Action::Block, "x.one", 102);
    block.version = Some("1.0.0".to_owned());
    assert!(store.moderate(&block).await.unwrap());
    assert!(!store.moderate(&block).await.unwrap());
    block.version = Some("2.0.0".to_owned());
    assert!(store.moderate(&block).await.unwrap());

    // A review is hidden once, and only by its own listing; it leaves the page and the rating.
    let mut hide = action(Action::Hide, "x.two", 103);
    hide.review_id = Some("r3".to_owned());
    assert!(!store.moderate(&hide).await.unwrap());
    hide.listing_id = "x.one".to_owned();
    assert!(store.moderate(&hide).await.unwrap());
    assert!(!store.moderate(&hide).await.unwrap());
    assert_eq!(
        store.rating("r3").await.unwrap().unwrap().hidden_at,
        Some(103)
    );
    assert_eq!(
        ids(&store.ratings("x.one", 0, 10).await.unwrap()),
        ["r2", "r1"]
    );
    assert_eq!(store.rating_totals("x.one").await.unwrap(), (2, 6));

    // A report is decided once.
    let mut resolve = action(Action::Resolve, "x.one", 104);
    resolve.report_id = Some("p2".to_owned());
    assert!(store.moderate(&resolve).await.unwrap());
    assert!(!store.moderate(&resolve).await.unwrap());
    let decided = store.report("p2").await.unwrap().unwrap();
    assert_eq!(
        (decided.state, decided.decided_at),
        (ReportState::Resolved, Some(104))
    );
    let mut dismiss = action(Action::Dismiss, "x.one", 105);
    dismiss.report_id = Some("p3".to_owned());
    assert!(store.moderate(&dismiss).await.unwrap());
    assert_eq!(
        store.report("p3").await.unwrap().unwrap().state,
        ReportState::Dismissed
    );
    dismiss.report_id = Some("nope".to_owned());
    assert!(!store.moderate(&dismiss).await.unwrap());
    let open: Vec<String> = store
        .open_reports()
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(open, ["p1"]);

    // The takedowns, oldest first, without the report decisions.
    let all = store.takedowns(None).await.unwrap();
    let seen: Vec<(Action, &str, Option<&str>, Option<&str>)> = all
        .iter()
        .map(|m| {
            (
                m.action,
                m.listing_id.as_str(),
                m.version.as_deref(),
                m.review_id.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (Action::Delist, "x.two", None, None),
            (Action::Block, "x.one", Some("1.0.0"), None),
            (Action::Block, "x.one", Some("2.0.0"), None),
            (Action::Hide, "x.one", None, Some("r3")),
        ]
    );
    assert_eq!(all[0], action(Action::Delist, "x.two", 100));
    let one = store.takedowns(Some("x.one")).await.unwrap();
    assert_eq!(one, all[1..]);
}

async fn retention(store: &dyn CommunityStore) {
    // Before anything was decided or hidden long enough, nothing goes.
    assert_eq!(store.delete_closed(102).await.unwrap(), 0);
    // r3 was hidden at 103 and p2 decided at 104; p3 (105) and the open p1 stay.
    assert_eq!(store.delete_closed(104).await.unwrap(), 2);
    assert_eq!(store.rating("r3").await.unwrap(), None);
    assert_eq!(store.report("p2").await.unwrap(), None);
    assert!(store.report("p3").await.unwrap().is_some());
    assert_eq!(store.delete_closed(1_000).await.unwrap(), 1);
    assert!(store.report("p1").await.unwrap().is_some());
    assert!(store.rating("r1").await.unwrap().is_some());
    // The log keeps every decision.
    assert_eq!(store.takedowns(None).await.unwrap().len(), 4);
}
