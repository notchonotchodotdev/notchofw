//! The payment routes (NOT-487; ADR 0033 §2 to §4): prices, checkout, the vendor's webhook,
//! trials, activation, deactivation, refresh, restoring purchases and the revocation list with the
//! revoked licenses (NOT-490). Each reads its input, calls [`Payments`]
//! and writes its answer.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use notcho_core::license::RefreshRequest;
use serde::Deserialize;
use serde_json::json;

use super::{Auth, Body, ClientIp, cached, failure};
use crate::accounts::Error;
use crate::payments::{self, Activation, Payments, Price};

type Till = State<Arc<Payments>>;

/// The payment routes, to merge with [`super::api`]'s.
pub fn router(payments: Arc<Payments>) -> Router {
    Router::new()
        .route("/v1/listings/{id}/price", get(price).put(set_price))
        .route("/v1/purchases", post(checkout))
        .route("/v1/vendor/webhook", post(webhook))
        .route("/v1/trials", post(trial))
        .route("/v1/licenses", get(licenses))
        .route("/v1/licenses/activate", post(activate))
        .route("/v1/licenses/refresh", post(refresh))
        .route("/v1/licenses/{id}/devices/{device}", delete(deactivate))
        .route("/v1/revocations", get(revocations))
        .with_state(payments)
}

impl IntoResponse for payments::Error {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::Listing(error) => return error.clone().into_response(),
            Self::NotForSale
            | Self::OwnListing
            | Self::AlreadyOwned
            | Self::PriceChangeRefused
            | Self::NoTrial
            | Self::TrialUsed
            | Self::DeviceLimit
            | Self::Ended
            | Self::Disputed => StatusCode::CONFLICT,
            Self::UnknownOrder => StatusCode::NOT_FOUND,
            Self::BadWebhook(_) | Self::Replayed => StatusCode::BAD_REQUEST,
            Self::Vendor(_) => StatusCode::BAD_GATEWAY,
        };
        failure(status, self.code(), &self.message())
    }
}

impl FromRequestParts<Arc<Payments>> for Auth {
    type Rejection = Error;

    async fn from_request_parts(
        parts: &mut Parts,
        payments: &Arc<Payments>,
    ) -> Result<Self, Self::Rejection> {
        Self::from_request_parts(parts, payments.listings().market()).await
    }
}

async fn price(State(till): Till, Path(id): Path<String>) -> Result<Response, payments::Error> {
    Ok(Json(till.price(&id).await?).into_response())
}

async fn set_price(
    State(till): Till,
    Auth(principal): Auth,
    Path(id): Path<String>,
    Body(price): Body<Price>,
) -> Result<Response, payments::Error> {
    Ok(Json(till.set_price(&principal, &id, &price).await?).into_response())
}

#[derive(Deserialize)]
struct ListingRef {
    listing: String,
}

async fn checkout(
    State(till): Till,
    Auth(principal): Auth,
    ClientIp(ip): ClientIp,
    Body(input): Body<ListingRef>,
) -> Result<Response, payments::Error> {
    let made = till.checkout(&principal, &input.listing, &ip, None).await?;
    Ok((StatusCode::CREATED, Json(made)).into_response())
}

async fn webhook(
    State(till): Till,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<StatusCode, payments::Error> {
    let body = body.map_err(|_| Error::InvalidInput("body", "the event didn't arrive whole"))?;
    till.webhook(&headers, &body).await?;
    Ok(StatusCode::OK)
}

async fn trial(
    State(till): Till,
    Auth(principal): Auth,
    Body(input): Body<ListingRef>,
) -> Result<Response, payments::Error> {
    let made = till.trial(&principal, &input.listing).await?;
    Ok((StatusCode::CREATED, Json(made)).into_response())
}

async fn licenses(State(till): Till, Auth(principal): Auth) -> Result<Response, payments::Error> {
    let held = till.licenses(&principal).await?;
    Ok(Json(json!({ "licenses": held })).into_response())
}

async fn activate(
    State(till): Till,
    Auth(principal): Auth,
    Body(input): Body<Activation>,
) -> Result<Response, payments::Error> {
    Ok(Json(till.activate(&principal, &input).await?).into_response())
}

async fn refresh(
    State(till): Till,
    Body(request): Body<RefreshRequest>,
) -> Result<Response, payments::Error> {
    Ok(Json(till.refresh(&request).await?).into_response())
}

async fn deactivate(
    State(till): Till,
    Auth(principal): Auth,
    Path((id, device)): Path<(String, String)>,
) -> Result<StatusCode, payments::Error> {
    till.deactivate(&principal, &id, &device).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn revocations(State(till): Till) -> Result<Response, payments::Error> {
    let list = till.revocations().await?;
    let body = serde_json::to_string(&list).expect("a revocation list serializes");
    Ok(cached(body, "application/json"))
}
