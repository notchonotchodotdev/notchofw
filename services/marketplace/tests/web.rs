//! The website (ADR 0032 Decisions 2; NOT-481) on the fakes: the public pages, sign-in, the
//! device grant's page and the developer's dashboard, as a browser sees them.
#![cfg(not(loom))]

mod support;

use std::sync::atomic::Ordering;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use notcho_marketplace::accounts::Principal;
use notcho_marketplace::community::{Action, MIN_ACCOUNT_AGE, RatingInput, TakedownInput};
use notcho_marketplace::http::api;
use notcho_marketplace::listings::{Kind, ListingInput, State};
use serde_json::json;
use support::listing_contract::{build as build_record, version as record};
use support::packages::key;
use support::{SITE, World};
use tower::ServiceExt;

const ID: &str = "com.example.focus";
const COOKIE: &str = "__Host-session";

struct Web {
    world: World,
    app: Router,
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Reply {
    fn location(&self) -> &str {
        self.headers[header::LOCATION].to_str().unwrap()
    }

    /// Every `Set-Cookie` header.
    fn cookies(&self) -> Vec<&str> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap())
            .collect()
    }

    /// The value `name` is set to.
    fn cookie(&self, name: &str) -> Option<String> {
        self.cookies().iter().find_map(|c| {
            let value = c.strip_prefix(&format!("{name}="))?;
            Some(value.split(';').next().unwrap().to_owned())
        })
    }

    fn has(&self, text: &str) -> bool {
        self.body.contains(text)
    }
}

impl Web {
    fn new() -> Self {
        Self::of(World::new())
    }

    fn of(world: World) -> Self {
        let app = api(world.community.clone());
        Self { world, app }
    }

    async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            headers,
            body: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    async fn get(&self, path: &str, cookies: &str) -> Reply {
        let mut request = Request::builder().uri(path);
        if !cookies.is_empty() {
            request = request.header(header::COOKIE, cookies);
        }
        self.send(request.body(Body::empty()).unwrap()).await
    }

    /// A form posted from the site's own page.
    async fn post(&self, path: &str, cookies: &str, form: &[(&str, &str)]) -> Reply {
        self.post_from(Some(SITE), path, cookies, form).await
    }

    async fn post_from(
        &self,
        origin: Option<&str>,
        path: &str,
        cookies: &str,
        form: &[(&str, &str)],
    ) -> Reply {
        let body: String = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form)
            .finish();
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        if !cookies.is_empty() {
            request = request.header(header::COOKIE, cookies);
        }
        self.send(request.body(Body::from(body)).unwrap()).await
    }

    /// The cookie header of `email`'s new session.
    async fn signed_in(&self, email: &str) -> String {
        format!("{COOKIE}={}", self.world.session(email).await)
    }
}

fn input(name: &str) -> ListingInput {
    ListingInput {
        kind: Kind::Both,
        name: name.to_owned(),
        summary: "Keeps you on task".to_owned(),
        description: String::new(),
        categories: vec!["focus".to_owned()],
        homepage: None,
        source: None,
        support: None,
        icon: None,
        screenshots: vec![],
    }
}

/// ada (key 1) lists `id` as `listing` with `version` published, holding `manifest`.
async fn publish(world: &World, ada: &Principal, id: &str, listing: &ListingInput, manifest: &str) {
    world.listings.put_listing(ada, id, listing).await.unwrap();
    let mut version = record(id, "1.0.0", State::Published, support::START);
    version.manifest = manifest.to_owned();
    version.blob = format!("p/{id}/1.0.0/abc.notchoplugin");
    world.store.insert_version(&version).await.unwrap();
}

// The catalog.

#[tokio::test]
async fn the_catalog_lists_published_listings_with_filters() {
    let web = Web::new();
    let ada = web.world.publisher("ada@example.com", &key(1)).await;
    publish(&web.world, &ada, ID, &input("Focus"), "{}").await;
    let mut zen = input("Zen");
    zen.kind = Kind::Plugin;
    publish(&web.world, &ada, "com.example.zen", &zen, "{}").await;
    let mut alarm = input("Alarm");
    alarm.kind = Kind::App;
    alarm.categories = vec!["timers".to_owned()];
    publish(&web.world, &ada, "com.example.alarm", &alarm, "{}").await;

    let page = web.get("/", "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert_eq!(
        page.headers[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
    assert!(page.has(r#"<a href="/listings/com.example.focus">Focus</a>"#));
    assert!(page.has(r#"<a href="/listings/com.example.alarm">Alarm</a>"#));
    assert!(page.has("Keeps you on task"));
    assert!(page.has(r#"Alarm</a> <span class="kind">App</span>"#));
    assert!(page.has(r#"Focus</a> <span class="kind">Plugin and app</span>"#));
    assert!(page.has(r#"Zen</a> <span class="kind">Plugin</span>"#));
    // A real form, with labels.
    assert!(page.has(r#"<label for="kind">"#));
    assert!(page.has(r#"<label for="category">"#));
    assert!(!page.has("Next page"));
    assert!(!page.has("Previous page"));

    let plugins = web.get("/?kind=plugin&category=", "").await;
    assert!(plugins.has("Focus"));
    assert!(!plugins.has("Alarm"));
    assert!(plugins.has(r#"<option value="plugin" selected>"#));
    let timers = web.get("/?kind=&category=timers", "").await;
    assert!(timers.has("Alarm"));
    assert!(!timers.has(">Focus<"));
    assert!(timers.has(r#"value="timers""#));

    let none = web.get("/?category=none", "").await;
    assert!(none.has("Nothing found."));
}

#[tokio::test]
async fn the_catalog_pages_by_fifty() {
    let web = Web::new();
    let ada = web.world.publisher("ada@example.com", &key(1)).await;
    for n in 0..51 {
        let id = format!("com.example.l{n:02}");
        publish(&web.world, &ada, &id, &input(&format!("L{n:02}")), "{}").await;
    }
    let first = web.get("/?category=focus", "").await;
    assert!(first.has(r#"<a href="/?category=focus&amp;page=2">Next page</a>"#));
    assert!(!first.has("Previous page"));
    let second = web.get("/?category=focus&page=2", "").await;
    assert!(second.has("L50"));
    assert!(second.has(r#"<a href="/?category=focus&amp;page=1">Previous page</a>"#));
    assert!(!second.has("Next page"));
    let plugins = web.get("/?kind=plugin&page=2", "").await;
    assert!(plugins.has(r#"<a href="/?kind=plugin&amp;page=1">Previous page</a>"#));
}

#[tokio::test]
async fn a_catalog_query_that_does_not_read_is_a_bad_request() {
    let web = Web::new();
    for path in [
        "/?page=0",
        "/?page=x",
        "/?kind=widget",
        "/?kind=app&kind=plugin",
    ] {
        let page = web.get(path, "").await;
        assert_eq!(page.status, StatusCode::BAD_REQUEST, "{path}");
        assert!(page.has("<h1>Something went wrong</h1>"), "{path}");
    }
}

// A listing's page.

#[tokio::test]
async fn a_listing_page_shows_what_a_user_needs_to_choose() {
    let web = Web::new();
    let ada = web.world.publisher("ada@example.com", &key(1)).await;
    web.world
        .market
        .update_profile(
            &web.world
                .principal(&web.world.session("ada@example.com").await)
                .await,
            &notcho_marketplace::accounts::ProfileChange {
                display_name: Some("Ada".to_owned()),
                website: None,
            },
        )
        .await
        .unwrap();
    web.world
        .verify_domain(&ada.account.id, "example.com")
        .await;
    let mut listing = input("Focus");
    listing.description = "First <b>part</b>.\n\nSecond part.".to_owned();
    listing.icon = Some("https://example.com/icon.png".to_owned());
    listing.screenshots = vec![
        "https://example.com/1.png".to_owned(),
        "https://example.com/2.png".to_owned(),
    ];
    listing.homepage = Some("https://example.com".to_owned());
    listing.source = Some("https://example.com/src".to_owned());
    listing.support = Some("https://example.com/help".to_owned());
    let manifest = json!({
        "permissions": ["notch.alert", "storage", "network", "clipboard.read", "clipboard.write", "openUrl", "future.thing"],
        "network": { "hosts": ["api.example.com", "cdn.example.com"] }
    });
    publish(&web.world, &ada, ID, &listing, &manifest.to_string()).await;
    let mut build = build_record(ID, "1.0.0", "macos");
    build.state = State::Published;
    build.blob = format!("a/{ID}/1.0.0/macos/Focus.dmg");
    web.world.store.insert_build(&build).await.unwrap();

    let page = web.get(&format!("/listings/{ID}"), "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.has("<title>Focus · notcho marketplace</title>"));
    assert!(page.has("<h1>Focus</h1>"));
    assert!(page.has(r#"<img class="icon" src="https://example.com/icon.png" alt="">"#));
    // Text is escaped, and paragraphs kept.
    assert!(page.has("<p>First &lt;b&gt;part&lt;/b&gt;.</p>\n<p>Second part.</p>"));
    assert!(page.has(
        r#"<img src="https://example.com/2.png" alt="Screenshot 2 of Focus" loading="lazy">"#
    ));
    assert!(page.has("By Ada"));
    assert!(page.has("Verified domain: example.com"));
    // Permissions in plain words.
    for words in [
        "Show alerts in the notch",
        "Keep its own data",
        "Use the network: api.example.com, cdn.example.com",
        "Read the clipboard",
        "Write to the clipboard",
        "Open links",
        "future.thing",
    ] {
        assert!(page.has(&format!("<li>{words}</li>")), "{words}");
    }
    assert!(page.has(&format!(
        r#"<a href="{SITE}/p/{ID}/1.0.0/abc.notchoplugin">Download for notcho</a>"#
    )));
    assert!(page.has(&format!(
        r#"<a href="{SITE}/a/{ID}/1.0.0/macos/Focus.dmg">Download the macOS app (Focus.dmg)</a>"#
    )));
    assert!(page.has("<li>1.0.0</li>"));
    assert!(page.has(r#"<a href="https://example.com/src">Source</a>"#));
    assert!(page.has(r#"<a href="https://example.com/help">Support</a>"#));
    assert!(page.has(r#"<a href="https://example.com">Website</a>"#));
    assert!(page.has("No ratings yet."));
}

#[tokio::test]
async fn a_listing_page_says_what_it_lacks() {
    let web = Web::new();
    let ada = web.world.publisher("ada@example.com", &key(1)).await;
    web.world
        .listings
        .put_listing(&ada, ID, &input("Focus"))
        .await
        .unwrap();
    let page = web.get(&format!("/listings/{ID}"), "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.has("No version is published yet."));
    assert!(page.has("No reviews yet."));
    assert!(!page.has("<h2>Versions</h2>"));
    assert!(!page.has("<h2>Links</h2>"));
    assert!(page.has("By an unnamed developer"));
    assert!(!page.has("Verified domain"));
    assert!(!page.has("Download"));

    publish(&web.world, &ada, "com.example.bare", &input("Bare"), "{}").await;
    let bare = web.get("/listings/com.example.bare", "").await;
    assert!(bare.has("It asks for no permissions."));
    // A build that isn't published isn't offered.
    web.world
        .store
        .insert_build(&build_record("com.example.bare", "1.0.0", "linux"))
        .await
        .unwrap();
    let bare = web.get("/listings/com.example.bare", "").await;
    assert!(!bare.has("Linux app"));
}

#[tokio::test]
async fn a_listing_page_shows_its_rating_and_pages_its_reviews() {
    let web = Web::new();
    let ada = web.world.publisher("ada@example.com", &key(1)).await;
    publish(&web.world, &ada, ID, &input("Focus"), "{}").await;
    let mut raters = Vec::new();
    for n in 0..21 {
        // Past the 20 sign-in links an hour from one address.
        web.world.clock.advance(200);
        let token = web.world.session(&format!("u{n}@example.com")).await;
        raters.push(web.world.principal(&token).await);
    }
    web.world.clock.advance(MIN_ACCOUNT_AGE);
    for (n, rater) in raters.iter().enumerate() {
        let rating = RatingInput {
            stars: if n == 0 { 5 } else { 4 },
            text: format!("Review <{n}>"),
        };
        web.world.community.rate(rater, ID, &rating).await.unwrap();
        web.world.clock.advance(1);
    }
    let review = web.world.community.reviews(ID, Some(1)).await.unwrap()[0].clone();
    let ada = web.world.session("ada@example.com").await;
    let ada = web.world.principal(&ada).await;
    web.world
        .community
        .reply(&ada, ID, &review.id, "Thanks <3")
        .await
        .unwrap();

    let page = web.get(&format!("/listings/{ID}"), "").await;
    assert!(page.has("Rated 4.0 out of 5 stars. Ratings: 21."));
    assert!(page.has("Review &lt;20&gt;"));
    assert!(page.has("4 out of 5 stars"));
    assert!(page.has("Reply from the developer: Thanks &lt;3"));
    assert!(page.has("Anonymous"));
    assert!(page.has(&format!(
        r#"<a href="/listings/{ID}?page=2">More reviews</a>"#
    )));
    assert!(!page.has("Review &lt;0&gt;"));
    let second = web.get(&format!("/listings/{ID}?page=2"), "").await;
    assert!(second.has("Review &lt;0&gt;"));
    assert!(second.has("5 out of 5 stars"));
    assert!(!second.has("More reviews"));
    assert_eq!(
        web.get(&format!("/listings/{ID}?page=0"), "").await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        web.get(&format!("/listings/{ID}?page=x"), "").await.status,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn an_unknown_or_delisted_listing_is_not_found() {
    let web = Web::new();
    let page = web.get("/listings/com.example.none", "").await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);
    assert!(page.has("not found"));

    let ada = web.world.publisher("ada@example.com", &key(1)).await;
    publish(&web.world, &ada, ID, &input("Focus"), "{}").await;
    let rex = web.world.reviewer("rex@example.com").await;
    let takedown = TakedownInput {
        action: Action::Delist,
        listing: ID.to_owned(),
        review: None,
        reason: "Spam".to_owned(),
        code: web.world.fresh_code(&rex).await,
    };
    web.world
        .community
        .take_down(&rex, &takedown)
        .await
        .unwrap();
    let page = web.get(&format!("/listings/{ID}"), "").await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn pages_carry_the_security_headers_and_the_stylesheet() {
    let web = Web::new();
    let page = web.get("/", "").await;
    let csp = page.headers[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap();
    for rule in [
        "default-src 'none'",
        "style-src 'self'",
        "img-src https:",
        "form-action 'self'",
        "frame-ancestors 'none'",
        "base-uri 'none'",
    ] {
        assert!(csp.contains(rule), "{rule}");
    }
    assert_eq!(page.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(page.headers[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(page.headers[header::CACHE_CONTROL], "no-store");
    assert!(page.has(r#"<html lang="en">"#));
    assert!(page.has(r#"<link rel="stylesheet" href="/style.css">"#));
    assert!(page.has(r##"<a class="skip" href="#main">Skip to content</a>"##));
    assert!(page.has(r#"<main id="main">"#));

    let css = web.get("/style.css", "").await;
    assert_eq!(css.status, StatusCode::OK);
    assert_eq!(css.headers[header::CONTENT_TYPE], "text/css; charset=utf-8");
    assert!(css.has(":root"));
    assert!(css.has("--accent"));
}

// Sign-in.

#[tokio::test]
async fn the_sign_in_page_offers_email_and_github() {
    let web = Web::new();
    let page = web.get("/sign-in", "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.has(r#"<form method="post" action="/sign-in/email">"#));
    assert!(page.has(r#"<label for="email">Email</label>"#));
    assert!(
        page.has(r#"<input id="email" name="email" type="email" autocomplete="email" required>"#)
    );
    assert!(page.has(r#"<a href="/sign-in/github">Sign in with GitHub</a>"#));
}

#[tokio::test]
async fn an_emailed_link_signs_in_only_when_its_page_is_submitted() {
    let web = Web::new();
    let sent = web
        .post("/sign-in/email", "", &[("email", "ada@example.com")])
        .await;
    assert_eq!(sent.status, StatusCode::OK);
    assert!(sent.has("Check your email"));
    let link = web.world.mailer.last_link();
    assert!(link.starts_with(&format!("{SITE}/sign-in?token=")));
    let token = web.world.mailer.last_token();

    // Opening the link (as a mail scanner does) doesn't use it up.
    let page = web.get(&format!("/sign-in?token={token}"), "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.has(r#"<form method="post" action="/sign-in">"#));
    assert!(page.has(&format!(
        r#"<input type="hidden" name="token" value="{token}">"#
    )));
    assert!(page.has(r#"<button type="submit">Sign in</button>"#));
    let page = web.get("/sign-in?token=%22%3E%3Cscript%3E", "").await;
    assert!(page.has(r#"value="&quot;&gt;&lt;script&gt;""#));

    let signed = web.post("/sign-in", "", &[("token", &token)]).await;
    assert_eq!(signed.status, StatusCode::SEE_OTHER);
    assert_eq!(signed.location(), "/account");
    let cookie = signed.cookies()[0].to_owned();
    assert!(cookie.starts_with(&format!("{COOKIE}=nmk_")));
    for attribute in [
        "Path=/",
        "Secure",
        "HttpOnly",
        "SameSite=Lax",
        "Max-Age=2592000",
    ] {
        assert!(cookie.contains(&format!("; {attribute}")), "{attribute}");
    }
    let session = signed.cookie(COOKIE).unwrap();
    assert!(web.world.market.authenticate(&session).await.is_ok());

    // A link works once.
    let again = web.post("/sign-in", "", &[("token", &token)]).await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
    assert!(again.has("that link or code is unknown, used or expired"));
    assert!(again.cookies().is_empty());
}

#[tokio::test]
async fn asking_for_a_link_reports_what_went_wrong() {
    let web = Web::new();
    let bad = web.post("/sign-in/email", "", &[("email", "nope")]).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert!(bad.has("that isn&#39;t an email address"));
    let missing = web.post("/sign-in/email", "", &[]).await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST);
    for _ in 0..5 {
        web.post("/sign-in/email", "", &[("email", "ada@example.com")])
            .await;
    }
    let limited = web
        .post("/sign-in/email", "", &[("email", "ada@example.com")])
        .await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    web.world.mailer.down.store(true, Ordering::SeqCst);
    let down = web
        .post("/sign-in/email", "", &[("email", "bob@example.com")])
        .await;
    assert_eq!(down.status, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn a_form_posted_from_another_site_is_refused() {
    let web = Web::new();
    for origin in [None, Some("https://evil.example"), Some("null")] {
        let reply = web
            .post_from(
                origin,
                "/sign-in/email",
                "",
                &[("email", "ada@example.com")],
            )
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{origin:?}");
        assert!(reply.has("This form came from another site."));
    }
    assert!(web.world.mailer.sent.lock().unwrap().is_empty());
    // The API's own writes don't take cookies, so they aren't checked.
    let (status, _) = support::api::Api::of(World::new())
        .call(
            Method::POST,
            "/v1/auth/email",
            None,
            Body::from(json!({ "email": "ada@example.com" }).to_string()),
        )
        .await;
    assert_ne!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn github_sign_in_is_tied_to_the_browser_that_started_it() {
    let web = Web::new();
    web.world
        .github
        .add("code-1", 7, "ada", Some("ada@example.com"));
    let start = web.get("/sign-in/github", "").await;
    assert_eq!(start.status, StatusCode::SEE_OTHER);
    assert!(
        start
            .location()
            .starts_with("https://github.test/authorize?state=")
    );
    let state = start.location().split_once("state=").unwrap().1.to_owned();
    assert_eq!(
        start.cookie("__Host-github").as_deref(),
        Some(state.as_str())
    );
    let set = start.cookies()[0];
    assert!(
        set.contains("; HttpOnly") && set.contains("; Secure") && set.contains("; Max-Age=600")
    );

    // Another browser (no cookie, or another one) can't finish it.
    let callback = format!("/sign-in/github/callback?code=code-1&state={state}");
    let stranger = web.get(&callback, "").await;
    assert_eq!(stranger.status, StatusCode::BAD_REQUEST);
    assert!(stranger.has("Start signing in again from this browser."));
    let other = web.get(&callback, "__Host-github=other").await;
    assert_eq!(other.status, StatusCode::BAD_REQUEST);

    let done = web
        .get(&callback, &format!("theme=dark; __Host-github={state}"))
        .await;
    assert_eq!(done.status, StatusCode::SEE_OTHER);
    assert_eq!(done.location(), "/account");
    let session = done.cookie(COOKIE).unwrap();
    let principal = web.world.market.authenticate(&session).await.unwrap();
    assert_eq!(principal.account.github_login.as_deref(), Some("ada"));
    assert!(
        done.cookies()
            .iter()
            .any(|c| c.starts_with("__Host-github=;") && c.contains("Max-Age=0"))
    );
}

#[tokio::test]
async fn a_github_callback_that_fails_says_why() {
    let web = Web::new();
    let missing = web.get("/sign-in/github/callback?code=x", "").await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST);
    let start = web.get("/sign-in/github", "").await;
    let state = start.location().split_once("state=").unwrap().1.to_owned();
    // GitHub doesn't know the code.
    let failed = web
        .get(
            &format!("/sign-in/github/callback?code=bad&state={state}"),
            &format!("__Host-github={state}"),
        )
        .await;
    assert_eq!(failed.status, StatusCode::BAD_GATEWAY);
    assert!(failed.cookie(COOKIE).is_none());
}

#[tokio::test]
async fn signing_out_ends_the_session_and_clears_the_cookie() {
    let web = Web::new();
    let cookie = web.signed_in("ada@example.com").await;
    let out = web.post("/sign-out", &cookie, &[]).await;
    assert_eq!(out.status, StatusCode::SEE_OTHER);
    assert_eq!(out.location(), "/");
    assert!(out.cookies()[0].starts_with(&format!("{COOKIE}=;")));
    assert!(out.cookies()[0].contains("Max-Age=0"));
    let token = cookie.split_once('=').unwrap().1;
    assert!(web.world.market.authenticate(token).await.is_err());
    // Without a session there's nothing to end.
    let again = web.post("/sign-out", &cookie, &[]).await;
    assert_eq!(again.status, StatusCode::SEE_OTHER);
    assert_eq!(again.location(), "/sign-in");
}

// The dashboard.

#[tokio::test]
async fn account_pages_send_strangers_to_sign_in() {
    let web = Web::new();
    for cookie in ["", "__Host-session=nmk_unknown", "other=1"] {
        let page = web.get("/account", cookie).await;
        assert_eq!(page.status, StatusCode::SEE_OTHER, "{cookie}");
        assert_eq!(page.location(), "/sign-in");
    }
    let cookie = web.signed_in("ada@example.com").await;
    web.world.clock.advance(30 * 86_400);
    assert_eq!(
        web.get("/account", &cookie).await.status,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        web.get("/device", "").await.location(),
        "/sign-in",
        "the device page needs a session"
    );
}

#[tokio::test]
async fn an_api_token_is_not_a_browser_session() {
    let web = Web::new();
    let token = web.world.publisher_token("ada@example.com", &key(1)).await;
    let page = web.get("/account", &format!("{COOKIE}={token}")).await;
    assert_eq!(page.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_dashboard_shows_the_developers_listings_and_review_states() {
    let web = Web::new();
    let ada = web.world.publisher("ada@example.com", &key(1)).await;
    publish(&web.world, &ada, ID, &input("Focus"), "{}").await;
    let mut rejected = record(ID, "1.1.0", State::Rejected, support::START + 1);
    rejected.reason = Some("Crashes <on start>".to_owned());
    web.world.store.insert_version(&rejected).await.unwrap();
    let mut build = build_record(ID, "1.1.0", "windows");
    build.state = State::InReview;
    web.world.store.insert_build(&build).await.unwrap();
    let linux = build_record(ID, "1.1.0", "linux");
    web.world.store.insert_build(&linux).await.unwrap();
    web.world
        .listings
        .put_listing(&ada, "com.example.draft", &input("Draft"))
        .await
        .unwrap();

    let cookie = web.signed_in("ada@example.com").await;
    let page = web.get("/account", &cookie).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.has("ada@example.com"));
    assert!(page.has(r#"<h3><a href="/listings/com.example.draft">Draft</a></h3>"#));
    assert!(page.has("No versions uploaded yet."));
    assert!(page.has("<td>1.1.0</td><td>rejected</td><td>Crashes &lt;on start&gt;</td>"));
    assert!(page.has("<td>1.0.0</td><td>published</td><td></td>"));
    assert!(page.has("<td>1.1.0 for Windows (Focus.dmg)</td><td>in review</td><td></td>"));
    assert!(page.has("<td>1.1.0 for Linux (Focus.dmg)</td><td>pending</td><td></td>"));
    assert!(page.has("Two-factor sign-in (TOTP) is on."));
    assert!(page.has(r#"<form method="post" action="/sign-out">"#));
}

#[tokio::test]
async fn a_new_account_sees_how_to_start() {
    let web = Web::new();
    let cookie = web.signed_in("bob@example.com").await;
    let page = web.get("/account", &cookie).await;
    assert!(page.has("You have no listings yet."));
    assert!(page.has(r#"<form method="post" action="/account/totp">"#));
    assert!(page.has("No API tokens."));
    // Tokens need TOTP first.
    assert!(!page.has(r#"action="/account/tokens""#));
}

#[tokio::test]
async fn setting_up_totp_shows_the_secret_then_confirms_a_code() {
    let web = Web::new();
    let cookie = web.signed_in("bob@example.com").await;
    let setup = web.post("/account/totp", &cookie, &[]).await;
    assert_eq!(setup.status, StatusCode::OK);
    let secret = setup
        .body
        .split_once("<code class=\"secret\">")
        .unwrap()
        .1
        .split_once("</code>")
        .unwrap()
        .0
        .to_owned();
    assert!(setup.has(r#"<a href="otpauth://totp/"#));
    assert!(setup.has(r#"<form method="post" action="/account/totp/confirm">"#));
    assert!(setup.has(r#"inputmode="numeric" autocomplete="one-time-code""#));

    let wrong = web
        .post("/account/totp/confirm", &cookie, &[("code", "000000")])
        .await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
    assert!(wrong.has("that one-time code doesn&#39;t match"));
    let secret = data_encoding::BASE32_NOPAD
        .decode(secret.as_bytes())
        .unwrap();
    let code = web.world.code(&secret);
    let done = web
        .post("/account/totp/confirm", &cookie, &[("code", &code)])
        .await;
    // The recovery codes are shown this once.
    assert_eq!(done.status, StatusCode::OK);
    assert!(done.has("<h1>Save your recovery codes</h1>"));
    assert_eq!(done.body.matches("<li><code>").count(), 10);
    assert!(done.has(r#"<a href="/account">"#));
    assert!(
        web.get("/account", &cookie)
            .await
            .has("Two-factor sign-in (TOTP) is on.")
    );
    let again = web.post("/account/totp", &cookie, &[]).await;
    assert_eq!(again.status, StatusCode::CONFLICT);
}

/// The recovery codes a page lists.
fn listed_codes(reply: &Reply) -> Vec<String> {
    reply
        .body
        .split("<li><code>")
        .skip(1)
        .map(|rest| rest.split_once("</code>").unwrap().0.to_owned())
        .collect()
}

#[tokio::test]
async fn recovery_codes_are_replaced_with_a_totp_code_and_one_turns_totp_off() {
    let web = Web::new();
    let (session, secret, old) = web.world.developer_with_codes("ada@example.com").await;
    let cookie = format!("{COOKIE}={session}");
    let page = web.get("/account", &cookie).await;
    assert!(page.has(r#"<form method="post" action="/account/totp/recovery">"#));
    assert!(page.has(r#"<form method="post" action="/account/totp/reset">"#));
    assert!(page.has(r#"<label for="recovery-totp">"#));
    assert!(page.has(r#"<input id="recovery-totp" name="code""#));
    assert!(page.has(r#"<label for="recovery-code">Recovery code</label>"#));
    assert!(
        page.has(r#"<input id="recovery-code" name="recovery_code" autocomplete="off" required>"#)
    );
    // Each id is used once on the page.
    assert_eq!(page.body.matches(r#"id="code""#).count(), 1);

    let wrong = web
        .post("/account/totp/recovery", &cookie, &[("code", "000000")])
        .await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
    let made = web
        .post(
            "/account/totp/recovery",
            &cookie,
            &[("code", &web.world.code(&secret))],
        )
        .await;
    assert_eq!(made.status, StatusCode::OK);
    assert!(made.has("<h1>Save your recovery codes</h1>"));
    let new = listed_codes(&made);
    assert_eq!(new.len(), 10);
    assert!(new.iter().all(|c| !old.contains(c)));

    let stale = web
        .post(
            "/account/totp/reset",
            &cookie,
            &[("recovery_code", &old[0])],
        )
        .await;
    assert_eq!(stale.status, StatusCode::BAD_REQUEST);
    let reset = web
        .post(
            "/account/totp/reset",
            &cookie,
            &[("recovery_code", &new[0])],
        )
        .await;
    assert_eq!(reset.status, StatusCode::SEE_OTHER);
    assert_eq!(reset.location(), "/account");
    let page = web.get("/account", &cookie).await;
    assert!(page.has(r#"<form method="post" action="/account/totp">"#));
    assert!(!page.has("/account/totp/reset"));
}

#[tokio::test]
async fn api_tokens_are_made_shown_once_and_revoked() {
    let web = Web::new();
    let (session, secret) = web.world.developer("ada@example.com").await;
    let cookie = format!("{COOKIE}={session}");
    let page = web.get("/account", &cookie).await;
    assert!(page.has(r#"<form method="post" action="/account/tokens">"#));
    assert!(page.has(r#"<input id="scopes" name="scopes" value="publish:*" required>"#));

    let code = web.world.code(&secret);
    let made = web
        .post(
            "/account/tokens",
            &cookie,
            &[
                ("label", "CI <main>"),
                (
                    "scopes",
                    "publish:com.example.focus publish:com.example.zen",
                ),
                ("code", &code),
            ],
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED);
    assert!(made.has("it is shown only this once"));
    let token = made
        .body
        .split_once("<code class=\"secret\">")
        .unwrap()
        .1
        .split_once("</code>")
        .unwrap()
        .0;
    let principal = web.world.market.authenticate(token).await.unwrap();
    assert_eq!(
        principal.token.scopes,
        ["publish:com.example.focus", "publish:com.example.zen"]
    );

    let page = web.get("/account", &cookie).await;
    assert!(
        page.has(
            "<td>CI &lt;main&gt;</td><td>publish:com.example.focus publish:com.example.zen</td>"
        )
    );
    let id = principal.token.id;
    assert!(page.has(&format!(
        r#"<form method="post" action="/account/tokens/{id}/revoke">"#
    )));

    // A code is needed, and used once.
    let reused = web
        .post(
            "/account/tokens",
            &cookie,
            &[("label", "x"), ("scopes", "publish:*"), ("code", &code)],
        )
        .await;
    assert_eq!(reused.status, StatusCode::BAD_REQUEST);

    let revoked = web
        .post(&format!("/account/tokens/{id}/revoke"), &cookie, &[])
        .await;
    assert_eq!(revoked.status, StatusCode::SEE_OTHER);
    assert_eq!(revoked.location(), "/account");
    assert!(web.world.market.authenticate(token).await.is_err());
    let gone = web
        .post(&format!("/account/tokens/{id}/revoke"), &cookie, &[])
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn writes_from_the_website_count_against_the_session_limit() {
    let web = Web::new();
    let cookie = web.signed_in("ada@example.com").await;
    let mut seen = Vec::new();
    for _ in 0..61 {
        let reply = web.post("/account/tokens/none/revoke", &cookie, &[]).await;
        seen.push(reply.status);
    }
    assert_eq!(seen[59], StatusCode::NOT_FOUND);
    assert_eq!(seen[60], StatusCode::TOO_MANY_REQUESTS);
}

// The device grant's page.

#[tokio::test]
async fn the_device_page_approves_a_cli_sign_in_with_a_totp_code() {
    let web = Web::new();
    let started = web
        .world
        .market
        .start_device("notcho-cli", "publish:*", support::IP)
        .await
        .unwrap();
    assert_eq!(started.verification_uri, format!("{SITE}/device"));
    let (session, secret) = web.world.developer("ada@example.com").await;
    let cookie = format!("{COOKIE}={session}");

    // The link's code isn't filled in: the developer types the one notcho login shows (RFC 8628
    // §5.4). The page shows what the link's request asks for and how long ago it started.
    let link = format!("/device?code={}", started.user_code.to_lowercase());
    let page = web.get(&link, &cookie).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.has(r#"<input id="user_code" name="user_code" autocomplete="off" required>"#));
    assert!(!page.has(&started.user_code));
    assert!(page.has(
        "<p>The link you opened is for a sign-in of notcho login that asks for publish:* and \
         started less than a minute ago. If you didn't just run notcho login yourself, close \
         this page.</p>"
    ));
    // The first step takes the code only: approving comes once its request is shown.
    assert!(page.has(r#"<button type="submit">Continue</button>"#));
    assert!(!page.has(r#"name="decision""#));
    assert!(!page.has(r#"name="code""#));
    web.world.clock.advance(60);
    assert!(web.get(&link, &cookie).await.has("started 1 minute ago."));
    web.world.clock.advance(70);
    assert!(web.get(&link, &cookie).await.has("started 2 minutes ago."));
    // Without a code, or with one that names no waiting request, there's nothing to show.
    for path in ["/device", "/device?code=ABCD-EFGH"] {
        let blank = web.get(path, &cookie).await;
        assert_eq!(blank.status, StatusCode::OK);
        assert!(blank.has(r#"name="user_code" autocomplete"#));
        assert!(!blank.has("The link you opened"), "{path}");
    }

    // A typed code (in any case) shows its request's scopes and age before the TOTP step, for a
    // developer who didn't come from a link too (NOT-551).
    let typed = started.user_code.to_lowercase();
    let shown = web.post("/device", &cookie, &[("user_code", &typed)]).await;
    assert_eq!(shown.status, StatusCode::OK);
    assert!(shown.has(
        "<p>This sign-in of notcho login asks for publish:* and started 2 minutes ago. If you \
         didn't just run notcho login yourself, deny it.</p>"
    ));
    assert!(shown.has(&format!(
        r#"<input type="hidden" name="user_code" value="{typed}">"#
    )));
    assert!(shown.has(r#"<input id="code" name="code" inputmode="numeric""#));
    assert!(shown.has(r#"<button type="submit" name="decision" value="approve">"#));
    assert!(shown.has(r#"<button type="submit" name="decision" value="deny">"#));
    // What was typed goes back escaped; a code that names no waiting request shows nothing.
    let odd = format!("{typed}\"<>");
    let shown = web.post("/device", &cookie, &[("user_code", &odd)]).await;
    assert!(shown.has(&format!(r#"value="{typed}&quot;&lt;&gt;">"#)));
    let unknown = web
        .post("/device", &cookie, &[("user_code", "ABCD-EFGH")])
        .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    // Its form, like every post, is taken only from the site's own origin.
    let foreign = web
        .post_from(
            Some("https://evil.example"),
            "/device",
            &cookie,
            &[("user_code", &typed)],
        )
        .await;
    assert_eq!(foreign.status, StatusCode::FORBIDDEN);

    let code = web.world.code(&secret);
    let approved = web
        .post(
            "/device",
            &cookie,
            &[
                ("user_code", &started.user_code),
                ("code", &code),
                ("decision", "approve"),
            ],
        )
        .await;
    assert_eq!(approved.status, StatusCode::OK);
    assert!(approved.has("notcho login is signed in. You can close this page."));
    web.world.clock.advance(5);
    let issued = web
        .world
        .market
        .poll_device(
            "notcho-cli",
            notcho_marketplace::accounts::DEVICE_GRANT,
            &started.device_code,
        )
        .await
        .unwrap();
    assert_eq!(issued.scope, "publish:*");
    // A decided request isn't shown.
    assert!(!web.get(&link, &cookie).await.has("The link you opened"));

    // A code is decided once.
    let again = web
        .post(
            "/device",
            &cookie,
            &[("user_code", &started.user_code), ("decision", "deny")],
        )
        .await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_device_page_denies_without_a_code() {
    let web = Web::new();
    let started = web
        .world
        .market
        .start_device("notcho-cli", "publish:*", support::IP)
        .await
        .unwrap();
    let cookie = web.signed_in("bob@example.com").await;
    let denied = web
        .post(
            "/device",
            &cookie,
            &[
                ("user_code", &started.user_code.to_lowercase()),
                ("decision", "deny"),
            ],
        )
        .await;
    assert_eq!(denied.status, StatusCode::OK);
    assert!(denied.has("notcho login was denied."));
    // Approving needs TOTP on the account.
    let next = web
        .world
        .market
        .start_device("notcho-cli", "publish:*", support::IP)
        .await
        .unwrap();
    let refused = web
        .post(
            "/device",
            &cookie,
            &[("user_code", &next.user_code), ("decision", "approve")],
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let unknown = web
        .post(
            "/device",
            &cookie,
            &[("user_code", &next.user_code), ("decision", "maybe")],
        )
        .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_broken_store_shows_an_error_page() {
    let web = Web::of(World::with_store(std::sync::Arc::new(support::BrokenStore)));
    let page = web.get("/", "").await;
    assert_eq!(page.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(page.has("the marketplace failed; try again"));
    let page = web.get(&format!("/listings/{ID}"), "").await;
    assert_eq!(page.status, StatusCode::INTERNAL_SERVER_ERROR);
    let page = web.get("/account", "__Host-session=nmk_x").await;
    assert_eq!(page.status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn a_signed_in_form_from_another_site_is_refused() {
    let web = Web::new();
    let (session, secret) = web.world.developer("ada@example.com").await;
    let cookie = format!("{COOKIE}={session}");
    let code = web.world.code(&secret);
    for origin in [None, Some("https://evil.example"), Some("null")] {
        let reply = web
            .post_from(
                origin,
                "/account/tokens",
                &cookie,
                &[("label", "CI"), ("scopes", "publish:*"), ("code", &code)],
            )
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{origin:?}");
        assert!(reply.has("This form came from another site."));
    }
    // Nothing was made: the account page lists no token.
    let page = web.get("/account", &cookie).await;
    assert!(!page.has("CI"));
}

#[tokio::test]
async fn signing_in_returns_to_the_page_that_asked_for_it() {
    // NOT-540: a page behind sign-in (the restore and buy pages too) keeps where the browser was
    // in a cookie, and signing in by a link or GitHub goes back there.
    let web = Web::new();
    let asked = web.get("/device?code=ABCD-EFGH", "").await;
    assert_eq!(asked.location(), "/sign-in");
    let back = asked.cookie("__Host-back").unwrap();
    assert_eq!(back, "/device?code=ABCD-EFGH");
    let set = asked.cookies()[0];
    for attribute in [
        "Path=/",
        "Secure",
        "HttpOnly",
        "SameSite=Lax",
        "Max-Age=900",
    ] {
        assert!(set.contains(&format!("; {attribute}")), "{attribute}");
    }
    let cleared = |reply: &Reply| {
        (reply.cookies().iter()).any(|c| c.starts_with("__Host-back=;") && c.contains("Max-Age=0"))
    };
    web.post("/sign-in/email", "", &[("email", "ada@example.com")])
        .await;
    let token = web.world.mailer.last_token();
    let cookies = format!("__Host-back={back}");
    let signed = web.post("/sign-in", &cookies, &[("token", &token)]).await;
    assert_eq!(signed.location(), back);
    assert!(cleared(&signed));
    // GitHub: the cookie rides beside the OAuth state's.
    web.world
        .github
        .add("code-1", 7, "ada", Some("ada@example.com"));
    let start = web.get("/sign-in/github", "").await;
    let state = start.location().split_once("state=").unwrap().1.to_owned();
    let callback = format!("/sign-in/github/callback?code=code-1&state={state}");
    let done = web
        .get(&callback, &format!("__Host-github={state}; {cookies}"))
        .await;
    assert_eq!(done.location(), back);
    assert!(cleared(&done));
}

#[tokio::test]
async fn signing_in_never_returns_off_the_site() {
    let web = Web::new();
    let long = format!("/{}", "a".repeat(512));
    let odd = [
        "https://evil.example/",
        "//evil.example",
        "/\\evil.example",
        "/%2F%2Fevil.example",
        "/%5Cevil.example",
        "evil.example",
        "/a b",
        "/a\"b",
        "",
        long.as_str(),
    ];
    for (n, back) in odd.into_iter().enumerate() {
        let email = format!("user{n}@example.com");
        let ip = format!("198.51.100.{n}");
        web.world.market.request_sign_in(&email, &ip).await.unwrap();
        let token = web.world.mailer.last_token();
        let cookies = format!("__Host-back={back}");
        let signed = web.post("/sign-in", &cookies, &[("token", &token)]).await;
        assert_eq!(signed.location(), "/account", "{back:?}");
    }
    // 512 bytes is the most it returns to.
    let longest = format!("/{}", "a".repeat(511));
    let ip = "203.0.113.9";
    web.world
        .market
        .request_sign_in("max@example.com", ip)
        .await
        .unwrap();
    let token = web.world.mailer.last_token();
    let cookies = format!("__Host-back={longest}");
    let signed = web.post("/sign-in", &cookies, &[("token", &token)]).await;
    assert_eq!(signed.location(), longest);
    // An address that can't be returned to keeps nothing; neither does a form.
    let asked = web.get("/device?code=%2F%2Fevil", "").await;
    assert_eq!(asked.location(), "/sign-in");
    assert_eq!(asked.cookie("__Host-back"), None);
    let posted = web.post("/account/tokens", "", &[("name", "ci")]).await;
    assert_eq!(posted.status, StatusCode::SEE_OTHER);
    assert_eq!(posted.cookie("__Host-back"), None);
}

#[tokio::test]
async fn the_device_page_shows_an_account_20_requests_an_hour() {
    let web = Web::new();
    let started = web
        .world
        .market
        .start_device("notcho-cli", "publish:*", support::IP)
        .await
        .unwrap();
    let cookie = web.signed_in("ada@example.com").await;
    let link = format!("/device?code={}", started.user_code);
    let typed = [("user_code", started.user_code.as_str())];
    // The link and the typed code each look a code up; the bare page doesn't.
    for _ in 0..10 {
        assert!(web.get(&link, &cookie).await.has("publish:*"));
        assert!(web.post("/device", &cookie, &typed).await.has("publish:*"));
        assert_eq!(web.get("/device", &cookie).await.status, StatusCode::OK);
    }
    for limited in [
        web.get(&link, &cookie).await,
        web.post("/device", &cookie, &typed).await,
    ] {
        assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
        assert!(!limited.has("publish:*"));
    }
}

#[tokio::test]
async fn the_device_page_doesnt_deny_past_an_accounts_lookups() {
    let web = Web::new();
    let started = web
        .world
        .market
        .start_device("notcho-cli", "publish:*", support::IP)
        .await
        .unwrap();
    let cookie = web.signed_in("ada@example.com").await;
    let guess = [("user_code", "BCDF-GHJK"), ("decision", "deny")];
    for _ in 0..20 {
        let denied = web.post("/device", &cookie, &guess).await;
        assert_eq!(denied.status, StatusCode::BAD_REQUEST);
    }
    let deny = [
        ("user_code", started.user_code.as_str()),
        ("decision", "deny"),
    ];
    let limited = web.post("/device", &cookie, &deny).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    // The request still waits for its own developer.
    let other = web.signed_in("bea@example.com").await;
    let typed = [("user_code", started.user_code.as_str())];
    assert!(web.post("/device", &other, &typed).await.has("publish:*"));
}
