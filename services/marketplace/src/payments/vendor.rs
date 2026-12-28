//! The `PaymentVendor` port: the merchant of record (ADR 0033 §1, Decisions 1). It opens a
//! checkout for our order, turns its signed webhooks into [`VendorEvent`]s, cancels a revoked
//! subscription and gives its payout schedule ([`VendorPayout`]). No real adapter
//! exists yet: the owner hasn't picked the vendor, so the service runs
//! [`crate::adapters::NoVendor`], which refuses all of it, and the tests run a fake.

use axum::http::HeaderMap;

use super::Order;
use crate::ports::{BoxFuture, PortError};

/// What the vendor's webhook says. Each has the vendor's event id, which makes it idempotent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VendorEvent {
    /// `order` was paid: a one-time purchase, or a subscription's first period, which ends at
    /// `period_end`. `net` is the US cents the vendor pays for it, after tax and its fee.
    Paid {
        id: String,
        order: String,
        period_end: Option<i64>,
        net: i64,
    },
    /// `order`'s subscription was paid for another period, which ends at `period_end`, `net`
    /// cents.
    Renewed {
        id: String,
        order: String,
        period_end: i64,
        net: i64,
    },
    /// `order` was refunded, in full or in part, the vendor taking back `net` cents: either
    /// revokes its license at once (ADR 0033, Decisions 8).
    Refunded { id: String, order: String, net: i64 },
    /// `order`'s payment was charged back, `net` cents: its license is revoked, and its account
    /// can't buy until the dispute closes (ADR 0033 §5).
    Chargeback { id: String, order: String, net: i64 },
    /// The dispute of `order`'s chargeback closed: `won`, the vendor giving back `net` cents, or
    /// lost.
    DisputeClosed {
        id: String,
        order: String,
        won: bool,
        net: i64,
    },
    /// Anything else, by its vendor's name, recorded and ignored (a cancelled subscription lapses
    /// at its period end).
    Other { id: String, kind: String },
}

impl VendorEvent {
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Paid { id, .. }
            | Self::Renewed { id, .. }
            | Self::Refunded { id, .. }
            | Self::Chargeback { id, .. }
            | Self::DisputeClosed { id, .. }
            | Self::Other { id, .. } => id,
        }
    }

    #[must_use]
    pub fn kind(&self) -> &str {
        match self {
            Self::Paid { .. } => "paid",
            Self::Renewed { .. } => "renewed",
            Self::Refunded { .. } => "refunded",
            Self::Chargeback { .. } => "chargeback",
            Self::DisputeClosed { .. } => "dispute_closed",
            Self::Other { kind, .. } => kind,
        }
    }
}

/// One of the vendor's payouts to the marketplace: on `on`, for the sales up to `through` (both
/// seconds since 1970, UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VendorPayout {
    pub through: i64,
    pub on: i64,
}

/// The merchant of record.
pub trait PaymentVendor: Send + Sync {
    /// Opens a checkout for `order` (our reference, the price, the model and period, the buyer's
    /// account id); where to send the buyer. The same order again opens the same checkout while it
    /// lasts (the order is its idempotency key), so the buyer pays it once.
    fn checkout<'a>(&'a self, order: &'a Order) -> BoxFuture<'a, Result<String, PortError>>;
    /// The webhook request's event, once its signature verifies; an error otherwise.
    fn event(&self, headers: &HeaderMap, body: &[u8]) -> Result<VendorEvent, PortError>;
    /// Cancels `order`'s subscription, so it renews no more; one cancelled already is no error.
    fn cancel<'a>(&'a self, order: &'a str) -> BoxFuture<'a, Result<(), PortError>>;
    /// Its payouts to the marketplace, scheduled and made.
    fn payouts(&self) -> BoxFuture<'_, Result<Vec<VendorPayout>, PortError>>;
}
