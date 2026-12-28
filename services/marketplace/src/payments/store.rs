//! The `PaymentStore` port: listing prices, orders, licenses (the entitlements), their device
//! activations, the vendor's events, refresh nonces and the ledger, beside the listing data. The Postgres store
//! and the tests' in-memory fake pass the same contract (`tests/support/payment_contract.rs`).

use notcho_core::license::{Kind, LicenseRevocation};
use serde::{Deserialize, Serialize};

use crate::community::CommunityStore;
use crate::ports::BoxFuture;
use crate::store::StoreResult;

/// How a listing sells (ADR 0033 §2), in the order it may change: only forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Model {
    Free,
    OneTime,
    Subscription,
}

impl Model {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::OneTime => "one-time",
            Self::Subscription => "subscription",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Free, Self::OneTime, Self::Subscription]
            .into_iter()
            .find(|m| m.as_str() == text)
    }
}

/// A subscription's billing period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Period {
    Monthly,
    Yearly,
}

impl Period {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Monthly => "monthly",
            Self::Yearly => "yearly",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Monthly, Self::Yearly]
            .into_iter()
            .find(|p| p.as_str() == text)
    }
}

/// A listing's price, as its developer sends it and the buyer reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    pub model: Model,
    /// US cents; 0 when free.
    #[serde(default)]
    pub cents: i64,
    /// One-time only: the npm range of versions a purchase covers; every version when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versions: Option<String>,
    /// Subscriptions only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<Period>,
    /// Paid only: 7 or 14 days, once per account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial_days: Option<i32>,
}

impl Price {
    pub const FREE: Self = Self {
        model: Model::Free,
        cents: 0,
        versions: None,
        period: None,
        trial_days: None,
    };
}

/// When a listing went from free to paid, and its latest published version then: hosts keep
/// running installs made while it was free, up to that version (ADR 0033 §4, NOT-488).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cutover {
    pub at: i64,
    pub version: Option<String>,
}

/// A listing's price as kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pricing {
    #[serde(skip)]
    pub listing_id: String,
    #[serde(flatten)]
    pub price: Price,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cutover: Option<Cutover>,
    #[serde(skip)]
    pub updated_at: i64,
}

/// A checkout: the account, the listing and its price when it began.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// Our reference, which the vendor sends back.
    pub id: String,
    pub account_id: String,
    pub listing_id: String,
    pub price: Price,
    /// The device key notcho's Buy… opened the page with (`ed25519:…`, NOT-540): the payment
    /// activates it.
    pub device: Option<String>,
    pub created_at: i64,
}

/// What an account holds: a license, whose tokens are signed per device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entitlement {
    /// `lic_` and random hex: the tokens' `id`.
    pub id: String,
    pub account_id: String,
    /// Also the plugin id.
    pub listing_id: String,
    /// The order paid; none for a trial.
    pub order_id: Option<String>,
    pub kind: Kind,
    pub versions: Option<String>,
    /// The end of the period paid (a subscription) or of the trial; none for a purchase.
    pub period_end: Option<i64>,
    pub revoked_at: Option<i64>,
    pub revoke_reason: Option<String>,
    /// The revocation's signature by the license key, for the revocation list.
    pub revoke_signature: Option<String>,
    pub created_at: i64,
}

/// A device key activated on a license (ADR 0033 §8: its first and last refresh).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Device {
    pub key: String,
    pub activated_at: i64,
    /// When it last refreshed its token; none before its first refresh.
    pub refreshed_at: Option<i64>,
}

/// What a ledger entry books.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Entry {
    /// A payment or a renewal.
    Sale,
    Refund,
    Chargeback,
    /// A won dispute: the chargeback's money back.
    Adjustment,
}

impl Entry {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sale => "sale",
            Self::Refund => "refund",
            Self::Chargeback => "chargeback",
            Self::Adjustment => "adjustment",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Sale, Self::Refund, Self::Chargeback, Self::Adjustment]
            .into_iter()
            .find(|e| e.as_str() == text)
    }
}

/// A row of the append-only ledger (ADR 0033 §6): money the vendor reported for an order of a
/// listing, net of tax and the vendor's fee, and the marketplace's fee of it. A refund's and a
/// chargeback's are negative; the developer earns `net - fee`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEntry {
    /// `<event kind>:<vendor event id>`, or `paid:<order>` for an order's payment, so each is
    /// booked once.
    pub id: String,
    pub listing_id: String,
    pub order_id: String,
    pub kind: Entry,
    /// US cents.
    pub net: i64,
    pub fee: i64,
    pub at: i64,
}

#[must_use]
pub fn kind_str(kind: Kind) -> &'static str {
    match kind {
        Kind::Purchase => "purchase",
        Kind::Subscription => "subscription",
        Kind::Trial => "trial",
    }
}

#[must_use]
pub fn parse_kind(text: &str) -> Option<Kind> {
    [Kind::Purchase, Kind::Subscription, Kind::Trial]
        .into_iter()
        .find(|k| kind_str(*k) == text)
}

/// Prices, orders, licenses and what keeps the webhook and refreshes from being replayed. Beside
/// the community data, since a delisted listing isn't sold.
pub trait PaymentStore: CommunityStore {
    fn price<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Option<Pricing>>>;
    /// Writes `pricing` if the listing's model is still `from` (none: no price kept yet);
    /// whether it did.
    fn set_price<'a>(
        &'a self,
        pricing: &'a Pricing,
        from: Option<Model>,
    ) -> BoxFuture<'a, StoreResult<bool>>;

    fn insert_order<'a>(&'a self, order: &'a Order) -> BoxFuture<'a, StoreResult<()>>;
    fn order<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Order>>>;
    /// `account`'s orders of `listing` made at or after `since` that have no license, newest
    /// first (then by id, last first).
    fn unpaid_orders<'a>(
        &'a self,
        account: &'a str,
        listing: &'a str,
        since: i64,
    ) -> BoxFuture<'a, StoreResult<Vec<Order>>>;

    /// Inserts `license` unless its order has one, or it is a second trial of its account for
    /// its listing; whether it did.
    fn insert_license<'a>(&'a self, license: &'a Entitlement) -> BoxFuture<'a, StoreResult<bool>>;
    fn license<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Entitlement>>>;
    /// The account's licenses, revoked too, oldest first (then by id).
    fn licenses_of<'a>(&'a self, account: &'a str) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>>;
    /// Moves the period end of `order`'s license to `period_end`, never back; whether the order
    /// has a license.
    fn renew<'a>(&'a self, order: &'a str, period_end: i64) -> BoxFuture<'a, StoreResult<bool>>;
    /// Revokes the license `revocation` names, keeping its reason and signature, unless it is
    /// revoked; whether it did.
    fn revoke<'a>(
        &'a self,
        revocation: &'a LicenseRevocation,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<bool>>;
    /// The revoked licenses, by when they were revoked, then by id.
    fn revoked(&self) -> BoxFuture<'_, StoreResult<Vec<Entitlement>>>;
    /// Opens (`open`) or closes the dispute of a chargeback on `order`; whether the order exists.
    fn dispute<'a>(&'a self, order: &'a str, open: bool) -> BoxFuture<'a, StoreResult<bool>>;
    /// Whether one of `account`'s orders has an open dispute.
    fn disputed<'a>(&'a self, account: &'a str) -> BoxFuture<'a, StoreResult<bool>>;

    /// Activates `device` on `license` unless it has `limit` other devices; whether the device is
    /// activated on it. Atomic: concurrent activations never pass the limit together.
    fn activate<'a>(
        &'a self,
        license: &'a str,
        device: &'a str,
        at: i64,
        limit: i64,
    ) -> BoxFuture<'a, StoreResult<bool>>;
    /// Removes `device` from `license`, freeing its slot; whether it was activated.
    fn deactivate<'a>(
        &'a self,
        license: &'a str,
        device: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>>;
    /// Records that `device` refreshed its token for `license` at `at`.
    fn refreshed<'a>(
        &'a self,
        license: &'a str,
        device: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<()>>;
    /// The devices activated on `license`, by key.
    fn devices<'a>(&'a self, license: &'a str) -> BoxFuture<'a, StoreResult<Vec<Device>>>;
    /// The licenses `device` is activated on, revoked too, oldest first (then by id).
    fn activated<'a>(&'a self, device: &'a str) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>>;

    /// Whether the vendor's event `id` was handled.
    fn seen_event<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<bool>>;
    /// Records the vendor's event `id` of `kind` as handled; once.
    fn record_event<'a>(
        &'a self,
        id: &'a str,
        kind: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<()>>;

    /// Records `device`'s refresh `nonce`; false when it was used.
    fn use_nonce<'a>(
        &'a self,
        device: &'a str,
        nonce: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<bool>>;
    /// Deletes the nonces recorded at or before `before`; how many.
    fn delete_nonces(&self, before: i64) -> BoxFuture<'_, StoreResult<u64>>;

    /// Books `entry` unless an entry with its id is booked; whether it did.
    fn record<'a>(&'a self, entry: &'a LedgerEntry) -> BoxFuture<'a, StoreResult<bool>>;
    /// The ledger of `listing`, by time, then by id.
    fn ledger<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<LedgerEntry>>>;
    /// The licenses of `listing`, revoked too, oldest first (then by id).
    fn licenses_for<'a>(&'a self, listing: &'a str)
    -> BoxFuture<'a, StoreResult<Vec<Entitlement>>>;
}
