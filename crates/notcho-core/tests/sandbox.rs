//! The `Sandbox` port's defaults, its error texts and the shared text cut.

use std::sync::mpsc;

use notcho_core::sandbox::{
    Answered, FakeEngine, FakeJob, JobError, Load, MAX_TEXT, Sandbox, ScriptEngine, cut,
};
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

#[test]
fn a_refused_job_reads_differently_from_an_interrupted_one() {
    assert_eq!(
        JobError::Interrupted.to_string(),
        "it ran over its 50 ms of CPU time"
    );
    assert_eq!(
        JobError::Refused.to_string(),
        "it used more than its share of CPU time and must rest before it runs again"
    );
    assert!(!JobError::Refused.stops_sandbox());
}

#[test]
fn text_up_to_8_kb_is_kept_whole() {
    assert_eq!(MAX_TEXT, 8 * 1024);
    let fits = "x".repeat(MAX_TEXT);
    assert_eq!(cut(&fits), fits);
    assert_eq!(cut(""), "");
}

#[test]
fn longer_text_is_cut_on_a_character_boundary_and_says_how_much_was_cut() {
    let over = "x".repeat(MAX_TEXT + 1);
    assert_eq!(
        cut(&over),
        format!("{}… (1 more bytes)", "x".repeat(MAX_TEXT))
    );
    // `é` is two bytes: the cut can't fall inside the one that straddles 8 KB.
    let wide = format!("a{}", "é".repeat(MAX_TEXT));
    assert_eq!(
        cut(&wide),
        format!("a{}… ({} more bytes)", "é".repeat(4095), wide.len() - 8191)
    );
}
