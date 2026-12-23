//! notcho-devserver — the simulator's devserver (spec §13.4, §14.2, §16): a WebSocket transport
//! for the host ports, on loopback only, that also serves the simulator UI.

pub mod bind;
pub mod gate;
pub mod inbound;
pub mod link;
pub mod server;
