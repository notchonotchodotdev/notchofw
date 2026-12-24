//! Permission prompts (spec §13.1, §6): the core asks, the host answers per permission.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use notcho_protocol::event::RequestId;
use notcho_protocol::manifest::{Manifest, Version};
use notcho_protocol::permission::{
    PendingRequests, Permission, PermissionDecision, PermissionError, Previous, Replaces,
};
use serde_json::json;

use Permission::*;

/// A valid manifest for `id` at `version` that declares `permissions`.
fn manifest(id: &str, version: &str, permissions: &[Permission]) -> Manifest {
    let permissions: Vec<&str> = permissions.iter().map(|p| p.as_str()).collect();
    let json = json!({
        "schemaVersion": 1,
        "id": id,
        "name": "Focus",
        "version": version,
        "author": "Example",
        "category": "widget",
        "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" },
        "permissions": permissions,
        "network": { "hosts": ["api.example.com"] },
    });
    Manifest::parse(&json.to_string()).unwrap().0
}

fn ask(
    pending: &mut PendingRequests,
    plugin: &str,
    permissions: Vec<Permission>,
) -> notcho_protocol::permission::PermissionRequest {
    pending.ask(
        &manifest(&format!("com.example.{plugin}"), "1.0.0", &permissions),
        None,
    )
}

fn previous(version: &str, granted: &[Permission]) -> Previous {
    Previous {
        version: Version::parse(version).unwrap(),
        granted: granted.to_vec(),
    }
}

#[test]
fn every_request_gets_a_new_id() {
    let mut pending = PendingRequests::default();
    let a = ask(&mut pending, "a", vec![Storage]);
    let b = ask(&mut pending, "a", vec![Storage]);
    assert_ne!(a.id, b.id);
    assert_eq!(a.plugin, "com.example.a");
    assert_eq!(a.permissions, [Storage]);
}

#[test]
fn a_full_grant() {
    let mut pending = PendingRequests::default();
    let req = ask(&mut pending, "p", vec![Storage, Network]);
    let answer = pending
        .answer(PermissionDecision {
            request_id: req.id,
            granted: vec![Network, Storage],
        })
        .unwrap();
    assert_eq!(answer.plugin, "com.example.p");
    assert_eq!(answer.granted, [Storage, Network], "in the order asked");
    assert!(answer.denied.is_empty());
}

#[test]
fn a_partial_grant_denies_the_rest() {
    let mut pending = PendingRequests::default();
    let req = ask(&mut pending, "p", vec![Storage, ClipboardRead, OpenUrl]);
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
    let req = ask(&mut pending, "p", vec![Storage]);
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
    let req = ask(&mut pending, "p", vec![Storage]);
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
    let a = ask(&mut pending, "a", vec![Storage]);
    let b = ask(&mut pending, "b", vec![Network]);
    assert_eq!(
        pending
            .answer(PermissionDecision {
                request_id: b.id,
                granted: vec![]
            })
            .unwrap()
            .plugin,
        "com.example.b"
    );
    assert_eq!(
        pending
            .answer(PermissionDecision {
                request_id: a.id,
                granted: vec![]
            })
            .unwrap()
            .plugin,
        "com.example.a"
    );
}

// ---- what the prompt shows (spec §12.3) ---------------------------------------------------------

#[test]
fn an_install_prompt_shows_name_author_version_and_every_permission() {
    let mut pending = PendingRequests::default();
    let req = pending.ask(
        &manifest("com.example.focus", "1.2.0", &[Storage, Network]),
        None,
    );
    assert_eq!(req.plugin, "com.example.focus");
    assert_eq!(req.name, "Focus");
    assert_eq!(req.author.as_deref(), Some("Example"));
    assert_eq!(req.version, "1.2.0");
    assert_eq!(req.permissions, [Storage, Network]);
    assert_eq!(req.replaces, None, "a first install replaces nothing");
    assert!(req.preselected.is_empty(), "the user grants each one");
}

#[test]
fn a_prompt_without_an_author() {
    let mut json = json!({
        "schemaVersion": 1, "id": "com.example.focus", "name": "Focus", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand", "engines": { "notcho": "^1.0.0" },
    });
    json["permissions"] = json!(["storage"]);
    let m = Manifest::parse(&json.to_string()).unwrap().0;
    assert_eq!(PendingRequests::default().ask(&m, None).author, None);
}

#[test]
fn an_update_warns_it_replaces_and_preselects_the_previous_grants_still_asked() {
    let mut pending = PendingRequests::default();
    let m = manifest("com.example.focus", "2.0.0", &[Network, Storage, OpenUrl]);
    let req = pending.ask(
        &m,
        Some(&previous("1.0.0", &[Storage, ClipboardRead, Network])),
    );
    assert_eq!(
        req.replaces,
        Some(Replaces {
            version: "1.0.0".into(),
            downgrade: false
        })
    );
    assert_eq!(
        req.preselected,
        [Network, Storage],
        "in the order asked; a grant no longer asked for is dropped"
    );
}

#[test]
fn a_lower_version_is_a_downgrade() {
    let mut pending = PendingRequests::default();
    let m = manifest("com.example.focus", "1.0.0-beta.1", &[]);
    let req = pending.ask(&m, Some(&previous("1.0.0", &[])));
    assert_eq!(
        req.replaces,
        Some(Replaces {
            version: "1.0.0".into(),
            downgrade: true
        })
    );
}

#[test]
fn a_reinstall_of_the_same_version_replaces_without_a_downgrade() {
    let mut pending = PendingRequests::default();
    let m = manifest("com.example.focus", "1.0.0", &[]);
    let req = pending.ask(&m, Some(&previous("1.0.0", &[])));
    assert_eq!(req.replaces.map(|r| r.downgrade), Some(false));
}

// ---- cancelling (the core's 10-minute timeout) ---------------------------------------------------

#[test]
fn a_cancelled_request_can_no_longer_be_answered() {
    let mut pending = PendingRequests::default();
    let req = ask(&mut pending, "p", vec![Storage]);
    assert!(pending.cancel(req.id));
    assert_eq!(
        pending.answer(PermissionDecision {
            request_id: req.id,
            granted: vec![Storage]
        }),
        Err(PermissionError::UnknownRequest(req.id))
    );
}

#[test]
fn cancelling_an_answered_or_unknown_request_does_nothing() {
    let mut pending = PendingRequests::default();
    let req = ask(&mut pending, "p", vec![Storage]);
    let other = ask(&mut pending, "q", vec![Storage]);
    pending
        .answer(PermissionDecision {
            request_id: req.id,
            granted: vec![],
        })
        .unwrap();
    assert!(!pending.cancel(req.id), "already answered");
    assert!(!pending.cancel(RequestId(99)), "never asked");
    assert!(pending.cancel(other.id), "the other request is still open");
}

#[test]
fn requests_numbered_on_shared_ids_never_repeat_one() {
    let ids = Arc::new(AtomicU64::new(7));
    let first = ask(
        &mut PendingRequests::numbered_by(ids.clone()),
        "a",
        vec![Storage],
    );
    let second = ask(&mut PendingRequests::numbered_by(ids), "a", vec![Storage]);
    assert_eq!((first.id, second.id), (RequestId(7), RequestId(8)));
}
