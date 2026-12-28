//! Prices, checkout, purchases and licenses (ADR 0033 §2 to §5; NOT-487). A listing's developer
//! prices it (free, one-time or a subscription, with an optional trial) and changes the model only
//! forward. A signed-in buyer checks out through the merchant of record ([`PaymentVendor`]); its
//! signed webhook turns the order into a license (an entitlement), idempotent by the vendor's event
//! id. A license is activated on up to [`MAX_DEVICES`] device keys, each getting a token signed by
//! the marketplace's license key (`notcho_core::license::issue`, through the [`Signer`]), and a
//! device refreshes its tokens with a request its key signed, no account needed. A refund or a
//! chargeback revokes the order's license at once, signed by the license key for the revocation
//! list, and a chargeback holds the account's checkouts until its dispute closes (ADR 0033 §5;
//! NOT-490). Each of them is booked in the ledger, which developers' sales and payouts read
//! ([`payouts`]; NOT-489).

use std::sync::Arc;

use data_encoding::HEXLOWER;
use notcho_core::catalog::RevocationList;
use notcho_core::license::{GRACE, Kind, License, LicenseFile, LicenseRevocation, RefreshRequest};
use notcho_core::signature::PublicKey;
use notcho_protocol::manifest::{Version, is_semver_range};
use serde::{Deserialize, Serialize};

use crate::accounts::{self, Principal};
use crate::community;
use crate::listings::{self, Cache, Listings, State};
use crate::ports::{Clock, PortError, Random, Signer};
use crate::store::StoreError;

pub mod payouts;
pub mod store;
pub mod vendor;

pub use payouts::{
    ListingSales, Payout, Sales, Statement, date, fee, month_start, next_month, statements,
};
pub use store::{
    Cutover, Device, Entitlement, Entry, LedgerEntry, Model, Order, PaymentStore, Period, Price,
    Pricing, kind_str, parse_kind,
};
pub use vendor::{PaymentVendor, VendorEvent, VendorPayout};

/// Devices a license is activated on at most (ADR 0033, Decisions 6).
pub const MAX_DEVICES: i64 = 5;
/// The trials a developer may offer, in days.
pub const TRIAL_DAYS: [i32; 2] = [7, 14];
/// When a purchase's token asks to be refreshed: 30 days after it was issued.
pub const PURCHASE_REFRESH: i64 = 30 * 86_400;
/// When a subscription's token asks to be refreshed: 3 days before the period paid ends.
pub const SUBSCRIPTION_REFRESH: i64 = 3 * 86_400;
/// How far a refresh request's `time` may be from the server's clock, either way.
pub const REFRESH_WINDOW: i64 = 5 * 60;
/// How long an account's unpaid order of a listing is checked out again rather than another made:
/// a vendor's checkout session's life, so a double submit pays once.
pub const CHECKOUT_REUSE: i64 = 86_400;
/// The license ids one refresh request asks for at most.
pub const MAX_REFRESH: usize = 100;
/// The most license revocations the revocation list carries, the newest: about 2 MB, so they
/// never crowd blocks and key revocations out of the hosts' 4 MB (`catalog::REVOCATIONS_LIMIT`,
/// NOT-545). An older one still ends its tokens: its devices' next refresh answers `revoked`.
pub const MAX_LICENSE_REVOCATIONS: usize = 10_000;

/// Why a payments request failed; [`Error::code`] is the API's stable `code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Sign-in, input, not found, the database, the signer, or a listing read.
    Listing(listings::Error),
    /// The listing is free: nothing to buy or try.
    NotForSale,
    /// The listing is the account's own.
    OwnListing,
    /// The account holds a live license for what the listing sells now.
    AlreadyOwned,
    /// Paid to free, or subscription to one-time.
    PriceChangeRefused,
    /// The listing offers no trial.
    NoTrial,
    /// The account tried the listing before.
    TrialUsed,
    /// The license is activated on [`MAX_DEVICES`] other devices.
    DeviceLimit,
    /// The license expired or was revoked.
    Ended,
    /// The vendor's event names an order without what it needs.
    UnknownOrder,
    /// The vendor's webhook didn't verify or read, and why.
    BadWebhook(String),
    /// The vendor failed, and why.
    Vendor(String),
    /// A refresh request too far from the server's clock, or with a nonce used before.
    Replayed,
    /// The account has a chargeback whose dispute is open.
    Disputed,
}

impl Error {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Listing(error) => error.code(),
            Self::NotForSale => "not_for_sale",
            Self::OwnListing => "own_listing",
            Self::AlreadyOwned => "already_owned",
            Self::PriceChangeRefused => "price_change_refused",
            Self::NoTrial => "no_trial",
            Self::TrialUsed => "trial_used",
            Self::DeviceLimit => "device_limit",
            Self::Ended => "license_ended",
            Self::UnknownOrder => "unknown_order",
            Self::BadWebhook(_) => "bad_webhook",
            Self::Vendor(_) => "vendor_unavailable",
            Self::Replayed => "replayed",
            Self::Disputed => "disputed",
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Listing(error) => error.message(),
            Self::NotForSale => "the listing is free".to_owned(),
            Self::OwnListing => "you can't buy or try your own listing".to_owned(),
            Self::AlreadyOwned => "this account has a license for the listing".to_owned(),
            Self::PriceChangeRefused => {
                "a price changes only forward: free to paid, one-time to subscription".to_owned()
            }
            Self::NoTrial => "the listing offers no trial".to_owned(),
            Self::TrialUsed => "this account tried the listing before".to_owned(),
            Self::DeviceLimit => {
                format!("the license is active on {MAX_DEVICES} devices; deactivate one first")
            }
            Self::Ended => "the license expired or was revoked".to_owned(),
            Self::UnknownOrder => "no such order, or nothing to renew".to_owned(),
            Self::BadWebhook(why) => format!("the webhook was refused: {why}"),
            Self::Vendor(why) => format!("the payment vendor failed: {why}"),
            Self::Replayed => {
                "send a refresh once, with the time within 5 minutes of the server's".to_owned()
            }
            Self::Disputed => {
                "a payment of this account is disputed; buy again once the dispute closes"
                    .to_owned()
            }
        }
    }
}

impl From<accounts::Error> for Error {
    fn from(error: accounts::Error) -> Self {
        Self::Listing(error.into())
    }
}

impl From<StoreError> for Error {
    fn from(error: StoreError) -> Self {
        Self::Listing(error.into())
    }
}

impl From<listings::Error> for Error {
    fn from(error: listings::Error) -> Self {
        Self::Listing(error)
    }
}

impl From<PortError> for Error {
    fn from(error: PortError) -> Self {
        Self::Listing(error.into())
    }
}

type Result<T, E = Error> = std::result::Result<T, E>;

/// Only a session (a browser's sign-in) buys, tries and manages licenses: an API token, a CI
/// publish token say, is `Forbidden` (NOT-543).
fn session(principal: &Principal) -> Result<()> {
    if principal.is_session() {
        Ok(())
    } else {
        Err(accounts::Error::Forbidden.into())
    }
}

fn invalid(field: &'static str, why: &'static str) -> Error {
    accounts::Error::InvalidInput(field, why).into()
}

/// Whether `cents` is a price point (ADR 0033, Decisions 5): $1.99 to $49.99 every dollar, then
/// $54.99 to $999.99 every $5.
#[must_use]
pub fn is_price(cents: i64) -> bool {
    ((199..=4999).contains(&cents) && cents % 100 == 99)
        || ((5499..=99_999).contains(&cents) && (cents + 1) % 500 == 0)
}

/// `price`, if it is one a developer may set.
fn check(price: &Price) -> Result<()> {
    let paid = price.model != Model::Free;
    if paid != is_price(price.cents) {
        return Err(invalid(
            "cents",
            "free costs 0; a paid price is $1.99 to $49.99 ending in .99, then every $5 to $999.99",
        ));
    }
    if price.versions.is_some() && price.model != Model::OneTime {
        return Err(invalid("versions", "only a one-time price covers versions"));
    }
    if price
        .versions
        .as_deref()
        .is_some_and(|v| !is_semver_range(v))
    {
        return Err(invalid("versions", "give an npm range, such as 1.x"));
    }
    if price.period.is_some() != (price.model == Model::Subscription) {
        return Err(invalid(
            "period",
            "a subscription, and only it, is monthly or yearly",
        ));
    }
    if price
        .trial_days
        .is_some_and(|d| !paid || !TRIAL_DAYS.contains(&d))
    {
        return Err(invalid(
            "trial_days",
            "a paid listing's trial is 7 or 14 days",
        ));
    }
    Ok(())
}

/// When `license`'s tokens stop; never for a purchase.
fn expires(license: &Entitlement) -> Option<i64> {
    let end = license.period_end?;
    Some(match license.kind {
        Kind::Subscription => end + GRACE.cast_signed(),
        _ => end,
    })
}

/// Why a license gives no token now, if it doesn't.
fn ended(license: &Entitlement, now: i64) -> Option<&'static str> {
    if license.revoked_at.is_some() {
        return Some("revoked");
    }
    expires(license).filter(|&e| now >= e).map(|_| "expired")
}

fn seconds(time: i64) -> u64 {
    time.unsigned_abs()
}

/// A checkout's answer: our order and where the vendor takes the buyer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checkout {
    pub order: String,
    pub url: String,
}

/// When and why a license was revoked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Revoked {
    pub at: i64,
    pub reason: String,
}

/// A license as its account sees it (restoring purchases).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LicenseView {
    pub id: String,
    pub listing: String,
    pub plugin: String,
    pub kind: Kind,
    pub versions: Option<String>,
    /// When its tokens stop; never for a purchase.
    pub expires: Option<i64>,
    /// The devices it is activated on, by key.
    pub devices: Vec<Device>,
    /// Set once it was revoked (a refund or a chargeback).
    pub revoked: Option<Revoked>,
}

/// A license a refresh gives no token for, and why: `revoked`, `expired` or `not_activated`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ended {
    pub license: String,
    pub reason: &'static str,
}

/// A refresh's answer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Refreshed {
    pub tokens: Vec<LicenseFile>,
    pub ended: Vec<Ended>,
}

/// A license to activate on a device key (`ed25519:…`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Activation {
    pub license: String,
    pub device: String,
}

/// The ports the payment rules use.
pub struct PaymentPorts {
    pub store: Arc<dyn PaymentStore>,
    pub vendor: Arc<dyn PaymentVendor>,
    pub signer: Arc<dyn Signer>,
    pub clock: Arc<dyn Clock>,
    pub random: Arc<dyn Random>,
}

/// The payment rules. Sign-in and publishing rights come from the account rules.
pub struct Payments {
    ports: PaymentPorts,
    listings: Arc<Listings>,
    /// The revocation list, as last built.
    revocations: Cache<RevocationList>,
}

impl Payments {
    #[must_use]
    pub fn new(ports: PaymentPorts, listings: Arc<Listings>) -> Self {
        Self {
            ports,
            listings,
            revocations: Cache::default(),
        }
    }

    /// The listing rules, to sign requests in.
    #[must_use]
    pub fn listings(&self) -> &Arc<Listings> {
        &self.listings
    }

    fn now(&self) -> i64 {
        self.ports.clock.now()
    }

    fn id(&self, prefix: &str) -> String {
        format!("{prefix}{}", HEXLOWER.encode(&self.ports.random.bytes(16)))
    }

    async fn find(&self, id: &str) -> Result<listings::Listing> {
        Ok(self
            .ports
            .store
            .listing(id)
            .await?
            .ok_or(accounts::Error::NotFound)?)
    }

    /// Listing `id`'s price; free until its developer sets one.
    pub async fn price(&self, id: &str) -> Result<Pricing> {
        self.find(id).await?;
        let kept = self.ports.store.price(id).await?;
        Ok(kept.unwrap_or_else(|| Pricing {
            listing_id: id.to_owned(),
            price: Price::FREE,
            cutover: None,
            updated_at: 0,
        }))
    }

    /// Prices listing `id`, for its owner with a publish token. Going from free to paid records
    /// the cutover: now, and the latest version published.
    pub async fn set_price(
        &self,
        principal: &Principal,
        id: &str,
        price: &Price,
    ) -> Result<Pricing> {
        self.listings.market().may_publish(principal, id)?;
        if self.find(id).await?.account_id != principal.account.id {
            return Err(accounts::Error::Forbidden.into());
        }
        check(price)?;
        let kept = self.ports.store.price(id).await?;
        let from = kept.as_ref().map(|p| p.price.model);
        if price.model < from.unwrap_or(Model::Free) {
            return Err(Error::PriceChangeRefused);
        }
        let now = self.now();
        let mut cutover = kept.and_then(|p| p.cutover);
        if cutover.is_none() && price.model != Model::Free {
            let versions = self.ports.store.versions(id).await?;
            let version = versions
                .into_iter()
                .filter(|v| v.state == State::Published)
                .filter_map(|v| Version::parse(&v.version).ok())
                .max()
                .map(|v| v.to_string());
            cutover = Some(Cutover { at: now, version });
        }
        let pricing = Pricing {
            listing_id: id.to_owned(),
            price: price.clone(),
            cutover,
            updated_at: now,
        };
        if !self.ports.store.set_price(&pricing, from).await? {
            return Err(accounts::Error::Conflict.into());
        }
        Ok(pricing)
    }

    /// The listing's price, for `principal` to buy or try: not free, not delisted, not theirs.
    async fn paid(&self, principal: &Principal, id: &str) -> Result<Price> {
        if self.find(id).await?.account_id == principal.account.id {
            return Err(Error::OwnListing);
        }
        if community::delisted(self.ports.store.as_ref(), id).await? {
            return Err(accounts::Error::NotFound.into());
        }
        let price = self.price(id).await?.price;
        if price.model == Model::Free {
            return Err(Error::NotForSale);
        }
        Ok(price)
    }

    /// Listing `id`'s name and price, for `principal` to buy (the buy page, NOT-540).
    pub async fn offer(&self, principal: &Principal, id: &str) -> Result<(String, Price)> {
        let price = self.paid(principal, id).await?;
        Ok((self.find(id).await?.name, price))
    }

    /// Starts buying listing `id` from address `ip`: an order, and the vendor's checkout for it.
    /// The order's payment activates `device`, when given (notcho's Buy…, NOT-540). Rate-limited
    /// per address and account.
    pub async fn checkout(
        &self,
        principal: &Principal,
        id: &str,
        ip: &str,
        device: Option<&str>,
    ) -> Result<Checkout> {
        session(principal)?;
        self.listings.market().count_checkout(principal, ip).await?;
        let device = (device.map(str::parse::<PublicKey>).transpose())
            .map_err(|_| invalid("device", "open this page from notcho's Buy…"))?;
        let price = self.paid(principal, id).await?;
        let account = &principal.account.id;
        let now = self.now();
        let held = self.ports.store.licenses_of(account).await?;
        if self.ports.store.disputed(account).await? {
            return Err(Error::Disputed);
        }
        // A subscription in its grace sells again: it renews no more.
        if held.iter().any(|l| {
            l.listing_id == id
                && l.kind != Kind::Trial
                && l.versions == price.versions
                && l.revoked_at.is_none()
                && l.period_end.is_none_or(|end| now < end)
        }) {
            return Err(Error::AlreadyOwned);
        }
        let device = device.map(|d| d.to_string());
        let unpaid = (self.ports.store)
            .unpaid_orders(account, id, now - CHECKOUT_REUSE)
            .await?;
        // A double submit checks out the same order again, which the vendor pays once.
        let reused = (unpaid.into_iter()).find(|o| o.price == price && o.device == device);
        let order = match reused {
            Some(order) => order,
            None => {
                let order = Order {
                    id: self.id("ord_"),
                    account_id: account.clone(),
                    listing_id: id.to_owned(),
                    price,
                    device,
                    created_at: now,
                };
                self.ports.store.insert_order(&order).await?;
                order
            }
        };
        let url = (self.ports.vendor.checkout(&order).await).map_err(|e| Error::Vendor(e.0))?;
        Ok(Checkout {
            order: order.id,
            url,
        })
    }

    /// Handles the vendor's webhook: a payment makes the order's license, a renewal moves its
    /// period end, a refund or a chargeback revokes it and cancels a subscription (a chargeback
    /// also opens a dispute, which its closing ends for good; won, the order gets a new license),
    /// anything else is recorded. An event id handled before is a no-op.
    pub async fn webhook(&self, headers: &axum::http::HeaderMap, body: &[u8]) -> Result<()> {
        let event = (self.ports.vendor.event(headers, body)).map_err(|e| Error::BadWebhook(e.0))?;
        let store = &self.ports.store;
        if store.seen_event(event.id()).await? {
            return Ok(());
        }
        match &event {
            VendorEvent::Paid {
                order,
                period_end,
                net,
                ..
            } => {
                let order = store.order(order).await?.ok_or(Error::UnknownOrder)?;
                let kind = match order.price.model {
                    Model::Subscription => Kind::Subscription,
                    _ => Kind::Purchase,
                };
                if kind == Kind::Subscription && period_end.is_none() {
                    return Err(invalid(
                        "period_end",
                        "a subscription's payment has its end",
                    ));
                }
                let license = Entitlement {
                    id: self.id("lic_"),
                    account_id: order.account_id.clone(),
                    listing_id: order.listing_id.clone(),
                    order_id: Some(order.id.clone()),
                    kind,
                    versions: order.price.versions,
                    period_end: period_end.filter(|_| kind == Kind::Subscription),
                    revoked_at: None,
                    revoke_reason: None,
                    revoke_signature: None,
                    created_at: self.now(),
                };
                // A second payment event for the order (another event id) keeps its license, even
                // revoked, and the order's payment is booked once.
                if self.license_for(&order.id).await?.is_none() {
                    store.insert_license(&license).await?;
                }
                if let Some(device) = &order.device {
                    // A license at its limit stays so: the buyer restores on another device.
                    let license = self.license_of(&order.id).await?;
                    (store.activate(&license.id, device, self.now(), MAX_DEVICES)).await?;
                }
                let id = format!("paid:{}", order.id);
                (self.book(id, &order.listing_id, &order.id, Entry::Sale, *net)).await?;
            }
            VendorEvent::Renewed {
                id,
                order,
                period_end,
                net,
            } => {
                let license = self.license_of(order).await?;
                if !store.renew(order, *period_end).await? {
                    return Err(Error::UnknownOrder);
                }
                if license.revoked_at.is_some() {
                    // Revoked, yet renewed: the cancel didn't take. Cancelled again, not booked,
                    // and kept under its own kind for the operator to refund.
                    self.cancel(order).await?;
                    let subject = format!("A revoked subscription renewed: {order}");
                    let body = format!(
                        "The vendor renewed order {order}'s revoked subscription (event {}) and \
                         it was cancelled again. Refund the renewal at the vendor.",
                        event.id()
                    );
                    let reviewers = self.listings.reviewers();
                    self.listings
                        .market()
                        .notify(reviewers, &subject, &body)
                        .await;
                    (store.record_event(event.id(), "renewed_revoked", self.now())).await?;
                    return Ok(());
                }
                let id = format!("renewed:{id}");
                (self.book(id, &license.listing_id, order, Entry::Sale, *net)).await?;
            }
            VendorEvent::Refunded { id, order, net }
            | VendorEvent::Chargeback { id, order, net } => {
                let license = self.license_of(order).await?;
                self.revoke(&license.id, event.kind()).await?;
                let (kind, id) = if matches!(event, VendorEvent::Chargeback { .. }) {
                    store.dispute(order, true).await?;
                    // Once per dispute: another event of it, or one after it was lost, books none.
                    let (charged, won) = self.disputes(&license.listing_id, order).await?;
                    let id = format!("{}:{order}:{charged}", event.kind());
                    (Entry::Chargeback, (charged == won).then_some(id))
                } else {
                    (Entry::Refund, Some(format!("{}:{id}", event.kind())))
                };
                if let Some(id) = id {
                    (self.book(id, &license.listing_id, order, kind, -net)).await?;
                }
                // Last, so a failing cancel leaves the revocation and fails the event for the
                // vendor's retry.
                if license.kind == Kind::Subscription {
                    self.cancel(order).await?;
                }
            }
            VendorEvent::DisputeClosed {
                order, won, net, ..
            } => {
                if !store.dispute(order, false).await? {
                    return Err(Error::UnknownOrder);
                }
                if *won {
                    let listing = self.license_of(order).await?.listing_id;
                    let (charged, returned) = self.disputes(&listing, order).await?;
                    // Only a booked chargeback is won, once; booked last, so a retry reissues
                    // again.
                    if returned < charged {
                        self.reissue(order).await?;
                        let id = format!("{}:{order}:{returned}", event.kind());
                        (self.book(id, &listing, order, Entry::Adjustment, *net)).await?;
                    }
                }
            }
            VendorEvent::Other { .. } => {}
        }
        store
            .record_event(event.id(), event.kind(), self.now())
            .await?;
        Ok(())
    }

    /// Starts the trial of listing `id` for the request's account, once.
    pub async fn trial(&self, principal: &Principal, id: &str) -> Result<LicenseView> {
        session(principal)?;
        let price = self.paid(principal, id).await?;
        let days = price.trial_days.ok_or(Error::NoTrial)?;
        let now = self.now();
        let license = Entitlement {
            id: self.id("lic_"),
            account_id: principal.account.id.clone(),
            listing_id: id.to_owned(),
            order_id: None,
            kind: Kind::Trial,
            versions: price.versions,
            period_end: Some(now + i64::from(days) * 86_400),
            revoked_at: None,
            revoke_reason: None,
            revoke_signature: None,
            created_at: now,
        };
        if !self.ports.store.insert_license(&license).await? {
            return Err(Error::TrialUsed);
        }
        Ok(self.view(license, vec![]))
    }

    /// `order`'s license; none yet is an unknown order, so the vendor retries.
    async fn license_of(&self, order: &str) -> Result<Entitlement> {
        self.license_for(order).await?.ok_or(Error::UnknownOrder)
    }

    /// `order`'s license, its live one first (a won dispute's); none before its payment.
    async fn license_for(&self, order: &str) -> Result<Option<Entitlement>> {
        let held = self.order_licenses(order).await?;
        Ok(held.into_iter().min_by_key(|l| l.revoked_at.is_some()))
    }

    /// `order`'s licenses, oldest first.
    async fn order_licenses(&self, order: &str) -> Result<Vec<Entitlement>> {
        let order = self.ports.store.order(order).await?;
        let order = order.ok_or(Error::UnknownOrder)?;
        let held = self.ports.store.licenses_of(&order.account_id).await?;
        Ok((held.into_iter())
            .filter(|l| l.order_id.as_deref() == Some(order.id.as_str()))
            .collect())
    }

    /// How many chargebacks of `order` (of `listing`) were booked, and how many disputes won.
    async fn disputes(&self, listing: &str, order: &str) -> Result<(usize, usize)> {
        let ledger = self.ports.store.ledger(listing).await?;
        let count = |kind| {
            (ledger.iter())
                .filter(|e| e.order_id == order && e.kind == kind)
                .count()
        };
        Ok((count(Entry::Chargeback), count(Entry::Adjustment)))
    }

    /// Gives `order` a new license, unless it has a live one, and the devices of its latest
    /// revoked one: hosts keep a revoked id for good, and the store keeps one live license per
    /// order. Again, it finishes a copy that failed midway.
    async fn reissue(&self, order: &str) -> Result<()> {
        let store = &self.ports.store;
        let now = self.now();
        let held = self.order_licenses(order).await?;
        let old = held.into_iter().max_by_key(|l| l.revoked_at);
        let old = old.ok_or(Error::UnknownOrder)?;
        let fresh = Entitlement {
            id: self.id("lic_"),
            revoked_at: None,
            revoke_reason: None,
            revoke_signature: None,
            created_at: now,
            ..old.clone()
        };
        // Refused if the order has a live license already (a retry's): the copy goes there.
        store.insert_license(&fresh).await?;
        let live = self.license_of(order).await?;
        for device in store.devices(&old.id).await? {
            (store.activate(&live.id, &device.key, now, MAX_DEVICES)).await?;
        }
        Ok(())
    }

    /// Cancels `order`'s subscription at the vendor.
    async fn cancel(&self, order: &str) -> Result<()> {
        (self.ports.vendor.cancel(order).await).map_err(|e| Error::Vendor(e.0))
    }

    fn view(&self, license: Entitlement, devices: Vec<Device>) -> LicenseView {
        let revoked = license.revoked_at.map(|at| Revoked {
            at,
            reason: license.revoke_reason.clone().unwrap_or_default(),
        });
        LicenseView {
            revoked,
            expires: expires(&license),
            id: license.id,
            plugin: license.listing_id.clone(),
            listing: license.listing_id,
            kind: license.kind,
            versions: license.versions,
            devices,
        }
    }

    /// The request's account's licenses, revoked ones too, oldest first: restoring purchases.
    pub async fn licenses(&self, principal: &Principal) -> Result<Vec<LicenseView>> {
        session(principal)?;
        let held = self.ports.store.licenses_of(&principal.account.id).await?;
        let mut views = Vec::with_capacity(held.len());
        for license in held {
            let devices = self.ports.store.devices(&license.id).await?;
            views.push(self.view(license, devices));
        }
        Ok(views)
    }

    /// The request's account's live licenses of listing `id`, to activate a device on (the
    /// restore page, NOT-537).
    pub async fn restorable(&self, principal: &Principal, id: &str) -> Result<Vec<LicenseView>> {
        let now = self.now();
        let mut views = self.licenses(principal).await?;
        views.retain(|v| {
            v.listing == id && v.revoked.is_none() && v.expires.is_none_or(|end| now < end)
        });
        Ok(views)
    }

    /// `license`'s token for `device`, signed by the license key.
    async fn token(&self, license: &Entitlement, device: &str, now: i64) -> Result<LicenseFile> {
        let refresh = match (license.kind, license.period_end) {
            (Kind::Purchase, _) => Some(now + PURCHASE_REFRESH),
            (Kind::Subscription, Some(end)) => Some(now.max(end - SUBSCRIPTION_REFRESH)),
            _ => None,
        };
        let token = License {
            id: license.id.clone(),
            plugin: license.listing_id.clone(),
            kind: license.kind,
            versions: license.versions.clone(),
            device: device.to_owned(),
            issued: seconds(now),
            expires: expires(license).map(seconds),
            refresh: refresh.map(seconds),
        };
        Ok(self.ports.signer.license(&token).await?)
    }

    /// Activates the request's account's license on a device key and signs its token. The same
    /// device again gets a fresh token; a license takes [`MAX_DEVICES`].
    pub async fn activate(&self, principal: &Principal, input: &Activation) -> Result<LicenseFile> {
        session(principal)?;
        let device: PublicKey = (input.device.parse())
            .map_err(|_| invalid("device", "send the device key as ed25519:<base64url>"))?;
        let device = device.to_string();
        let license = self.own(principal, &input.license).await?;
        let now = self.now();
        if ended(&license, now).is_some() {
            return Err(Error::Ended);
        }
        let store = &self.ports.store;
        if !store
            .activate(&license.id, &device, now, MAX_DEVICES)
            .await?
        {
            return Err(Error::DeviceLimit);
        }
        self.token(&license, &device, now).await
    }

    /// `principal`'s license `id`; another account's is not found.
    async fn own(&self, principal: &Principal, id: &str) -> Result<Entitlement> {
        Ok((self.ports.store.license(id).await?)
            .filter(|l| l.account_id == principal.account.id)
            .ok_or(accounts::Error::NotFound)?)
    }

    /// Removes `device` from the request's account's license `id`, freeing its slot; rate-limited
    /// per license, so deactivating doesn't hand out tokens without limit. Only a device activated
    /// on it counts (NOT-543).
    pub async fn deactivate(&self, principal: &Principal, id: &str, device: &str) -> Result<()> {
        session(principal)?;
        self.own(principal, id).await?;
        let store = &self.ports.store;
        if !store.devices(id).await?.iter().any(|d| d.key == device) {
            return Err(accounts::Error::NotFound.into());
        }
        self.listings.market().count_deactivation(id).await?;
        // Two requests for the same device at once both count and succeed, though one removes
        // it: the count errs on the safe side.
        store.deactivate(id, device).await?;
        Ok(())
    }

    /// Fresh tokens for a device's licenses, from a request its key signed: within
    /// [`REFRESH_WINDOW`] of the server's clock, each nonce once, 60 an hour per key (NOT-540). A
    /// license gives a token only when the device is activated on it and it is live. For each plugin it asks about, a live
    /// license activated on the device that it didn't name gives a token too, a purchase or a
    /// subscription before a trial (claiming, NOT-537): the restore page activated the device,
    /// and only its key learns of it.
    pub async fn refresh(&self, request: &RefreshRequest) -> Result<Refreshed> {
        let refresh = request
            .verify()
            .map_err(|_| accounts::Error::BadSignature)?;
        if refresh.licenses.len() > MAX_REFRESH {
            return Err(invalid("licenses", "refresh at most 100 licenses at once"));
        }
        if refresh.plugins.len() > MAX_REFRESH {
            return Err(invalid("plugins", "ask for at most 100 plugins at once"));
        }
        let now = self.now();
        let device = refresh.device.to_string();
        let store = &self.ports.store;
        if seconds(now).abs_diff(refresh.time) > seconds(REFRESH_WINDOW)
            || !store.use_nonce(&device, &refresh.nonce, now).await?
        {
            return Err(Error::Replayed);
        }
        self.listings.market().count_refresh(&device).await?;
        let mut answer = Refreshed {
            tokens: vec![],
            ended: vec![],
        };
        // The plugins a token is sent for: one each.
        let mut claimed: Vec<String> = vec![];
        for id in &refresh.licenses {
            let license = store.license(id).await?;
            let activated = match &license {
                Some(l) => store.devices(&l.id).await?.iter().any(|d| d.key == device),
                None => false,
            };
            let reason = match license.filter(|_| activated) {
                None => Some("not_activated"),
                Some(license) => match ended(&license, now) {
                    None => {
                        answer
                            .tokens
                            .push(self.token(&license, &device, now).await?);
                        store.refreshed(&license.id, &device, now).await?;
                        claimed.push(license.listing_id);
                        None
                    }
                    reason => reason,
                },
            };
            if let Some(reason) = reason {
                answer.ended.push(Ended {
                    license: id.clone(),
                    reason,
                });
            }
        }
        let mut held = store.activated(&device).await?;
        held.sort_by_key(|l| l.kind == Kind::Trial);
        for license in held {
            if !refresh.plugins.contains(&license.listing_id)
                || claimed.contains(&license.listing_id)
                || ended(&license, now).is_some()
            {
                continue;
            }
            answer
                .tokens
                .push(self.token(&license, &device, now).await?);
            store.refreshed(&license.id, &device, now).await?;
            claimed.push(license.listing_id);
        }
        Ok(answer)
    }

    /// Revokes license `id` for `reason` (a refund or a chargeback): it is activated and
    /// refreshed no more, and its revocation, signed by the license key, goes on the revocation
    /// list. Revoking it again keeps the first reason and signature.
    pub async fn revoke(&self, id: &str, reason: &str) -> Result<()> {
        let store = &self.ports.store;
        let license = store.license(id).await?.ok_or(accounts::Error::NotFound)?;
        if license.revoked_at.is_none() {
            let revocation = self.ports.signer.revoke_license(id, reason).await?;
            store.revoke(&revocation, self.now()).await?;
        }
        Ok(())
    }

    /// The revocation list (ADR 0032 §5, ADR 0033 §5): the version blocks and the revoked
    /// licenses, by when they were revoked, leaving out those whose tokens have expired anyway,
    /// the newest [`MAX_LICENSE_REVOCATIONS`] at most.
    /// It is built again only once the store's generation moves or it is an hour old
    /// (`listings::REBUILD_SECONDS`).
    pub async fn revocations(&self) -> Result<RevocationList> {
        let generation = self.listings.generation().await?;
        let now = self.now();
        if let Some(kept) = self.revocations.get(generation, now) {
            return Ok(kept);
        }
        let built = self.build_revocations(now).await?;
        self.revocations.put(generation, now, built.clone());
        Ok(built)
    }

    async fn build_revocations(&self, now: i64) -> Result<RevocationList> {
        let mut list = self.listings.revocations().await?;
        let revoked = self.ports.store.revoked().await?;
        list.licenses = (revoked.into_iter())
            .filter(|l| expires(l).is_none_or(|end| now < end))
            .map(|l| LicenseRevocation {
                license: l.id,
                reason: l.revoke_reason.unwrap_or_default(),
                signature: l.revoke_signature.unwrap_or_default(),
            })
            .collect();
        let over = list.licenses.len().saturating_sub(MAX_LICENSE_REVOCATIONS);
        list.licenses.drain(..over);
        Ok(list)
    }

    /// Deletes the refresh nonces old enough that their requests' time is refused anyway; how
    /// many. The service runs it hourly.
    pub async fn clean_up(&self) -> Result<u64> {
        let before = self.now() - 2 * REFRESH_WINDOW;
        Ok(self.ports.store.delete_nonces(before).await?)
    }
}
