//! notcho-sandbox — runs plugin code with no ambient authority (spec §5.2, §13.2).
//!
//! [`ScriptEngine`] is the port the core depends on (spec §3.2); [`QuickJsEngine`] is the real
//! adapter (ADR 0005) and [`FakeEngine`] the scripted fake for tests.

mod bridge;
mod console;
mod cpu;
mod quickjs;
mod rejections;
mod sourcemap;
mod timers;
mod web;

pub use cpu::{CpuClock, ThreadCpuClock};
// The port lives in the core, which owns it (spec §3.2); re-exported so users of this crate see one API.
pub use notcho_core::sandbox::{
    Answered, Done, FakeEngine, FakeJob, JobError, Load, NextDeadline, Outbound, Outbox, Sandbox,
    ScriptEngine, Strikes,
};
pub use quickjs::QuickJsEngine;
