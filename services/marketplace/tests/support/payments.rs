//! The payments fakes: the in-memory `PaymentStore` half of `MemoryStore`, a vendor whose
//! webhooks carry a shared secret, and a `Shop` that wires them into `Payments` beside a `World`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::http::HeaderMap;
use notcho_core::license::LicenseRevocation;
use notcho_core::signature::DeveloperKey;
use notcho_marketplace::accounts::Principal;
use notcho_marketplace::community::CommunityStore;
use notcho_marketplace::listings::{Kind, ListingInput, State};
use notcho_marketplace::payments::{
    Device, Entitlement, LedgerEntry, Model, Order, PaymentPorts, PaymentStore, PaymentVendor,
    Payments, Price, Pricing, VendorEvent, VendorPayout,
};
use notcho_marketplace::ports::{BoxFuture, PortError};
use notcho_marketplace::store::{StoreError, StoreResult};
use serde::Deserialize;
use serde_json::json;

use super::listing_contract::version as record;
use super::packages::key;
use super::{BrokenStore, FakeRandom, MemoryStore, START, World};

#[derive(Default)]
pub struct PaymentData {
    prices: Vec<Pricing>,
    orders: Vec<Order>,
    licenses: Vec<Entitlement>,
    /// License id and device, in activation order.
    activations: Vec<(String, Device)>,
    /// Event id and kind.
    events: Vec<(String, String)>,
    /// Orders with an open dispute.
    disputed: Vec<String>,
    /// Orders whose dispute closed: for good.
    closed: Vec<String>,
    ledger: Vec<LedgerEntry>,
    nonces: Vec<(String, String, i64)>,
}

fn ready<'a, T: Send + 'a>(value: T) -> BoxFuture<'a, T> {
    Box::pin(std::future::ready(value))
}

impl MemoryStore {
    fn pay(&self) -> std::sync::MutexGuard<'_, PaymentData> {
        self.payments.lock().unwrap()
    }

    /// The kind the vendor's event `id` was recorded as.
    pub fn event_kind(&self, id: &str) -> Option<String> {
        let data = self.pay();
        let found = data.events.iter().find(|(e, _)| e == id);
        found.map(|(_, kind)| kind.clone())
    }

    /// The licenses' revocations, for the store's generation.
    pub(super) fn license_state(&self) -> String {
        let revoked = self
            .pay()
            .licenses
            .iter()
            .map(|l| (l.id.clone(), l.revoked_at))
            .collect::<Vec<_>>();
        format!("{revoked:?}")
    }
}

impl PaymentStore for MemoryStore {
    fn price<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Option<Pricing>>> {
        let data = self.pay();
        ready(Ok(data
            .prices
            .iter()
            .find(|p| p.listing_id == listing)
            .cloned()))
    }

    fn set_price<'a>(
        &'a self,
        pricing: &'a Pricing,
        from: Option<Model>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        if self.fail_changes.load(Ordering::SeqCst) {
            return ready(Err(StoreError::Backend("database down".to_owned())));
        }
        if self.lose_races.load(Ordering::SeqCst) {
            return ready(Ok(false));
        }
        let mut data = self.pay();
        let index = data
            .prices
            .iter()
            .position(|p| p.listing_id == pricing.listing_id);
        let done = match (index, from) {
            (None, _) => {
                data.prices.push(pricing.clone());
                true
            }
            (Some(i), Some(model)) if data.prices[i].price.model == model => {
                data.prices[i] = pricing.clone();
                true
            }
            _ => false,
        };
        ready(Ok(done))
    }

    fn insert_order<'a>(&'a self, order: &'a Order) -> BoxFuture<'a, StoreResult<()>> {
        self.pay().orders.push(order.clone());
        ready(Ok(()))
    }

    fn order<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Order>>> {
        let data = self.pay();
        ready(Ok(data.orders.iter().find(|o| o.id == id).cloned()))
    }

    fn unpaid_orders<'a>(
        &'a self,
        account: &'a str,
        listing: &'a str,
        since: i64,
    ) -> BoxFuture<'a, StoreResult<Vec<Order>>> {
        let data = self.pay();
        let paid = |o: &Order| (data.licenses.iter()).any(|l| l.order_id.as_ref() == Some(&o.id));
        let mut orders: Vec<Order> = (data.orders.iter())
            .filter(|o| o.account_id == account && o.listing_id == listing)
            .filter(|o| o.created_at >= since && !paid(o))
            .cloned()
            .collect();
        orders.sort_by(|a, b| (b.created_at, &b.id).cmp(&(a.created_at, &a.id)));
        ready(Ok(orders))
    }

    fn insert_license<'a>(&'a self, license: &'a Entitlement) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.pay();
        let taken = data.licenses.iter().any(|l| {
            l.id == license.id
                || (l.order_id.is_some()
                    && l.order_id == license.order_id
                    && l.revoked_at.is_none())
                || (l.kind == license.kind
                    && license.kind == notcho_core::license::Kind::Trial
                    && l.account_id == license.account_id
                    && l.listing_id == license.listing_id)
        });
        if !taken {
            data.licenses.push(license.clone());
        }
        ready(Ok(!taken))
    }

    fn license<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Entitlement>>> {
        let data = self.pay();
        ready(Ok(data.licenses.iter().find(|l| l.id == id).cloned()))
    }

    fn licenses_of<'a>(&'a self, account: &'a str) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>> {
        let data = self.pay();
        let mut held: Vec<Entitlement> = data
            .licenses
            .iter()
            .filter(|l| l.account_id == account)
            .cloned()
            .collect();
        held.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        ready(Ok(held))
    }

    fn renew<'a>(&'a self, order: &'a str, period_end: i64) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.pay();
        let mut done = false;
        for license in data.licenses.iter_mut().filter(|l| {
            l.order_id.as_deref() == Some(order)
                && l.kind == notcho_core::license::Kind::Subscription
        }) {
            license.period_end = license.period_end.max(Some(period_end));
            done = true;
        }
        ready(Ok(done))
    }

    fn revoke<'a>(
        &'a self,
        revocation: &'a LicenseRevocation,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.pay();
        let found = data
            .licenses
            .iter_mut()
            .find(|l| l.id == revocation.license && l.revoked_at.is_none());
        let done = found.is_some();
        if let Some(license) = found {
            license.revoked_at = Some(at);
            license.revoke_reason = Some(revocation.reason.clone());
            license.revoke_signature = Some(revocation.signature.clone());
        }
        ready(Ok(done))
    }

    fn revoked(&self) -> BoxFuture<'_, StoreResult<Vec<Entitlement>>> {
        let data = self.pay();
        let mut revoked: Vec<Entitlement> = (data.licenses.iter())
            .filter(|l| l.revoked_at.is_some())
            .cloned()
            .collect();
        revoked.sort_by(|a, b| (a.revoked_at, &a.id).cmp(&(b.revoked_at, &b.id)));
        ready(Ok(revoked))
    }

    fn dispute<'a>(&'a self, order: &'a str, open: bool) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.pay();
        let found = data.orders.iter().any(|o| o.id == order);
        let closed = data.closed.iter().any(|o| o == order);
        data.disputed.retain(|o| o != order);
        if found && open && !closed {
            data.disputed.push(order.to_owned());
        }
        if found && !open {
            data.closed.push(order.to_owned());
        }
        ready(Ok(found))
    }

    fn disputed<'a>(&'a self, account: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        let data = self.pay();
        ready(Ok(data.orders.iter().any(|o| {
            o.account_id == account && data.disputed.contains(&o.id)
        })))
    }

    fn activate<'a>(
        &'a self,
        license: &'a str,
        device: &'a str,
        at: i64,
        limit: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        if self.fail_activations.load(Ordering::SeqCst) {
            return ready(Err(StoreError::Backend("database down".to_owned())));
        }
        // One lock over the count and the insert: concurrent activations can't both pass.
        let mut data = self.pay();
        let on = |(l, _): &&(String, Device)| l == license;
        let mine = data
            .activations
            .iter()
            .filter(on)
            .any(|(_, d)| d.key == device);
        let count = data.activations.iter().filter(on).count();
        let done = mine || i64::try_from(count).unwrap() < limit;
        if done && !mine {
            let device = Device {
                key: device.to_owned(),
                activated_at: at,
                refreshed_at: None,
            };
            data.activations.push((license.to_owned(), device));
        }
        ready(Ok(done))
    }

    fn deactivate<'a>(
        &'a self,
        license: &'a str,
        device: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.pay();
        let count = data.activations.len();
        data.activations
            .retain(|(l, d)| !(l == license && d.key == device));
        ready(Ok(data.activations.len() < count))
    }

    fn refreshed<'a>(
        &'a self,
        license: &'a str,
        device: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.pay();
        for (_, d) in data
            .activations
            .iter_mut()
            .filter(|(l, d)| l == license && d.key == device)
        {
            d.refreshed_at = Some(at);
        }
        ready(Ok(()))
    }

    fn devices<'a>(&'a self, license: &'a str) -> BoxFuture<'a, StoreResult<Vec<Device>>> {
        let data = self.pay();
        let mut devices: Vec<Device> = data
            .activations
            .iter()
            .filter(|(l, _)| l == license)
            .map(|(_, d)| d.clone())
            .collect();
        devices.sort_by(|a, b| a.key.cmp(&b.key));
        ready(Ok(devices))
    }

    fn activated<'a>(&'a self, device: &'a str) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>> {
        let data = self.pay();
        let on = |l: &&Entitlement| {
            (data.activations.iter()).any(|(id, d)| *id == l.id && d.key == device)
        };
        let mut held: Vec<Entitlement> = data.licenses.iter().filter(on).cloned().collect();
        held.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        ready(Ok(held))
    }

    fn seen_event<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        ready(Ok(self.pay().events.iter().any(|(e, _)| e == id)))
    }

    fn record_event<'a>(
        &'a self,
        id: &'a str,
        kind: &'a str,
        _: i64,
    ) -> BoxFuture<'a, StoreResult<()>> {
        let mut data = self.pay();
        if !data.events.iter().any(|(e, _)| e == id) {
            data.events.push((id.to_owned(), kind.to_owned()));
        }
        ready(Ok(()))
    }

    fn record<'a>(&'a self, entry: &'a LedgerEntry) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.pay();
        let fresh = !data.ledger.iter().any(|e| e.id == entry.id);
        if fresh {
            data.ledger.push(entry.clone());
        }
        ready(Ok(fresh))
    }

    fn ledger<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<LedgerEntry>>> {
        if self.fail_ledger.load(Ordering::SeqCst) {
            return down();
        }
        let data = self.pay();
        let mut entries: Vec<LedgerEntry> = (data.ledger.iter())
            .filter(|e| e.listing_id == listing)
            .cloned()
            .collect();
        entries.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        ready(Ok(entries))
    }

    fn licenses_for<'a>(
        &'a self,
        listing: &'a str,
    ) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>> {
        let data = self.pay();
        let mut held: Vec<Entitlement> = (data.licenses.iter())
            .filter(|l| l.listing_id == listing)
            .cloned()
            .collect();
        held.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        ready(Ok(held))
    }

    fn use_nonce<'a>(
        &'a self,
        device: &'a str,
        nonce: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        let mut data = self.pay();
        let used = data
            .nonces
            .iter()
            .any(|(d, n, _)| d == device && n == nonce);
        if !used {
            data.nonces.push((device.to_owned(), nonce.to_owned(), at));
        }
        ready(Ok(!used))
    }

    fn delete_nonces(&self, before: i64) -> BoxFuture<'_, StoreResult<u64>> {
        let mut data = self.pay();
        let count = data.nonces.len();
        data.nonces.retain(|(_, _, at)| *at > before);
        ready(Ok((count - data.nonces.len()) as u64))
    }
}

fn down<'a, T: Send + 'a>() -> BoxFuture<'a, StoreResult<T>> {
    ready(Err(StoreError::Backend("database down".to_owned())))
}

/// The database down: every payment call fails.
impl PaymentStore for BrokenStore {
    fn price<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<Pricing>>> {
        down()
    }
    fn set_price<'a>(
        &'a self,
        _: &'a Pricing,
        _: Option<Model>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn insert_order<'a>(&'a self, _: &'a Order) -> BoxFuture<'a, StoreResult<()>> {
        down()
    }
    fn order<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<Order>>> {
        down()
    }
    fn unpaid_orders<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: i64,
    ) -> BoxFuture<'a, StoreResult<Vec<Order>>> {
        down()
    }
    fn insert_license<'a>(&'a self, _: &'a Entitlement) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn license<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Option<Entitlement>>> {
        down()
    }
    fn licenses_of<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>> {
        down()
    }
    fn renew<'a>(&'a self, _: &'a str, _: i64) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn revoke<'a>(&'a self, _: &'a LicenseRevocation, _: i64) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn revoked(&self) -> BoxFuture<'_, StoreResult<Vec<Entitlement>>> {
        down()
    }
    fn dispute<'a>(&'a self, _: &'a str, _: bool) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn disputed<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn activate<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: i64,
        _: i64,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn deactivate<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn activated<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>> {
        down()
    }
    fn refreshed<'a>(&'a self, _: &'a str, _: &'a str, _: i64) -> BoxFuture<'a, StoreResult<()>> {
        down()
    }
    fn devices<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<Device>>> {
        down()
    }
    fn seen_event<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn record_event<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: i64,
    ) -> BoxFuture<'a, StoreResult<()>> {
        down()
    }
    fn use_nonce<'a>(&'a self, _: &'a str, _: &'a str, _: i64) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn record<'a>(&'a self, _: &'a LedgerEntry) -> BoxFuture<'a, StoreResult<bool>> {
        down()
    }
    fn ledger<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<LedgerEntry>>> {
        down()
    }
    fn licenses_for<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoreResult<Vec<Entitlement>>> {
        down()
    }
    fn delete_nonces(&self, _: i64) -> BoxFuture<'_, StoreResult<u64>> {
        down()
    }
}

/// The shared secret the fake vendor's webhooks carry in `x-fake-signature`.
pub const SECRET: &str = "whsec_test";

/// Checkouts at `https://pay.test/checkout/<order>`, recorded, and the payout schedule `payouts`;
/// both fail when `down`. Its webhooks are JSON `{ type, id, order, period_end, net }`.
#[derive(Default)]
pub struct FakeVendor {
    pub checkouts: Mutex<Vec<Order>>,
    pub payouts: Mutex<Vec<VendorPayout>>,
    /// The orders whose subscriptions it was asked to cancel, in order.
    pub cancels: Mutex<Vec<String>>,
    pub down: AtomicBool,
}

#[derive(Deserialize)]
struct Raw {
    r#type: String,
    id: String,
    #[serde(default)]
    order: String,
    period_end: Option<i64>,
    #[serde(default)]
    net: i64,
    #[serde(default)]
    won: bool,
}

impl PaymentVendor for FakeVendor {
    fn checkout<'a>(&'a self, order: &'a Order) -> BoxFuture<'a, Result<String, PortError>> {
        if self.down.load(Ordering::SeqCst) {
            return ready(Err(PortError("vendor down".to_owned())));
        }
        self.checkouts.lock().unwrap().push(order.clone());
        ready(Ok(format!("https://pay.test/checkout/{}", order.id)))
    }

    fn cancel<'a>(&'a self, order: &'a str) -> BoxFuture<'a, Result<(), PortError>> {
        if self.down.load(Ordering::SeqCst) {
            return ready(Err(PortError("vendor down".to_owned())));
        }
        self.cancels.lock().unwrap().push(order.to_owned());
        ready(Ok(()))
    }

    fn payouts(&self) -> BoxFuture<'_, Result<Vec<VendorPayout>, PortError>> {
        if self.down.load(Ordering::SeqCst) {
            return ready(Err(PortError("vendor down".to_owned())));
        }
        ready(Ok(self.payouts.lock().unwrap().clone()))
    }

    fn event(&self, headers: &HeaderMap, body: &[u8]) -> Result<VendorEvent, PortError> {
        let signed = headers
            .get("x-fake-signature")
            .and_then(|v| v.to_str().ok());
        if signed != Some(SECRET) {
            return Err(PortError("bad signature".to_owned()));
        }
        let raw: Raw = serde_json::from_slice(body).map_err(|e| PortError(e.to_string()))?;
        Ok(match (raw.r#type.as_str(), raw.period_end) {
            ("paid", period_end) => VendorEvent::Paid {
                id: raw.id,
                order: raw.order,
                period_end,
                net: raw.net,
            },
            ("renewed", Some(period_end)) => VendorEvent::Renewed {
                id: raw.id,
                order: raw.order,
                period_end,
                net: raw.net,
            },
            ("refunded", _) => VendorEvent::Refunded {
                id: raw.id,
                order: raw.order,
                net: raw.net,
            },
            ("chargeback", _) => VendorEvent::Chargeback {
                id: raw.id,
                order: raw.order,
                net: raw.net,
            },
            ("dispute_closed", _) => VendorEvent::DisputeClosed {
                id: raw.id,
                order: raw.order,
                won: raw.won,
                net: raw.net,
            },
            (kind, _) => VendorEvent::Other {
                id: raw.id,
                kind: kind.to_owned(),
            },
        })
    }
}

/// A webhook's headers, signed with `secret`.
pub fn signed(secret: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("x-fake-signature", secret.parse().unwrap());
    headers
}

/// A webhook's body.
pub fn event(kind: &str, id: &str, order: &str, period_end: Option<i64>) -> Vec<u8> {
    event_net(kind, id, order, period_end, 0)
}

/// A webhook's body, with the `net` cents the vendor pays out or takes back.
pub fn event_net(kind: &str, id: &str, order: &str, period_end: Option<i64>, net: i64) -> Vec<u8> {
    json!({ "type": kind, "id": id, "order": order, "period_end": period_end, "net": net })
        .to_string()
        .into_bytes()
}

pub const ID: &str = "com.example.focus";

pub fn one_time(cents: i64) -> Price {
    Price {
        model: Model::OneTime,
        cents,
        ..Price::FREE
    }
}

pub fn subscription(cents: i64) -> Price {
    Price {
        model: Model::Subscription,
        cents,
        period: Some(notcho_marketplace::payments::Period::Monthly),
        ..Price::FREE
    }
}

/// A `World` with `Payments` on the fake vendor.
pub struct Shop {
    pub world: World,
    pub payments: Arc<Payments>,
    pub vendor: Arc<FakeVendor>,
    pub store: Arc<dyn PaymentStore>,
}

impl Shop {
    pub fn new() -> Self {
        Self::with_store(Arc::new(MemoryStore::default()))
    }

    pub fn with_store<S: CommunityStore + PaymentStore + 'static>(store: Arc<S>) -> Self {
        let world = World::with_store(store.clone());
        let vendor = Arc::new(FakeVendor::default());
        let ports = PaymentPorts {
            store: store.clone(),
            vendor: vendor.clone(),
            signer: world.signer.clone(),
            clock: world.clock.clone(),
            random: Arc::new(FakeRandom::default()),
        };
        Self {
            payments: Arc::new(Payments::new(ports, world.listings.clone())),
            world,
            vendor,
            store,
        }
    }

    /// ada's listing `ID`, with 1.0.0 published; her publish token's principal.
    pub async fn listed(&self) -> Principal {
        let ada = self.world.publisher("ada@example.com", &key(1)).await;
        let input = ListingInput {
            kind: Kind::Plugin,
            name: "Focus".to_owned(),
            summary: "Keeps you on task".to_owned(),
            description: String::new(),
            categories: vec![],
            homepage: None,
            source: None,
            support: None,
            icon: None,
            screenshots: vec![],
        };
        self.world
            .listings
            .put_listing(&ada, ID, &input)
            .await
            .unwrap();
        let mut published = record(ID, "1.0.0", State::Published, START);
        published.account_id = ada.account.id.clone();
        self.world.store.insert_version(&published).await.unwrap();
        ada
    }

    /// `ID` listed and priced at `price`; ada's principal.
    pub async fn priced(&self, price: &Price) -> Principal {
        let ada = self.listed().await;
        self.payments.set_price(&ada, ID, price).await.unwrap();
        ada
    }

    /// A buyer signed in with `email`.
    pub async fn buyer(&self, email: &str) -> Principal {
        let session = self.world.session(email).await;
        self.world.principal(&session).await
    }

    /// `buyer` bought `ID` (the vendor's `paid` event, with `period_end` for a subscription); the
    /// license's id.
    pub async fn bought(&self, buyer: &Principal, period_end: Option<i64>) -> String {
        let order = self
            .payments
            .checkout(buyer, ID, "192.0.2.1", None)
            .await
            .unwrap()
            .order;
        let body = event("paid", &format!("ev-{order}"), &order, period_end);
        self.payments.webhook(&signed(SECRET), &body).await.unwrap();
        let held = self.store.licenses_of(&buyer.account.id).await.unwrap();
        held.into_iter()
            .find(|l| l.order_id.as_deref() == Some(order.as_str()))
            .unwrap()
            .id
    }
}

/// Device key `n`'s public key, as sent.
pub fn device(n: u8) -> String {
    DeveloperKey::from_seed([n; 32]).public().to_string()
}
