//! The publishing routes of the HTTP API (ADR 0032 §3, §5, §7, §9; NOT-480) on the fakes: the
//! catalog, the revocation list, blocks, update feeds and the published files.
#![cfg(not(loom))]

mod support;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use notcho_core::catalog::CatalogFile;
use notcho_core::feed::{Release, sign_feed};
use notcho_marketplace::accounts::Principal;
use notcho_marketplace::listings::Decision;
use notcho_marketplace::ports::Clock;
use serde_json::{Value, json};
use support::api::Api;
use support::packages::{key, signed};
use support::payments::Shop;
use tower::ServiceExt;

const ID: &str = "com.example.focus";

/// An API with the payment routes, as the service merges them, where ada listed `ID` and 1.0.0
/// was published; ada's and rex's tokens.
async fn published() -> (Api, String, String) {
    let shop = Shop::new();
    let payments = notcho_marketplace::http::payments::router(shop.payments.clone());
    let mut api = Api::of(shop.world);
    api.app = api.app.merge(payments);
    let ada = api.world.publisher_token("ada@example.com", &key(1)).await;
    let body = json!({ "kind": "both", "name": "Focus", "summary": "Keeps you on task" });
    let (status, _) = api
        .json(Method::PUT, &format!("/v1/listings/{ID}"), &ada, &body)
        .await;
    assert_eq!(status, StatusCode::OK);
    let path = format!("/v1/listings/{ID}/versions");
    let package = Body::from(signed(ID, "1.0.0", &key(1)));
    let (status, _) = api.call(Method::POST, &path, Some(&ada), package).await;
    assert_eq!(status, StatusCode::CREATED);
    let world = &api.world;
    world.listings.run_checks().await.unwrap();
    let rex: Principal = world.reviewer("rex@example.com").await;
    let yes = Decision {
        approve: true,
        reason: None,
        code: world.fresh_code(&rex).await,
    };
    world
        .listings
        .decide(&rex, ID, "1.0.0", None, &yes)
        .await
        .unwrap();
    world.listings.run_publish().await.unwrap();
    let rex = world.session("rex@example.com").await;
    (api, ada, rex)
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap()
}

/// `GET path`: its status, headers and bytes.
async fn raw(api: &Api, path: &str) -> (StatusCode, header::HeaderMap, Vec<u8>) {
    let request = Request::get(path).body(Body::empty()).unwrap();
    let response = api.app.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes().to_vec();
    (parts.status, parts.headers, bytes)
}

fn header(headers: &header::HeaderMap, name: header::HeaderName) -> &str {
    headers.get(name).unwrap().to_str().unwrap()
}

#[tokio::test]
async fn the_catalog_and_revocations_are_public_and_cached_briefly() {
    let (api, _, _) = published().await;
    let (status, headers, bytes) = raw(&api, "/v1/catalog?channel=stable").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&headers, header::CONTENT_TYPE), "application/json");
    assert_eq!(
        header(&headers, header::CACHE_CONTROL),
        "public, max-age=300"
    );
    let catalog = CatalogFile::parse(&bytes).unwrap();
    assert_eq!(catalog.key, api.world.signer.public().to_string());
    assert_eq!(catalog.catalog["listings"][0]["id"], ID);

    let (status, body) = api.get("/v1/revocations").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({ "v": 1, "revocations": [], "blocks": [], "unblocks": [], "licenses": [] })
    );

    api.world
        .signer
        .down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    // The catalog built is kept; an hour on it is signed again, which needs the signer.
    let (status, again, _) = raw(&api, "/v1/catalog").await;
    assert_eq!(status, StatusCode::OK);
    assert!(again.contains_key(header::CACHE_CONTROL));
    api.world
        .clock
        .advance(notcho_marketplace::listings::REBUILD_SECONDS);
    let (status, body) = api.get("/v1/catalog").await;
    assert_eq!((status, code(&body)), (StatusCode::BAD_GATEWAY, "upstream"));
}

#[tokio::test]
async fn a_reviewer_blocks_a_version_through_the_api() {
    let (api, ada, rex) = published().await;
    let path = format!("/v1/listings/{ID}/blocks");
    // A reviewer's action takes a fresh TOTP code with it.
    let input = json!({ "versions": "1.0.0", "reason": "malware" });
    let (status, body) = api.json(Method::POST, &path, &rex, &input).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_code")
    );
    let input =
        json!({ "versions": "1.0.0", "reason": "malware", "code": api.fresh_code(&rex).await });
    let (status, body) = api.json(Method::POST, &path, &rex, &input).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["plugin"], ID);
    assert_eq!(body["versions"], "1.0.0");
    assert_eq!(
        (body["id"].as_i64(), &body["events"]),
        (Some(1), &json!([]))
    );
    let (_, list) = api.get("/v1/revocations").await;
    for field in ["plugin", "versions", "reason", "signature"] {
        assert_eq!(list["blocks"][0][field], body[field], "{field}");
    }

    let (status, body) = api.json(Method::POST, &path, &ada, &input).await;
    assert_eq!((status, code(&body)), (StatusCode::FORBIDDEN, "forbidden"));
    let bad = json!({ "versions": "nope", "reason": "malware" });
    let (status, body) = api.json(Method::POST, &path, &rex, &bad).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
    let (status, _) = api
        .call(Method::POST, &path, None, Body::from(input.to_string()))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_block_is_confirmed_appealed_and_lifted_through_the_api() {
    let (api, ada, rex) = published().await;
    let blocks = format!("/v1/listings/{ID}/blocks");
    let input =
        json!({ "versions": "1.0.0", "reason": "malware", "code": api.fresh_code(&rex).await });
    let (_, made) = api.json(Method::POST, &blocks, &rex, &input).await;
    api.world.reviewer("sam@example.com").await;
    let sam = api.world.session("sam@example.com").await;
    let (status, open) = api
        .call(
            Method::GET,
            "/v1/moderation/blocks",
            Some(&sam),
            Body::empty(),
        )
        .await;
    assert_eq!(
        (status, &open["blocks"][0]["id"]),
        (StatusCode::OK, &made["id"])
    );
    let (status, body) = api
        .call(
            Method::GET,
            "/v1/moderation/blocks",
            Some(&ada),
            Body::empty(),
        )
        .await;
    assert_eq!((status, code(&body)), (StatusCode::FORBIDDEN, "forbidden"));

    let why = json!({ "reason": "checked" });
    let stepped = async || json!({ "reason": "checked", "code": api.fresh_code(&sam).await });
    let act = |action: &str| format!("{blocks}/1/{action}");
    let (status, body) = api.json(Method::POST, &act("confirm"), &sam, &why).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_code")
    );
    let (status, body) = (api.json(Method::POST, &act("confirm"), &sam, &stepped().await)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["events"][0]["action"], "confirm");
    let (status, body) = (api.json(Method::POST, &act("confirm"), &sam, &stepped().await)).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "already_decided")
    );
    let (status, _) = api.json(Method::POST, &act("appeal"), &ada, &why).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = (api.json(Method::POST, &act("lift"), &sam, &stepped().await)).await;
    assert_eq!(
        (status, body["events"][2]["action"].as_str()),
        (StatusCode::OK, Some("lift"))
    );
    let (_, list) = api.get("/v1/revocations").await;
    assert_eq!(list["blocks"], json!([]));
    // The developer reads the block and its history among the takedowns, on the website.
    let web = api.world.session("ada@example.com").await;
    let (_, seen) = api
        .call(
            Method::GET,
            &format!("/v1/listings/{ID}/takedowns"),
            Some(&web),
            Body::empty(),
        )
        .await;
    assert_eq!(seen["blocks"][0]["events"][1]["action"], "appeal");

    // An unknown block or action is 404; a missing reason, 400.
    for path in [
        format!("{blocks}/2/lift"),
        format!("{blocks}/x/lift"),
        act("delete"),
    ] {
        let (status, body) = api.json(Method::POST, &path, &sam, &why).await;
        assert_eq!(
            (status, code(&body)),
            (StatusCode::NOT_FOUND, "not_found"),
            "{path}"
        );
    }
    let (status, _) = api.json(Method::POST, &act("lift"), &sam, &json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_version_is_pulled_through_the_api() {
    let (api, ada, rex) = published().await;
    let path = format!("/v1/listings/{ID}/versions/1.0.0/pull");
    let why = json!({ "reason": "broken" });
    let (status, body) = api.json(Method::POST, &path, &ada, &why).await;
    assert_eq!(
        (status, body["state"].as_str()),
        (StatusCode::OK, Some("pulled"))
    );
    let (status, body) = api.json(Method::POST, &path, &rex, &why).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "not_published")
    );
    let (_, catalog) = api.get("/v1/catalog").await;
    assert_eq!(catalog["catalog"]["listings"], json!([]));
}

#[tokio::test]
async fn a_delisted_listing_takes_no_feed() {
    let (api, ada, rex) = published().await;
    let delist = json!({
        "action": "delist", "listing": ID, "reason": "malware", "code": api.fresh_code(&rex).await
    });
    let (status, _) = api
        .json(Method::POST, "/v1/moderation/takedowns", &rex, &delist)
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let path = format!("/v1/listings/{ID}/feed");
    let (status, body) = api
        .call(Method::PUT, &path, Some(&ada), Body::from(feed(&api, 1)))
        .await;
    assert_eq!((status, code(&body)), (StatusCode::FORBIDDEN, "delisted"));
}

fn feed(api: &Api, signer: u8) -> String {
    let release = Release {
        version: "1.0.0".to_owned(),
        notcho: "^1.0.0".to_owned(),
        url: "https://market.example/p/x.notchoplugin".to_owned(),
        sha256: format!("sha256:{}", "a".repeat(64)),
        size: 100,
    };
    let expires = api.world.clock.now() as u64 + 86_400;
    sign_feed(ID, &[release], expires, &key(signer)).to_json()
}

#[tokio::test]
async fn the_owner_puts_a_feed_and_anyone_reads_it() {
    let (api, ada, _) = published().await;
    let path = format!("/v1/listings/{ID}/feed");
    let (status, body) = api.get(&path).await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));

    let text = feed(&api, 1);
    let (status, _) = api
        .call(Method::PUT, &path, Some(&ada), Body::from(text.clone()))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, headers, bytes) = raw(&api, &path).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, text.as_bytes());
    assert_eq!(
        header(&headers, header::CACHE_CONTROL),
        "public, max-age=300"
    );

    let (status, body) = api
        .call(Method::PUT, &path, Some(&ada), Body::from("{}"))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_feed")
    );
    let (status, body) = api
        .call(Method::PUT, &path, Some(&ada), Body::from(feed(&api, 2)))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::FORBIDDEN, "key_not_linked")
    );
    let huge = vec![b' '; 256 * 1024 + 1];
    let (status, body) = api
        .call(Method::PUT, &path, Some(&ada), Body::from(huge))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::PAYLOAD_TOO_LARGE, "too_large")
    );
}

#[tokio::test]
async fn published_files_download_with_a_short_cache() {
    let (api, ada, _) = published().await;
    let (_, versions) = api
        .call(
            Method::GET,
            &format!("/v1/listings/{ID}/uploads"),
            Some(&ada),
            Body::empty(),
        )
        .await;
    let url = versions["versions"][0]["url"].as_str().unwrap().to_owned();
    let path = url.strip_prefix(support::SITE).unwrap();
    assert!(path.starts_with(&format!("/p/{ID}/1.0.0/")), "{path}");
    let (status, headers, bytes) = raw(&api, path).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        header(&headers, header::CACHE_CONTROL),
        "public, max-age=300",
        "a pulled or blocked file leaves caches within minutes"
    );
    assert_eq!(
        notcho_core::signature::hash(&bytes),
        versions["versions"][0]["sha256"]
    );
    // The public version page carries the URL too.
    let (_, page) = api.get(&format!("/v1/listings/{ID}/versions/1.0.0")).await;
    assert_eq!(page["url"], url.as_str());
    // And the listing's page, beside its rating.
    let (_, listing) = api.get(&format!("/v1/listings/{ID}")).await;
    assert_eq!(listing["versions"][0]["url"], url.as_str());
    assert_eq!(listing["rating"], json!({ "count": 0, "average": null }));

    for missing in ["/a/none", "/p/..%2Fquarantine", "/p/none.notchoplugin"] {
        let (status, _, _) = raw(&api, missing).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }
}
