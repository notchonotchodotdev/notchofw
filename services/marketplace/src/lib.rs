//! notcho-marketplace — the marketplace service (ADR 0032): accounts, sign-in and developer
//! profiles so far. The rules are in [`accounts`], behind the ports in [`ports`] and [`store`];
//! [`http`] maps them to the API, and [`postgres`] and [`adapters`] are the real adapters.
#![cfg(not(loom))]

pub mod accounts;
pub mod adapters;
pub mod http;
pub mod ports;
pub mod postgres;
pub mod store;
pub mod totp;
