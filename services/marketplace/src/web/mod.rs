//! The website (ADR 0032 Decisions 2, spec §5.5; NOT-481): server-rendered HTML the service
//! serves at its own origin beside the API. Pages call the rules in-process, as [`crate::http`]
//! does. A browser's session is an `HttpOnly`, `Secure`, `SameSite=Lax` cookie, and a form is
//! taken only from the site's own origin (CSRF). No JavaScript; one stylesheet, `web/style.css`,
//! re-themed through its CSS variables. [`public`] has the catalog and listing pages, [`account`]
//! sign-in, the device grant's page and the developer's dashboard, [`sales`] the developer's sales
//! and payouts and [`restore`] the page that activates a device for a license
//! ([`payments_router`], merged beside the payment API).

use std::sync::Arc;

use axum::Router;
use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{Form, FromRequest, FromRequestParts, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::de::DeserializeOwned;

use crate::accounts::{self, Marketplace, Principal};
use crate::community::{self, Community};
use crate::listings;
use crate::payments::{self, Payments};

mod account;
mod public;
mod restore;
mod sales;

type Town = State<Arc<Community>>;

/// The session cookie. `__Host-` makes browsers keep it to this origin, over HTTPS, on `/`.
const SESSION: &str = "__Host-session";
/// The GitHub sign-in's OAuth state, so only the browser that started it can finish it.
const GITHUB_STATE: &str = "__Host-github";
/// Where signing in returns to: the page that sent the browser to sign in (NOT-540). A cookie
/// rather than a parameter, so it survives an emailed link opened in this browser and the GitHub
/// round trip beside its state, and no link can name it.
const BACK: &str = "__Host-back";
/// As long as a sign-in link works.
const BACK_SECONDS: i64 = 15 * 60;
const STYLESHEET: &str = include_str!("../../web/style.css");
/// Pages load nothing but the stylesheet and `https:` images (icons and screenshots), and post
/// forms only to the site.
const POLICY: &str = "default-src 'none'; style-src 'self'; img-src https:; form-action 'self'; \
                      frame-ancestors 'none'; base-uri 'none'";

/// The website's routes.
pub fn router(community: Arc<Community>) -> Router {
    Router::new()
        .route("/", get(public::catalog))
        .route("/listings/{id}", get(public::listing))
        .route("/style.css", get(stylesheet))
        .route(
            "/sign-in",
            get(account::sign_in_page).post(account::sign_in),
        )
        .route("/sign-in/email", post(account::email_link))
        .route("/sign-in/github", get(account::github))
        .route("/sign-in/github/callback", get(account::github_callback))
        .route("/sign-out", post(account::sign_out))
        .route(
            "/device",
            get(account::device_page).post(account::decide_device),
        )
        .route("/account", get(account::dashboard))
        .route("/account/totp", post(account::begin_totp))
        .route("/account/totp/confirm", post(account::confirm_totp))
        .route("/account/totp/recovery", post(account::new_recovery_codes))
        .route("/account/totp/reset", post(account::reset_totp))
        .route("/account/tokens", post(account::create_token))
        .route("/account/tokens/{id}/revoke", post(account::revoke_token))
        .layer(middleware::from_fn_with_state(
            community.listings().market().site().to_owned(),
            same_origin,
        ))
        .with_state(community)
}

/// The pages of payments: the developer's sales and payouts, buying and restoring a purchase,
/// and the account's licenses and their devices.
pub fn payments_router(payments: Arc<Payments>) -> Router {
    let site = payments.listings().market().site().to_owned();
    Router::new()
        .route("/account/sales", get(sales::sales))
        .route(
            "/restore/{id}",
            get(restore::restore_page).post(restore::activate),
        )
        .route("/buy/{id}", get(restore::buy_page).post(restore::buy))
        .route("/account/licenses", get(restore::licenses))
        .route(
            "/account/licenses/{id}/deactivate",
            post(restore::deactivate),
        )
        .layer(middleware::from_fn_with_state(site, same_origin))
        .with_state(payments)
}

async fn stylesheet() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        STYLESHEET,
    )
        .into_response()
}

/// CSRF: a form (anything but a safe method) must come from the site's own pages. Browsers send
/// `Origin` with every `POST`.
async fn same_origin(State(site): State<String>, request: Request, next: Next) -> Response {
    let origin = request.headers().get(header::ORIGIN);
    if request.method().is_safe() || origin.is_some_and(|o| o.as_bytes() == site.as_bytes()) {
        next.run(request).await
    } else {
        Failure(
            StatusCode::FORBIDDEN,
            "This form came from another site.".to_owned(),
        )
        .into_response()
    }
}

/// `text` safe inside HTML text and double-quoted attributes.
fn esc(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            '\'' => safe.push_str("&#39;"),
            _ => safe.push(c),
        }
    }
    safe
}

/// A whole page: `main` (already HTML) in the site's frame, titled `title` (text).
fn page(status: StatusCode, title: &str, main: &str) -> Response {
    let body = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{} · notcho marketplace</title>\n<link rel=\"stylesheet\" href=\"/style.css\">\n\
         </head>\n<body>\n<a class=\"skip\" href=\"#main\">Skip to content</a>\n\
         <header><nav aria-label=\"Site\"><a href=\"/\">notcho marketplace</a> \
         <a href=\"/account\">Your account</a></nav></header>\n<main id=\"main\">\n{main}\n</main>\n\
         </body>\n</html>\n",
        esc(title)
    );
    let headers = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CONTENT_SECURITY_POLICY, POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        // Sign-in and device pages carry secrets in their address.
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    (status, headers, body).into_response()
}

/// A failed request, as a page: its status and the message the API would give.
struct Failure(StatusCode, String);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let main = format!("<h1>Something went wrong</h1>\n<p>{}</p>", esc(&self.1));
        page(self.0, "Something went wrong", &main)
    }
}

impl From<accounts::Error> for Failure {
    fn from(error: accounts::Error) -> Self {
        Self(error.clone().into_response().status(), error.message())
    }
}

impl From<listings::Error> for Failure {
    fn from(error: listings::Error) -> Self {
        Self(error.clone().into_response().status(), error.message())
    }
}

impl From<payments::Error> for Failure {
    fn from(error: payments::Error) -> Self {
        Self(error.clone().into_response().status(), error.message())
    }
}

impl From<community::Error> for Failure {
    fn from(error: community::Error) -> Self {
        Self(error.clone().into_response().status(), error.message())
    }
}

fn invalid(field: &'static str, why: &'static str) -> Failure {
    accounts::Error::InvalidInput(field, why).into()
}

/// A query string whose rejection is a page.
struct Q<T>(T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for Q<T> {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Failure> {
        let Query(value) = Query::<T>::from_request_parts(parts, state)
            .await
            .map_err(|_: QueryRejection| invalid("address", "the link isn't complete"))?;
        Ok(Self(value))
    }
}

/// A form body whose rejection is a page.
struct F<T>(T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for F<T> {
    type Rejection = Failure;

    async fn from_request(request: Request, state: &S) -> Result<Self, Failure> {
        let Form(value) = Form::<T>::from_request(request, state)
            .await
            .map_err(|_: FormRejection| invalid("form", "fill in the form on this page"))?;
        Ok(Self(value))
    }
}

/// A page number from the address: none is the first page; [`listings`] and [`community`] check
/// the range.
fn page_number(text: Option<&str>) -> Result<Option<i64>, Failure> {
    text.map(|t| t.parse().map_err(|_| invalid("page", "pages are numbers")))
        .transpose()
}

/// The cookie `name` the browser sent.
fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| {
            let value = pair.trim().strip_prefix(name)?.strip_prefix('=')?;
            Some(value.to_owned())
        })
}

/// `path` when signing in may return to it: a path on this site (`/`, not `//`) of only the
/// characters an address needs no escaping for, at most 512 bytes. So no absolute URL, `//host`,
/// backslash or percent-encoding passes, nor anything a cookie can't hold.
fn back_to(path: &str) -> Option<&str> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/-._~:=&?+".contains(&b);
    let safe = path.len() <= 512
        && path.starts_with('/')
        && !path.starts_with("//")
        && path.bytes().all(plain);
    safe.then_some(path)
}

/// A `Set-Cookie` value for a cookie scripts can't read, sent only over HTTPS and on top-level
/// navigations from other sites; `seconds` 0 removes it.
fn set_cookie(name: &str, value: &str, seconds: i64) -> String {
    format!("{name}={value}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={seconds}")
}

/// The signed-in browser's principal, from the session cookie. Without a live session the
/// browser goes to sign in. A form counts against the session's write limit, as the API's do.
struct Session(Principal);

impl FromRequestParts<Arc<Community>> for Session {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        town: &Arc<Community>,
    ) -> Result<Self, Response> {
        Self::of(parts, town.listings().market()).await
    }
}

impl FromRequestParts<Arc<Payments>> for Session {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, till: &Arc<Payments>) -> Result<Self, Response> {
        Self::of(parts, till.listings().market()).await
    }
}

impl Session {
    async fn of(parts: &Parts, market: &Marketplace) -> Result<Self, Response> {
        let token = cookie(&parts.headers, SESSION).unwrap_or_default();
        let principal = match market.authenticate(&token).await {
            Ok(principal) => principal,
            Err(accounts::Error::Unauthorized) => {
                let back = (parts.method.is_safe().then(|| parts.uri.path_and_query()))
                    .flatten()
                    .and_then(|path| back_to(path.as_str()));
                let cookies =
                    back.map(|path| (header::SET_COOKIE, set_cookie(BACK, path, BACK_SECONDS)));
                let headers = axum::response::AppendHeaders(cookies);
                return Err((headers, Redirect::to("/sign-in")).into_response());
            }
            Err(error) => return Err(Failure::from(error).into_response()),
        };
        if !parts.method.is_safe() {
            market
                .count_write(&principal)
                .await
                .map_err(|error| Failure::from(error).into_response())?;
        }
        Ok(Self(principal))
    }
}
