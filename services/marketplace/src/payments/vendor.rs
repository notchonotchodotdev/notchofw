//! The `PaymentVendor` port: the merchant of record (ADR 0033 §1, Decisions 1). It opens a
//! checkout for our order and turns its signed webhooks into [`VendorEvent`]s. No real adapter
//! exists yet: the owner hasn't picked the vendor, so the service runs
//! [`crate::adapters::NoVendor`], which refuses both, and the tests run a fake.

use axum::http::HeaderMap;

use super::Order;
use crate::ports::{BoxFuture, PortError};

/// What the vendor's webhook says. Each has the vendor's event id, which makes it idempotent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VendorEvent {
    /// `order` was paid: a one-time purchase, or a subscription's first period, which ends at
    /// `period_end`.
    Paid {
        id: String,
        order: String,
        period_end: Option<i64>,
    },
    /// `order`'s subscription was paid for another period, which ends at `period_end`.
    Renewed {
        id: String,
        order: String,
        period_end: i64,
    },
    /// Anything else, by its vendor's name, recorded and ignored (refunds and chargebacks are
    /// NOT-490).
    Other { id: String, kind: String },
}

impl VendorEvent {
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Paid { id, .. } | Self::Renewed { id, .. } | Self::Other { id, .. } => id,
        }
    }

    #[must_use]
    pub fn kind(&self) -> &str {
        match self {
            Self::Paid { .. } => "paid",
            Self::Renewed { .. } => "renewed",
            Self::Other { kind, .. } => kind,
        }
    }
}

/// The merchant of record.
pub trait PaymentVendor: Send + Sync {
    /// Opens a checkout for `order` (our reference, the price, the model and period, the buyer's
    /// account id); where to send the buyer.
    fn checkout<'a>(&'a self, order: &'a Order) -> BoxFuture<'a, Result<String, PortError>>;
    /// The webhook request's event, once its signature verifies; an error otherwise.
    fn event(&self, headers: &HeaderMap, body: &[u8]) -> Result<VendorEvent, PortError>;
}
