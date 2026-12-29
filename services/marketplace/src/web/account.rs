//! Sign-in (an emailed link or GitHub), the device grant's page for `notcho login`, and the
//! developer's dashboard: their listings and versions with review states and reasons, TOTP set-up
//! and its recovery codes, and API tokens.

use std::fmt::Write as _;

use axum::extract::Path;
use axum::response::AppendHeaders;
use serde::Deserialize;

use super::public::system_name;
use super::*;
use crate::accounts::SESSION_SECONDS;
use crate::http::ClientIp;
use crate::listings::VersionView;

/// The GitHub sign-in's state lives as long as the state itself.
const GITHUB_STATE_SECONDS: i64 = 10 * 60;
const CODE_FIELD: &str = "<label for=\"code\">Code from your authenticator app</label>\n\
     <input id=\"code\" name=\"code\" inputmode=\"numeric\" autocomplete=\"one-time-code\"";

/// Signed in with `session`: keep it in the cookie and go back to the page that sent the browser
/// to sign in (NOT-540), else to the dashboard.
fn signed_in(session: &str, headers: &HeaderMap, extra: Option<String>) -> Response {
    let back = cookie(headers, BACK);
    let to = back.as_deref().and_then(back_to).unwrap_or("/account");
    let cookies = [
        Some(set_cookie(SESSION, session, SESSION_SECONDS)),
        back.is_some().then(|| set_cookie(BACK, "", 0)),
        extra,
    ];
    let headers = cookies
        .into_iter()
        .flatten()
        .map(|c| (header::SET_COOKIE, c));
    (AppendHeaders(headers.collect::<Vec<_>>()), Redirect::to(to)).into_response()
}

fn done(title: &str, text: &str) -> Response {
    page(
        StatusCode::OK,
        title,
        &format!("<h1>{title}</h1>\n<p>{text}</p>"),
    )
}

#[derive(Deserialize)]
pub(super) struct LinkQuery {
    token: Option<String>,
}

/// The sign-in page; from an emailed link (`?token=`), a button that posts the token back, so a
/// mail scanner opening the link doesn't use it up.
pub(super) async fn sign_in_page(Q(query): Q<LinkQuery>) -> Response {
    let main = match query.token {
        Some(token) => format!(
            "<h1>Sign in</h1>\n<form method=\"post\" action=\"/sign-in\">\n\
             <input type=\"hidden\" name=\"token\" value=\"{}\">\n\
             <button type=\"submit\">Sign in</button>\n</form>",
            esc(&token)
        ),
        None => "<h1>Sign in</h1>\n<p>We email you a link that signs you in.</p>\n\
                 <form method=\"post\" action=\"/sign-in/email\">\n\
                 <label for=\"email\">Email</label>\n\
                 <input id=\"email\" name=\"email\" type=\"email\" autocomplete=\"email\" required>\n\
                 <button type=\"submit\">Email me a link</button>\n</form>\n\
                 <p><a href=\"/sign-in/github\">Sign in with GitHub</a></p>"
            .to_owned(),
    };
    page(StatusCode::OK, "Sign in", &main)
}

#[derive(Deserialize)]
pub(super) struct TokenForm {
    token: String,
}

pub(super) async fn sign_in(
    State(town): Town,
    headers: HeaderMap,
    F(form): F<TokenForm>,
) -> Result<Response, Failure> {
    let session = town
        .listings()
        .market()
        .sign_in_with_link(&form.token)
        .await?;
    Ok(signed_in(&session, &headers, None))
}

#[derive(Deserialize)]
pub(super) struct EmailForm {
    email: String,
}

pub(super) async fn email_link(
    State(town): Town,
    ClientIp(ip): ClientIp,
    F(form): F<EmailForm>,
) -> Result<Response, Failure> {
    let market = town.listings().market();
    market.request_sign_in(&form.email, &ip).await?;
    let text = format!(
        "We sent a sign-in link to {}. It works once, within 15 minutes.",
        esc(form.email.trim())
    );
    Ok(done("Check your email", &text))
}

/// Starts GitHub sign-in, keeping its state in a cookie for the callback to match.
pub(super) async fn github(State(town): Town, ClientIp(ip): ClientIp) -> Result<Response, Failure> {
    let to = town.listings().market().github_sign_in_url(&ip).await?;
    let state = url::Url::parse(&to)
        .ok()
        .and_then(|url| {
            url.query_pairs()
                .find(|(name, _)| name == "state")
                .map(|(_, value)| value.into_owned())
        })
        .unwrap_or_default();
    let cookie = set_cookie(GITHUB_STATE, &state, GITHUB_STATE_SECONDS);
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to(&to)).into_response())
}

#[derive(Deserialize)]
pub(super) struct Callback {
    code: String,
    state: String,
}

/// GitHub's callback (the OAuth app's callback URL is `<site>/sign-in/github/callback`).
pub(super) async fn github_callback(
    State(town): Town,
    headers: HeaderMap,
    Q(callback): Q<Callback>,
) -> Result<Response, Failure> {
    if cookie(&headers, GITHUB_STATE).as_deref() != Some(callback.state.as_str()) {
        let why = "Start signing in again from this browser.";
        return Err(Failure(StatusCode::BAD_REQUEST, why.to_owned()));
    }
    let session = town
        .listings()
        .market()
        .sign_in_with_github(&callback.code, &callback.state)
        .await?;
    let cleared = set_cookie(GITHUB_STATE, "", 0);
    Ok(signed_in(&session, &headers, Some(cleared)))
}

pub(super) async fn sign_out(
    State(town): Town,
    Session(principal): Session,
) -> Result<Response, Failure> {
    town.listings().market().sign_out(&principal).await?;
    let cookie = set_cookie(SESSION, "", 0);
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response())
}

#[derive(Deserialize)]
pub(super) struct DeviceQuery {
    code: Option<String>,
}

/// How long ago a device request `age` seconds old started.
fn ago(age: i64) -> String {
    match age / 60 {
        0 => "less than a minute ago".to_owned(),
        1 => "1 minute ago".to_owned(),
        minutes => format!("{minutes} minutes ago"),
    }
}

/// Where `notcho login` sends the developer: the code it shows, typed (never filled in from the
/// link, RFC 8628 §5.4), then its request's scopes and age, then a TOTP code to approve it. What
/// the link's request asks for is shown here too, so a link from someone else's request stands
/// out at once.
pub(super) async fn device_page(
    State(town): Town,
    Session(principal): Session,
    ClientIp(ip): ClientIp,
    Q(query): Q<DeviceQuery>,
) -> Result<Response, Failure> {
    let market = town.listings().market();
    let request = match query.code.as_deref() {
        Some(code) => market.device_request(&principal, &ip, code).await?,
        None => None,
    };
    let about = request.map_or_else(String::new, |(age, scopes)| {
        format!(
            "<p>The link you opened is for a sign-in of notcho login that asks for {} and \
             started {}. If you didn't just run notcho login yourself, close this page.</p>\n",
            esc(&scopes.join(" ")),
            ago(age)
        )
    });
    let main = format!(
        "<h1>Sign in notcho login</h1>\n\
         {about}<p>Type the code notcho login shows.</p>\n\
         <form method=\"post\" action=\"/device\">\n\
         <label for=\"user_code\">Code shown by notcho login</label>\n\
         <input id=\"user_code\" name=\"user_code\" autocomplete=\"off\" required>\n\
         <button type=\"submit\">Continue</button>\n</form>"
    );
    Ok(page(StatusCode::OK, "Sign in notcho login", &main))
}

/// The device page's second step: the typed code's request, its scopes and age, to approve with a
/// TOTP code or deny.
async fn device_request_page(
    town: &Community,
    principal: &Principal,
    ip: &str,
    user_code: &str,
) -> Result<Response, Failure> {
    let market = town.listings().market();
    let request = market.device_request(principal, ip, user_code).await?;
    let (age, scopes) = request.ok_or(accounts::Error::InvalidToken)?;
    let main = format!(
        "<h1>Sign in notcho login</h1>\n\
         <p>This sign-in of notcho login asks for {} and started {}. If you didn't just run \
         notcho login yourself, deny it.</p>\n\
         <form method=\"post\" action=\"/device\">\n\
         <input type=\"hidden\" name=\"user_code\" value=\"{}\">\n\
         {CODE_FIELD}>\n\
         <button type=\"submit\" name=\"decision\" value=\"approve\">Approve</button>\n\
         <button type=\"submit\" name=\"decision\" value=\"deny\">Deny</button>\n</form>",
        esc(&scopes.join(" ")),
        ago(age),
        esc(user_code)
    );
    Ok(page(StatusCode::OK, "Sign in notcho login", &main))
}

#[derive(Deserialize)]
pub(super) struct DecideForm {
    user_code: String,
    #[serde(default)]
    code: String,
    /// None on the first step, which shows the request.
    decision: Option<String>,
}

pub(super) async fn decide_device(
    State(town): Town,
    Session(principal): Session,
    ClientIp(ip): ClientIp,
    F(form): F<DecideForm>,
) -> Result<Response, Failure> {
    let approve = match form.decision.as_deref() {
        None => return device_request_page(&town, &principal, &ip, &form.user_code).await,
        Some("approve") => true,
        Some("deny") => false,
        _ => return Err(invalid("decision", "approve or deny")),
    };
    let code = Some(form.code.as_str()).filter(|code| !code.is_empty());
    town.listings()
        .market()
        .decide_device(&principal, &ip, &form.user_code, approve, code)
        .await?;
    Ok(if approve {
        done(
            "Signed in",
            "notcho login is signed in. You can close this page.",
        )
    } else {
        done("Denied", "notcho login was denied.")
    })
}

/// The developer's dashboard.
pub(super) async fn dashboard(
    State(town): Town,
    Session(principal): Session,
) -> Result<Response, Failure> {
    let market = town.listings().market();
    let profile = market.profile(&principal).await?;
    let own = town.listings().mine(&principal).await?;
    let tokens = market.tokens(&principal).await?;
    let who = profile.email.or(profile.github_login).unwrap_or_default();
    let mut main = format!(
        "<h1>Your account</h1>\n<p>Signed in as {}.</p>\n\
         <form method=\"post\" action=\"/sign-out\"><button type=\"submit\">Sign out</button></form>\n\
         <h2>Your listings</h2>\n<p><a href=\"/account/sales\">Sales and payouts</a></p>\n",
        esc(&who)
    );
    if own.is_empty() {
        main.push_str(
            "<p>You have no listings yet. Publish one with <code>notcho publish</code>.</p>\n",
        );
    }
    for listing in &own {
        let _ = writeln!(
            main,
            "<section>\n<h3><a href=\"/listings/{}\">{}</a></h3>",
            esc(&listing.id),
            esc(&listing.name)
        );
        if listing.versions.is_empty() {
            main.push_str("<p>No versions uploaded yet.</p>\n");
        } else {
            let _ = writeln!(
                main,
                "<table>\n<caption>Uploads of {}</caption>\n<thead><tr><th scope=\"col\">Upload</th>\
                 <th scope=\"col\">State</th><th scope=\"col\">Reason</th></tr></thead>\n<tbody>",
                esc(&listing.name)
            );
            for version in &listing.versions {
                main.push_str(&upload_rows(version));
            }
            main.push_str("</tbody>\n</table>\n");
        }
        main.push_str("</section>\n");
    }
    main.push_str("<h2>Two-factor sign-in</h2>\n");
    if profile.second_factor {
        main.push_str(
            "<p>Two-factor sign-in (TOTP) is on.</p>\n\
             <form method=\"post\" action=\"/account/totp/recovery\">\n\
             <label for=\"recovery-totp\">Code from your authenticator app</label>\n\
             <input id=\"recovery-totp\" name=\"code\" inputmode=\"numeric\" autocomplete=\"one-time-code\" required>\n\
             <button type=\"submit\">Make new recovery codes</button>\n</form>\n\
             <p>Lost your authenticator app? A recovery code turns two-factor sign-in off, so you can set it up again.</p>\n\
             <form method=\"post\" action=\"/account/totp/reset\">\n\
             <label for=\"recovery-code\">Recovery code</label>\n\
             <input id=\"recovery-code\" name=\"recovery_code\" autocomplete=\"off\" required>\n\
             <button type=\"submit\">Turn off two-factor sign-in</button>\n</form>\n",
        );
    } else {
        main.push_str(
            "<p>Publishing and API tokens need two-factor sign-in (TOTP).</p>\n\
             <form method=\"post\" action=\"/account/totp\"><button type=\"submit\">Set up TOTP</button></form>\n",
        );
    }
    main.push_str("<h2>API tokens</h2>\n");
    if tokens.is_empty() {
        main.push_str("<p>No API tokens.</p>\n");
    } else {
        main.push_str(
            "<table>\n<thead><tr><th scope=\"col\">Label</th><th scope=\"col\">Scopes</th>\
             <th scope=\"col\"><span class=\"visually-hidden\">Revoke</span></th></tr></thead>\n<tbody>\n",
        );
        for token in &tokens {
            let _ = writeln!(
                main,
                "<tr><td>{}</td><td>{}</td><td><form method=\"post\" action=\"/account/tokens/{}/revoke\">\
                 <button type=\"submit\">Revoke</button></form></td></tr>",
                esc(&token.label),
                esc(&token.scopes.join(" ")),
                esc(&token.id)
            );
        }
        main.push_str("</tbody>\n</table>\n");
    }
    if profile.second_factor {
        let _ = write!(
            main,
            "<form method=\"post\" action=\"/account/tokens\">\n\
             <label for=\"label\">Label</label>\n<input id=\"label\" name=\"label\" required>\n\
             <label for=\"scopes\">Scopes</label>\n<input id=\"scopes\" name=\"scopes\" value=\"publish:*\" required>\n\
             {CODE_FIELD} required>\n<button type=\"submit\">Make a token</button>\n</form>"
        );
    }
    Ok(page(StatusCode::OK, "Your account", &main))
}

/// A version's row and its builds' rows: what was uploaded, its state and the reviewer's reason.
fn upload_rows(version: &VersionView) -> String {
    let reason = |review: &Option<crate::listings::Review>| {
        esc(review
            .as_ref()
            .and_then(|r| r.reason.as_deref())
            .unwrap_or_default())
    };
    let state = |state: crate::listings::State| state.as_str().replace('_', " ");
    let mut rows = format!(
        "<tr><td>{}</td><td>{}</td><td>{}</td></tr>\n",
        esc(&version.version),
        state(version.state),
        reason(&version.review)
    );
    for build in &version.builds {
        let _ = writeln!(
            rows,
            "<tr><td>{} for {} ({})</td><td>{}</td><td>{}</td></tr>",
            esc(&version.version),
            system_name(&build.os),
            esc(&build.file),
            state(build.state),
            reason(&build.review)
        );
    }
    rows
}

/// Starts TOTP: the secret to add to an authenticator app, then a code to confirm it.
pub(super) async fn begin_totp(
    State(town): Town,
    Session(principal): Session,
) -> Result<Response, Failure> {
    let setup = town.listings().market().begin_totp(&principal).await?;
    let main = format!(
        "<h1>Set up two-factor sign-in</h1>\n\
         <p>Add this key to your authenticator app, or open the link on a device that has one.</p>\n\
         <p><code class=\"secret\">{}</code></p>\n<p><a href=\"{}\">Open in an authenticator app</a></p>\n\
         <form method=\"post\" action=\"/account/totp/confirm\">\n{CODE_FIELD} required>\n\
         <button type=\"submit\">Turn on</button>\n</form>",
        esc(&setup.secret),
        esc(&setup.uri)
    );
    Ok(page(StatusCode::OK, "Set up two-factor sign-in", &main))
}

#[derive(Deserialize)]
pub(super) struct CodeForm {
    code: String,
}

/// The recovery codes, shown this once.
fn recovery_page(codes: &[String]) -> Response {
    let mut main = "<h1>Save your recovery codes</h1>\n\
         <p>Keep these somewhere safe. Each turns two-factor sign-in off once, if you lose your \
         authenticator app. They aren't shown again.</p>\n<ul>\n"
        .to_owned();
    for code in codes {
        let _ = writeln!(main, "<li><code>{}</code></li>", esc(code));
    }
    main.push_str("</ul>\n<p><a href=\"/account\">Back to your account</a></p>");
    page(StatusCode::OK, "Save your recovery codes", &main)
}

pub(super) async fn confirm_totp(
    State(town): Town,
    Session(principal): Session,
    F(form): F<CodeForm>,
) -> Result<Response, Failure> {
    let market = town.listings().market();
    Ok(recovery_page(
        &market.confirm_totp(&principal, &form.code).await?,
    ))
}

/// New recovery codes, with a TOTP code.
pub(super) async fn new_recovery_codes(
    State(town): Town,
    Session(principal): Session,
    F(form): F<CodeForm>,
) -> Result<Response, Failure> {
    let market = town.listings().market();
    Ok(recovery_page(
        &market.new_recovery_codes(&principal, &form.code).await?,
    ))
}

#[derive(Deserialize)]
pub(super) struct RecoveryForm {
    recovery_code: String,
}

/// Turns TOTP off with a recovery code.
pub(super) async fn reset_totp(
    State(town): Town,
    Session(principal): Session,
    F(form): F<RecoveryForm>,
) -> Result<Response, Failure> {
    let market = town.listings().market();
    market.reset_totp(&principal, &form.recovery_code).await?;
    Ok(Redirect::to("/account").into_response())
}

#[derive(Deserialize)]
pub(super) struct NewTokenForm {
    label: String,
    scopes: String,
    code: String,
}

/// Makes an API token and shows it this once.
pub(super) async fn create_token(
    State(town): Town,
    Session(principal): Session,
    F(form): F<NewTokenForm>,
) -> Result<Response, Failure> {
    let scopes: Vec<String> = form.scopes.split_whitespace().map(str::to_owned).collect();
    let made = town
        .listings()
        .market()
        .create_token(&principal, &form.label, &scopes, &form.code)
        .await?;
    let main = format!(
        "<h1>Your new API token</h1>\n<p>Copy it now: it is shown only this once.</p>\n\
         <p><code class=\"secret\">{}</code></p>\n<p><a href=\"/account\">Back to your account</a></p>",
        esc(&made.token)
    );
    Ok(page(StatusCode::CREATED, "Your new API token", &main))
}

pub(super) async fn revoke_token(
    State(town): Town,
    Session(principal): Session,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    town.listings()
        .market()
        .revoke_token(&principal, &id)
        .await?;
    Ok(Redirect::to("/account").into_response())
}
