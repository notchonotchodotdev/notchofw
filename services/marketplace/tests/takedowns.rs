//! What follows a block, pulled versions and the cached catalog (ADR 0032 §5, §9; NOT-534) on
//! the fakes.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, UNIX_EPOCH};

use notcho_core::catalog::Catalog;
use notcho_marketplace::accounts::{self, Principal};
use notcho_marketplace::listings::{
    BlockAction, BlockInput, BlockView, Decision, Error, Kind, ListingInput, PullInput,
    REBUILD_SECONDS, State, VersionBlock,
};
use notcho_marketplace::ports::{Blobs, Clock};
use notcho_marketplace::store::{Account, Token};
use support::packages::{key, signed};
use support::{BrokenStore, REVIEWERS, World};

const ID: &str = "com.example.focus";

fn input() -> ListingInput {
    ListingInput {
        kind: Kind::Plugin,
        name: "Focus".to_owned(),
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

/// ada's listing `ID` with `versions` published; rex and sam review.
struct Desk {
    world: World,
    ada: Principal,
    rex: Principal,
    sam: Principal,
}

async fn desk(versions: &[&str]) -> Desk {
    desk_in(World::new(), versions).await
}

async fn desk_in(world: World, versions: &[&str]) -> Desk {
    let ada = world.publisher("ada@example.com", &key(1)).await;
    world
        .listings
        .put_listing(&ada, ID, &input())
        .await
        .unwrap();
    let rex = world.reviewer("rex@example.com").await;
    let sam = world.reviewer("sam@example.com").await;
    for version in versions {
        let made = world
            .listings
            .upload(&ada, ID, &signed(ID, version, &key(1)))
            .await
            .unwrap();
        world.clock.advance(1);
        world.listings.run_checks().await.unwrap();
        let yes = Decision {
            approve: true,
            reason: None,
            code: world.fresh_code(&rex).await,
        };
        world
            .listings
            .decide(&rex, ID, &made.version, None, &yes)
            .await
            .unwrap();
    }
    world.listings.run_publish().await.unwrap();
    Desk {
        world,
        ada,
        rex,
        sam,
    }
}

impl Desk {
    async fn block(&self, versions: &str) -> BlockView {
        let input = BlockInput {
            versions: versions.to_owned(),
            reason: "malware".to_owned(),
            code: self.world.fresh_code(&self.rex).await,
        };
        self.world
            .listings
            .block(&self.rex, ID, &input)
            .await
            .unwrap()
    }

    async fn act(
        &self,
        who: &Principal,
        block: i64,
        action: BlockAction,
    ) -> Result<BlockView, Error> {
        let code = self.world.fresh_code(who).await;
        let listings = &self.world.listings;
        (listings.act_on_block(who, ID, block, action, " why ", code.as_deref())).await
    }

    async fn catalog(&self) -> Catalog {
        let file = self.world.catalog_file().await;
        let keys = [("notcho".to_owned(), self.world.signer.public())];
        let now = UNIX_EPOCH + Duration::from_secs(self.world.clock.now() as u64);
        file.verify(&keys, now).unwrap()
    }

    async fn unblocks(&self) -> Vec<notcho_core::catalog::Unblock> {
        self.world.listings.revocations().await.unwrap().unblocks
    }

    async fn served(&self) -> Vec<String> {
        let list = self.world.listings.revocations().await.unwrap();
        list.blocks.into_iter().map(|b| b.versions).collect()
    }

    /// Moves the clock on to `at`.
    fn until(&self, at: i64) {
        self.world.clock.advance(at - self.world.clock.now());
    }

    fn pull(&self, why: &str) -> PullInput {
        PullInput {
            reason: why.to_owned(),
            code: None,
        }
    }
}

impl Desk {
    /// The notices mailed since `from` of them, as (to, subject, body).
    fn mailed(&self, from: usize) -> Vec<(String, String, String)> {
        self.world.mailer.notices.lock().unwrap()[from..].to_vec()
    }

    fn mail_count(&self) -> usize {
        self.world.mailer.notices.lock().unwrap().len()
    }
}

const ADA: &str = "ada@example.com";

fn forbidden() -> Error {
    Error::Account(accounts::Error::Forbidden)
}

fn not_found() -> Error {
    Error::Account(accounts::Error::NotFound)
}

fn invalid(field: &'static str) -> impl Fn(&Error) -> bool {
    move |error| matches!(error, Error::Account(accounts::Error::InvalidInput(f, _)) if *f == field)
}

// Confirming, appealing, upholding and lifting a block.

#[tokio::test]
async fn a_block_is_served_at_once_and_waits_for_a_second_reviewer() {
    let d = desk(&["1.0.0", "1.1.0"]).await;
    let block = d.block("1.1.0").await;
    assert_eq!(d.served().await, ["1.1.0"]);
    assert_eq!(
        d.world.listings.open_blocks(&d.sam).await.unwrap(),
        std::slice::from_ref(&block)
    );

    // Not by the reviewer who blocked, nor the developer.
    for who in [&d.rex, &d.ada] {
        assert_eq!(
            d.act(who, block.id, BlockAction::Confirm).await,
            Err(forbidden())
        );
    }
    let confirmed = d.act(&d.sam, block.id, BlockAction::Confirm).await.unwrap();
    let at = d.world.clock.now();
    assert_eq!(confirmed.events.len(), 1);
    let event = &confirmed.events[0];
    assert_eq!(
        (
            event.action,
            event.reason.as_str(),
            event.actor.as_str(),
            event.at
        ),
        (BlockAction::Confirm, "why", d.sam.account.id.as_str(), at)
    );
    // The developer sees what happened, without who did it.
    let json = serde_json::to_value(&confirmed).unwrap();
    assert_eq!(
        json["events"],
        serde_json::json!([{ "action": "confirm", "reason": "why", "at": at }])
    );
    assert_eq!(
        d.act(&d.sam, block.id, BlockAction::Confirm).await,
        Err(Error::AlreadyDecided)
    );
    // Confirmed and not appealed: nothing waits for a reviewer, and it is still served.
    assert!(
        d.world
            .listings
            .open_blocks(&d.sam)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(d.served().await, ["1.1.0"]);
}

#[tokio::test]
async fn each_step_of_a_block_is_mailed_to_whom_it_concerns() {
    let d = desk(&["1.0.0"]).await;
    let mut from = d.mail_count();
    let block = d.block("1.0.0").await;
    let what = format!("{ID} 1.0.0");
    assert_eq!(
        d.mailed(from),
        [
            (
                ADA.to_owned(),
                format!("{what} was blocked"),
                format!(
                    "A reviewer blocked {what} on the notcho marketplace: hosts disable it and \
                     don't install it. A second reviewer confirms the block, and you may appeal \
                     it once.\n\nWhy: malware"
                ),
            ),
            (
                REVIEWERS.to_owned(),
                format!("The block of {what} waits for a second reviewer"),
                format!(
                    "A reviewer blocked {what}: a second reviewer confirms or lifts it within 24 \
                     hours.\n\nWhy: malware"
                ),
            ),
        ]
    );
    // The developer hears of each reviewer's step; the reviewers of an appeal.
    for (who, action, to, subject, body) in [
        (
            &d.sam,
            BlockAction::Confirm,
            ADA,
            format!("The block of {what} was confirmed"),
            format!(
                "A reviewer confirmed the block of {what} on the notcho marketplace.\n\nWhy: why"
            ),
        ),
        (
            &d.ada,
            BlockAction::Appeal,
            REVIEWERS,
            format!("An appeal of the block of {what} waits"),
            format!(
                "The developer appealed the block of {what}: a reviewer other than the one who \
                 blocked it upholds or lifts it.\n\nWhy: why"
            ),
        ),
        (
            &d.sam,
            BlockAction::Uphold,
            ADA,
            format!("The block of {what} was upheld"),
            format!("A reviewer upheld the block of {what} on the notcho marketplace.\n\nWhy: why"),
        ),
        (
            &d.rex,
            BlockAction::Lift,
            ADA,
            format!("The block of {what} was lifted"),
            format!("A reviewer lifted the block of {what} on the notcho marketplace.\n\nWhy: why"),
        ),
    ] {
        from = d.mail_count();
        d.act(who, block.id, action).await.unwrap();
        assert_eq!(d.mailed(from), [(to.to_owned(), subject, body)]);
    }
    // A step refused mails no one.
    from = d.mail_count();
    assert!(d.act(&d.sam, block.id, BlockAction::Lift).await.is_err());
    assert!(d.mailed(from).is_empty());
}

#[tokio::test]
async fn an_unconfirmed_block_is_overdue_a_day_after_it_was_made() {
    let d = desk(&["1.0.0", "1.1.0"]).await;
    let confirmed = d.block("1.0.0").await;
    let waiting = d.block("1.1.0").await;
    assert!(!waiting.overdue);
    d.act(&d.sam, confirmed.id, BlockAction::Confirm)
        .await
        .unwrap();
    d.act(&d.ada, confirmed.id, BlockAction::Appeal)
        .await
        .unwrap();
    d.until(waiting.at + 86_400 - 1);
    let open = d.world.listings.open_blocks(&d.sam).await.unwrap();
    assert_eq!(
        open.iter().map(|b| b.overdue).collect::<Vec<_>>(),
        [false, false]
    );
    d.world.clock.advance(1);
    let open = d.world.listings.open_blocks(&d.sam).await.unwrap();
    // A confirmed block isn't, though its appeal waits.
    assert_eq!(
        open.iter().map(|b| b.overdue).collect::<Vec<_>>(),
        [false, true]
    );
    assert_eq!(serde_json::to_value(&open[1]).unwrap()["overdue"], true);
    // Nor is a lifted one.
    d.act(&d.rex, waiting.id, BlockAction::Lift).await.unwrap();
    let all = d.world.listings.blocks_of(Some(ID)).await.unwrap();
    assert!(all.iter().all(|b| !b.overdue), "{all:?}");
}

#[tokio::test]
async fn a_lifted_block_leaves_the_list_and_the_catalog() {
    let d = desk(&["1.0.0", "1.1.0"]).await;
    let block = d.block("1.1.0").await;
    assert_eq!(
        block.block.at,
        d.world.clock.now() as u64,
        "signed with its time"
    );
    assert_eq!(d.catalog().await.listings[0].release.version, "1.0.0");
    assert!(d.unblocks().await.is_empty());
    // A blocked version's files aren't served, and the website doesn't show it.
    let blocked = d.world.store.version(ID, "1.1.0").await.unwrap().unwrap();
    let build = format!("a/{ID}/1.1.0/macos/Focus.zip");
    d.world.blobs.put(&build, b"app").await.unwrap();
    let gone = Err(not_found());
    assert_eq!(d.world.listings.download(&blocked.blob).await, gone);
    assert_eq!(d.world.listings.download(&build).await, gone);
    let shown = |page: notcho_marketplace::listings::ListingView| {
        page.versions
            .into_iter()
            .map(|v| v.version)
            .collect::<Vec<_>>()
    };
    let page = d.world.listings.listing(ID).await.unwrap();
    assert_eq!(shown(page), ["1.0.0"]);
    // The reviewer who blocked may lift their own block while no appeal waits.
    let lifted = d.act(&d.rex, block.id, BlockAction::Lift).await.unwrap();
    assert_eq!(lifted.events[0].action, BlockAction::Lift);
    assert!(d.served().await.is_empty());
    // A lifted block stops applying.
    assert!(d.world.listings.download(&blocked.blob).await.is_ok());
    assert!(d.world.listings.download(&build).await.is_ok());
    let page = d.world.listings.listing(ID).await.unwrap();
    assert_eq!(shown(page), ["1.1.0", "1.0.0"]);
    // Hosts that kept it are told by a signed unblock naming it.
    let [unblock] = d.unblocks().await.try_into().unwrap();
    assert!(unblock.names(&block.block));
    assert!(unblock.verify_by(&d.world.signer.public()));
    assert_eq!(d.catalog().await.listings[0].release.version, "1.1.0");
    // Nothing follows a lift, and it no longer waits for anyone.
    for (who, action) in [
        (&d.sam, BlockAction::Confirm),
        (&d.sam, BlockAction::Lift),
        (&d.ada, BlockAction::Appeal),
    ] {
        assert_eq!(
            d.act(who, block.id, action).await,
            Err(Error::AlreadyDecided)
        );
    }
    assert!(
        d.world
            .listings
            .open_blocks(&d.sam)
            .await
            .unwrap()
            .is_empty()
    );
    // The developer still reads it, with its history.
    let web = d.world.session(ADA).await;
    let web = d.world.principal(&web).await;
    let seen = d.world.community.takedowns(&web, ID).await.unwrap();
    assert_eq!(seen.blocks, [lifted]);
}

#[tokio::test]
async fn the_developer_appeals_once_and_another_reviewer_answers() {
    let d = desk(&["1.0.0"]).await;
    let block = d.block("1.0.0").await;
    d.act(&d.sam, block.id, BlockAction::Confirm).await.unwrap();
    // Only the listing's developer appeals, once.
    for who in [&d.rex, &d.sam] {
        assert_eq!(
            d.act(who, block.id, BlockAction::Appeal).await,
            Err(forbidden())
        );
    }
    // Upholding answers an appeal: there is none yet.
    let error = d
        .act(&d.sam, block.id, BlockAction::Uphold)
        .await
        .unwrap_err();
    assert!(invalid("action")(&error), "{error:?}");
    d.act(&d.ada, block.id, BlockAction::Appeal).await.unwrap();
    assert_eq!(
        d.act(&d.ada, block.id, BlockAction::Appeal).await,
        Err(Error::AlreadyDecided)
    );
    // The appeal waits for a reviewer, though the block was confirmed.
    assert_eq!(d.world.listings.open_blocks(&d.sam).await.unwrap().len(), 1);
    // A different reviewer from the one who blocked answers it, upholding or lifting.
    for action in [BlockAction::Uphold, BlockAction::Lift] {
        assert_eq!(d.act(&d.rex, block.id, action).await, Err(forbidden()));
    }
    let upheld = d.act(&d.sam, block.id, BlockAction::Uphold).await.unwrap();
    let actions: Vec<_> = upheld.events.iter().map(|e| e.action).collect();
    assert_eq!(
        actions,
        [
            BlockAction::Confirm,
            BlockAction::Appeal,
            BlockAction::Uphold
        ]
    );
    assert_eq!(
        d.act(&d.sam, block.id, BlockAction::Uphold).await,
        Err(Error::AlreadyDecided)
    );
    assert!(
        d.world
            .listings
            .open_blocks(&d.sam)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(d.served().await, ["1.0.0"]);
    // Once answered, any reviewer may still lift it.
    d.act(&d.rex, block.id, BlockAction::Lift).await.unwrap();
    assert!(d.served().await.is_empty());
}

#[tokio::test]
async fn an_appeal_is_answered_by_lifting() {
    let d = desk(&["1.0.0"]).await;
    let block = d.block("1.0.0").await;
    d.act(&d.ada, block.id, BlockAction::Appeal).await.unwrap();
    // Unconfirmed and appealed: one entry waits for a reviewer.
    assert_eq!(d.world.listings.open_blocks(&d.sam).await.unwrap().len(), 1);
    d.act(&d.sam, block.id, BlockAction::Lift).await.unwrap();
    assert!(d.served().await.is_empty());
    assert!(
        d.world
            .listings
            .open_blocks(&d.sam)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_block_action_needs_a_known_block_of_the_listing_and_a_reason() {
    let d = desk(&["1.0.0"]).await;
    let block = d.block("1.0.0").await;
    let listings = &d.world.listings;
    let act = |id: &'static str, block: i64, why: &'static str| {
        listings.act_on_block(&d.sam, id, block, BlockAction::Confirm, why, None)
    };
    assert_eq!(act(ID, block.id + 1, "why").await, Err(not_found()));
    assert_eq!(
        act("com.example.none", block.id, "why").await,
        Err(not_found())
    );
    for why in ["  ", &"x".repeat(1001)] {
        let error = listings
            .act_on_block(&d.sam, ID, block.id, BlockAction::Confirm, why, None)
            .await
            .unwrap_err();
        assert!(invalid("reason")(&error), "{error:?}");
    }
    let longest = "é".repeat(1000);
    let code = d.world.fresh_code(&d.sam).await;
    let done = listings
        .act_on_block(
            &d.sam,
            ID,
            block.id,
            BlockAction::Confirm,
            &longest,
            code.as_deref(),
        )
        .await
        .unwrap();
    assert_eq!(done.events[0].reason, longest);
}

#[tokio::test]
async fn only_reviewers_see_and_act_on_open_blocks() {
    let d = desk(&["1.0.0"]).await;
    let block = d.block("1.0.0").await;
    let bob = d.world.publisher("bob@example.com", &key(2)).await;
    assert_eq!(d.world.listings.open_blocks(&bob).await, Err(forbidden()));
    for action in [BlockAction::Confirm, BlockAction::Lift] {
        assert_eq!(d.act(&bob, block.id, action).await, Err(forbidden()));
    }
}

// A reviewer's step-up.

#[tokio::test]
async fn reviewer_and_moderator_actions_take_a_fresh_totp_code() {
    let d = desk(&["1.0.0"]).await;
    let (world, community) = (&d.world, &d.world.community);
    let made = world
        .listings
        .upload(&d.ada, ID, &signed(ID, "1.1.0", &key(1)))
        .await
        .unwrap();
    world.listings.run_checks().await.unwrap();
    let block = d.block("1.0.0").await;
    let complaint = notcho_marketplace::community::ReportInput {
        listing: ID.to_owned(),
        version: None,
        review: None,
        category: notcho_marketplace::community::Category::Malware,
        text: "It mines coins".to_owned(),
    };
    let report = community.report(&d.sam, &complaint).await.unwrap();
    let decision = |code: Option<String>| Decision {
        approve: true,
        reason: None,
        code,
    };
    let blocking = |code: Option<String>| BlockInput {
        versions: "1.1.0".to_owned(),
        reason: "malware".to_owned(),
        code,
    };
    let resolving = |code: Option<String>| notcho_marketplace::community::ReportDecision {
        resolve: true,
        reason: "Blocked".to_owned(),
        code,
    };
    let delisting = |code: Option<String>| notcho_marketplace::community::TakedownInput {
        action: notcho_marketplace::community::Action::Delist,
        listing: ID.to_owned(),
        review: None,
        reason: "Malware".to_owned(),
        code,
    };
    let (listings, rex, sam) = (&world.listings, &d.rex, &d.sam);
    let confirm = BlockAction::Confirm;
    // Without a code, or with a wrong one, nothing is done.
    for code in [None, Some("000000".to_owned())] {
        let decided =
            (listings.decide(rex, ID, &made.version, None, &decision(code.clone()))).await;
        assert_eq!(decided.unwrap_err().code(), "invalid_code");
        let blocked = listings.block(rex, ID, &blocking(code.clone())).await;
        assert_eq!(blocked.unwrap_err().code(), "invalid_code");
        let confirmed = listings.act_on_block(sam, ID, block.id, confirm, "why", code.as_deref());
        assert_eq!(confirmed.await.unwrap_err().code(), "invalid_code");
        let resolved = community
            .decide_report(rex, &report, &resolving(code.clone()))
            .await;
        assert_eq!(resolved.unwrap_err().code(), "invalid_code");
        let delisted = community.take_down(rex, &delisting(code)).await;
        assert_eq!(delisted.unwrap_err().code(), "invalid_code");
    }
    let version = world
        .store
        .version(ID, &made.version)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(version.state, State::InReview);
    assert_eq!(world.store.blocks().await.unwrap().len(), 1);
    assert!(world.store.block_events().await.unwrap().is_empty());
    assert_eq!(community.reports(rex).await.unwrap().len(), 1);
    assert!(community.listing(ID).await.is_ok());

    // A fresh code works once; the wrong ones counted against the account's tries.
    world.clock.advance(15 * 60);
    let code = world.fresh_code(sam).await;
    let confirmed = listings.act_on_block(sam, ID, block.id, confirm, "why", code.as_deref());
    confirmed.await.unwrap();
    let lift = listings.act_on_block(sam, ID, block.id, BlockAction::Lift, "why", code.as_deref());
    assert_eq!(lift.await.unwrap_err().code(), "invalid_code");
    let code = world.fresh_code(rex).await;
    let decided = listings
        .decide(rex, ID, &made.version, None, &decision(code))
        .await;
    assert_eq!(decided.unwrap().state, State::Approved);
    let code = world.fresh_code(rex).await;
    listings.block(rex, ID, &blocking(code)).await.unwrap();
    let code = world.fresh_code(rex).await;
    community
        .decide_report(rex, &report, &resolving(code))
        .await
        .unwrap();
    let code = world.fresh_code(rex).await;
    community.take_down(rex, &delisting(code)).await.unwrap();
    assert!(community.listing(ID).await.is_err());
    // The developer's appeal takes none.
    d.act(&d.ada, block.id, BlockAction::Appeal).await.unwrap();
}

// Pulling a version (level 2).

#[tokio::test]
async fn the_developer_pulls_a_version_and_the_catalog_falls_back() {
    let d = desk(&["1.0.0", "1.1.0"]).await;
    let newest = d.world.store.version(ID, "1.1.0").await.unwrap().unwrap();
    assert!(d.world.listings.download(&newest.blob).await.is_ok());
    let build = format!("a/{ID}/1.1.0/macos/Focus.zip");
    d.world.blobs.put(&build, b"app").await.unwrap();
    assert!(d.world.listings.download(&build).await.is_ok());

    let at = d.world.clock.now();
    let pulled = d
        .world
        .listings
        .pull(&d.ada, ID, "1.1.0", &d.pull(" broke settings "))
        .await
        .unwrap();
    assert_eq!(pulled.state, State::Pulled);
    assert_eq!(pulled.url, None);
    let what = format!("{ID} 1.1.0");
    assert_eq!(
        d.mailed(d.mail_count() - 1),
        [(
            ADA.to_owned(),
            format!("{what} was pulled"),
            format!(
                "{what} was pulled from the notcho marketplace: the catalog falls back to the \
                 version before it and its files aren't served. Its update feed isn't served \
                 while it lists this version: sign one for a published version with notcho \
                 publish --feed <version>.\n\nWhy: broke settings"
            ),
        )]
    );
    let review = pulled.review.unwrap();
    assert_eq!(review.reason.as_deref(), Some("broke settings"));
    let log = d.world.store.log(ID, "1.1.0").await.unwrap();
    let last = log.last().unwrap();
    assert_eq!(
        (last.from, last.to, last.actor.as_str(), last.at),
        (
            State::Published,
            State::Pulled,
            d.ada.account.id.as_str(),
            at
        )
    );
    // Its files aren't served; the catalog falls back to the version before it.
    let gone = Err(not_found());
    assert_eq!(d.world.listings.download(&newest.blob).await, gone);
    assert_eq!(d.world.listings.download(&build).await, gone);
    assert_eq!(d.catalog().await.listings[0].release.version, "1.0.0");
    // Once.
    assert_eq!(
        d.world
            .listings
            .pull(&d.ada, ID, "1.1.0", &d.pull("again"))
            .await,
        Err(Error::NotPublished)
    );
}

#[tokio::test]
async fn a_reviewer_pulls_another_accounts_version_with_a_fresh_code() {
    let d = desk(&["1.0.0"]).await;
    // As strong as a block, so it takes a fresh TOTP code like one (NOT-551).
    for code in [None, Some("000000".to_owned())] {
        let why = PullInput {
            code,
            ..d.pull("malware")
        };
        let pulled = d.world.listings.pull(&d.sam, ID, "1.0.0", &why).await;
        assert_eq!(pulled.unwrap_err().code(), "invalid_code");
    }
    let state = d.world.store.version(ID, "1.0.0").await.unwrap().unwrap();
    assert_eq!(state.state, State::Published);
    d.world.clock.advance(15 * 60);
    let why = PullInput {
        code: d.world.fresh_code(&d.sam).await,
        ..d.pull("malware")
    };
    d.world
        .listings
        .pull(&d.sam, ID, "1.0.0", &why)
        .await
        .unwrap();
    assert!(d.catalog().await.listings.is_empty());
    let log = d.world.store.log(ID, "1.0.0").await.unwrap();
    assert_eq!(log.last().unwrap().actor, d.sam.account.id);
}

#[tokio::test]
async fn only_the_developer_or_a_reviewer_pulls_a_published_version() {
    let d = desk(&["1.0.0"]).await;
    let world = &d.world;
    let bob = world.publisher("bob@example.com", &key(2)).await;
    let why = d.pull("why");
    assert_eq!(
        world.listings.pull(&bob, ID, "1.0.0", &why).await,
        Err(forbidden())
    );
    // A developer's own listing, without the version.
    world
        .listings
        .put_listing(&bob, "com.example.bob", &input())
        .await
        .unwrap();
    assert_eq!(
        world
            .listings
            .pull(&bob, "com.example.bob", "1.0.0", &why)
            .await,
        Err(not_found())
    );
    assert_eq!(
        world
            .listings
            .pull(&d.ada, "com.example.none", "1.0.0", &why)
            .await,
        Err(not_found())
    );
    for why in ["", &"x".repeat(1001)] {
        let error = world
            .listings
            .pull(&d.ada, ID, "1.0.0", &d.pull(why))
            .await
            .unwrap_err();
        assert!(invalid("reason")(&error), "{error:?}");
    }
    // Only a published version.
    world
        .listings
        .upload(&d.ada, ID, &signed(ID, "2.0.0", &key(1)))
        .await
        .unwrap();
    assert_eq!(
        world.listings.pull(&d.ada, ID, "2.0.0", &why).await,
        Err(Error::NotPublished)
    );
    assert_eq!(
        world
            .store
            .version(ID, "1.0.0")
            .await
            .unwrap()
            .unwrap()
            .state,
        State::Published
    );
}

#[tokio::test]
async fn a_pull_that_loses_a_race_pulls_nothing() {
    // Another request pulled it first, unseen: the store refuses the second.
    let store = Arc::new(support::MemoryStore::default());
    let d = desk_in(World::with_store(store.clone()), &["1.0.0"]).await;
    store.lose_races.store(true, Ordering::SeqCst);
    let why = d.pull("why");
    let pull = d.world.listings.pull(&d.ada, ID, "1.0.0", &why);
    assert_eq!(pull.await, Err(Error::NotPublished));
}

// The catalog and the revocation list are kept while nothing changes.

#[tokio::test]
async fn the_catalog_is_kept_until_the_store_changes_or_an_hour_passes() {
    let d = desk(&["1.0.0"]).await;
    let first = d.world.catalog_file().await;
    // Kept: the signer isn't asked again.
    d.world.signer.down.store(true, Ordering::SeqCst);
    d.world.clock.advance(REBUILD_SECONDS - 1);
    assert_eq!(d.world.catalog_file().await, first);
    // An hour on, it is built and signed again.
    d.world.clock.advance(1);
    assert!(d.world.listings.catalog().await.is_err());
    d.world.signer.down.store(false, Ordering::SeqCst);
    let second = d.world.catalog_file().await;
    assert_ne!(second, first);
    // A change made in the store, by this instance or another, builds it again.
    d.world.signer.down.store(true, Ordering::SeqCst);
    assert_eq!(d.world.catalog_file().await, second);
    d.world
        .store
        .update_listing(&{
            let mut listing = d.world.store.listing(ID).await.unwrap().unwrap();
            listing.name = "Focus 2".to_owned();
            listing
        })
        .await
        .unwrap();
    assert!(d.world.listings.catalog().await.is_err());
}

#[tokio::test]
async fn the_revocation_list_is_kept_until_the_store_changes() {
    let d = desk(&["1.0.0"]).await;
    assert!(d.served().await.is_empty());
    // A block another instance kept is seen at once.
    let kept = VersionBlock {
        id: 0,
        block: notcho_core::catalog::block(&key(9), ID, "1.0.0", "malware", 0),
        actor: d.rex.account.id.clone(),
        at: 1,
    };
    d.world.store.insert_block(&kept).await.unwrap();
    assert_eq!(d.served().await, ["1.0.0"]);
}

#[tokio::test]
async fn the_served_blocks_are_kept_until_the_store_changes() {
    // Page views and downloads don't read every block per request (NOT-551).
    let store = Arc::new(support::MemoryStore::default());
    let d = desk_in(World::with_store(store.clone()), &["1.0.0", "1.1.0"]).await;
    let newest = d.world.store.version(ID, "1.1.0").await.unwrap().unwrap();
    let reads = || store.block_reads.load(Ordering::SeqCst);
    let page = || async { d.world.listings.listing(ID).await.unwrap().versions.len() };
    let from = reads();
    assert_eq!(page().await, 2);
    assert!(d.world.listings.download(&newest.blob).await.is_ok());
    assert_eq!(page().await, 2);
    assert_eq!(reads(), from + 1);
    // An hour on, they are read again.
    d.world.clock.advance(REBUILD_SECONDS);
    assert_eq!(page().await, 2);
    assert_eq!(reads(), from + 2);
    // A block, and its lift, are seen at once.
    let block = d.block("1.1.0").await;
    assert_eq!(page().await, 1);
    let gone = d.world.listings.download(&newest.blob).await;
    assert_eq!(gone, Err(not_found()));
    d.act(&d.sam, block.id, BlockAction::Lift).await.unwrap();
    assert_eq!(page().await, 2);
    assert!(d.world.listings.download(&newest.blob).await.is_ok());
}

#[tokio::test]
async fn an_unblock_is_signed_once_when_its_block_is_lifted() {
    let d = desk(&["1.0.0"]).await;
    let block = d.block("1.0.0").await;
    // A lift the signer can't sign isn't taken: the block stays served.
    d.world.signer.down.store(true, Ordering::SeqCst);
    assert!(d.act(&d.rex, block.id, BlockAction::Lift).await.is_err());
    assert_eq!(d.served().await, ["1.0.0"]);
    d.world.signer.down.store(false, Ordering::SeqCst);
    let lifted = d.act(&d.rex, block.id, BlockAction::Lift).await.unwrap();
    // The developer sees the lift, not its unblock.
    let json = serde_json::to_value(&lifted).unwrap();
    assert_eq!(json["events"][0].as_object().unwrap().len(), 3);
    // The list is built from the stored unblock, without the signer.
    d.world.signer.down.store(true, Ordering::SeqCst);
    let [unblock] = d.unblocks().await.try_into().unwrap();
    assert!(unblock.names(&block.block));
    assert_eq!(unblock.plugin, ID);
    assert!(unblock.verify_by(&d.world.signer.public()));
}

#[tokio::test]
async fn reviewers_are_reminded_once_of_each_overdue_block() {
    let d = desk(&["1.0.0", "1.1.0", "1.2.0"]).await;
    let confirmed = d.block("1.0.0").await;
    let overdue = d.block("1.1.0").await;
    let lifted = d.block("1.2.0").await;
    d.act(&d.sam, confirmed.id, BlockAction::Confirm)
        .await
        .unwrap();
    d.act(&d.rex, lifted.id, BlockAction::Lift).await.unwrap();
    d.until(overdue.at + 86_400 - 1);
    let from = d.mail_count();
    d.unblocks().await;
    assert!(d.mailed(from).is_empty(), "not overdue yet");
    d.world.clock.advance(1);
    // Building the revocation list, which hosts fetch, reminds them: no scheduler needed.
    d.unblocks().await;
    let what = format!("{ID} 1.1.0");
    assert_eq!(
        d.mailed(from),
        [(
            REVIEWERS.to_owned(),
            format!("The block of {what} is overdue"),
            format!(
                "A reviewer blocked {what} a day ago, and no second reviewer has confirmed or \
                 lifted it yet.\n\nWhy: malware"
            ),
        )]
    );
    // Once per block, from any instance.
    d.unblocks().await;
    assert_eq!(d.mailed(from).len(), 1);
}

#[tokio::test]
async fn a_failing_database_fails_the_block_process() {
    let world = World::with_store(Arc::new(BrokenStore));
    let principal = Principal {
        account: Account {
            id: "a".to_owned(),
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
    let listings = &world.listings;
    assert!(listings.catalog().await.is_err());
    assert!(listings.revocations().await.is_err());
    assert!(listings.open_blocks(&principal).await.is_err());
    assert!(listings.blocks_of(None).await.is_err());
    let act = listings.act_on_block(&principal, ID, 1, BlockAction::Lift, "why", None);
    assert!(act.await.is_err());
    let pull = PullInput {
        reason: "why".to_owned(),
        code: None,
    };
    assert!(listings.pull(&principal, ID, "1.0.0", &pull).await.is_err());
}
