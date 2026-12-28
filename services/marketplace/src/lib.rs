//! notcho-marketplace — the marketplace service (ADR 0032): accounts, sign-in and developer
//! profiles, listings, uploads and versions, and their automated and human review so far. The rules are in [`accounts`] and
//! [`listings`], behind the ports in [`ports`], [`store`] and [`listings::store`]; [`http`] maps
//! them to the API, and [`postgres`] and [`adapters`] are the real adapters.
#![cfg(not(loom))]

pub mod accounts;
pub mod adapters;
pub mod clamav;
pub mod http;
pub mod listings;
pub mod ports;
pub mod postgres;
pub mod store;
pub mod totp;
