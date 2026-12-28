//! The developer's sales and payouts page (ADR 0033 §6; NOT-489): each listing's sales, refunds,
//! trials, subscriptions and money, and the monthly statements with when each is paid. Counts and
//! amounts only, never a buyer.

use std::fmt::Write as _;

use super::*;
use crate::payments::{Payout, Sales, date, payouts};

/// `cents` as dollars, `$1.99`, with a minus sign when negative.
pub(super) fn dollars(cents: i64) -> String {
    let sign = if cents < 0 { "−" } else { "" };
    let cents = cents.unsigned_abs();
    format!("{sign}${}.{:02}", cents / 100, cents % 100)
}

fn payout(payout: Payout) -> String {
    match payout {
        Payout::Open => "Open".to_owned(),
        Payout::Carried => "Carried over".to_owned(),
        Payout::Due(Some(on)) => format!("Due {}", date(on)),
        Payout::Due(None) => "Due once the payment vendor pays out".to_owned(),
    }
}

fn render(sales: &Sales) -> String {
    let mut main = String::from("<h1>Sales and payouts</h1>\n");
    if sales.listings.is_empty() {
        main.push_str("<p>You have no listings yet.</p>\n");
        return main;
    }
    main.push_str(
        "<table>\n<caption>Sales by listing</caption>\n<thead><tr><th scope=\"col\">Listing</th>\
         <th scope=\"col\">Sales</th><th scope=\"col\">Refunds</th><th scope=\"col\">Trials</th>\
         <th scope=\"col\">Active subscriptions</th><th scope=\"col\">Net</th>\
         <th scope=\"col\">Marketplace fee</th><th scope=\"col\">Your earnings</th></tr></thead>\n<tbody>\n",
    );
    for l in &sales.listings {
        let _ = writeln!(
            main,
            "<tr><th scope=\"row\"><a href=\"/listings/{}\">{}</a></th><td>{}</td><td>{}</td>\
             <td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            esc(&l.id),
            esc(&l.name),
            l.sales,
            l.refunds,
            l.trials,
            l.subscriptions,
            dollars(l.net),
            dollars(l.fees),
            dollars(l.earned)
        );
    }
    main.push_str("</tbody>\n</table>\n<h2>Payouts</h2>\n");
    let _ = writeln!(
        main,
        "<p>Net is what buyers paid after tax and the payment vendor's fee. The marketplace keeps \
         {}% of it. Payouts are monthly, 30 days after the month ends, once your balance reaches \
         {}; a smaller balance carries over to the next month, and refunds are taken from the next \
         payout.</p>",
        payouts::FEE_PERCENT,
        dollars(payouts::MIN_PAYOUT)
    );
    if !sales.schedule {
        main.push_str(
            "<p>The payment vendor's payout schedule isn't available, so payout dates aren't \
             known yet.</p>\n",
        );
    }
    if !sales.statements.is_empty() {
        main.push_str(
            "<table>\n<caption>Monthly statements</caption>\n<thead><tr><th scope=\"col\">Month</th>\
             <th scope=\"col\">Earned</th><th scope=\"col\">Balance</th>\
             <th scope=\"col\">Payout</th></tr></thead>\n<tbody>\n",
        );
        for s in &sales.statements {
            let _ = writeln!(
                main,
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                s.month,
                dollars(s.earned),
                dollars(s.balance),
                payout(s.payout)
            );
        }
        main.push_str("</tbody>\n</table>\n");
    }
    main
}

pub(super) async fn sales(
    State(till): State<Arc<Payments>>,
    Session(principal): Session,
) -> Result<Response, Failure> {
    let sales = till.sales(&principal).await?;
    Ok(page(StatusCode::OK, "Sales and payouts", &render(&sales)))
}
