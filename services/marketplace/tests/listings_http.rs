//! The listing routes of the HTTP API (ADR 0032 §7) on the fakes: input, answers and errors.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::{BodyExt, Channel};
use notcho_marketplace::http::api;
use notcho_marketplace::listings::{MAX_PACKAGE, State};
use serde_json::{Value, json};
use support::listing_contract::version as record;
use support::packages::{key, manifest, signed, unsigned};
use support::{BrokenStore, World};
use tower::ServiceExt;

const ID: &str = "com.example.focus";

struct Api {
    world: World,
    app: Router,
}

impl Api {
    fn of(world: World) -> Self {
        let app = api(world.listings.clone());
        Self { world, app }
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Body,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        self.send(request.body(body).unwrap()).await
    }

    async fn json(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: &Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.send(request).await
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        self.call(Method::GET, path, None, Body::empty()).await
    }
}

fn listing_body() -> Value {
    json!({ "kind": "app", "name": "Focus", "summary": "Keeps you on task", "categories": ["focus"] })
}

/// An API with ada's listing `ID` and her publish token.
async fn listed() -> (Api, String) {
    let api = Api::of(World::new());
    let token = api.world.publisher_token("ada@example.com", &key(1)).await;
    let path = format!("/v1/listings/{ID}");
    let (status, body) = api.json(Method::PUT, &path, &token, &listing_body()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (api, token)
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap()
}

#[tokio::test]
async fn a_listing_is_put_and_read() {
    let (api, _) = listed().await;
    let (status, body) = api.get(&format!("/v1/listings/{ID}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["id"], ID);
    assert_eq!(body["kind"], "app");
    assert_eq!(body["name"], "Focus");
    assert_eq!(body["description"], "");
    assert_eq!(body["categories"], json!(["focus"]));
    assert_eq!(body["homepage"], Value::Null);
    assert_eq!(body["screenshots"], json!([]));
    assert_eq!(
        body["developer"],
        json!({ "name": null, "verified_domain": null })
    );
    assert_eq!(body["versions"], json!([]));
    let (status, body) = api.get("/v1/listings/com.example.none").await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));
}

#[tokio::test]
async fn putting_a_listing_answers_its_errors() {
    let (api, _) = listed().await;
    let path = format!("/v1/listings/{ID}");
    let request = Request::put(&path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(listing_body().to_string()))
        .unwrap();
    let (status, body) = api.send(request).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNAUTHORIZED, "unauthorized")
    );
    let bob = api.world.publisher_token("bob@example.com", &key(2)).await;
    let (status, body) = api
        .json(Method::PUT, &path, &bob, &json!({ "kind": "theme" }))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
    let (status, body) = api.json(Method::PUT, &path, &bob, &listing_body()).await;
    assert_eq!((status, code(&body)), (StatusCode::CONFLICT, "id_taken"));
    let bob_id = api.world.principal(&bob).await.account.id;
    api.world.verify_domain(&bob_id, "other.com").await;
    let ada = api
        .world
        .publisher_token("carol@example.com", &key(3))
        .await;
    let (status, body) = api
        .json(
            Method::PUT,
            "/v1/listings/com.other.focus",
            &ada,
            &listing_body(),
        )
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::FORBIDDEN, "id_reserved")
    );
    assert_eq!(
        body["error"]["message"],
        "ids under other.com belong to the account that verified it"
    );
}

#[tokio::test]
async fn a_package_is_uploaded_and_its_version_read() {
    let (api, token) = listed().await;
    let path = format!("/v1/listings/{ID}/versions");
    let bytes = signed(ID, "1.0.0", &key(1));
    let (status, body) = api
        .call(Method::POST, &path, Some(&token), Body::from(bytes.clone()))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["version"], "1.0.0");
    assert_eq!(body["state"], "pending");
    assert_eq!(body["size"], bytes.len());
    assert_eq!(body["manifest"], manifest(ID, "1.0.0"));
    assert_eq!(body["builds"], json!([]));

    let (status, read) = api.get(&format!("{path}/1.0.0")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read, body);
    let (status, body) = api.get(&format!("{path}/2.0.0")).await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));
}

#[tokio::test]
async fn an_upload_answers_its_errors() {
    let (api, token) = listed().await;
    let path = format!("/v1/listings/{ID}/versions");
    let post = |bytes: Vec<u8>| api.call(Method::POST, &path, Some(&token), Body::from(bytes));
    let cases = [
        (
            unsigned(&manifest(ID, "1.0.0")),
            StatusCode::BAD_REQUEST,
            "unsigned",
        ),
        (
            b"not a zip".to_vec(),
            StatusCode::BAD_REQUEST,
            "invalid_package",
        ),
        (
            signed("com.example.other", "1.0.0", &key(1)),
            StatusCode::BAD_REQUEST,
            "wrong_plugin",
        ),
        (
            signed(ID, "1.0.0", &key(9)),
            StatusCode::FORBIDDEN,
            "key_not_linked",
        ),
        (
            vec![0; MAX_PACKAGE + 1],
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
        ),
    ];
    for (bytes, status, expected) in cases {
        let (got, body) = post(bytes).await;
        assert_eq!((got, code(&body)), (status, expected), "{body}");
    }
    assert_eq!(
        post(signed(ID, "1.0.0", &key(1))).await.0,
        StatusCode::CREATED
    );
    let (status, body) = post(signed(ID, "1.0.0", &key(1))).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "version_not_newer")
    );
    // A package at the limit gets past the body limit, to the package rules.
    let (status, body) = post(vec![0; MAX_PACKAGE]).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_package")
    );
}

#[tokio::test]
async fn an_upload_cut_short_is_refused() {
    let (api, token) = listed().await;
    let (mut sender, channel) = Channel::<Bytes, std::io::Error>::new(1);
    sender.send_data(Bytes::from_static(b"PK")).await.unwrap();
    sender.abort(std::io::Error::other("connection reset"));
    let path = format!("/v1/listings/{ID}/versions");
    let (status, body) = api
        .call(Method::POST, &path, Some(&token), Body::new(channel))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
}

#[tokio::test]
async fn an_app_build_is_uploaded() {
    let (api, token) = listed().await;
    let versions = format!("/v1/listings/{ID}/versions");
    api.call(
        Method::POST,
        &versions,
        Some(&token),
        Body::from(signed(ID, "1.0.0", &key(1))),
    )
    .await;
    let path = format!("{versions}/1.0.0/builds/macos?file=Focus.dmg");
    let put = || api.call(Method::PUT, &path, Some(&token), Body::from("a disk image"));
    let (status, body) = put().await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        body,
        json!({
            "os": "macos", "file": "Focus.dmg", "state": "pending",
            "sha256": notcho_core::signature::hash(b"a disk image"), "size": 12
        })
    );
    let (status, body) = put().await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "build_exists")
    );
    let no_file = format!("{versions}/1.0.0/builds/linux");
    let (status, body) = api
        .call(Method::PUT, &no_file, Some(&token), Body::from("x"))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
    assert_eq!(
        body["error"]["message"],
        "file: name the file: ?file=<name>"
    );
    let (status, read) = api.get(&format!("{versions}/1.0.0")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read["builds"][0]["os"], "macos");
}

#[tokio::test]
async fn listings_are_searched() {
    let (api, _) = listed().await;
    api.world
        .store
        .insert_version(&record(ID, "1.0.0", State::Published, 1))
        .await
        .unwrap();
    let (status, body) = api.get("/v1/listings?kind=app&category=focus&page=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({ "listings": [{
            "id": ID, "kind": "app", "name": "Focus", "summary": "Keeps you on task",
            "categories": ["focus"], "icon": null
        }] })
    );
    let (_, body) = api.get("/v1/listings?kind=plugin").await;
    assert_eq!(body, json!({ "listings": [] }));
    let (status, body) = api.get("/v1/listings?kind=theme").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
    let (status, body) = api.get("/v1/listings?page=0").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
}

#[tokio::test]
async fn the_account_routes_are_served_too() {
    let (api, token) = listed().await;
    let (status, _) = api
        .call(Method::GET, "/v1/tokens", Some(&token), Body::empty())
        .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "an API token can't list tokens"
    );
    let (status, body) = api.get("/v1/nothing").await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));
}

#[tokio::test]
async fn reads_fail_when_the_database_does() {
    let api = Api::of(World::with_store(Arc::new(BrokenStore)));
    let (status, body) = api.get(&format!("/v1/listings/{ID}")).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::INTERNAL_SERVER_ERROR, "internal")
    );
}

#[tokio::test]
async fn listing_writes_count_against_the_tokens_limit() {
    let (api, token) = listed().await;
    let path = format!("/v1/listings/{ID}");
    // The publisher's set-up and `listed` made writes with other credentials or this one.
    let mut refused = None;
    for _ in 0..60 {
        let (status, body) = api.json(Method::PUT, &path, &token, &listing_body()).await;
        if status != StatusCode::OK {
            refused = Some((status, code(&body).to_owned()));
            break;
        }
    }
    assert_eq!(
        refused,
        Some((StatusCode::TOO_MANY_REQUESTS, "rate_limited".to_owned()))
    );
    let (status, _) = api.get(&path).await;
    assert_eq!(status, StatusCode::OK, "reads aren't limited");
}
