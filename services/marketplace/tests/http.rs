//! The HTTP API (ADR 0032 §7) on the fakes: each route's input, answer and errors.
#![cfg(not(loom))]

mod support;

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use notcho_core::signature::{DeveloperKey, sign_account_link};
use notcho_marketplace::accounts::{DEVICE_GRANT, Error};
use notcho_marketplace::http::{TrustedProxies, router};
use serde_json::{Value, json};
use support::{BrokenStore, World};
use tower::ServiceExt;

struct Api {
    world: World,
    app: Router,
}

struct Answer {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Value,
}

impl Api {
    fn new() -> Self {
        Self::of(World::new())
    }

    fn of(world: World) -> Self {
        let app = router(world.market.clone());
        Self { world, app }
    }

    async fn send(&self, request: Request<Body>) -> Answer {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        Answer {
            status,
            headers,
            body,
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Answer {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = match body {
            Some(body) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.send(request.body(body).unwrap()).await
    }

    async fn form(&self, path: &str, form: &str) -> Answer {
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form.to_owned()))
            .unwrap();
        self.send(request).await
    }

    /// Signs in `email` through the API; returns the session token.
    async fn session(&self, email: &str) -> String {
        let sent = self
            .call(
                Method::POST,
                "/v1/auth/email",
                None,
                Some(json!({ "email": email })),
            )
            .await;
        assert_eq!(sent.status, StatusCode::ACCEPTED);
        let token = self.world.mailer.last_token();
        let answer = self
            .call(
                Method::POST,
                "/v1/auth/email/verify",
                None,
                Some(json!({ "token": token })),
            )
            .await;
        assert_eq!(answer.status, StatusCode::OK);
        answer.body["token"].as_str().unwrap().to_owned()
    }
}

fn error(answer: &Answer) -> &str {
    answer.body["error"]["code"].as_str().unwrap()
}

#[tokio::test]
async fn sign_in_by_mail_then_read_the_profile() {
    let api = Api::new();
    let session = api.session("ada@example.com").await;
    let profile = api
        .call(Method::GET, "/v1/account", Some(&session), None)
        .await;
    assert_eq!(profile.status, StatusCode::OK);
    assert_eq!(profile.body["email"], "ada@example.com");
    assert_eq!(profile.body["second_factor"], false);
    assert_eq!(profile.body["keys"], json!([]));
}

#[tokio::test]
async fn errors_have_a_code_a_message_and_a_status() {
    let api = Api::new();
    let bad = api
        .call(
            Method::POST,
            "/v1/auth/email",
            None,
            Some(json!({ "email": "nope" })),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(error(&bad), "invalid_email");
    assert_eq!(bad.body["error"]["message"], "that isn't an email address");

    let used = api
        .call(
            Method::POST,
            "/v1/auth/email/verify",
            None,
            Some(json!({ "token": "x" })),
        )
        .await;
    assert_eq!(
        (used.status, error(&used)),
        (StatusCode::BAD_REQUEST, "invalid_token")
    );

    // A body that isn't the JSON the route takes.
    let request = Request::post("/v1/auth/email")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{"))
        .unwrap();
    let malformed = api.send(request).await;
    assert_eq!(
        (malformed.status, error(&malformed)),
        (StatusCode::BAD_REQUEST, "invalid_input")
    );
    assert_eq!(
        malformed.body["error"]["message"],
        "body: send the JSON this endpoint takes"
    );

    let missing = api.call(Method::GET, "/v1/nothing", None, None).await;
    assert_eq!(
        (missing.status, error(&missing)),
        (StatusCode::NOT_FOUND, "not_found")
    );
}

#[tokio::test]
async fn every_error_maps_to_its_status() {
    let cases = [
        (Error::InvalidEmail, 400),
        (Error::InvalidToken, 400),
        (Error::InvalidInput("f", "why"), 400),
        (Error::InvalidCode, 400),
        (Error::DomainNotVerified, 400),
        (Error::BadSignature, 400),
        (Error::Unauthorized, 401),
        (Error::Forbidden, 403),
        (Error::SecondFactorRequired, 403),
        (Error::NotFound, 404),
        (Error::SecondFactorEnabled, 409),
        (Error::KeyTaken, 409),
        (Error::AccountConflict, 409),
        (Error::Conflict, 409),
        (Error::DomainTaken, 409),
        (Error::RateLimited, 429),
        (Error::Upstream("u".to_owned()), 502),
        (Error::Internal("i".to_owned()), 500),
    ];
    for (error, status) in cases {
        let code = error.code();
        let message = error.message();
        let response = axum::response::IntoResponse::into_response(error);
        assert_eq!(response.status().as_u16(), status, "{code}");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body,
            json!({ "error": { "code": code, "message": message } })
        );
    }
}

#[test]
fn error_messages_name_the_problem_without_internal_details() {
    let cases = [
        (
            Error::InvalidInput("label", "use 1 to 64 characters"),
            "label: use 1 to 64 characters",
        ),
        (Error::InvalidCode, "that one-time code doesn't match"),
        (Error::Unauthorized, "sign in first"),
        (Error::Forbidden, "this token can't do that"),
        (
            Error::SecondFactorRequired,
            "set up a second factor (TOTP) first",
        ),
        (
            Error::SecondFactorEnabled,
            "a second factor is already set up",
        ),
        (
            Error::DomainNotVerified,
            "the domain's TXT record wasn't found",
        ),
        (
            Error::BadSignature,
            "the signature doesn't verify with that key",
        ),
        (Error::KeyTaken, "that key is linked to another account"),
        (
            Error::AccountConflict,
            "that email belongs to an account linked to another GitHub user",
        ),
        (
            Error::Conflict,
            "something else changed it at the same time; try again",
        ),
        (Error::NotFound, "not found"),
        (
            Error::DomainTaken,
            "another account verified that domain first",
        ),
        (Error::RateLimited, "too many requests; wait and try again"),
        (
            Error::Upstream("smtp 550".to_owned()),
            "a service the marketplace depends on failed; try again",
        ),
        (
            Error::Internal("pg down".to_owned()),
            "the marketplace failed; try again",
        ),
    ];
    for (error, message) in cases {
        assert_eq!(error.message(), message);
    }
    let codes = [
        (Error::InvalidCode, "invalid_code"),
        (Error::Unauthorized, "unauthorized"),
        (Error::Forbidden, "forbidden"),
        (Error::SecondFactorRequired, "second_factor_required"),
        (Error::SecondFactorEnabled, "second_factor_enabled"),
        (Error::DomainNotVerified, "domain_not_verified"),
        (Error::BadSignature, "bad_signature"),
        (Error::KeyTaken, "key_taken"),
        (Error::AccountConflict, "account_conflict"),
        (Error::Conflict, "conflict"),
        (Error::NotFound, "not_found"),
        (Error::DomainTaken, "domain_taken"),
        (Error::RateLimited, "rate_limited"),
        (Error::Upstream(String::new()), "upstream"),
        (Error::Internal(String::new()), "internal"),
    ];
    for (error, code) in codes {
        assert_eq!(error.code(), code);
    }
}

#[tokio::test]
async fn a_missing_or_bad_bearer_token_is_unauthorized() {
    let api = Api::new();
    let none = api.call(Method::GET, "/v1/account", None, None).await;
    assert_eq!(
        (none.status, error(&none)),
        (StatusCode::UNAUTHORIZED, "unauthorized")
    );
    let bad = api
        .call(Method::GET, "/v1/account", Some("made-up"), None)
        .await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);
    let request = Request::get("/v1/account")
        .header(header::AUTHORIZATION, "Basic abc")
        .body(Body::empty())
        .unwrap();
    assert_eq!(api.send(request).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn github_sign_in_redirects_then_signs_in_on_the_callback() {
    let api = Api::new();
    api.world
        .github
        .add("c1", 7, "ada", Some("ada@example.com"));
    let start = api.call(Method::GET, "/v1/auth/github", None, None).await;
    assert_eq!(start.status, StatusCode::SEE_OTHER);
    let location = start.headers[header::LOCATION].to_str().unwrap().to_owned();
    let state = location.split_once("state=").unwrap().1;

    let done = api
        .call(
            Method::GET,
            &format!("/v1/auth/github/callback?code=c1&state={state}"),
            None,
            None,
        )
        .await;
    assert_eq!(done.status, StatusCode::OK);
    let session = done.body["token"].as_str().unwrap();
    let profile = api
        .call(Method::GET, "/v1/account", Some(session), None)
        .await;
    assert_eq!(profile.body["github_login"], "ada");

    let missing = api
        .call(Method::GET, "/v1/auth/github/callback?code=c1", None, None)
        .await;
    assert_eq!(
        (missing.status, error(&missing)),
        (StatusCode::BAD_REQUEST, "invalid_token")
    );
}

#[tokio::test]
async fn the_database_down_is_a_500_and_signing_out_ends_the_session() {
    let api = Api::of(World::with_store(Arc::new(BrokenStore)));
    let start = api.call(Method::GET, "/v1/auth/github", None, None).await;
    assert_eq!(
        (start.status, error(&start)),
        (StatusCode::INTERNAL_SERVER_ERROR, "internal")
    );

    let api = Api::new();
    let session = api.session("ada@example.com").await;
    let out = api
        .call(Method::POST, "/v1/auth/signout", Some(&session), None)
        .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    assert_eq!(
        api.call(Method::GET, "/v1/account", Some(&session), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn the_profile_domain_and_totp_routes() {
    let api = Api::new();
    let session = api.session("ada@example.com").await;
    let s = Some(session.as_str());

    let edited = api
        .call(
            Method::PATCH,
            "/v1/account",
            s,
            Some(json!({ "display_name": "Ada" })),
        )
        .await;
    assert_eq!(
        (edited.status, &edited.body["display_name"]),
        (StatusCode::OK, &json!("Ada"))
    );

    let domain = api
        .call(
            Method::PUT,
            "/v1/account/domain",
            s,
            Some(json!({ "domain": "example.com" })),
        )
        .await;
    assert_eq!(domain.status, StatusCode::OK);
    assert_eq!(domain.body["name"], "_notcho-challenge.example.com");
    let unverified = api
        .call(Method::POST, "/v1/account/domain/verify", s, None)
        .await;
    assert_eq!(error(&unverified), "domain_not_verified");
    let value = domain.body["value"].as_str().unwrap().to_owned();
    api.world
        .dns
        .records
        .lock()
        .unwrap()
        .insert("_notcho-challenge.example.com".to_owned(), vec![value]);
    assert_eq!(
        api.call(Method::POST, "/v1/account/domain/verify", s, None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );

    let setup = api.call(Method::POST, "/v1/account/totp", s, None).await;
    assert_eq!(setup.status, StatusCode::OK);
    let secret = data_encoding::BASE32_NOPAD
        .decode(setup.body["secret"].as_str().unwrap().as_bytes())
        .unwrap();
    let wrong = api
        .call(
            Method::POST,
            "/v1/account/totp/confirm",
            s,
            Some(json!({ "code": "000000" })),
        )
        .await;
    assert_eq!(error(&wrong), "invalid_code");
    let code = api.world.code(&secret);
    let confirmed = api
        .call(
            Method::POST,
            "/v1/account/totp/confirm",
            s,
            Some(json!({ "code": code })),
        )
        .await;
    // Turning TOTP on answers with the recovery codes, shown this once.
    assert_eq!(confirmed.status, StatusCode::OK);
    assert_eq!(
        confirmed.body["recovery_codes"].as_array().unwrap().len(),
        10
    );
    let profile = api.call(Method::GET, "/v1/account", s, None).await;
    assert_eq!(profile.body["domain_verified"], true);
    assert_eq!(profile.body["second_factor"], true);
}

#[tokio::test]
async fn recovery_codes_are_replaced_with_a_totp_code_and_one_turns_totp_off() {
    let api = Api::new();
    let (session, secret, old) = api.world.developer_with_codes("ada@example.com").await;
    let s = Some(session.as_str());
    let wrong = api
        .call(
            Method::POST,
            "/v1/account/totp/recovery",
            s,
            Some(json!({ "code": "000000" })),
        )
        .await;
    assert_eq!(
        (wrong.status, error(&wrong)),
        (StatusCode::BAD_REQUEST, "invalid_code")
    );
    let made = api
        .call(
            Method::POST,
            "/v1/account/totp/recovery",
            s,
            Some(json!({ "code": api.world.code(&secret) })),
        )
        .await;
    assert_eq!(made.status, StatusCode::OK);
    let new: Vec<String> = serde_json::from_value(made.body["recovery_codes"].clone()).unwrap();
    assert_eq!(new.len(), 10);
    let stale = api
        .call(
            Method::POST,
            "/v1/account/totp/reset",
            s,
            Some(json!({ "recovery_code": old[0] })),
        )
        .await;
    assert_eq!(
        (stale.status, error(&stale)),
        (StatusCode::BAD_REQUEST, "invalid_code")
    );
    let reset = api
        .call(
            Method::POST,
            "/v1/account/totp/reset",
            s,
            Some(json!({ "recovery_code": new[0] })),
        )
        .await;
    assert_eq!(reset.status, StatusCode::NO_CONTENT);
    let profile = api.call(Method::GET, "/v1/account", s, None).await;
    assert_eq!(profile.body["second_factor"], false);
}

#[tokio::test]
async fn the_token_routes() {
    let api = Api::new();
    let (session, secret) = api.world.developer("ada@example.com").await;
    let s = Some(session.as_str());
    let body = json!({ "label": "ci", "scopes": ["publish:*"], "code": api.world.code(&secret) });
    let made = api.call(Method::POST, "/v1/tokens", s, Some(body)).await;
    assert_eq!(made.status, StatusCode::CREATED);
    let id = made.body["id"].as_str().unwrap().to_owned();
    assert!(made.body["token"].as_str().unwrap().starts_with("nmk_"));

    let listed = api.call(Method::GET, "/v1/tokens", s, None).await;
    assert_eq!(listed.body[0]["id"], json!(id));
    assert_eq!(listed.body[0]["scopes"], json!(["publish:*"]));
    assert!(listed.body[0].get("token").is_none());

    let forbidden = api
        .call(Method::GET, "/v1/tokens", made.body["token"].as_str(), None)
        .await;
    assert_eq!(
        (forbidden.status, error(&forbidden)),
        (StatusCode::FORBIDDEN, "forbidden")
    );

    assert_eq!(
        api.call(Method::DELETE, &format!("/v1/tokens/{id}"), s, None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let again = api
        .call(Method::DELETE, &format!("/v1/tokens/{id}"), s, None)
        .await;
    assert_eq!(
        (again.status, error(&again)),
        (StatusCode::NOT_FOUND, "not_found")
    );
}

#[tokio::test]
async fn the_device_grant_routes_speak_rfc_8628() {
    let api = Api::new();
    let started = api
        .form(
            "/v1/auth/device",
            "client_id=notcho-cli&scope=publish%3A%2A",
        )
        .await;
    assert_eq!(started.status, StatusCode::OK);
    for field in [
        "device_code",
        "user_code",
        "verification_uri",
        "verification_uri_complete",
        "expires_in",
        "interval",
    ] {
        assert!(started.body.get(field).is_some(), "{field}");
    }
    let device_code = started.body["device_code"].as_str().unwrap().to_owned();
    let user_code = started.body["user_code"].as_str().unwrap().to_owned();
    let grant = format!(
        "grant_type={}&client_id=notcho-cli&device_code={device_code}",
        url_encode(DEVICE_GRANT)
    );

    let pending = api.form("/v1/auth/token", &grant).await;
    assert_eq!(pending.status, StatusCode::BAD_REQUEST);
    assert_eq!(pending.body, json!({ "error": "authorization_pending" }));
    assert_eq!(pending.headers[header::CACHE_CONTROL], "no-store");

    let (session, secret) = api.world.developer("ada@example.com").await;
    let decision =
        json!({ "user_code": user_code, "approve": true, "code": api.world.code(&secret) });
    let decided = api
        .call(
            Method::POST,
            "/v1/auth/device/decide",
            Some(&session),
            Some(decision),
        )
        .await;
    assert_eq!(decided.status, StatusCode::NO_CONTENT);

    let issued = api.form("/v1/auth/token", &grant).await;
    assert_eq!(issued.status, StatusCode::OK);
    assert_eq!(issued.headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(issued.body["token_type"], "Bearer");
    assert_eq!(issued.body["scope"], "publish:*");
    assert!(
        issued.body["access_token"]
            .as_str()
            .unwrap()
            .starts_with("nmk_")
    );
}

#[tokio::test]
async fn deciding_past_the_lookup_limit_is_rate_limited() {
    let api = Api::new();
    let session = api.session("ada@example.com").await;
    let guess = json!({ "user_code": "BCDF-GHJK", "approve": false });
    for _ in 0..20 {
        let denied = api
            .call(
                Method::POST,
                "/v1/auth/device/decide",
                Some(&session),
                Some(guess.clone()),
            )
            .await;
        assert_eq!(denied.status, StatusCode::BAD_REQUEST);
    }
    let refused = api
        .call(
            Method::POST,
            "/v1/auth/device/decide",
            Some(&session),
            Some(guess),
        )
        .await;
    assert_eq!(
        (refused.status, error(&refused)),
        (StatusCode::TOO_MANY_REQUESTS, "rate_limited")
    );
}

fn url_encode(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

#[tokio::test]
async fn bad_device_grant_requests_get_oauth_errors() {
    let api = Api::new();
    let client = api
        .form("/v1/auth/device", "client_id=other&scope=publish%3A%2A")
        .await;
    assert_eq!(
        (client.status, client.body.clone()),
        (
            StatusCode::UNAUTHORIZED,
            json!({ "error": "invalid_client" })
        )
    );
    let missing = api.form("/v1/auth/device", "scope=publish%3A%2A").await;
    assert_eq!(
        (missing.status, client_error(&missing)),
        (StatusCode::BAD_REQUEST, "invalid_request")
    );
    let token = api.form("/v1/auth/token", "grant_type=x").await;
    assert_eq!(
        (token.status, client_error(&token)),
        (StatusCode::BAD_REQUEST, "invalid_request")
    );

    let broken = Api::of(World::with_store(Arc::new(BrokenStore)));
    let failed = broken
        .form(
            "/v1/auth/device",
            "client_id=notcho-cli&scope=publish%3A%2A",
        )
        .await;
    assert_eq!(
        (failed.status, client_error(&failed)),
        (StatusCode::INTERNAL_SERVER_ERROR, "server_error")
    );
    let grant = format!(
        "grant_type={}&client_id=notcho-cli&device_code=x",
        url_encode(DEVICE_GRANT)
    );
    let failed = broken.form("/v1/auth/token", &grant).await;
    assert_eq!(
        (failed.status, client_error(&failed)),
        (StatusCode::INTERNAL_SERVER_ERROR, "server_error")
    );
}

fn client_error(answer: &Answer) -> &str {
    answer.body["error"].as_str().unwrap()
}

#[tokio::test]
async fn the_key_routes_link_a_signed_challenge() {
    let api = Api::new();
    let session = api.session("ada@example.com").await;
    let s = Some(session.as_str());
    let challenge = api.call(Method::POST, "/v1/keys/challenge", s, None).await;
    assert_eq!(challenge.status, StatusCode::OK);
    let account = challenge.body["account"].as_str().unwrap();
    let nonce = challenge.body["nonce"].as_str().unwrap();
    let key = DeveloperKey::from_seed([1; 32]);
    let body = json!({ "nonce": nonce, "key": key.public().to_string(), "signature": sign_account_link(&key, account, nonce) });
    assert_eq!(
        api.call(Method::POST, "/v1/keys/link", s, Some(body))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let profile = api.call(Method::GET, "/v1/account", s, None).await;
    assert_eq!(profile.body["keys"], json!([key.public().to_string()]));
}

#[tokio::test]
async fn an_api_token_links_a_key_with_its_code() {
    let api = Api::new();
    let world = &api.world;
    let (session, secret) = world.developer("ada@example.com").await;
    let made = world
        .market
        .create_token(
            &world.principal(&session).await,
            "notcho login",
            &["publish:*".to_owned()],
            &world.code(&secret),
        )
        .await
        .unwrap();
    world.clock.advance(30);
    let t = Some(made.token.as_str());
    let challenge = api.call(Method::POST, "/v1/keys/challenge", t, None).await;
    let account = challenge.body["account"].as_str().unwrap();
    let nonce = challenge.body["nonce"].as_str().unwrap();
    let key = DeveloperKey::from_seed([1; 32]);
    let mut body = json!({ "nonce": nonce, "key": key.public().to_string(), "signature": sign_account_link(&key, account, nonce) });
    let refused = api
        .call(Method::POST, "/v1/keys/link", t, Some(body.clone()))
        .await;
    assert_eq!(
        (refused.status, error(&refused)),
        (StatusCode::BAD_REQUEST, "invalid_code")
    );
    body["code"] = json!(world.code(&secret));
    let linked = api.call(Method::POST, "/v1/keys/link", t, Some(body)).await;
    assert_eq!(linked.status, StatusCode::NO_CONTENT);
}

/// A sign-in request from `ip`, as the server's connection info gives it.
fn sign_in_from(ip: &str, email: &str) -> Request<Body> {
    let mut request = Request::post("/v1/auth/email")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "email": email }).to_string()))
        .unwrap();
    let address: std::net::SocketAddr = format!("{ip}:4000").parse().unwrap();
    request
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(address));
    request
}

/// A request from `peer` through the trusted proxies `proxies`, with these `X-Forwarded-For`
/// headers.
fn through(
    mut request: Request<Body>,
    peer: &str,
    proxies: &str,
    forwarded: &[&str],
) -> Request<Body> {
    let address: std::net::SocketAddr = format!("{peer}:4000").parse().unwrap();
    request
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(address));
    request
        .extensions_mut()
        .insert(TrustedProxies::parse(proxies).unwrap());
    for hop in forwarded {
        request
            .headers_mut()
            .append("x-forwarded-for", hop.parse().unwrap());
    }
    request
}

#[tokio::test]
async fn behind_a_trusted_proxy_sign_in_links_are_limited_per_forwarded_ip() {
    let api = Api::new();
    for n in 0..20 {
        let request = sign_in_from("10.0.0.1", &format!("u{n}@example.com"));
        let request = through(
            request,
            "10.0.0.1",
            "10.0.0.1",
            &["198.51.100.7, 203.0.113.9"],
        );
        assert_eq!(api.send(request).await.status, StatusCode::ACCEPTED);
    }
    // A spoofed left-hand address doesn't make a new client.
    let request = through(
        sign_in_from("10.0.0.1", "ada@example.com"),
        "10.0.0.1",
        "10.0.0.1",
        &["192.0.2.50, 203.0.113.9"],
    );
    let refused = api.send(request).await;
    assert_eq!(
        (refused.status, error(&refused)),
        (StatusCode::TOO_MANY_REQUESTS, "rate_limited")
    );
    // Another client behind the same proxy isn't held back.
    let request = through(
        sign_in_from("10.0.0.1", "ada@example.com"),
        "10.0.0.1",
        "10.0.0.1",
        &["203.0.113.10"],
    );
    assert_eq!(api.send(request).await.status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn a_forwarded_ip_from_an_untrusted_peer_is_ignored() {
    let api = Api::new();
    for n in 0..20 {
        let forwarded = format!("203.0.113.{n}");
        let request = through(
            sign_in_from("192.0.2.1", &format!("u{n}@example.com")),
            "192.0.2.1",
            "10.0.0.1",
            &[&forwarded],
        );
        assert_eq!(api.send(request).await.status, StatusCode::ACCEPTED);
    }
    let refused = api.send(sign_in_from("192.0.2.1", "ada@example.com")).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
}

#[test]
fn trusted_proxies_are_comma_separated_ip_addresses_or_ranges() {
    assert_eq!(TrustedProxies::parse(""), Ok(TrustedProxies::default()));
    assert_eq!(TrustedProxies::parse(" , "), Ok(TrustedProxies::default()));
    let two = TrustedProxies::parse(" 10.0.0.1 , ::1 ").unwrap();
    let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
    let none = axum::http::HeaderMap::new();
    assert_eq!(two.client(ip("::1"), &none), ip("::1"));
    for bad in [
        "10.0.0.1,proxy",
        "10.0.0.1:80",
        "10.0.0.0/33",
        "2001:db8::/129",
        "10.0.0.0/x",
        "10.0.0.0/-1",
        "/8",
        "10.0.0.0/8/8",
    ] {
        let wrong = bad.split(',').next_back().unwrap();
        assert_eq!(
            TrustedProxies::parse(bad),
            Err(format!(
                "MARKET_TRUSTED_PROXY: {wrong} isn't an IP address or range"
            ))
        );
    }
}

#[test]
fn a_trusted_range_trusts_every_address_in_it() {
    let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
    let mut forwarded = axum::http::HeaderMap::new();
    forwarded.insert("x-forwarded-for", "203.0.113.9".parse().unwrap());
    let client = |proxies: &str, peer: &str| {
        TrustedProxies::parse(proxies)
            .unwrap()
            .client(ip(peer), &forwarded)
    };
    let behind = ip("203.0.113.9");
    for (proxies, peer) in [
        ("10.0.0.0/8", "10.0.0.0"),
        ("10.0.0.0/8", "10.255.255.255"),
        ("10.0.0.0/8", "::ffff:10.1.2.3"),
        ("192.0.2.128/25", "192.0.2.200"),
        ("2001:db8::/32", "2001:db8:ffff::1"),
        ("2001:db8::1/128", "2001:db8::1"),
        ("10.0.0.1/32", "10.0.0.1"),
        // Host bits past the prefix are ignored.
        ("10.9.9.9/8", "10.1.2.3"),
        // A zero-length prefix trusts every address of its family.
        ("0.0.0.0/0", "198.51.100.7"),
        ("::/0", "2001:db8::7"),
    ] {
        assert_eq!(client(proxies, peer), behind, "{proxies} trusts {peer}");
    }
    for (proxies, peer) in [
        ("10.0.0.0/8", "11.0.0.0"),
        ("10.0.0.0/8", "9.255.255.255"),
        ("192.0.2.128/25", "192.0.2.127"),
        ("2001:db8::/32", "2001:db9::1"),
        ("10.0.0.1/32", "10.0.0.2"),
        // A range of one family never holds the other's addresses.
        ("0.0.0.0/0", "2001:db8::7"),
        ("::/0", "198.51.100.7"),
    ] {
        assert_eq!(
            client(proxies, peer),
            ip(peer),
            "{proxies} doesn't trust {peer}"
        );
    }
}

#[test]
fn the_client_is_the_right_most_forwarded_address_that_isnt_a_trusted_proxy() {
    let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
    let headers = |values: &[&[u8]]| {
        let mut map = axum::http::HeaderMap::new();
        for value in values {
            map.append(
                "x-forwarded-for",
                axum::http::HeaderValue::from_bytes(value).unwrap(),
            );
        }
        map
    };
    let proxies = TrustedProxies::parse("10.0.0.1, 10.0.0.2").unwrap();
    let client = |peer: &str, values: &[&[u8]]| proxies.client(ip(peer), &headers(values));
    // An untrusted peer is the client, whatever it forwards.
    assert_eq!(client("192.0.2.1", &[b"203.0.113.9"]), ip("192.0.2.1"));
    // A trusted one without the header is the client too.
    assert_eq!(client("10.0.0.1", &[]), ip("10.0.0.1"));
    assert_eq!(
        client("10.0.0.1", &[b"198.51.100.1, 203.0.113.9"]),
        ip("203.0.113.9")
    );
    // Trusted proxies in the chain are skipped.
    assert_eq!(
        client("10.0.0.1", &[b"198.51.100.1, 203.0.113.9, 10.0.0.2"]),
        ip("203.0.113.9")
    );
    // Several headers read as one list, in order.
    assert_eq!(
        client("10.0.0.1", &[b"198.51.100.1", b"203.0.113.9"]),
        ip("203.0.113.9")
    );
    // Only trusted proxies: the left-most of them.
    assert_eq!(client("10.0.0.1", &[b"10.0.0.2"]), ip("10.0.0.2"));
    // An entry that isn't an address stops the walk at the last trusted hop.
    assert_eq!(client("10.0.0.1", &[b"203.0.113.9, junk"]), ip("10.0.0.1"));
    assert_eq!(
        client("10.0.0.1", &[b"203.0.113.9, junk, 10.0.0.2"]),
        ip("10.0.0.2")
    );
    // Bytes that aren't text on the left don't hide what the proxy added on the right.
    assert_eq!(
        client("10.0.0.1", &[b"\xff\xfe, 203.0.113.9"]),
        ip("203.0.113.9")
    );
    // IPv4 addresses mapped into IPv6 are read as IPv4.
    assert_eq!(
        client("::ffff:10.0.0.1", &[b"::ffff:203.0.113.9"]),
        ip("203.0.113.9")
    );
}

#[tokio::test]
async fn device_grants_and_github_sign_ins_are_limited_per_connecting_ip() {
    let api = Api::new();
    let device = || {
        let request = Request::post("/v1/auth/device")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("client_id=notcho-cli&scope=publish:*"))
            .unwrap();
        through(request, "192.0.2.1", "", &[])
    };
    let github = || {
        through(
            Request::get("/v1/auth/github").body(Body::empty()).unwrap(),
            "192.0.2.1",
            "",
            &[],
        )
    };
    for _ in 0..30 {
        let started = api.send(device()).await;
        assert_eq!(started.status, StatusCode::OK);
        // Dropped, so the fake's few user codes don't run out.
        let code = started.body["device_code"].as_str().unwrap();
        let store = &api.world.store;
        assert!(
            store
                .delete_device(&notcho_marketplace::accounts::hash(code))
                .await
                .unwrap()
        );
        assert_eq!(api.send(github()).await.status, StatusCode::SEE_OTHER);
    }
    let refused = api.send(device()).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.body, json!({ "error": "rate_limited" }));
    let refused = api.send(github()).await;
    assert_eq!(
        (refused.status, error(&refused)),
        (StatusCode::TOO_MANY_REQUESTS, "rate_limited")
    );
}

#[tokio::test]
async fn sign_in_links_are_limited_per_connecting_ip() {
    let api = Api::new();
    for n in 0..20 {
        let sent = api
            .send(sign_in_from("192.0.2.1", &format!("u{n}@example.com")))
            .await;
        assert_eq!(sent.status, StatusCode::ACCEPTED);
    }
    let refused = api.send(sign_in_from("192.0.2.1", "ada@example.com")).await;
    assert_eq!(
        (refused.status, error(&refused)),
        (StatusCode::TOO_MANY_REQUESTS, "rate_limited")
    );
    let elsewhere = api.send(sign_in_from("192.0.2.2", "ada@example.com")).await;
    assert_eq!(elsewhere.status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn a_token_makes_60_writes_a_minute_and_reads_dont_count() {
    let api = Api::new();
    let session = api.session("ada@example.com").await;
    for _ in 0..70 {
        let read = api
            .call(Method::GET, "/v1/account", Some(&session), None)
            .await;
        assert_eq!(read.status, StatusCode::OK);
    }
    for _ in 0..60 {
        let wrote = api
            .call(Method::POST, "/v1/keys/challenge", Some(&session), None)
            .await;
        assert_eq!(wrote.status, StatusCode::OK);
    }
    let refused = api
        .call(Method::POST, "/v1/keys/challenge", Some(&session), None)
        .await;
    assert_eq!(
        (refused.status, error(&refused)),
        (StatusCode::TOO_MANY_REQUESTS, "rate_limited")
    );
    api.world.clock.advance(60);
    let again = api
        .call(Method::POST, "/v1/keys/challenge", Some(&session), None)
        .await;
    assert_eq!(again.status, StatusCode::OK);
}
