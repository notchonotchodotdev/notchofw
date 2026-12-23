//! The `Sandbox` port's defaults.

use std::sync::mpsc;

use notcho_core::sandbox::{Answered, FakeEngine, FakeJob, Load, Sandbox, ScriptEngine};
use notcho_protocol::bridge::HostError;
use notcho_protocol::event::RequestId;
use serde_json::Value as Json;

/// A sandbox that keeps every default.
struct Bare;

impl Sandbox for Bare {
    fn call(&self, _: String, _: Vec<Json>, _: Answered) {}
    fn reply(&self, _: RequestId, _: Result<Json, HostError>) {}
    fn wake(&self) {}
}

#[test]
fn a_sandbox_without_timers_of_its_own_has_no_next_deadline() {
    let (tx, rx) = mpsc::channel();
    Bare.next_deadline(Box::new(move |deadline| {
        tx.send(deadline).expect("waiting")
    }));
    assert_eq!(rx.try_recv(), Ok(None));
}

#[test]
fn the_fake_records_the_question_and_has_no_timers() {
    let engine = FakeEngine::new([]);
    let load = Load {
        plugin: "dev.notcho.fake".to_owned(),
        bundle: String::new(),
        declared: Vec::new(),
        source_map: None,
    };
    let sandbox = engine.start(load.clone(), Box::new(drop), Box::new(drop));
    let (tx, rx) = mpsc::channel();
    sandbox.next_deadline(Box::new(move |deadline| {
        tx.send(deadline).expect("waiting")
    }));
    assert_eq!(rx.try_recv(), Ok(None));
    assert_eq!(engine.jobs(), [FakeJob::Load(load), FakeJob::NextDeadline]);
}
