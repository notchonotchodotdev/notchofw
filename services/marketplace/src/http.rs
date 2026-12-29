//! The HTTP API (ADR 0032 §7): each route reads its input, calls [`Marketplace`] and writes its
//! answer. Errors are `{ "error": { "code", "message" } }`, except the device grant's token
//! endpoint, which answers in OAuth's form (RFC 6749 §5.2). [`api`] adds the listing and community
//! routes to [`router`]'s.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, FormRejection, JsonRejection, QueryRejection};
use axum::extract::{
    ConnectInfo, DefaultBodyLimit, FromRequest, FromRequestParts, Path, Query, Request, State,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post, put};
use axum::{Form, Json, Router};
use notcho_core::feed::FEED_LIMIT;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::accounts::{Error, Marketplace, OAuthError, Principal, ProfileChange};
use crate::community::{self, Community, RatingInput, ReportDecision, ReportInput, TakedownInput};
use crate::listings::{
    self, BlockAction, BlockInput, Decision, ListingInput, Listings, MAX_BUILD, MAX_PACKAGE,
    PullInput, Search,
};

pub mod payments;

type Market = State<Arc<Marketplace>>;

/// The API's routes, under `/v1`.
pub fn router(market: Arc<Marketplace>) -> Router {
    Router::new()
        .route("/v1/auth/email", post(request_sign_in))
        .route("/v1/auth/email/verify", post(sign_in_with_link))
        .route("/v1/auth/github", get(github))
        .route("/v1/auth/github/callback", get(github_callback))
        .route("/v1/auth/signout", post(sign_out))
        .route("/v1/auth/device", post(start_device))
        .route("/v1/auth/device/decide", post(decide_device))
        .route("/v1/auth/token", post(poll_device))
        .route("/v1/account", get(profile).patch(update_profile))
        .route("/v1/account/domain", put(set_domain))
        .route("/v1/account/domain/verify", post(verify_domain))
        .route("/v1/account/totp", post(begin_totp))
        .route("/v1/account/totp/confirm", post(confirm_totp))
        .route("/v1/account/totp/recovery", post(new_recovery_codes))
        .route("/v1/account/totp/reset", post(reset_totp))
        .route("/v1/tokens", get(tokens).post(create_token))
        .route("/v1/tokens/{id}", delete(revoke_token))
        .route("/v1/keys/challenge", post(key_challenge))
        .route("/v1/keys/link", post(link_key))
        .fallback(|| async { Error::NotFound })
        .with_state(market)
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::InvalidEmail
            | Self::InvalidToken
            | Self::InvalidInput(..)
            | Self::InvalidCode => StatusCode::BAD_REQUEST,
            Self::DomainNotVerified | Self::BadSignature => StatusCode::BAD_REQUEST,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Forbidden | Self::SecondFactorRequired => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::SecondFactorEnabled
            | Self::KeyTaken
            | Self::AccountConflict
            | Self::Conflict
            | Self::DomainTaken => StatusCode::CONFLICT,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::Upstream(_) => StatusCode::BAD_GATEWAY,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        failure(status, self.code(), &self.message())
    }
}

/// The API's error body.
fn failure(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({ "error": { "code": code, "message": message } });
    (status, Json(body)).into_response()
}

/// RFC 6749 §5.2: 400 with `{ error }`, or 401 for a bad client, 500 for the server's own failure.
struct OAuth(OAuthError);

impl IntoResponse for OAuth {
    fn into_response(self) -> Response {
        let status = match self.0 {
            OAuthError::InvalidClient => StatusCode::UNAUTHORIZED,
            OAuthError::ServerError => StatusCode::INTERNAL_SERVER_ERROR,
            OAuthError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            _ => StatusCode::BAD_REQUEST,
        };
        (
            status,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({ "error": self.0.code() })),
        )
            .into_response()
    }
}

/// A JSON body whose rejection is the API's `invalid_input` error.
struct Body<T>(T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Body<T> {
    type Rejection = Error;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Json(value) =
            Json::<T>::from_request(request, state)
                .await
                .map_err(|_: JsonRejection| {
                    Error::InvalidInput("body", "send the JSON this endpoint takes")
                })?;
        Ok(Self(value))
    }
}

/// The request's account, from `Authorization: Bearer <token>`. A write (anything but `GET`)
/// counts against the token's rate limit.
struct Auth(Principal);

impl FromRequestParts<Arc<Marketplace>> for Auth {
    type Rejection = Error;

    async fn from_request_parts(
        parts: &mut Parts,
        market: &Arc<Marketplace>,
    ) -> Result<Self, Self::Rejection> {
        let bearer = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .ok_or(Error::Unauthorized)?;
        let principal = market.authenticate(bearer.trim()).await?;
        if parts.method != Method::GET {
            market.count_write(&principal).await?;
        }
        Ok(Self(principal))
    }
}

/// The proxies whose `X-Forwarded-For` the service believes (`MARKET_TRUSTED_PROXY`): none
/// unless set. `main` adds it to every request as an extension.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedProxies(Vec<(IpAddr, u8)>);

/// An address as a number, and its family's length in bits.
fn bits(ip: IpAddr) -> (u128, u8) {
    match ip {
        IpAddr::V4(v4) => (u128::from(u32::from(v4)), 32),
        IpAddr::V6(v6) => (u128::from(v6), 128),
    }
}

/// `10.0.0.1` (one address; an IPv4-mapped IPv6 one reads as IPv4) or `10.0.0.0/8` (a range).
fn proxy(entry: &str) -> Option<(IpAddr, u8)> {
    let Some((address, prefix)) = entry.split_once('/') else {
        let ip = entry.parse::<IpAddr>().ok()?.to_canonical();
        return Some((ip, bits(ip).1));
    };
    let ip = address.parse::<IpAddr>().ok()?;
    let prefix = prefix.parse::<u8>().ok().filter(|&p| p <= bits(ip).1)?;
    Some((ip, prefix))
}

impl TrustedProxies {
    /// Comma-separated IP addresses and CIDR ranges; empty is none. The error names what isn't
    /// one.
    pub fn parse(value: &str) -> Result<Self, String> {
        value
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                proxy(entry).ok_or_else(|| {
                    format!("MARKET_TRUSTED_PROXY: {entry} isn't an IP address or range")
                })
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// Whether `ip` (canonical) is in one of the ranges: same family, same leading bits.
    fn trusts(&self, ip: IpAddr) -> bool {
        let (address, family) = bits(ip);
        self.0.iter().any(|&(network, prefix)| {
            let (network, length) = bits(network);
            length == family
                && (network ^ address)
                    .checked_shr(u32::from(length - prefix))
                    .unwrap_or(0)
                    == 0
        })
    }

    /// The client's IP: the `peer` that connected, unless it is a trusted proxy; then, walking
    /// `X-Forwarded-For` from the right (what the nearest proxy added), the first address that
    /// isn't one. An entry that isn't an address stops the walk at the last trusted hop.
    #[must_use]
    pub fn client(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let mut client = peer.to_canonical();
        let hops: Vec<String> = headers
            .get_all("x-forwarded-for")
            .iter()
            .flat_map(|value| {
                let text = String::from_utf8_lossy(value.as_bytes()).into_owned();
                text.split(',')
                    .map(|hop| hop.trim().to_owned())
                    .collect::<Vec<_>>()
            })
            .collect();
        for hop in hops.iter().rev() {
            if !self.trusts(client) {
                break;
            }
            let Ok(ip) = hop.parse::<IpAddr>() else {
                break;
            };
            client = ip.to_canonical();
        }
        client
    }
}

/// The client's IP: the connecting peer's, or behind a trusted proxy the one it forwarded.
pub(crate) struct ClientIp(pub(crate) String);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let none = TrustedProxies::default();
        let proxies = parts.extensions.get::<TrustedProxies>().unwrap_or(&none);
        let ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map_or_else(String::new, |ConnectInfo(address)| {
                proxies.client(address.ip(), &parts.headers).to_string()
            });
        Ok(Self(ip))
    }
}

fn token(value: String) -> Json<Value> {
    Json(json!({ "token": value }))
}

#[derive(Deserialize)]
struct EmailInput {
    email: String,
}

async fn request_sign_in(
    State(market): Market,
    ClientIp(ip): ClientIp,
    Body(input): Body<EmailInput>,
) -> Result<StatusCode, Error> {
    market.request_sign_in(&input.email, &ip).await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct TokenInput {
    token: String,
}

async fn sign_in_with_link(
    State(market): Market,
    Body(input): Body<TokenInput>,
) -> Result<Json<Value>, Error> {
    Ok(token(market.sign_in_with_link(&input.token).await?))
}

async fn github(State(market): Market, ClientIp(ip): ClientIp) -> Result<Redirect, Error> {
    Ok(Redirect::to(&market.github_sign_in_url(&ip).await?))
}

#[derive(Deserialize)]
struct Callback {
    code: String,
    state: String,
}

async fn github_callback(
    State(market): Market,
    query: Result<Query<Callback>, QueryRejection>,
) -> Result<Json<Value>, Error> {
    let Query(callback) = query.map_err(|_| Error::InvalidToken)?;
    Ok(token(
        market
            .sign_in_with_github(&callback.code, &callback.state)
            .await?,
    ))
}

async fn sign_out(State(market): Market, Auth(principal): Auth) -> Result<StatusCode, Error> {
    market.sign_out(&principal).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct DeviceInput {
    client_id: String,
    #[serde(default)]
    scope: String,
}

async fn start_device(
    State(market): Market,
    ClientIp(ip): ClientIp,
    form: Result<Form<DeviceInput>, FormRejection>,
) -> Response {
    let Ok(Form(input)) = form else {
        return OAuth(OAuthError::InvalidRequest).into_response();
    };
    match market
        .start_device(&input.client_id, &input.scope, &ip)
        .await
    {
        Ok(started) => Json(started).into_response(),
        Err(error) => OAuth(error).into_response(),
    }
}

#[derive(Deserialize)]
struct PollInput {
    grant_type: String,
    device_code: String,
    client_id: String,
}

async fn poll_device(
    State(market): Market,
    form: Result<Form<PollInput>, FormRejection>,
) -> Response {
    let Ok(Form(input)) = form else {
        return OAuth(OAuthError::InvalidRequest).into_response();
    };
    match market
        .poll_device(&input.client_id, &input.grant_type, &input.device_code)
        .await
    {
        Ok(issued) => {
            let body = json!({ "access_token": issued.token, "token_type": "Bearer", "scope": issued.scope });
            ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
        }
        Err(error) => OAuth(error).into_response(),
    }
}

#[derive(Deserialize)]
struct DecideInput {
    user_code: String,
    approve: bool,
    code: Option<String>,
}

async fn decide_device(
    State(market): Market,
    Auth(principal): Auth,
    ClientIp(ip): ClientIp,
    Body(input): Body<DecideInput>,
) -> Result<StatusCode, Error> {
    market
        .decide_device(
            &principal,
            &ip,
            &input.user_code,
            input.approve,
            input.code.as_deref(),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn profile(State(market): Market, Auth(principal): Auth) -> Result<Response, Error> {
    Ok(Json(market.profile(&principal).await?).into_response())
}

async fn update_profile(
    State(market): Market,
    Auth(principal): Auth,
    Body(change): Body<ProfileChange>,
) -> Result<Response, Error> {
    Ok(Json(market.update_profile(&principal, &change).await?).into_response())
}

#[derive(Deserialize)]
struct DomainInput {
    domain: String,
}

async fn set_domain(
    State(market): Market,
    Auth(principal): Auth,
    Body(input): Body<DomainInput>,
) -> Result<Response, Error> {
    Ok(Json(market.set_domain(&principal, &input.domain).await?).into_response())
}

async fn verify_domain(State(market): Market, Auth(principal): Auth) -> Result<StatusCode, Error> {
    market.verify_domain(&principal).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn begin_totp(State(market): Market, Auth(principal): Auth) -> Result<Response, Error> {
    Ok(Json(market.begin_totp(&principal).await?).into_response())
}

#[derive(Deserialize)]
struct CodeInput {
    code: String,
}

fn recovery_codes(codes: Vec<String>) -> Response {
    Json(json!({ "recovery_codes": codes })).into_response()
}

async fn confirm_totp(
    State(market): Market,
    Auth(principal): Auth,
    Body(input): Body<CodeInput>,
) -> Result<Response, Error> {
    Ok(recovery_codes(
        market.confirm_totp(&principal, &input.code).await?,
    ))
}

async fn new_recovery_codes(
    State(market): Market,
    Auth(principal): Auth,
    Body(input): Body<CodeInput>,
) -> Result<Response, Error> {
    Ok(recovery_codes(
        market.new_recovery_codes(&principal, &input.code).await?,
    ))
}

#[derive(Deserialize)]
struct RecoveryInput {
    recovery_code: String,
}

async fn reset_totp(
    State(market): Market,
    Auth(principal): Auth,
    Body(input): Body<RecoveryInput>,
) -> Result<StatusCode, Error> {
    market.reset_totp(&principal, &input.recovery_code).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn tokens(State(market): Market, Auth(principal): Auth) -> Result<Response, Error> {
    Ok(Json(market.tokens(&principal).await?).into_response())
}

#[derive(Deserialize)]
struct NewTokenInput {
    label: String,
    scopes: Vec<String>,
    code: String,
}

async fn create_token(
    State(market): Market,
    Auth(principal): Auth,
    Body(input): Body<NewTokenInput>,
) -> Result<Response, Error> {
    let made = market
        .create_token(&principal, &input.label, &input.scopes, &input.code)
        .await?;
    Ok((StatusCode::CREATED, Json(made)).into_response())
}

async fn revoke_token(
    State(market): Market,
    Auth(principal): Auth,
    Path(id): Path<String>,
) -> Result<StatusCode, Error> {
    market.revoke_token(&principal, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn key_challenge(State(market): Market, Auth(principal): Auth) -> Result<Response, Error> {
    Ok(Json(market.key_challenge(&principal).await?).into_response())
}

#[derive(Deserialize)]
struct LinkInput {
    nonce: String,
    key: String,
    signature: String,
    /// A TOTP code, needed with an API token.
    code: Option<String>,
}

async fn link_key(
    State(market): Market,
    Auth(principal): Auth,
    Body(input): Body<LinkInput>,
) -> Result<StatusCode, Error> {
    market
        .link_key(
            &principal,
            &input.nonce,
            &input.key,
            &input.signature,
            input.code.as_deref(),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// Listings, uploads and versions (ADR 0032 §7).

type Shop = State<Arc<Listings>>;

/// The whole service: [`router`]'s routes, the listing routes, the community routes and the
/// website ([`crate::web`]).
pub fn api(community: Arc<Community>) -> Router {
    let listings = community.listings().clone();
    let routes = Router::new()
        .route("/v1/listings", get(search))
        .route("/v1/listings/{id}", put(put_listing))
        .route(
            "/v1/listings/{id}/versions",
            post(upload).layer(DefaultBodyLimit::max(MAX_PACKAGE)),
        )
        .route(
            "/v1/listings/{id}/versions/{version}/builds/{os}",
            put(upload_build).layer(DefaultBodyLimit::max(MAX_BUILD)),
        )
        .route("/v1/listings/{id}/uploads", get(uploads))
        .route("/v1/review/queue", get(queue))
        .route("/v1/review/{id}/{version}", get(review).post(decide))
        .route("/v1/review/{id}/{version}/{os}", post(decide_build))
        .route("/v1/catalog", get(catalog))
        .route("/v1/listings/{id}/blocks", post(block))
        .route(
            "/v1/listings/{id}/blocks/{block}/{action}",
            post(act_on_block),
        )
        .route("/v1/moderation/blocks", get(open_blocks))
        .route("/v1/listings/{id}/versions/{version}/pull", post(pull))
        .route(
            "/v1/listings/{id}/feed",
            get(feed)
                .put(put_feed)
                .layer(DefaultBodyLimit::max(FEED_LIMIT)),
        )
        .route("/p/{*path}", get(download))
        .route("/a/{*path}", get(download))
        .with_state(listings.clone());
    router(listings.market().clone())
        .merge(routes)
        .merge(community_routes(community.clone()))
        .merge(crate::web::router(community))
}

impl IntoResponse for listings::Error {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::Account(error) => return error.clone().into_response(),
            Self::InvalidPackage(_)
            | Self::WrongPlugin(_)
            | Self::Unsigned
            | Self::InvalidFeed(_) => StatusCode::BAD_REQUEST,
            Self::IdReserved(_) | Self::KeyNotLinked | Self::Delisted => StatusCode::FORBIDDEN,
            Self::IdTaken
            | Self::VersionNotNewer
            | Self::BuildExists
            | Self::NotInReview
            | Self::VersionNotApproved
            | Self::AlreadyDecided
            | Self::NotPublished => StatusCode::CONFLICT,
            Self::TooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
        };
        failure(status, self.code(), &self.message())
    }
}

impl FromRequestParts<Arc<Listings>> for Auth {
    type Rejection = Error;

    async fn from_request_parts(
        parts: &mut Parts,
        listings: &Arc<Listings>,
    ) -> Result<Self, Self::Rejection> {
        Self::from_request_parts(parts, listings.market()).await
    }
}

/// An upload's bytes; a body over the route's limit is `too_large`.
fn upload_body(body: Result<Bytes, BytesRejection>, most: usize) -> Result<Bytes, listings::Error> {
    body.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            listings::Error::TooLarge(most)
        } else {
            Error::InvalidInput("body", "the upload didn't arrive whole").into()
        }
    })
}

async fn search(
    State(shop): Shop,
    query: Result<Query<Search>, QueryRejection>,
) -> Result<Response, listings::Error> {
    let Query(query) =
        query.map_err(|_| Error::InvalidInput("query", "use kind, category and page"))?;
    let found = shop.search(&query).await?;
    Ok(Json(json!({ "listings": found })).into_response())
}

async fn put_listing(
    State(shop): Shop,
    Auth(principal): Auth,
    Path(id): Path<String>,
    Body(input): Body<ListingInput>,
) -> Result<Response, listings::Error> {
    Ok(Json(shop.put_listing(&principal, &id, &input).await?).into_response())
}

async fn upload(
    State(shop): Shop,
    Auth(principal): Auth,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, listings::Error> {
    let bytes = upload_body(body, MAX_PACKAGE)?;
    let made = shop.upload(&principal, &id, &bytes).await?;
    Ok((StatusCode::CREATED, Json(made)).into_response())
}

#[derive(Deserialize)]
struct BuildFile {
    file: String,
}

async fn upload_build(
    State(shop): Shop,
    Auth(principal): Auth,
    Path((id, version, os)): Path<(String, String, String)>,
    query: Result<Query<BuildFile>, QueryRejection>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, listings::Error> {
    let Query(BuildFile { file }) =
        query.map_err(|_| Error::InvalidInput("file", "name the file: ?file=<name>"))?;
    let bytes = upload_body(body, MAX_BUILD)?;
    let made = shop
        .upload_build(&principal, &id, &version, &os, &file, &bytes)
        .await?;
    Ok((StatusCode::CREATED, Json(made)).into_response())
}

async fn uploads(
    State(shop): Shop,
    Auth(principal): Auth,
    Path(id): Path<String>,
) -> Result<Response, listings::Error> {
    let versions = shop.uploads(&principal, &id).await?;
    Ok(Json(json!({ "versions": versions })).into_response())
}

// The review queue (NOT-479).

async fn queue(State(shop): Shop, Auth(principal): Auth) -> Result<Response, listings::Error> {
    let queue = shop.queue(&principal).await?;
    Ok(Json(json!({ "queue": queue })).into_response())
}

async fn review(
    State(shop): Shop,
    Auth(principal): Auth,
    Path((id, version)): Path<(String, String)>,
) -> Result<Response, listings::Error> {
    Ok(Json(shop.review(&principal, &id, &version).await?).into_response())
}

async fn decide(
    State(shop): Shop,
    Auth(principal): Auth,
    Path((id, version)): Path<(String, String)>,
    Body(decision): Body<Decision>,
) -> Result<Response, listings::Error> {
    let view = shop
        .decide(&principal, &id, &version, None, &decision)
        .await?;
    Ok(Json(view).into_response())
}

async fn decide_build(
    State(shop): Shop,
    Auth(principal): Auth,
    Path((id, version, os)): Path<(String, String, String)>,
    Body(decision): Body<Decision>,
) -> Result<Response, listings::Error> {
    let view = shop
        .decide(&principal, &id, &version, Some(&os), &decision)
        .await?;
    Ok(Json(view).into_response())
}

// Countersigned packages, the catalog, revocations and feeds (NOT-480).

/// `body` as JSON that caches and CDNs may keep for 5 minutes (ADR 0032 §3).
fn cached(body: impl Into<axum::body::Body>, kind: &'static str) -> Response {
    let headers = [
        (header::CONTENT_TYPE, HeaderValue::from_static(kind)),
        (
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=300"),
        ),
    ];
    (headers, body.into()).into_response()
}

async fn catalog(State(shop): Shop) -> Result<Response, listings::Error> {
    Ok(cached(shop.catalog().await?, "application/json"))
}

async fn block(
    State(shop): Shop,
    Auth(principal): Auth,
    Path(id): Path<String>,
    Body(input): Body<BlockInput>,
) -> Result<Response, listings::Error> {
    let made = shop.block(&principal, &id, &input).await?;
    Ok((StatusCode::CREATED, Json(made)).into_response())
}

#[derive(Deserialize)]
struct Why {
    reason: String,
    /// A fresh TOTP code, which a reviewer's step takes.
    #[serde(default)]
    code: Option<String>,
}

async fn act_on_block(
    State(shop): Shop,
    Auth(principal): Auth,
    Path((id, block, action)): Path<(String, String, String)>,
    Body(why): Body<Why>,
) -> Result<Response, listings::Error> {
    let (Ok(block), Some(action)) = (block.parse(), BlockAction::parse(&action)) else {
        return Err(Error::NotFound.into());
    };
    let view = shop
        .act_on_block(
            &principal,
            &id,
            block,
            action,
            &why.reason,
            why.code.as_deref(),
        )
        .await?;
    Ok(Json(view).into_response())
}

async fn open_blocks(
    State(shop): Shop,
    Auth(principal): Auth,
) -> Result<Response, listings::Error> {
    let blocks = shop.open_blocks(&principal).await?;
    Ok(Json(json!({ "blocks": blocks })).into_response())
}

async fn pull(
    State(shop): Shop,
    Auth(principal): Auth,
    Path((id, version)): Path<(String, String)>,
    Body(input): Body<PullInput>,
) -> Result<Response, listings::Error> {
    Ok(Json(shop.pull(&principal, &id, &version, &input).await?).into_response())
}

async fn put_feed(
    State(shop): Shop,
    Auth(principal): Auth,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Result<StatusCode, listings::Error> {
    let bytes = upload_body(body, FEED_LIMIT)?;
    shop.put_feed(&principal, &id, &bytes).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn feed(State(shop): Shop, Path(id): Path<String>) -> Result<Response, listings::Error> {
    Ok(cached(shop.feed(&id).await?, "application/json"))
}

/// A published file, cached briefly like the catalog: a pulled or blocked file must leave caches
/// soon, and an app build's path doesn't name its content.
async fn download(State(shop): Shop, uri: Uri) -> Result<Response, listings::Error> {
    let bytes = shop.download(uri.path().trim_start_matches('/')).await?;
    Ok(cached(bytes, "application/octet-stream"))
}

// Ratings, reviews, reports and takedowns (NOT-484). The listing's page and a version's are read
// here, so a delisted listing's are hidden.

type Town = State<Arc<Community>>;

fn community_routes(community: Arc<Community>) -> Router {
    Router::new()
        .route("/v1/listings/{id}", get(listing))
        .route("/v1/listings/{id}/versions/{version}", get(version))
        .route("/v1/listings/{id}/reviews", get(reviews).post(rate))
        .route("/v1/listings/{id}/reviews/{review}", delete(delete_review))
        .route("/v1/listings/{id}/reviews/{review}/reply", post(reply))
        .route("/v1/listings/{id}/takedowns", get(takedowns))
        .route("/v1/reports", post(report))
        .route("/v1/moderation/reports", get(open_reports))
        .route("/v1/moderation/reports/{id}", post(decide_report))
        .route("/v1/moderation/takedowns", post(take_down))
        .with_state(community)
}

impl IntoResponse for community::Error {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::Listing(error) => return error.clone().into_response(),
            Self::NotEligible => StatusCode::FORBIDDEN,
            Self::AlreadyReplied | Self::AlreadyDecided => StatusCode::CONFLICT,
        };
        failure(status, self.code(), &self.message())
    }
}

impl FromRequestParts<Arc<Community>> for Auth {
    type Rejection = Error;

    async fn from_request_parts(
        parts: &mut Parts,
        community: &Arc<Community>,
    ) -> Result<Self, Self::Rejection> {
        Self::from_request_parts(parts, community.listings().market()).await
    }
}

async fn listing(State(town): Town, Path(id): Path<String>) -> Result<Response, community::Error> {
    Ok(Json(town.listing(&id).await?).into_response())
}

async fn version(
    State(town): Town,
    Path((id, version)): Path<(String, String)>,
) -> Result<Response, community::Error> {
    Ok(Json(town.version(&id, &version).await?).into_response())
}

#[derive(Deserialize)]
struct Page {
    page: Option<i64>,
}

async fn reviews(
    State(town): Town,
    Path(id): Path<String>,
    query: Result<Query<Page>, QueryRejection>,
) -> Result<Response, community::Error> {
    let Query(Page { page }) =
        query.map_err(|_| Error::InvalidInput("page", "pages are numbers"))?;
    let reviews = town.reviews(&id, page).await?;
    Ok(Json(json!({ "reviews": reviews })).into_response())
}

async fn rate(
    State(town): Town,
    Auth(principal): Auth,
    Path(id): Path<String>,
    Body(input): Body<RatingInput>,
) -> Result<Response, community::Error> {
    Ok(Json(town.rate(&principal, &id, &input).await?).into_response())
}

async fn delete_review(
    State(town): Town,
    Auth(principal): Auth,
    Path((id, review)): Path<(String, String)>,
) -> Result<StatusCode, community::Error> {
    town.delete_review(&principal, &id, &review).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ReplyInput {
    text: String,
}

async fn reply(
    State(town): Town,
    Auth(principal): Auth,
    Path((id, review)): Path<(String, String)>,
    Body(input): Body<ReplyInput>,
) -> Result<Response, community::Error> {
    Ok(Json(town.reply(&principal, &id, &review, &input.text).await?).into_response())
}

async fn takedowns(
    State(town): Town,
    Auth(principal): Auth,
    Path(id): Path<String>,
) -> Result<Response, community::Error> {
    Ok(Json(town.takedowns(&principal, &id).await?).into_response())
}

async fn report(
    State(town): Town,
    Auth(principal): Auth,
    Body(input): Body<ReportInput>,
) -> Result<Response, community::Error> {
    let id = town.report(&principal, &input).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))).into_response())
}

async fn open_reports(
    State(town): Town,
    Auth(principal): Auth,
) -> Result<Response, community::Error> {
    let reports = town.reports(&principal).await?;
    Ok(Json(json!({ "reports": reports })).into_response())
}

async fn decide_report(
    State(town): Town,
    Auth(principal): Auth,
    Path(id): Path<String>,
    Body(decision): Body<ReportDecision>,
) -> Result<StatusCode, community::Error> {
    town.decide_report(&principal, &id, &decision).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn take_down(
    State(town): Town,
    Auth(principal): Auth,
    Body(input): Body<TakedownInput>,
) -> Result<Response, community::Error> {
    let done = town.take_down(&principal, &input).await?;
    Ok((StatusCode::CREATED, Json(done)).into_response())
}
