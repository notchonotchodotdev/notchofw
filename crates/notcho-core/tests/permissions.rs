//! Grants and the per-call check (spec §13.1, §11.3): declared, granted, and for the gesture-gated
//! APIs called within 1 s of a handler.

use std::time::Duration;

use notcho_core::permissions::{GESTURE_WINDOW, Permissions, PermissionsChanged};
use notcho_protocol::bridge::{HostApi, HostError, HostErrorName};
use notcho_protocol::permission::Permission::{self, *};

const PLUGIN: &str = "com.example.focus";
const ALL: [Permission; 6] = [
    NotchAlert,
    Storage,
    Network,
    ClipboardRead,
    ClipboardWrite,
    OpenUrl,
];

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Every permission declared and granted.
fn granted_all() -> Permissions {
    let mut permissions = Permissions::default();
    permissions.set_grants(PLUGIN, ALL.to_vec());
    permissions
}

fn check(permissions: &Permissions, api: HostApi, now: Duration) -> Result<(), HostErrorName> {
    permissions
        .check(PLUGIN, &ALL, api, now)
        .map_err(|e: HostError| e.name)
}

#[test]
fn the_window_is_one_second() {
    assert_eq!(GESTURE_WINDOW, Duration::from_secs(1));
}

#[test]
fn apis_without_a_permission_always_pass() {
    let permissions = Permissions::default();
    for api in [HostApi::NotchSetActive, HostApi::NotchCollapse] {
        assert_eq!(permissions.check(PLUGIN, &[], api, ms(0)), Ok(()));
    }
}

#[test]
fn an_undeclared_permission_is_refused_even_if_granted() {
    let permissions = granted_all();
    let error = permissions
        .check(PLUGIN, &[Network], HostApi::StorageSet, ms(0))
        .unwrap_err();
    assert_eq!(error.name, HostErrorName::PermissionNotDeclaredError);
    assert_eq!(error.message, "add `storage` to permissions in notcho.json");
}

#[test]
fn a_declared_permission_not_granted_is_denied() {
    let mut permissions = Permissions::default();
    permissions.set_grants(PLUGIN, vec![Network]);
    let error = permissions
        .check(PLUGIN, &ALL, HostApi::StorageSet, ms(0))
        .unwrap_err();
    assert_eq!(error.name, HostErrorName::PermissionDeniedError);
    assert_eq!(error.message, "the user has not granted `storage`");
    assert_eq!(check(&permissions, HostApi::Fetch, ms(0)), Ok(()));
}

#[test]
fn grants_are_per_plugin() {
    let permissions = granted_all();
    assert_eq!(
        permissions
            .check("com.example.other", &ALL, HostApi::Fetch, ms(0))
            .unwrap_err()
            .name,
        HostErrorName::PermissionDeniedError
    );
    assert!(permissions.granted("com.example.other").is_empty());
    assert_eq!(permissions.granted(PLUGIN), ALL);
}

#[test]
fn ungated_granted_apis_need_no_gesture() {
    let permissions = granted_all();
    for api in [
        HostApi::NotchExpand,
        HostApi::StorageSet,
        HostApi::StorageDelete,
        HostApi::Fetch,
    ] {
        assert_eq!(check(&permissions, api, ms(5_000)), Ok(()), "{api:?}");
    }
}

#[test]
fn gated_apis_without_any_gesture_are_refused() {
    let permissions = granted_all();
    for api in [
        HostApi::ClipboardReadText,
        HostApi::ClipboardWriteText,
        HostApi::OpenUrl,
    ] {
        let error = permissions.check(PLUGIN, &ALL, api, ms(0)).unwrap_err();
        assert_eq!(error.name, HostErrorName::GestureRequiredError, "{api:?}");
        assert_eq!(
            error.message,
            format!(
                "`{}` needs a user gesture: call it within 1 s of a handler running",
                api.name()
            )
        );
    }
}

#[test]
fn a_gesture_opens_a_window_of_one_second() {
    let mut permissions = granted_all();
    permissions.user_gesture(PLUGIN, ms(10_000));
    for api in [
        HostApi::ClipboardReadText,
        HostApi::ClipboardWriteText,
        HostApi::OpenUrl,
    ] {
        assert_eq!(check(&permissions, api, ms(10_000)), Ok(()), "{api:?}");
        assert_eq!(check(&permissions, api, ms(10_999)), Ok(()), "{api:?}");
        assert_eq!(
            check(&permissions, api, ms(11_000)),
            Err(HostErrorName::GestureRequiredError),
            "the window is half-open"
        );
        assert_eq!(
            check(&permissions, api, ms(11_001)),
            Err(HostErrorName::GestureRequiredError)
        );
    }
}

#[test]
fn a_window_serves_any_number_of_calls() {
    let mut permissions = granted_all();
    permissions.user_gesture(PLUGIN, ms(0));
    for at in [0, 100, 500, 999] {
        assert_eq!(check(&permissions, HostApi::OpenUrl, ms(at)), Ok(()));
    }
}

#[test]
fn a_nested_handler_extends_the_window_and_an_outer_one_never_shortens_it() {
    let mut permissions = granted_all();
    permissions.user_gesture(PLUGIN, ms(0));
    permissions.user_gesture(PLUGIN, ms(600));
    assert_eq!(check(&permissions, HostApi::OpenUrl, ms(1_599)), Ok(()));
    // The outer handler's gesture, reported late, doesn't move the window back.
    permissions.user_gesture(PLUGIN, ms(0));
    assert_eq!(check(&permissions, HostApi::OpenUrl, ms(1_599)), Ok(()));
    assert_eq!(
        check(&permissions, HostApi::OpenUrl, ms(1_600)),
        Err(HostErrorName::GestureRequiredError)
    );
}

#[test]
fn a_gesture_belongs_to_its_plugin() {
    let mut permissions = granted_all();
    permissions.set_grants("com.example.other", ALL.to_vec());
    permissions.user_gesture("com.example.other", ms(0));
    assert_eq!(
        check(&permissions, HostApi::OpenUrl, ms(0)),
        Err(HostErrorName::GestureRequiredError)
    );
}

#[test]
fn a_denial_comes_before_the_gesture_check() {
    let mut permissions = Permissions::default();
    permissions.user_gesture(PLUGIN, ms(0));
    assert_eq!(
        check(&permissions, HostApi::OpenUrl, ms(5_000)),
        Err(HostErrorName::PermissionDeniedError)
    );
}

#[test]
fn a_revoke_while_a_call_is_in_flight_fails_only_the_next_call() {
    let mut permissions = granted_all();
    // The call in flight passed its check when it was dispatched; nothing takes that back.
    assert_eq!(check(&permissions, HostApi::Fetch, ms(0)), Ok(()));
    permissions.set_grants(PLUGIN, vec![Storage]);
    assert_eq!(
        check(&permissions, HostApi::Fetch, ms(1)),
        Err(HostErrorName::PermissionDeniedError)
    );
    assert_eq!(check(&permissions, HostApi::StorageSet, ms(1)), Ok(()));
}

#[test]
fn a_change_of_grants_is_an_event_for_the_plugin() {
    let mut permissions = Permissions::default();
    assert_eq!(
        permissions.set_grants(PLUGIN, vec![Storage, Network]),
        Some(PermissionsChanged {
            plugin: PLUGIN.into(),
            granted: vec![Storage, Network],
        })
    );
    assert_eq!(
        permissions.set_grants(PLUGIN, vec![Network]),
        Some(PermissionsChanged {
            plugin: PLUGIN.into(),
            granted: vec![Network],
        })
    );
    assert_eq!(
        permissions.set_grants(PLUGIN, vec![]),
        Some(PermissionsChanged {
            plugin: PLUGIN.into(),
            granted: vec![],
        })
    );
}

#[test]
fn the_same_grants_again_are_no_event() {
    let mut permissions = Permissions::default();
    assert_eq!(
        permissions.set_grants(PLUGIN, vec![]),
        None,
        "none before, none now"
    );
    permissions.set_grants(PLUGIN, vec![Storage, Network]);
    assert_eq!(
        permissions.set_grants(PLUGIN, vec![Network, Storage]),
        None,
        "order doesn't matter"
    );
    assert_eq!(permissions.granted(PLUGIN), [Network, Storage]);
    assert_eq!(
        permissions
            .set_grants(PLUGIN, vec![Network, OpenUrl])
            .map(|e| e.granted),
        Some(vec![Network, OpenUrl]),
        "same count, different set"
    );
}

#[test]
fn forgetting_a_plugin_drops_its_grants_and_its_gesture() {
    let mut permissions = granted_all();
    permissions.user_gesture(PLUGIN, ms(0));
    permissions.set_grants("com.example.other", vec![Storage]);
    permissions.forget(PLUGIN);
    assert_eq!(permissions.granted(PLUGIN), []);
    assert_eq!(permissions.granted("com.example.other"), [Storage]);
    permissions.set_grants(PLUGIN, ALL.to_vec());
    assert_eq!(
        check(&permissions, HostApi::ClipboardReadText, ms(1)),
        Err(HostErrorName::GestureRequiredError),
        "a reinstall starts without the old gesture"
    );
    permissions.forget("com.example.unknown");
}
