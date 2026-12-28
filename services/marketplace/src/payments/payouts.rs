//! Developer payouts and the sales dashboard (ADR 0033 §6, Decisions 3 and 9; NOT-489). The
//! vendor's webhooks book each payment, renewal, refund and chargeback in the append-only ledger
//! with the marketplace's fee; a developer sees each listing's sales and their monthly statements:
//! a calendar month (UTC) is paid 30 days after it ends, once the vendor has paid the marketplace
//! for it, when the balance is at least $50; a smaller one, or a negative one after refunds, carries
//! over to the next month. Only counts and amounts are shown, never a buyer.

use notcho_core::license::Kind;

use super::{Entry, LedgerEntry, Payments, Result, VendorPayout};
use crate::accounts::Principal;

/// The marketplace's fee, in percent of the net (ADR 0033, Decisions 3).
pub const FEE_PERCENT: i64 = 15;
/// The least balance paid out, in US cents (Decisions 9).
pub const MIN_PAYOUT: i64 = 5000;
/// How long after a month ends its balance is paid: the refund window (Decisions 9).
pub const HOLD: i64 = 30 * DAY;
const DAY: i64 = 86_400;

/// The marketplace's fee of `net` cents: [`FEE_PERCENT`], rounded half away from zero, with
/// `net`'s sign.
#[must_use]
pub fn fee(net: i64) -> i64 {
    (net.abs() * FEE_PERCENT + 50) / 100 * net.signum()
}

/// The year and month of `days` after 1970-01-01, by Howard Hinnant's `civil_from_days`.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// The days from 1970-01-01 to the first of `month` in `year`, by Hinnant's `days_from_civil`.
fn first_day(year: i64, month: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The start of the calendar month (UTC) `at` falls in.
#[must_use]
pub fn month_start(at: i64) -> i64 {
    let (year, month, _) = civil(at.div_euclid(DAY));
    first_day(year, month) * DAY
}

/// The start of the month after the one starting at `start`.
#[must_use]
pub fn next_month(start: i64) -> i64 {
    let (year, month, _) = civil(start.div_euclid(DAY));
    let (year, month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    first_day(year, month) * DAY
}

/// `at` as `YYYY-MM-DD` (UTC).
#[must_use]
pub fn date(at: i64) -> String {
    let (year, month, day) = civil(at.div_euclid(DAY));
    format!("{year:04}-{month:02}-{day:02}")
}

/// What a month's balance comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payout {
    /// The month hasn't ended.
    Open,
    /// Below [`MIN_PAYOUT`] (or negative): carried over to the next month.
    Carried,
    /// Paid on this date: [`HOLD`] after the month ends, or once the vendor pays the marketplace
    /// for it if that is later; none while the vendor's schedule doesn't cover it.
    Due(Option<i64>),
}

/// A month's statement of a developer's earnings, across their listings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    /// `YYYY-MM`.
    pub month: String,
    pub start: i64,
    /// What the month's entries earned the developer: net minus the fee.
    pub earned: i64,
    /// With what earlier months carried over.
    pub balance: i64,
    pub payout: Payout,
}

/// The monthly statements of `entries` (in any order) from the first entry's month to the one
/// `now` is in, with the vendor's payout `schedule`.
#[must_use]
pub fn statements(entries: &[LedgerEntry], schedule: &[VendorPayout], now: i64) -> Vec<Statement> {
    let Some(first) = entries.iter().map(|e| e.at).min() else {
        return vec![];
    };
    let mut made = Vec::new();
    let mut carried = 0;
    let mut start = month_start(first);
    // A month count, not `while start <= now`, so a wrong `next_month` can't loop forever.
    let (first_year, first_month, _) = civil(first.div_euclid(DAY));
    let (now_year, now_month, _) = civil(now.div_euclid(DAY));
    for _ in 0..=(now_year - first_year) * 12 + now_month - first_month {
        let end = next_month(start);
        let earned = (entries.iter())
            .filter(|e| (start..end).contains(&e.at))
            .map(|e| e.net - e.fee)
            .sum();
        let balance = carried + earned;
        let payout = if now < end {
            Payout::Open
        } else if balance < MIN_PAYOUT {
            Payout::Carried
        } else {
            let vendor = schedule.iter().filter(|p| p.through >= end).map(|p| p.on);
            Payout::Due(vendor.min().map(|on| on.max(end + HOLD)))
        };
        carried = if matches!(payout, Payout::Due(_)) {
            0
        } else {
            balance
        };
        made.push(Statement {
            month: date(start)[..7].to_owned(),
            start,
            earned,
            balance,
            payout,
        });
        start = end;
    }
    made
}

/// A listing's sales, as its developer sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingSales {
    pub id: String,
    pub name: String,
    /// Payments and renewals.
    pub sales: i64,
    /// Refunds and chargebacks.
    pub refunds: i64,
    /// US cents after tax and the vendor's fee, refunds taken off.
    pub net: i64,
    pub fees: i64,
    pub earned: i64,
    /// Trials started.
    pub trials: i64,
    /// Subscriptions paid for now.
    pub subscriptions: i64,
}

/// A developer's dashboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sales {
    pub listings: Vec<ListingSales>,
    pub statements: Vec<Statement>,
    /// Whether the vendor gave its payout schedule.
    pub schedule: bool,
}

fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

impl Payments {
    /// Books `net` cents of `kind` for `order` of `listing` once, by `id`, with the fee.
    pub(super) async fn book(
        &self,
        id: String,
        listing: &str,
        order: &str,
        kind: Entry,
        net: i64,
    ) -> Result<()> {
        let entry = LedgerEntry {
            id,
            listing_id: listing.to_owned(),
            order_id: order.to_owned(),
            kind,
            net,
            fee: fee(net),
            at: self.now(),
        };
        self.ports.store.record(&entry).await?;
        Ok(())
    }

    /// The request's account's listings' sales and its monthly statements. The vendor's payout
    /// schedule is read through the port; without it the dates aren't known and the rest shows.
    pub async fn sales(&self, principal: &Principal) -> Result<Sales> {
        let store = &self.ports.store;
        let now = self.now();
        let mut listings = Vec::new();
        let mut entries = Vec::new();
        for listing in store.listings_of(&principal.account.id).await? {
            let ledger = store.ledger(&listing.id).await?;
            let held = store.licenses_for(&listing.id).await?;
            let sum = |f: fn(&LedgerEntry) -> i64| ledger.iter().map(f).sum::<i64>();
            let (net, fees) = (sum(|e| e.net), sum(|e| e.fee));
            listings.push(ListingSales {
                sales: count(ledger.iter().filter(|e| e.kind == Entry::Sale).count()),
                refunds: count(
                    (ledger.iter())
                        .filter(|e| matches!(e.kind, Entry::Refund | Entry::Chargeback))
                        .count(),
                ),
                net,
                fees,
                earned: net - fees,
                trials: count(held.iter().filter(|l| l.kind == Kind::Trial).count()),
                subscriptions: count(
                    held.iter()
                        .filter(|l| l.kind == Kind::Subscription && l.revoked_at.is_none())
                        .filter(|l| l.period_end.is_some_and(|end| now < end))
                        .count(),
                ),
                id: listing.id,
                name: listing.name,
            });
            entries.extend(ledger);
        }
        let schedule = self.ports.vendor.payouts().await;
        Ok(Sales {
            listings,
            statements: statements(&entries, schedule.as_deref().unwrap_or_default(), now),
            schedule: schedule.is_ok(),
        })
    }
}
