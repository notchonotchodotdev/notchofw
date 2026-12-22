//! Permission prompts (spec §13.1, §6): the core asks, the host answers per permission.

use notcho_protocol::event::RequestId;
use notcho_protocol::permission::{
    PendingRequests, Permission, PermissionDecision, PermissionError,
};

use Permission::*;

#[test]
fn every_request_gets_a_new_id() {
    let mut pending = PendingRequests::default();
    let a = pending.ask("dev.example.a", vec![Storage]);
    let b = pending.ask("dev.example.a", vec![Storage]);
    assert_ne!(a.id, b.id);
    assert_eq!(a.plugin, "dev.example.a");
    assert_eq!(a.permissions, [Storage]);
}

#[test]
fn a_full_grant() {
    let mut pending = PendingRequests::default();
    let req = pending.ask("p", vec![Storage, Network]);
    let answer = pending
        .answer(PermissionDecision {
            request_id: req.id,
            granted: vec![Network, Storage],
        })
        .unwrap();
    assert_eq!(answer.plugin, "p");
    assert_eq!(answer.granted, [Storage, Network], "in the order asked");
    assert!(answer.denied.is_empty());
}

#[test]
fn a_partial_grant_denies_the_rest() {
    let mut pending = PendingRequests::default();
    let req = pending.ask("p", vec![Storage, ClipboardRead, OpenUrl]);
    let answer = pending
        .answer(PermissionDecision {
            request_id: req.id,
            granted: vec![ClipboardRead],
        })
        .unwrap();
    assert_eq!(answer.granted, [ClipboardRead]);
    assert_eq!(answer.denied, [Storage, OpenUrl]);
}

#[test]
fn a_grant_for_something_not_asked_is_ignored() {
    let mut pending = PendingRequests::default();
    let req = pending.ask("p", vec![Storage]);
    let answer = pending
        .answer(PermissionDecision {
            request_id: req.id,
            granted: vec![NotchAlert, Storage],
        })
        .unwrap();
    assert_eq!(answer.granted, [Storage]);
}

#[test]
fn a_decision_for_an_unknown_request_is_refused() {
    let mut pending = PendingRequests::default();
    let e = pending
        .answer(PermissionDecision {
            request_id: RequestId(42),
            granted: vec![],
        })
        .unwrap_err();
    assert_eq!(e, PermissionError::UnknownRequest(RequestId(42)));
    assert!(e.to_string().contains("42"), "{e}");
}

#[test]
fn a_request_is_answered_only_once() {
    let mut pending = PendingRequests::default();
    let req = pending.ask("p", vec![Storage]);
    let decision = PermissionDecision {
        request_id: req.id,
        granted: vec![Storage],
    };
    assert!(pending.answer(decision.clone()).is_ok());
    assert_eq!(
        pending.answer(decision),
        Err(PermissionError::UnknownRequest(req.id))
    );
}

#[test]
fn requests_are_answered_independently() {
    let mut pending = PendingRequests::default();
    let a = pending.ask("a", vec![Storage]);
    let b = pending.ask("b", vec![Network]);
    assert_eq!(
        pending
            .answer(PermissionDecision {
                request_id: b.id,
                granted: vec![]
            })
            .unwrap()
            .plugin,
        "b"
    );
    assert_eq!(
        pending
            .answer(PermissionDecision {
                request_id: a.id,
                granted: vec![]
            })
            .unwrap()
            .plugin,
        "a"
    );
}
