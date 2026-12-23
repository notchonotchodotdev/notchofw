//! notcho-sandbox — runs plugin code with no ambient authority (spec §5.2, §13.2).
//!
//! [`ScriptEngine`] is the port the core depends on (spec §3.2); [`QuickJsEngine`] is the real
//! adapter (ADR 0005) and [`FakeEngine`] the scripted fake for tests.

mod bridge;
mod console;
mod cpu;
mod fake;
mod port;
mod quickjs;
mod rejections;
mod sourcemap;
mod timers;
mod web;

pub use cpu::{CpuClock, Strikes, ThreadCpuClock};
pub use fake::{FakeEngine, FakeJob};
pub use port::{
    Answered, Done, HostError, JobError, Load, Outbound, Outbox, Sandbox, ScriptEngine,
};
pub use quickjs::QuickJsEngine;
