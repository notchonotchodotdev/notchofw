//! notcho-core — see spec.md §5.

pub mod actor;
mod atomic;
pub mod bundled;
pub mod clock;
pub mod driver;
pub mod geometry;
pub mod handoff;
pub mod host;
pub mod ids;
mod inbox;
pub mod installer;
pub mod kv;
pub mod l10n;
pub mod lifecycle;
pub mod log;
pub mod manager;
pub mod network;
pub mod package;
pub mod permissions;
pub mod presentation;
pub mod registry;
mod resolution;
pub mod sandbox;
pub mod scheduler;
pub mod services;
pub mod settings;
pub mod state;
