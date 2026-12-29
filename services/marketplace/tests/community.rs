//! Ratings, reviews, reports and takedowns (ADR 0032 §9, §10; NOT-484) on the fakes.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;

use notcho_marketplace::accounts::Principal;
use notcho_marketplace::community::{
    Action, Category, Error, MIN_ACCOUNT_AGE, RETENTION, RatingInput, ReportDecision, ReportInput,
    ReportState, TakedownInput,
};
use notcho_marketplace::listings::{BlockInput, BlockView, Kind, ListingInput, Search, State};
use notcho_marketplace::ports::Clock;
use notcho_marketplace::store::{Account, Token};
use support::listing_contract::version as record;
use support::{BrokenStore, START, World};

const ID: &str = "com.example.focus";
const OTHER: &str = "com.example.other";

fn input(name: &str) -> ListingInput {
    ListingInput {
        kind: Kind::Plugin,
        name: name.to_owned(),
        summary: "Keeps you on task".to_owned(),
        description: String::new(),
        categories: vec![],
        homepage: None,
        source: None,
        support: None,
        icon: None,
        screenshots: vec![],
    }
}

fn stars(stars: i32, text: &str) -> RatingInput {
    RatingInput {
        stars,
        text: text.to_owned(),
    }
}

/// Ada lists `ID` and `OTHER` (1.0.0 published), bob and cy are a week old, rex reviews.
struct Town {
    world: World,
    ada: Principal,
    /// Ada's `publish:*` API token.
    ada_token: Principal,
    bob: Principal,
    cy: Principal,
    rex: Principal,
}

async fn town() -> Town {
    let world = World::new();
    let ada = world
        .publisher("ada@example.com", &support::packages::key(1))
        .await;
    for (id, name) in [(ID, "Focus"), (OTHER, "Other")] {
        world
            .listings
            .put_listing(&ada, id, &input(name))
            .await
            .unwrap();
        world
            .store
            .insert_version(&record(id, "1.0.0", State::Published, START))
            .await
            .unwrap();
    }
    // Ada acts on her listings' community from the website.
    let ada_token = ada;
    let ada = world.session("ada@example.com").await;
    let ada = world.principal(&ada).await;
    let bob = world.session("bob@example.com").await;
    let bob = world.principal(&bob).await;
    world
        .market
        .update_profile(
            &bob,
            &notcho_marketplace::accounts::ProfileChange {
                display_name: Some("Bob".to_owned()),
                website: None,
            },
        )
        .await
        .unwrap();
    let cy = world.session("cy@example.com").await;
    let cy = world.principal(&cy).await;
    let rex = world.reviewer("rex@example.com").await;
    world.clock.advance(MIN_ACCOUNT_AGE);
    Town {
        world,
        ada,
        ada_token,
        bob,
        cy,
        rex,
    }
}

fn code<T: std::fmt::Debug>(result: Result<T, Error>) -> &'static str {
    result.unwrap_err().code()
}

impl Town {
    async fn rate(&self, who: &Principal, id: &str, input: RatingInput) -> Result<String, Error> {
        let view = self.world.community.rate(who, id, &input).await?;
        Ok(view.id)
    }

    async fn report(&self, input: &ReportInput) -> Result<String, Error> {
        self.world.community.report(&self.bob, input).await
    }

    async fn take_down(
        &self,
        action: Action,
        listing: &str,
        review: Option<&str>,
    ) -> Result<notcho_marketplace::community::Moderation, Error> {
        let input = TakedownInput {
            action,
            listing: listing.to_owned(),
            review: review.map(str::to_owned),
            reason: "  breaks the rules ".to_owned(),
            code: self.world.fresh_code(&self.rex).await,
        };
        self.world.community.take_down(&self.rex, &input).await
    }
}

fn report_of(listing: &str) -> ReportInput {
    ReportInput {
        listing: listing.to_owned(),
        version: None,
        review: None,
        category: Category::Malware,
        text: " It mines coins ".to_owned(),
    }
}

// Ratings and reviews.

#[tokio::test]
async fn community_writes_take_a_session_not_an_api_token() {
    let t = town().await;
    let community = &t.world.community;
    let dan = (t.world)
        .publisher("dan@example.com", &support::packages::key(2))
        .await;
    let ada = &t.ada_token;
    t.world.clock.advance(MIN_ACCOUNT_AGE);
    let review = t.rate(&t.bob, ID, stars(4, "Fine")).await.unwrap();
    let mut bob = t.bob.clone();
    bob.token = dan.token.clone();
    let forbidden = "forbidden";
    assert_eq!(code(t.rate(&dan, ID, stars(5, "")).await), forbidden);
    let delete = community.delete_review(&bob, ID, &review).await;
    assert_eq!(code(delete), forbidden);
    let reply = community.reply(ada, ID, &review, "Thanks").await;
    assert_eq!(code(reply), forbidden);
    assert_eq!(
        code(community.report(&dan, &report_of(ID)).await),
        forbidden
    );
    assert_eq!(code(community.takedowns(ada, ID).await), forbidden);
    // With a session each works.
    assert!(community.reply(&t.ada, ID, &review, "Thanks").await.is_ok());
    assert!(community.takedowns(&t.ada, ID).await.is_ok());
    assert!(t.report(&report_of(ID)).await.is_ok());
    assert!(community.delete_review(&t.bob, ID, &review).await.is_ok());
}

#[tokio::test]
async fn an_account_rates_and_reviews_a_listing_once_and_edits_it() {
    let t = town().await;
    let view = t
        .world
        .community
        .rate(&t.bob, ID, &stars(4, "  Good  "))
        .await
        .unwrap();
    assert_eq!(
        (view.author.as_deref(), view.stars, view.text.as_str()),
        (Some("Bob"), 4, "Good")
    );
    assert_eq!(view.created_at, t.world.clock.now());
    assert_eq!(view.reply, None);
    t.world.clock.advance(60);
    let edited = t
        .world
        .community
        .rate(&t.bob, ID, &stars(2, ""))
        .await
        .unwrap();
    assert_eq!(edited.id, view.id);
    assert_eq!((edited.stars, edited.text.as_str()), (2, ""));
    assert_eq!(edited.updated_at, view.created_at + 60);
    let page = t.world.community.listing(ID).await.unwrap();
    assert_eq!((page.rating.count, page.rating.average), (1, Some(2.0)));
    assert_eq!(page.listing.id, ID);
}

#[tokio::test]
async fn stars_run_from_one_to_five_and_a_review_is_at_most_2000_characters() {
    let t = town().await;
    for bad in [0, 6] {
        assert_eq!(
            code(t.rate(&t.bob, ID, stars(bad, "")).await),
            "invalid_input"
        );
    }
    let long = "é".repeat(2001);
    assert_eq!(
        code(t.rate(&t.bob, ID, stars(3, &long)).await),
        "invalid_input"
    );
    t.rate(&t.bob, ID, stars(1, &"é".repeat(2000)))
        .await
        .unwrap();
    t.rate(&t.bob, ID, stars(5, "")).await.unwrap();
}

#[tokio::test]
async fn rating_needs_an_account_a_week_old_with_a_verified_email() {
    let t = town().await;
    let new = t.world.session("new@example.com").await;
    let new = t.world.principal(&new).await;
    assert_eq!(
        t.world.community.rate(&new, ID, &stars(5, "")).await,
        Err(Error::NotEligible)
    );
    t.world.clock.advance(MIN_ACCOUNT_AGE - 1);
    assert_eq!(code(t.rate(&new, ID, stars(5, "")).await), "not_eligible");
    t.world.clock.advance(1);
    t.rate(&new, ID, stars(5, "")).await.unwrap();
    // An account without an email (a GitHub user whose email isn't verified).
    let mut github = t.cy.clone();
    github.account.email = None;
    assert_eq!(
        code(t.rate(&github, ID, stars(5, "")).await),
        "not_eligible"
    );
}

#[tokio::test]
async fn nobody_rates_their_own_listing_or_one_that_is_missing_or_delisted() {
    let t = town().await;
    assert_eq!(code(t.rate(&t.ada, ID, stars(5, "")).await), "forbidden");
    assert_eq!(code(t.rate(&t.bob, "x.y", stars(5, "")).await), "not_found");
    t.take_down(Action::Delist, ID, None).await.unwrap();
    assert_eq!(code(t.rate(&t.bob, ID, stars(5, "")).await), "not_found");
}

#[tokio::test]
async fn its_author_deletes_a_review() {
    let t = town().await;
    let review = t.rate(&t.bob, ID, stars(5, "Great")).await.unwrap();
    let community = &t.world.community;
    assert_eq!(
        code(community.delete_review(&t.cy, ID, &review).await),
        "forbidden"
    );
    assert_eq!(
        code(community.delete_review(&t.bob, OTHER, &review).await),
        "not_found"
    );
    assert_eq!(
        code(community.delete_review(&t.bob, ID, "nope").await),
        "not_found"
    );
    community.delete_review(&t.bob, ID, &review).await.unwrap();
    assert!(community.reviews(ID, None).await.unwrap().is_empty());
    assert_eq!(community.listing(ID).await.unwrap().rating.count, 0);
}

#[tokio::test]
async fn the_developer_replies_once_to_a_review() {
    let t = town().await;
    let review = t.rate(&t.bob, ID, stars(3, "Okay")).await.unwrap();
    let community = &t.world.community;
    assert_eq!(
        code(community.reply(&t.cy, ID, &review, "Hi").await),
        "forbidden"
    );
    assert_eq!(
        code(community.reply(&t.ada, "x.y", &review, "Hi").await),
        "not_found"
    );
    assert_eq!(
        code(community.reply(&t.ada, ID, "nope", "Hi").await),
        "not_found"
    );
    for bad in ["  ".to_owned(), "a".repeat(2001)] {
        assert_eq!(
            code(community.reply(&t.ada, ID, &review, &bad).await),
            "invalid_input"
        );
    }
    let view = community
        .reply(&t.ada, ID, &review, " Thanks! ")
        .await
        .unwrap();
    let reply = view.reply.unwrap();
    assert_eq!(
        (reply.text.as_str(), reply.at),
        ("Thanks!", t.world.clock.now())
    );
    assert_eq!(
        community.reply(&t.ada, ID, &review, "Again").await,
        Err(Error::AlreadyReplied)
    );
    let shown = &community.reviews(ID, None).await.unwrap()[0];
    assert_eq!(shown.reply.as_ref().unwrap().text, "Thanks!");
}

#[tokio::test]
async fn a_hidden_review_takes_no_reply() {
    let t = town().await;
    let review = t.rate(&t.bob, ID, stars(1, "Bad")).await.unwrap();
    t.take_down(Action::Hide, ID, Some(&review)).await.unwrap();
    assert_eq!(
        code(t.world.community.reply(&t.ada, ID, &review, "Hi").await),
        "not_found"
    );
}

#[tokio::test]
async fn the_page_shows_the_rating_and_the_reviews_newest_first_twenty_a_page() {
    let t = town().await;
    let community = &t.world.community;
    let empty = community.listing(ID).await.unwrap();
    assert_eq!((empty.rating.count, empty.rating.average), (0, None));
    let mut ids = vec![];
    for n in 0..21 {
        let who = t.world.session(&format!("u{n}@example.com")).await;
        let who = t.world.principal(&who).await;
        t.world.clock.advance(MIN_ACCOUNT_AGE);
        ids.push(t.rate(&who, ID, stars(n % 5 + 1, "")).await.unwrap());
    }
    t.rate(&t.bob, OTHER, stars(1, "")).await.unwrap();
    let first = community.reviews(ID, None).await.unwrap();
    assert_eq!(first.len(), 20);
    assert_eq!(first[0].id, ids[20]);
    assert_eq!(first[0].author, None);
    let second = community.reviews(ID, Some(2)).await.unwrap();
    assert_eq!(
        second.iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
        [ids[0].clone()]
    );
    assert_eq!(code(community.reviews(ID, Some(0)).await), "invalid_input");
    assert_eq!(code(community.reviews("x.y", None).await), "not_found");
    // 21 ratings: stars 1 to 5 four times, then 1.
    let page = community.listing(ID).await.unwrap();
    assert_eq!(
        (page.rating.count, page.rating.average),
        (21, Some(61.0 / 21.0))
    );
}

// Reports.

#[tokio::test]
async fn anyone_signed_in_reports_a_listing_a_version_or_a_review() {
    let t = town().await;
    let review = t.rate(&t.cy, ID, stars(1, "Scam")).await.unwrap();
    let listing = t.report(&report_of(ID)).await.unwrap();
    let mut of_version = report_of(ID);
    of_version.version = Some("1.0.0".to_owned());
    of_version.category = Category::Copyright;
    let version = t.report(&of_version).await.unwrap();
    let mut of_review = report_of(ID);
    of_review.review = Some(review.clone());
    of_review.category = Category::Spam;
    let reported = t.report(&of_review).await.unwrap();
    assert_ne!(listing, version);

    let queue = t.world.community.reports(&t.rex).await.unwrap();
    let ids: Vec<&str> = queue.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, [&listing, &version, &reported]);
    assert_eq!(queue[0].text, "It mines coins");
    assert_eq!(queue[0].category, Category::Malware);
    assert_eq!(queue[0].reporter.account, t.bob.account.id);
    assert_eq!(queue[0].reporter.email.as_deref(), Some("bob@example.com"));
    assert_eq!(queue[0].created_at, t.world.clock.now());
    assert_eq!(
        (queue[0].version.as_deref(), queue[0].content.as_ref()),
        (None, None)
    );
    assert_eq!(queue[1].version.as_deref(), Some("1.0.0"));
    assert_eq!(queue[2].review.as_deref(), Some(review.as_str()));
    assert_eq!(queue[2].content.as_ref().unwrap().text, "Scam");
    // Once its author deletes the review, the report stays without it.
    t.world
        .community
        .delete_review(&t.cy, ID, &review)
        .await
        .unwrap();
    let queue = t.world.community.reports(&t.rex).await.unwrap();
    assert_eq!(queue[2].content, None);
    assert_eq!(queue[2].review.as_deref(), Some(review.as_str()));
}

#[tokio::test]
async fn a_report_names_what_exists_and_says_what_is_wrong() {
    let t = town().await;
    let review = t.rate(&t.cy, OTHER, stars(1, "")).await.unwrap();
    assert_eq!(code(t.report(&report_of("x.y")).await), "not_found");
    let mut bad = report_of(ID);
    bad.version = Some("9.9.9".to_owned());
    assert_eq!(code(t.report(&bad).await), "not_found");
    let mut bad = report_of(ID);
    bad.review = Some(review);
    assert_eq!(code(t.report(&bad).await), "not_found");
    for text in ["  ".to_owned(), "a".repeat(2001)] {
        let mut bad = report_of(ID);
        bad.text = text;
        assert_eq!(code(t.report(&bad).await), "invalid_input");
    }
    let mut most = report_of(ID);
    most.text = "a".repeat(2000);
    t.report(&most).await.unwrap();
}

#[tokio::test]
async fn reports_are_limited_to_ten_an_hour_per_account() {
    let t = town().await;
    for _ in 0..10 {
        t.report(&report_of(ID)).await.unwrap();
    }
    assert_eq!(code(t.report(&report_of(ID)).await), "rate_limited");
    // Another account has its own count.
    t.world
        .community
        .report(&t.cy, &report_of(ID))
        .await
        .unwrap();
    t.world.clock.advance(3600);
    t.report(&report_of(ID)).await.unwrap();
}

#[tokio::test]
async fn only_reviewers_read_and_decide_reports() {
    let t = town().await;
    let id = t.report(&report_of(ID)).await.unwrap();
    let community = &t.world.community;
    assert_eq!(code(community.reports(&t.bob).await), "forbidden");
    let decision = ReportDecision {
        resolve: true,
        reason: "Delisted".to_owned(),
        code: None,
    };
    assert_eq!(
        code(community.decide_report(&t.bob, &id, &decision).await),
        "forbidden"
    );
    // Nor do reviewers decide reports of their own listings.
    let mut ada_reviews = t.ada_token.clone();
    ada_reviews.account.reviewer = true;
    let session = t.world.session("ada@example.com").await;
    let mut ada_session = t.world.principal(&session).await;
    ada_session.account.reviewer = true;
    assert_eq!(
        code(community.decide_report(&ada_session, &id, &decision).await),
        "forbidden"
    );
    assert_eq!(code(community.reports(&ada_reviews).await), "forbidden");
}

#[tokio::test]
async fn a_reviewer_resolves_or_dismisses_a_report_once_with_a_reason() {
    let t = town().await;
    let first = t.report(&report_of(ID)).await.unwrap();
    let second = t.report(&report_of(ID)).await.unwrap();
    let community = &t.world.community;
    let decide = async |resolve: bool, reason: &str| ReportDecision {
        resolve,
        reason: reason.to_owned(),
        code: t.world.fresh_code(&t.rex).await,
    };
    for reason in ["  ".to_owned(), "a".repeat(1001)] {
        assert_eq!(
            code(
                community
                    .decide_report(&t.rex, &first, &decide(true, &reason).await)
                    .await
            ),
            "invalid_input"
        );
    }
    assert_eq!(
        code(
            community
                .decide_report(&t.rex, "nope", &decide(true, "x").await)
                .await
        ),
        "not_found"
    );
    community
        .decide_report(&t.rex, &first, &decide(true, &"a".repeat(1000)).await)
        .await
        .unwrap();
    community
        .decide_report(&t.rex, &second, &decide(false, "Not malware").await)
        .await
        .unwrap();
    let decided_at = t.world.clock.now();
    assert_eq!(
        community
            .decide_report(&t.rex, &first, &decide(false, "x").await)
            .await,
        Err(Error::AlreadyDecided)
    );
    assert!(community.reports(&t.rex).await.unwrap().is_empty());
    let stored = t.world.store.report(&second).await.unwrap().unwrap();
    assert_eq!(
        (stored.state, stored.decided_at),
        (ReportState::Dismissed, Some(decided_at))
    );
    assert_eq!(
        t.world.store.report(&first).await.unwrap().unwrap().state,
        ReportState::Resolved
    );
    // Decisions aren't takedowns: the developer sees none.
    assert!(
        community
            .takedowns(&t.ada, ID)
            .await
            .unwrap()
            .takedowns
            .is_empty()
    );
}

// Takedowns.

#[tokio::test]
async fn a_delisted_listing_leaves_search_and_the_public_reads_and_stays_on_record() {
    let t = town().await;
    t.rate(&t.bob, ID, stars(5, "")).await.unwrap();
    let community = &t.world.community;
    let done = t.take_down(Action::Delist, ID, None).await.unwrap();
    assert_eq!(
        (
            done.action,
            done.listing_id.as_str(),
            done.version.clone(),
            done.reason.as_str()
        ),
        (Action::Delist, ID, None, "breaks the rules")
    );
    assert_eq!(
        (done.actor.as_str(), done.at),
        (t.rex.account.id.as_str(), t.world.clock.now())
    );
    assert_eq!(code(community.listing(ID).await), "not_found");
    assert_eq!(code(community.version(ID, "1.0.0").await), "not_found");
    assert_eq!(code(community.reviews(ID, None).await), "not_found");
    let found = t.world.listings.search(&Search::default()).await.unwrap();
    assert_eq!(
        found.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        [OTHER]
    );
    // Kept for the record: its developer and reviewers still reach it.
    assert!(t.world.listings.uploads(&t.ada_token, ID).await.is_ok());
    assert_eq!(
        community.takedowns(&t.ada, ID).await.unwrap().takedowns,
        std::slice::from_ref(&done)
    );
    assert_eq!(code(community.takedowns(&t.bob, ID).await), "forbidden");
    assert_eq!(code(community.takedowns(&t.ada, "x.y").await), "not_found");
    assert_eq!(
        t.take_down(Action::Delist, ID, None).await,
        Err(Error::AlreadyDecided)
    );
    // Other listings read as before.
    assert_eq!(
        community.version(OTHER, "1.0.0").await.unwrap().version,
        "1.0.0"
    );
}

#[tokio::test]
async fn a_hidden_review_leaves_the_page_and_the_rating() {
    let t = town().await;
    let hidden = t.rate(&t.bob, ID, stars(1, "Spam")).await.unwrap();
    t.rate(&t.cy, ID, stars(5, "")).await.unwrap();
    let other = t.rate(&t.cy, OTHER, stars(5, "")).await.unwrap();
    assert_eq!(
        code(t.take_down(Action::Hide, ID, None).await),
        "invalid_input"
    );
    assert_eq!(
        code(t.take_down(Action::Hide, ID, Some("nope")).await),
        "not_found"
    );
    assert_eq!(
        code(t.take_down(Action::Hide, ID, Some(&other)).await),
        "not_found"
    );
    let done = t.take_down(Action::Hide, ID, Some(&hidden)).await.unwrap();
    assert_eq!(
        (done.version, done.review_id.as_deref()),
        (None, Some(hidden.as_str()))
    );
    assert_eq!(
        t.take_down(Action::Hide, ID, Some(&hidden)).await,
        Err(Error::AlreadyDecided)
    );
    let community = &t.world.community;
    assert_eq!(community.reviews(ID, None).await.unwrap().len(), 1);
    let page = community.listing(ID).await.unwrap();
    assert_eq!((page.rating.count, page.rating.average), (1, Some(5.0)));
}

#[tokio::test]
async fn only_reviewers_take_down_and_not_their_own_listings() {
    let t = town().await;
    assert_eq!(
        code(t.take_down(Action::Resolve, ID, None).await),
        "invalid_input"
    );
    assert_eq!(
        code(t.take_down(Action::Dismiss, ID, None).await),
        "invalid_input"
    );
    assert_eq!(
        code(t.take_down(Action::Delist, "x.y", None).await),
        "not_found"
    );
    let input = TakedownInput {
        action: Action::Delist,
        listing: ID.to_owned(),
        review: None,
        reason: " ".to_owned(),
        code: None,
    };
    let community = &t.world.community;
    assert_eq!(
        code(community.take_down(&t.rex, &input).await),
        "invalid_input"
    );
    assert_eq!(code(community.take_down(&t.bob, &input).await), "forbidden");
    let session = t.world.session("ada@example.com").await;
    let mut ada = t.world.principal(&session).await;
    ada.account.reviewer = true;
    let mut own = input.clone();
    own.reason = "x".to_owned();
    assert_eq!(code(community.take_down(&ada, &own).await), "forbidden");
}

// Retention (ADR 0032 §10).

#[tokio::test]
async fn decided_reports_and_hidden_reviews_go_a_year_after() {
    let t = town().await;
    let community = &t.world.community;
    let hidden = t.rate(&t.bob, ID, stars(1, "")).await.unwrap();
    let kept = t.rate(&t.cy, ID, stars(5, "")).await.unwrap();
    t.take_down(Action::Hide, ID, Some(&hidden)).await.unwrap();
    let hidden_at = t.world.clock.now();
    let decided = t.report(&report_of(ID)).await.unwrap();
    let open = t.report(&report_of(ID)).await.unwrap();
    let decision = ReportDecision {
        resolve: false,
        reason: "Fine".to_owned(),
        code: t.world.fresh_code(&t.rex).await,
    };
    community
        .decide_report(&t.rex, &decided, &decision)
        .await
        .unwrap();
    let decided_at = t.world.clock.now();
    t.world
        .clock
        .advance(hidden_at + RETENTION - 1 - decided_at);
    assert_eq!(community.clean_up().await.unwrap(), 0);
    t.world.clock.advance(decided_at - hidden_at + 1);
    assert_eq!(community.clean_up().await.unwrap(), 2);
    let store = &t.world.store;
    assert_eq!(store.rating(&hidden).await.unwrap(), None);
    assert_eq!(store.report(&decided).await.unwrap(), None);
    assert!(store.rating(&kept).await.unwrap().is_some());
    assert!(store.report(&open).await.unwrap().is_some());
    // The log keeps the decision and its reason.
    assert_eq!(
        community
            .takedowns(&t.ada, ID)
            .await
            .unwrap()
            .takedowns
            .len(),
        1
    );
}

#[tokio::test]
async fn the_developer_sees_their_listings_blocks_and_why() {
    let t = town().await;
    let community = &t.world.community;
    assert!(
        community
            .takedowns(&t.ada, ID)
            .await
            .unwrap()
            .blocks
            .is_empty()
    );
    let mut made = Vec::new();
    for (id, reason) in [(ID, "steals keys"), (OTHER, "spam")] {
        let block = BlockInput {
            versions: "1.0.0".to_owned(),
            reason: reason.to_owned(),
            code: t.world.fresh_code(&t.rex).await,
        };
        made.push(t.world.listings.block(&t.rex, id, &block).await.unwrap());
    }
    // Only this listing's, with its history and without the reviewer; blocks aren't takedowns.
    let seen = community.takedowns(&t.ada, ID).await.unwrap();
    assert!(seen.takedowns.is_empty());
    assert_eq!(seen.blocks, [made[0].clone()]);
    let BlockView { block, events, .. } = &seen.blocks[0];
    assert_eq!((block.reason.as_str(), events.len()), ("steals keys", 0));
    let json = serde_json::to_value(&seen.blocks[0]).unwrap();
    assert_eq!(json["versions"], "1.0.0");
    assert!(json.get("actor").is_none());
    assert_eq!(code(community.takedowns(&t.bob, ID).await), "forbidden");
}

// The database failing.

#[tokio::test]
async fn a_failing_database_is_an_internal_error() {
    let world = World::with_store(Arc::new(BrokenStore));
    let principal = Principal {
        account: Account {
            id: "a".to_owned(),
            email: Some("a@example.com".to_owned()),
            reviewer: true,
            totp_enabled: true,
            ..Account::default()
        },
        token: Token {
            id: "t".to_owned(),
            account_id: "a".to_owned(),
            hash: String::new(),
            scopes: vec!["session".to_owned()],
            label: String::new(),
            created_at: 0,
            expires_at: None,
        },
    };
    let community = &world.community;
    assert_eq!(code(community.listing(ID).await), "internal");
    assert_eq!(code(community.reviews(ID, None).await), "internal");
    assert_eq!(code(community.reports(&principal).await), "internal");
    assert_eq!(code(community.clean_up().await), "internal");
    let error = community.listing(ID).await.unwrap_err();
    assert_eq!(error.message(), "the marketplace failed; try again");
}

#[test]
fn a_rater_is_a_week_old_and_closed_reports_are_kept_a_year() {
    assert_eq!(MIN_ACCOUNT_AGE, 7 * 24 * 60 * 60);
    assert_eq!(RETENTION, 365 * 24 * 60 * 60);
}

#[test]
fn each_error_has_a_code_and_a_message() {
    for (error, code, message) in [
        (
            Error::NotEligible,
            "not_eligible",
            "rating needs an account at least 7 days old with a verified email",
        ),
        (
            Error::AlreadyReplied,
            "already_replied",
            "the developer replied to this review already",
        ),
        (
            Error::AlreadyDecided,
            "already_decided",
            "a moderator did that already",
        ),
    ] {
        assert_eq!((error.code(), error.message().as_str()), (code, message));
    }
}

#[test]
fn categories_states_and_actions_read_back_from_their_names() {
    for category in Category::ALL {
        assert_eq!(Category::parse(category.as_str()), Some(category));
    }
    assert_eq!(
        Category::ALL.map(Category::as_str),
        [
            "malware",
            "impersonation",
            "copyright",
            "spam",
            "privacy",
            "other"
        ]
    );
    assert_eq!(Category::parse("nope"), None);
    for (state, name) in [
        (ReportState::Open, "open"),
        (ReportState::Resolved, "resolved"),
        (ReportState::Dismissed, "dismissed"),
    ] {
        assert_eq!(
            (state.as_str(), ReportState::parse(name)),
            (name, Some(state))
        );
    }
    assert_eq!(ReportState::parse("nope"), None);
    for (action, name, takedown) in [
        (Action::Delist, "delist", true),
        (Action::Hide, "hide", true),
        (Action::Resolve, "resolve", false),
        (Action::Dismiss, "dismiss", false),
    ] {
        assert_eq!(
            (action.as_str(), Action::parse(name), action.is_takedown()),
            (name, Some(action), takedown)
        );
    }
    assert_eq!(Action::parse("nope"), None);
}
