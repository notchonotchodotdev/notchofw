//! notcho-marketplace — the marketplace service (ADR 0032): accounts, sign-in and developer
//! profiles, listings, uploads and versions, their automated and human review, ratings, reports
//! and takedowns, and prices, purchases and licenses so far. The rules are in [`accounts`],
//! [`listings`], [`community`] and [`payments`], behind the ports in [`ports`], [`store`],
//! [`listings::store`], [`community::store`], [`payments::store`] and [`payments::vendor`]; [`http`]
//! maps them to the API and [`web`] to the website, and [`postgres`] and [`adapters`] are the real
//! adapters.
#![cfg(not(loom))]

pub mod accounts;
pub mod adapters;
pub mod clamav;
pub mod community;
pub mod http;
pub mod listings;
pub mod payments;
pub mod ports;
pub mod postgres;
pub mod signing;
pub mod store;
pub mod totp;
pub mod web;
