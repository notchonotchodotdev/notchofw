//! The restore page (ADR 0033 §4; NOT-537): notcho's Restore Purchase… opens
//! `/restore/<listing>?device=<device key>`, and the signed-in buyer activates that device for a
//! live license of the listing they hold. The app then claims the token with its next refresh,
//! signed by the device key, so no token passes through the browser.

use axum::extract::Path;
use notcho_core::license::Kind;
use notcho_core::signature::PublicKey;
use serde::Deserialize;

use super::*;
use crate::payments::{Activation, MAX_DEVICES};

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
    let mut main = "<h1>Restore your purchase</h1>\n".to_owned();
    if licenses.is_empty() {
        main.push_str(&format!(
            "<p>This account holds no license for this plugin.</p>\n\
             <p><a href=\"/listings/{}\">Buy it on its page</a>, then come back here from notcho.</p>",
            esc(&id)
        ));
    } else {
        main.push_str(
            "<p>Activate this device for a license your account holds. notcho starts the plugin \
             within a minute.</p>\n",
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
