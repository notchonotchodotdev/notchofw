//! The restore page (ADR 0033 §4; NOT-537): notcho's Restore Purchase… opens
//! `/restore/<listing>?device=<device key>`, and the signed-in buyer activates that device for a
//! live license of the listing they hold. The app then claims the token with its next refresh,
//! signed by the device key, so no token passes through the browser. notcho's Buy… opens the buy
//! page, `/buy/<listing>?device=<device key>`, whose order's payment activates that device; and
//! `/account/licenses` lists each license's devices, to deactivate one (NOT-540). Both pages show
//! the device key's fingerprint, as notcho's Settings does, so a crafted link shows (NOT-543).

use std::fmt::Write as _;

use axum::extract::Path;
use notcho_core::license::Kind;
use notcho_core::signature::PublicKey;
use serde::Deserialize;

use super::sales::dollars;
use super::*;
use crate::http::ClientIp;
use crate::payments::{Activation, MAX_DEVICES, Model, Period, date};

#[derive(Deserialize)]
pub(super) struct DeviceQuery {
    device: String,
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Purchase => "Purchase",
        Kind::Subscription => "Subscription",
        Kind::Trial => "Trial",
    }
}

/// Which device a page acts for: its key's fingerprint, which notcho's Settings shows too, so a
/// link crafted with another device's key shows (NOT-543).
fn this_device(device: &PublicKey) -> String {
    format!(
        "<p>This device is <strong>{}</strong> in notcho's Settings. If it shows another, don't \
         go on.</p>\n",
        device.fingerprint()
    )
}

/// The licenses of listing `id` the account may activate the device on, a form each.
pub(super) async fn restore_page(
    State(till): State<Arc<Payments>>,
    Session(principal): Session,
    Path(id): Path<String>,
    Q(query): Q<DeviceQuery>,
) -> Result<Response, Failure> {
    let device: PublicKey = (query.device.parse())
        .map_err(|_| invalid("device", "open this page from notcho's Restore Purchase…"))?;
    let licenses = till.restorable(&principal, &id).await?;
    let mut main = format!("<h1>Restore your purchase</h1>\n{}", this_device(&device));
    if licenses.is_empty() {
        main.push_str(&format!(
            "<p>This account holds no license for this plugin.</p>\n\
             <p><a href=\"/buy/{}?device={}\">Buy it for this device</a>.</p>",
            esc(&id),
            esc(&device.to_string()),
        ));
    } else {
        main.push_str(
            "<p>Activate this device for a license your account holds. notcho starts the plugin \
             within a minute. A license at its limit frees a slot on \
             <a href=\"/account/licenses\">your licenses</a>.</p>\n",
        );
    }
    for license in licenses {
        main.push_str(&format!(
            "<section>\n<h2>{}</h2>\n<p>Active on {} of {MAX_DEVICES} devices.</p>\n\
             <form method=\"post\" action=\"/restore/{}\">\n\
             <input type=\"hidden\" name=\"license\" value=\"{}\">\n\
             <input type=\"hidden\" name=\"device\" value=\"{}\">\n\
             <button type=\"submit\">Activate this device</button>\n</form>\n</section>\n",
            kind_name(license.kind),
            license.devices.len(),
            esc(&id),
            esc(&license.id),
            esc(&device.to_string()),
        ));
    }
    Ok(page(StatusCode::OK, "Restore your purchase", &main))
}

/// Activates the device for the license; the app claims its token.
pub(super) async fn activate(
    State(till): State<Arc<Payments>>,
    Session(principal): Session,
    F(form): F<Activation>,
) -> Result<Response, Failure> {
    till.activate(&principal, &form).await?;
    let main = "<h1>This device is activated</h1>\n\
                <p>Go back to notcho: the plugin starts within a minute.</p>";
    Ok(page(StatusCode::OK, "This device is activated", main))
}

/// The device key notcho's Buy… opened the buy page with.
#[derive(Deserialize)]
pub(super) struct DeviceForm {
    device: String,
}

/// What listing `id` costs, and a form that checks out for the device (NOT-540).
pub(super) async fn buy_page(
    State(till): State<Arc<Payments>>,
    Session(principal): Session,
    Path(id): Path<String>,
    Q(query): Q<DeviceQuery>,
) -> Result<Response, Failure> {
    let device: PublicKey = (query.device.parse())
        .map_err(|_| invalid("device", "open this page from notcho's Buy…"))?;
    let (name, price) = till.offer(&principal, &id).await?;
    let per = match (price.model, price.period) {
        (Model::Subscription, Some(Period::Monthly)) => " a month",
        (Model::Subscription, _) => " a year",
        _ => "",
    };
    let main = format!(
        "<h1>Buy {}</h1>\n{}<p>{}{per}. Once it is paid, notcho starts the plugin on this device \
         within a minute.</p>\n<form method=\"post\" action=\"/buy/{}\">\n\
         <input type=\"hidden\" name=\"device\" value=\"{}\">\n\
         <button type=\"submit\">Buy</button>\n</form>",
        esc(&name),
        this_device(&device),
        dollars(price.cents),
        esc(&id),
        esc(&device.to_string()),
    );
    Ok(page(StatusCode::OK, "Buy", &main))
}

/// Checks out for the device: to the payment vendor's page.
pub(super) async fn buy(
    State(till): State<Arc<Payments>>,
    Session(principal): Session,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
    F(form): F<DeviceForm>,
) -> Result<Response, Failure> {
    let made = (till.checkout(&principal, &id, &ip, Some(&form.device))).await?;
    Ok(Redirect::to(&made.url).into_response())
}

/// The account's licenses and the devices each is activated on, a form each to deactivate one.
pub(super) async fn licenses(
    State(till): State<Arc<Payments>>,
    Session(principal): Session,
) -> Result<Response, Failure> {
    let held = till.licenses(&principal).await?;
    let mut main = "<h1>Your licenses</h1>\n".to_owned();
    if held.is_empty() {
        main.push_str("<p>This account holds no license.</p>\n");
    }
    for license in held {
        let _ = write!(
            main,
            "<section>\n<h2>{}</h2>\n<p>{}, active on {} of {MAX_DEVICES} devices.</p>\n",
            esc(&license.listing),
            kind_name(license.kind),
            license.devices.len(),
        );
        if license.devices.is_empty() {
            main.push_str("<p>No device is activated.</p>\n");
        }
        for device in license.devices {
            let refreshed = device.refreshed_at.map_or_else(|| "never".to_owned(), date);
            let _ = write!(
                main,
                "<p><code>{}</code>, activated {}, last refreshed {refreshed}.</p>\n\
                 <form method=\"post\" action=\"/account/licenses/{}/deactivate\">\n\
                 <input type=\"hidden\" name=\"device\" value=\"{}\">\n\
                 <button type=\"submit\">Deactivate</button>\n</form>\n",
                esc(&device.key),
                date(device.activated_at),
                esc(&license.id),
                esc(&device.key),
            );
        }
        main.push_str("</section>\n");
    }
    Ok(page(StatusCode::OK, "Your licenses", &main))
}

/// Deactivates a device of the account's license `id`, freeing its slot.
pub(super) async fn deactivate(
    State(till): State<Arc<Payments>>,
    Session(principal): Session,
    Path(id): Path<String>,
    F(form): F<DeviceForm>,
) -> Result<Response, Failure> {
    till.deactivate(&principal, &id, &form.device).await?;
    Ok(Redirect::to("/account/licenses").into_response())
}
