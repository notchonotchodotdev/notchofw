//! Installing a package (spec §12.3): validate, prompt for every permission, copy all or nothing.

use std::io::{Cursor, Write};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use notcho_core::host::{HostCall, RecordingHost};
use notcho_core::installer::{
    BRIDGE_ABI, DirPluginFiles, InstallError, Installed, Installer, MemoryPluginFiles,
    PROMPT_TIMEOUT, PluginFiles,
};
use notcho_core::package::PackageError;
use notcho_core::permissions::Permissions;
use notcho_core::trust::Pins;
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission::{self, *};
use notcho_protocol::permission::{PermissionDecision, PermissionRequest, Replaces};
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const ID: &str = "com.example.focus";
const HOST: &str = "1.2.0";

fn manifest() -> Value {
    json!({
        "schemaVersion": 1,
        "id": ID,
        "name": "Focus",
        "version": "1.0.0",
        "category": "widget",
        "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" },
        "permissions": ["storage", "network"],
        "network": { "hosts": ["api.example.com"] },
        "build": { "sdk": "1.0.0", "abi": 1 }
    })
}

fn with(changes: Value) -> Value {
    let mut manifest = manifest();
    for (key, value) in changes.as_object().unwrap() {
        manifest[key] = value.clone();
    }
    manifest
}

fn zip(manifest: &Value) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("notcho.json", manifest.to_string()),
        (
            "index.js",
            format!("export default {{}}; // {}", manifest["version"]),
        ),
    ] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn min(minutes: u64) -> Duration {
    Duration::from_secs(minutes * 60)
}

struct Setup {
    host: Arc<RecordingHost>,
    files: Arc<MemoryPluginFiles>,
    installer: Installer,
    permissions: Permissions,
    /// What the registry would pin: each `decide` records the developer key as it does.
    pins: Pins,
}

fn setup() -> Setup {
    let host = Arc::new(RecordingHost::new());
    let files = Arc::new(MemoryPluginFiles::default());
    let installer = Installer::new(HOST, host.clone(), files.clone());
    Setup {
        host,
        files,
        installer,
        permissions: Permissions::default(),
        pins: Pins::default(),
    }
}

impl Setup {
    fn install(&mut self, manifest: &Value, now: Duration) -> Result<(), InstallError> {
        self.install_zip(zip(manifest), now)
    }

    fn install_zip(&mut self, zip: Vec<u8>, now: Duration) -> Result<(), InstallError> {
        self.installer.install(
            &mut Cursor::new(zip),
            &self.permissions,
            &self.pins,
            &|_| false,
            now,
        )
    }

    fn prompts(&self) -> Vec<PermissionRequest> {
        self.host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::Prompt(request) => Some(request),
                HostCall::Dismiss(_) => None,
                other => panic!("only prompts expected, got {other:?}"),
            })
            .collect()
    }

    fn dismissed(&self) -> Vec<RequestId> {
        self.host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::Dismiss(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    /// Installs `manifest`, granting `granted`.
    fn installed(&mut self, manifest: &Value, granted: &[Permission]) {
        self.install(manifest, min(0)).unwrap();
        self.decide(self.last_prompt(), granted, min(0)).unwrap();
    }

    fn last_prompt(&self) -> RequestId {
        self.prompts().last().unwrap().id
    }

    fn decide(
        &mut self,
        id: RequestId,
        granted: &[Permission],
        now: Duration,
    ) -> Result<Installed, InstallError> {
        let mut pinned = None;
        let installed = self.installer.decide(
            PermissionDecision {
                request_id: id,
                granted: granted.to_vec(),
            },
            &mut self.permissions,
            &self.pins,
            now,
            |plugin, _, developer| {
                pinned = Some((plugin.to_owned(), developer));
                Ok::<_, InstallError>(())
            },
        );
        if let (Ok(_), Some((plugin, developer))) = (&installed, pinned) {
            self.pins.developers.insert(plugin, developer);
        }
        installed
    }

    fn installed_version(&self) -> Option<String> {
        self.files
            .get(ID)
            .map(|p| serde_json::from_str::<Value>(&p.manifest).unwrap()["version"].to_string())
    }
}

#[test]
fn the_constants() {
    assert_eq!(PROMPT_TIMEOUT, min(10));
    assert_eq!(BRIDGE_ABI, 1);
}

#[test]
fn an_install_asks_for_every_declared_permission_then_copies() {
    let mut s = setup();
    s.install(&manifest(), min(0)).unwrap();
    let prompts = s.prompts();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].plugin, ID);
    assert_eq!(prompts[0].permissions, [Storage, Network]);
    assert_eq!(s.files.get(ID), None, "nothing is copied before the answer");

    let installed = s
        .decide(prompts[0].id, &[Storage, Network], min(1))
        .unwrap();
    assert_eq!(
        installed,
        Installed {
            plugin: ID.into(),
            version: "1.0.0".into(),
            granted: vec![Storage, Network],
            denied: vec![],
            warnings: vec![],
        }
    );
    assert_eq!(s.installed_version().as_deref(), Some("\"1.0.0\""));
    assert_eq!(
        s.files.get(ID).unwrap().code,
        "export default {}; // \"1.0.0\""
    );
    assert_eq!(s.permissions.granted(ID), [Storage, Network]);
    assert_eq!(s.installer.deadline(), None);
}

#[test]
fn a_user_who_denies_everything_installs_with_no_grants() {
    let mut s = setup();
    s.install(&manifest(), min(0)).unwrap();
    let installed = s.decide(s.last_prompt(), &[], min(0)).unwrap();
    assert_eq!(installed.granted, []);
    assert_eq!(installed.denied, [Storage, Network]);
    assert!(s.files.get(ID).is_some());
    assert!(s.permissions.granted(ID).is_empty());
}

#[test]
fn a_partial_grant_and_a_grant_for_something_not_asked_for() {
    let mut s = setup();
    s.install(&manifest(), min(0)).unwrap();
    let installed = s
        .decide(s.last_prompt(), &[Network, OpenUrl], min(0))
        .unwrap();
    assert_eq!(installed.granted, [Network]);
    assert_eq!(installed.denied, [Storage]);
    assert_eq!(s.permissions.granted(ID), [Network]);
}

#[test]
fn a_plugin_without_permissions_still_asks_to_be_installed() {
    let mut s = setup();
    s.install(&with(json!({ "permissions": [], "network": null })), min(0))
        .unwrap();
    assert_eq!(s.prompts()[0].permissions, []);
    assert!(s.decide(s.last_prompt(), &[], min(0)).is_ok());
}

#[test]
fn manifest_warnings_come_with_the_result() {
    let mut s = setup();
    s.install(&with(json!({ "homepage": "https://example.com" })), min(0))
        .unwrap();
    let installed = s.decide(s.last_prompt(), &[], min(0)).unwrap();
    assert_eq!(installed.warnings, ["unknown field `homepage` ignored"]);
}

#[test]
fn a_prompt_never_answered_is_cancelled_after_10_minutes() {
    let mut s = setup();
    s.install(&manifest(), min(1)).unwrap();
    let request = s.last_prompt();
    assert_eq!(s.installer.deadline(), Some(min(11)));
    assert_eq!(
        s.installer.expire(min(11) - Duration::from_millis(1)),
        Vec::<String>::new()
    );
    assert!(s.dismissed().is_empty());
    assert_eq!(s.installer.expire(min(11)), [ID]);
    assert_eq!(s.dismissed(), [request], "the host closes the prompt");
    assert_eq!(s.installer.deadline(), None);
    assert_eq!(s.files.get(ID), None, "nothing installed");
    assert_eq!(
        s.decide(request, &[Storage], min(12)),
        Err(InstallError::UnknownRequest(request)),
        "a late answer is refused"
    );
    assert!(s.permissions.granted(ID).is_empty());
    assert_eq!(s.installer.expire(min(60)), Vec::<String>::new());
}

#[test]
fn a_declined_prompt_installs_nothing_and_asks_the_next_install() {
    let mut s = setup();
    s.install(&manifest(), min(0)).unwrap();
    s.install(&with(json!({ "version": "2.0.0" })), min(1))
        .unwrap();
    let first = s.last_prompt();
    assert_eq!(s.installer.decline(first, min(2)), Ok(ID.to_owned()));
    assert!(s.dismissed().is_empty(), "the host closed it itself");
    assert_eq!(s.files.get(ID), None, "nothing installed");
    assert!(s.permissions.granted(ID).is_empty());
    let second = s.prompts().last().unwrap().clone();
    assert_eq!(second.version, "2.0.0", "the waiting install is asked next");
    assert_eq!(second.replaces, None, "nothing was installed to replace");
    assert_eq!(s.installer.deadline(), Some(min(12)), "its own 10 minutes");
    assert_eq!(
        s.decide(first, &[Storage], min(3)),
        Err(InstallError::UnknownRequest(first)),
        "a late answer is refused"
    );
    assert_eq!(
        s.installer.decline(first, min(3)),
        Err(InstallError::UnknownRequest(first)),
        "declined once"
    );
    s.decide(second.id, &[], min(3)).unwrap();
    assert_eq!(s.installed_version().as_deref(), Some("\"2.0.0\""));
}

#[test]
fn a_declined_update_keeps_the_installed_version_and_its_grants() {
    let mut s = setup();
    s.installed(&manifest(), &[Storage]);
    s.install(&with(json!({ "version": "2.0.0" })), min(1))
        .unwrap();
    s.installer.decline(s.last_prompt(), min(1)).unwrap();
    assert_eq!(s.installed_version().as_deref(), Some("\"1.0.0\""));
    assert_eq!(s.permissions.granted(ID), [Storage]);
    assert_eq!(s.installer.deadline(), None);
}

#[test]
fn declining_a_prompt_that_expired_or_never_was_is_refused() {
    let mut s = setup();
    let never = RequestId(99);
    assert_eq!(
        s.installer.decline(never, min(0)),
        Err(InstallError::UnknownRequest(never))
    );
    s.install(&manifest(), min(0)).unwrap();
    let request = s.last_prompt();
    s.installer.expire(min(10));
    assert_eq!(
        s.installer.decline(request, min(10)),
        Err(InstallError::UnknownRequest(request))
    );
}

#[test]
fn the_deadline_is_the_earliest_open_prompt() {
    let mut s = setup();
    s.install(&manifest(), min(3)).unwrap();
    s.install(&with(json!({ "id": "com.example.other" })), min(1))
        .unwrap();
    assert_eq!(s.installer.deadline(), Some(min(11)));
    assert_eq!(s.installer.expire(min(12)), ["com.example.other"]);
    assert_eq!(s.installer.deadline(), Some(min(13)));
}

#[test]
fn a_full_disk_mid_copy_rolls_back_and_keeps_the_grants() {
    let mut s = setup();
    s.install(&manifest(), min(0)).unwrap();
    s.decide(s.last_prompt(), &[Storage], min(0)).unwrap();

    s.files.set_full(true);
    s.install(&with(json!({ "version": "2.0.0" })), min(1))
        .unwrap();
    let error = s.decide(s.last_prompt(), &[Storage, Network], min(1));
    assert_eq!(
        error,
        Err(InstallError::Copy {
            plugin: ID.into(),
            reason: "disk full".into(),
        })
    );
    assert_eq!(s.installed_version().as_deref(), Some("\"1.0.0\""));
    assert_eq!(s.permissions.granted(ID), [Storage]);
    assert_eq!(s.installer.deadline(), None);
}

#[test]
fn a_second_install_of_the_same_id_waits_for_the_first() {
    let mut s = setup();
    s.install(&manifest(), min(0)).unwrap();
    s.install(&with(json!({ "version": "2.0.0" })), min(1))
        .unwrap();
    s.install(&with(json!({ "id": "com.example.other" })), min(1))
        .unwrap();
    let prompts = s.prompts();
    assert_eq!(
        prompts
            .iter()
            .map(|p| p.plugin.as_str())
            .collect::<Vec<_>>(),
        [ID, "com.example.other"],
        "only the first of the same id is asked; another id is asked at once"
    );

    s.decide(prompts[0].id, &[Storage], min(5)).unwrap();
    assert_eq!(s.installed_version().as_deref(), Some("\"1.0.0\""));
    let second = s.prompts()[2].clone();
    assert_eq!(second.plugin, ID, "the waiting install is asked next");
    assert_eq!(
        s.installer.deadline(),
        Some(min(11)),
        "the other plugin's prompt"
    );
    s.installer.expire(min(11));
    assert_eq!(
        s.installer.deadline(),
        Some(min(15)),
        "its 10 minutes start when it is asked"
    );

    s.decide(second.id, &[Network], min(6)).unwrap();
    assert_eq!(s.installed_version().as_deref(), Some("\"2.0.0\""));
    assert_eq!(s.permissions.granted(ID), [Network]);
}

#[test]
fn a_waiting_install_starts_when_the_first_is_cancelled_or_fails() {
    let mut s = setup();
    s.install(&manifest(), min(0)).unwrap();
    s.install(&with(json!({ "version": "2.0.0" })), min(0))
        .unwrap();
    s.install(&with(json!({ "version": "3.0.0" })), min(0))
        .unwrap();
    assert_eq!(s.prompts().len(), 1);
    s.installer.expire(min(10));
    assert_eq!(s.prompts().len(), 2, "cancelled, so 2.0.0 is asked");
    s.files.set_full(true);
    assert!(s.decide(s.last_prompt(), &[], min(10)).is_err());
    assert_eq!(s.prompts().len(), 3, "failed, so 3.0.0 is asked");
    s.files.set_full(false);
    s.decide(s.last_prompt(), &[], min(10)).unwrap();
    assert_eq!(s.installed_version().as_deref(), Some("\"3.0.0\""));
}

#[test]
fn an_engines_mismatch_is_refused_before_asking() {
    let mut s = setup();
    assert_eq!(
        s.install(&with(json!({ "engines": { "notcho": "^2.0.0" } })), min(0)),
        Err(InstallError::Engines {
            plugin: ID.into(),
            engines: "^2.0.0".into(),
            host: HOST.into(),
        })
    );
    assert!(
        s.install(
            &with(json!({ "engines": { "notcho": ">=1.2.0 <1.3.0" } })),
            min(0)
        )
        .is_ok()
    );
    assert_eq!(s.prompts().len(), 1);
}

#[test]
fn an_engines_mismatch_is_named_before_a_value_this_version_lacks() {
    let mut s = setup();
    let newer = |range: &str| with(json!({ "category": "game", "engines": { "notcho": range } }));
    assert_eq!(
        s.install(&newer("^1.4.0"), min(0)),
        Err(InstallError::Engines {
            plugin: ID.into(),
            engines: "^1.4.0".into(),
            host: HOST.into(),
        })
    );
    // A range that includes the host, or none readable, keeps the value's own error.
    for range in ["^1.0.0", "banana"] {
        assert!(matches!(
            s.install(&newer(range), min(0)),
            Err(InstallError::Manifest(e)) if e.field == "category"
        ));
    }
    assert!(s.prompts().is_empty());
}

#[test]
fn an_unsupported_abi_is_refused_before_asking() {
    let mut s = setup();
    assert_eq!(
        s.install(
            &with(json!({ "build": { "sdk": "1.0.0", "abi": 2 } })),
            min(0)
        ),
        Err(InstallError::Abi {
            plugin: ID.into(),
            abi: Some(2),
        })
    );
    assert_eq!(
        s.install(&with(json!({ "build": null })), min(0)),
        Err(InstallError::Abi {
            plugin: ID.into(),
            abi: None,
        }),
        "not built by notcho build"
    );
    assert!(s.prompts().is_empty());
}

#[test]
fn an_invalid_package_or_manifest_is_refused_before_asking() {
    let mut s = setup();
    assert!(matches!(
        s.installer.install(
            &mut Cursor::new(b"not a zip"),
            &s.permissions,
            &Pins::default(),
            &|_| false,
            min(0)
        ),
        Err(InstallError::Package(PackageError::Malformed(_)))
    ));
    assert!(matches!(
        s.install(&with(json!({ "id": "Bad" })), min(0)),
        Err(InstallError::Manifest(e)) if e.field == "id"
    ));
    assert!(s.prompts().is_empty());
}

#[test]
fn an_answer_to_no_open_prompt_is_refused() {
    let mut s = setup();
    assert_eq!(
        s.decide(RequestId(42), &[], min(0)),
        Err(InstallError::UnknownRequest(RequestId(42)))
    );
}

#[test]
fn every_error_says_what_is_wrong() {
    let cases = [
        (
            InstallError::Package(PackageError::Missing("index.js")),
            "the package has no index.js",
        ),
        (
            InstallError::Engines {
                plugin: ID.into(),
                engines: "^2.0.0".into(),
                host: HOST.into(),
            },
            "com.example.focus needs notcho ^2.0.0; this is notcho 1.2.0",
        ),
        (
            InstallError::Installed {
                plugin: ID.into(),
                reason: "no version".into(),
            },
            "com.example.focus is installed, but its version couldn't be read (no version); \
             uninstall it first",
        ),
        (
            InstallError::Abi {
                plugin: ID.into(),
                abi: Some(2),
            },
            "com.example.focus was built for bridge ABI 2; this notcho supports ABI 1",
        ),
        (
            InstallError::Abi {
                plugin: ID.into(),
                abi: None,
            },
            "com.example.focus has no build section: package it with `notcho build`",
        ),
        (
            InstallError::Copy {
                plugin: ID.into(),
                reason: "disk full".into(),
            },
            "com.example.focus couldn't be copied (disk full); nothing was changed",
        ),
        (
            InstallError::UnknownRequest(RequestId(7)),
            "no install is waiting for permission request 7",
        ),
    ];
    for (error, message) in cases {
        assert_eq!(error.to_string(), message);
    }
    let manifest = notcho_protocol::manifest::Manifest::parse("[]").unwrap_err();
    assert_eq!(
        InstallError::Manifest(manifest.clone()).to_string(),
        manifest.to_string()
    );
}

// ---- updates (T-804) ---------------------------------------------------------------------------

#[test]
fn a_first_install_replaces_nothing_and_preselects_nothing() {
    let mut s = setup();
    s.install(&manifest(), min(0)).unwrap();
    assert_eq!(s.prompts()[0].replaces, None);
    assert_eq!(s.prompts()[0].preselected, []);
}

#[test]
fn an_update_warns_it_replaces_the_installed_version_and_preselects_its_grants() {
    let mut s = setup();
    s.installed(&manifest(), &[Storage]);
    s.install(&with(json!({ "version": "1.1.0" })), min(1))
        .unwrap();
    let prompt = s.prompts().last().unwrap().clone();
    assert_eq!(
        prompt.replaces,
        Some(Replaces {
            version: "1.0.0".into(),
            downgrade: false,
            paid: false,
        })
    );
    assert_eq!(
        prompt.permissions,
        [Storage, Network],
        "the full list again"
    );
    assert_eq!(prompt.preselected, [Storage]);
}

#[test]
fn the_same_version_reinstalled_is_an_update_but_not_a_downgrade() {
    let mut s = setup();
    s.installed(&manifest(), &[]);
    s.install(&manifest(), min(1)).unwrap();
    assert_eq!(
        s.prompts().last().unwrap().replaces,
        Some(Replaces {
            version: "1.0.0".into(),
            downgrade: false,
            paid: false,
        })
    );
}

#[test]
fn a_lower_version_is_a_downgrade_to_confirm() {
    let mut s = setup();
    s.installed(&with(json!({ "version": "2.0.0" })), &[]);
    s.install(&with(json!({ "version": "2.0.0-beta.1" })), min(1))
        .unwrap();
    assert_eq!(
        s.prompts().last().unwrap().replaces,
        Some(Replaces {
            version: "2.0.0".into(),
            downgrade: true,
            paid: false,
        })
    );
}

/// `manifest` at `version`, needing a license (ADR 0033 §4).
fn licensed(version: &str) -> Value {
    with(json!({ "version": version, "license": { "marketplace": "market.notchonotcho.dev" } }))
}

#[test]
fn an_update_that_needs_a_license_the_installed_version_did_not_is_paid() {
    let mut s = setup();
    s.installed(&manifest(), &[]);
    s.install(&licensed("2.0.0"), min(1)).unwrap();
    assert_eq!(
        s.prompts()
            .last()
            .unwrap()
            .replaces
            .as_ref()
            .map(|r| r.paid),
        Some(true)
    );
    s.decide(s.last_prompt(), &[], min(1)).unwrap();
    s.install(&licensed("3.0.0"), min(2)).unwrap();
    assert_eq!(
        s.prompts()
            .last()
            .unwrap()
            .replaces
            .as_ref()
            .map(|r| r.paid),
        Some(false),
        "the installed version needs one already"
    );
}

#[test]
fn an_installed_manifest_with_a_null_license_is_free() {
    let mut s = setup();
    s.installed(&with(json!({ "license": null })), &[]);
    s.install(&licensed("2.0.0"), min(1)).unwrap();
    assert_eq!(
        s.prompts()
            .last()
            .unwrap()
            .replaces
            .as_ref()
            .map(|r| r.paid),
        Some(true)
    );
}

#[test]
fn a_waiting_update_is_paid_against_what_the_install_before_it_installed() {
    let mut s = setup();
    s.installed(&manifest(), &[]);
    s.install(&licensed("2.0.0"), min(1)).unwrap();
    s.install(&licensed("3.0.0"), min(1)).unwrap();
    s.decide(s.last_prompt(), &[], min(1)).unwrap();
    let second = s.prompts().last().unwrap().clone();
    assert_eq!(second.version, "3.0.0");
    assert_eq!(second.replaces.map(|r| r.paid), Some(false));
}

#[test]
fn a_new_permission_is_asked_for_but_not_preselected() {
    let mut s = setup();
    s.installed(&manifest(), &[Storage, Network]);
    s.install(
        &with(json!({ "version": "2.0.0", "permissions": ["storage", "network", "openUrl"] })),
        min(1),
    )
    .unwrap();
    let prompt = s.prompts().last().unwrap().clone();
    assert_eq!(prompt.permissions, [Storage, Network, OpenUrl]);
    assert_eq!(prompt.preselected, [Storage, Network]);
}

#[test]
fn a_permission_the_update_no_longer_declares_is_revoked() {
    let mut s = setup();
    s.installed(&manifest(), &[Storage, Network]);
    s.install(
        &with(json!({ "version": "2.0.0", "permissions": ["storage"], "network": null })),
        min(1),
    )
    .unwrap();
    assert_eq!(s.prompts().last().unwrap().preselected, [Storage]);
    let installed = s.decide(s.last_prompt(), &[Storage, Network], min(1));
    assert_eq!(installed.unwrap().granted, [Storage]);
    assert_eq!(s.permissions.granted(ID), [Storage]);
}

#[test]
fn an_update_that_fails_validation_leaves_the_installed_version() {
    let mut s = setup();
    s.installed(&manifest(), &[Storage]);
    let prompts = s.prompts().len();
    let refused = s.install(
        &with(json!({ "version": "2.0.0", "engines": { "notcho": "^9.0.0" } })),
        min(1),
    );
    assert!(matches!(refused, Err(InstallError::Engines { .. })));
    assert_eq!(s.prompts().len(), prompts, "not asked");
    assert_eq!(s.installed_version().as_deref(), Some("\"1.0.0\""));
    assert_eq!(s.permissions.granted(ID), [Storage]);
}

#[test]
fn a_waiting_update_replaces_what_the_install_before_it_installed() {
    let mut s = setup();
    s.install(&manifest(), min(0)).unwrap();
    s.install(&with(json!({ "version": "2.0.0" })), min(0))
        .unwrap();
    s.decide(s.last_prompt(), &[Network], min(1)).unwrap();
    let second = s.prompts().last().unwrap().clone();
    assert_eq!(
        second.replaces,
        Some(Replaces {
            version: "1.0.0".into(),
            downgrade: false,
            paid: false,
        })
    );
    assert_eq!(second.preselected, [Network]);
}

#[test]
fn a_waiting_install_keeps_what_was_installed_when_the_one_before_it_is_cancelled_or_fails() {
    let mut s = setup();
    s.installed(&manifest(), &[Storage]);
    for version in ["2.0.0", "3.0.0", "4.0.0"] {
        s.install(&with(json!({ "version": version })), min(1))
            .unwrap();
    }
    s.installer.expire(min(11));
    let after_cancel = s.prompts().last().unwrap().clone();
    assert_eq!(after_cancel.version, "3.0.0");
    s.files.set_full(true);
    assert!(s.decide(after_cancel.id, &[], min(11)).is_err());
    let after_failure = s.prompts().last().unwrap().clone();
    assert_eq!(after_failure.version, "4.0.0");
    for prompt in [after_cancel, after_failure] {
        assert_eq!(prompt.replaces.unwrap().version, "1.0.0");
        assert_eq!(prompt.preselected, [Storage]);
    }
}

#[test]
fn an_installed_version_that_cannot_be_read_refuses_the_update() {
    let mut s = setup();
    s.installed(&manifest(), &[]);
    let mut package = s.files.get(ID).unwrap();
    package.manifest = r#"{"version":"one"}"#.into();
    s.files.replace(ID, &package).unwrap();
    let refused = s.install(&with(json!({ "version": "2.0.0" })), min(1));
    assert!(
        matches!(&refused, Err(InstallError::Installed { plugin, .. }) if plugin == ID),
        "{refused:?}"
    );
}

#[test]
fn an_installed_manifest_that_cannot_be_read_refuses_the_update() {
    let dir = tempfile::TempDir::new().unwrap();
    let root = dir.path().join("plugins dir");
    let host = Arc::new(RecordingHost::new());
    let files = Arc::new(DirPluginFiles::new(&root));
    let mut installer = Installer::new(HOST, host.clone(), files);
    let permissions = Permissions::default();
    let install = |installer: &mut Installer| {
        installer.install(
            &mut Cursor::new(zip(&manifest())),
            &permissions,
            &Pins::default(),
            &|_| false,
            min(0),
        )
    };
    install(&mut installer).unwrap();
    let HostCall::Prompt(request) = host.calls().remove(0) else {
        panic!("a prompt")
    };
    let decision = PermissionDecision {
        request_id: request.id,
        granted: vec![],
    };
    installer
        .decide(
            decision,
            &mut Permissions::default(),
            &Pins::default(),
            min(0),
            |_, _, _| Ok::<_, InstallError>(()),
        )
        .unwrap();
    let manifest = root.join(ID).join("code").join("1").join("notcho.json");
    std::fs::remove_file(&manifest).unwrap();
    std::fs::create_dir(&manifest).unwrap();
    assert!(matches!(
        install(&mut installer),
        Err(InstallError::Installed { .. })
    ));
}

#[test]
fn cancelling_a_plugin_drops_its_shown_and_waiting_installs_only() {
    let mut s = setup();
    s.install(&manifest(), min(0)).unwrap();
    let shown = s.last_prompt();
    s.install(&with(json!({ "version": "2.0.0" })), min(0))
        .unwrap();
    let other = with(json!({ "id": "com.example.other" }));
    s.install(&other, min(0)).unwrap();
    let other_prompt = s.last_prompt();
    s.installer.cancel(ID);
    assert_eq!(s.dismissed(), [shown], "the shown prompt closes");
    assert_eq!(s.prompts().len(), 2, "the waiting update is never shown");
    assert_eq!(
        s.decide(shown, &[], min(1)),
        Err(InstallError::UnknownRequest(shown))
    );
    assert_eq!(s.installer.deadline(), Some(min(10)), "the other's prompt");
    s.install(
        &with(json!({ "id": "com.example.other", "version": "2.0.0" })),
        min(0),
    )
    .unwrap();
    s.installer.cancel(ID);
    assert!(s.decide(other_prompt, &[], min(1)).is_ok());
    assert_eq!(s.prompts().len(), 3, "the other's waiting update is shown");
    assert_eq!(s.files.get(ID), None);
    s.installer.cancel(ID);
    assert_eq!(s.dismissed(), [shown], "nothing more to cancel");
}

#[test]
fn an_install_of_a_plugin_being_uninstalled_is_refused_without_a_prompt() {
    let mut s = setup();
    let uninstalling = |plugin: &str| plugin == ID;
    let file = &mut Cursor::new(zip(&manifest()));
    let error = s
        .installer
        .install(file, &s.permissions, &s.pins, &uninstalling, min(0))
        .unwrap_err();
    assert_eq!(error, InstallError::Uninstalling(ID.to_owned()));
    assert_eq!(
        error.to_string(),
        format!("{ID} is being uninstalled; install it again once that has finished")
    );
    assert_eq!(s.prompts(), []);
    assert_eq!(s.installer.deadline(), None);
}

#[test]
fn an_installer_rebuilt_on_the_same_request_ids_never_reuses_an_id() {
    let ids = Arc::new(AtomicU64::default());
    let mut crashed = setup();
    crashed.installer = Installer::new(HOST, crashed.host.clone(), crashed.files.clone())
        .with_request_ids(ids.clone());
    crashed.install(&manifest(), min(0)).unwrap();
    let stale = crashed.last_prompt();
    let mut rebuilt = setup();
    rebuilt.installer =
        Installer::new(HOST, rebuilt.host.clone(), rebuilt.files.clone()).with_request_ids(ids);
    rebuilt.install(&manifest(), min(0)).unwrap();
    assert_ne!(rebuilt.last_prompt(), stale);
    assert!(matches!(
        rebuilt.decide(stale, &[Storage], min(0)),
        Err(InstallError::UnknownRequest(id)) if id == stale
    ));
}

mod signed {
    //! ADR 0031: the signature is verified before anything else is checked, the prompt names
    //! the developer, and an update must come from the pinned key or one its rotations reach.

    use super::*;
    use notcho_core::package::read_package_file_and_signature;
    use notcho_core::signature::{DeveloperKey, SignatureError, rotate, sign};
    use notcho_core::trust::TrustError;
    use notcho_protocol::permission::Signer;

    fn key(n: u8) -> DeveloperKey {
        DeveloperKey::from_seed([n; 32])
    }

    /// `manifest`'s package with `notcho.sig` by key `n`, reached from `chain` by rotations, and
    /// `index.js` replaced by `tampered` after signing.
    fn signed_zip(manifest: &Value, n: u8, chain: &[u8], tampered: Option<&str>) -> Vec<u8> {
        let (package, _) =
            read_package_file_and_signature(&mut Cursor::new(zip(manifest))).unwrap();
        let version = manifest["version"].as_str().unwrap();
        let mut file = sign(&package, ID, version, &key(n));
        let mut keys = chain.to_vec();
        keys.push(n);
        file.rotations = keys
            .windows(2)
            .map(|pair| rotate(&key(pair[0]), &key(pair[1]).public()))
            .collect();
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let code = tampered.map_or(package.code, str::to_owned);
        for (name, data) in [
            ("notcho.json", package.manifest),
            ("index.js", code),
            ("notcho.sig", file.to_json()),
        ] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn version(v: &str) -> Value {
        with(json!({ "version": v }))
    }

    fn signer(n: u8, newly_signed: bool) -> Option<Signer> {
        Some(Signer {
            fingerprint: key(n).public().fingerprint(),
            marketplace: None,
            newly_signed,
        })
    }

    /// Installs version `v` signed by `n` (through `chain`) and grants nothing.
    fn install_signed(
        s: &mut Setup,
        v: &str,
        n: u8,
        chain: &[u8],
    ) -> Result<Installed, InstallError> {
        s.install_zip(signed_zip(&version(v), n, chain, None), min(0))?;
        s.decide(s.last_prompt(), &[], min(0))
    }

    fn refused(s: &mut Setup, zip: Vec<u8>, error: TrustError) {
        let prompts = s.prompts().len();
        assert_eq!(
            s.install_zip(zip, min(0)),
            Err(InstallError::Trust {
                plugin: ID.to_owned(),
                error
            })
        );
        assert_eq!(s.prompts().len(), prompts, "refused before asking");
    }

    #[test]
    fn a_signed_first_install_names_its_developer_and_pins_the_key() {
        let mut s = setup();
        install_signed(&mut s, "1.0.0", 1, &[]).unwrap();
        assert_eq!(s.prompts()[0].signer, signer(1, false));
        assert_eq!(
            s.pins.pin(ID),
            notcho_core::trust::Pin::Key(key(1).public())
        );
    }

    #[test]
    fn an_unsigned_install_says_so_and_pins_nothing() {
        let mut s = setup();
        s.installed(&manifest(), &[]);
        assert_eq!(s.prompts()[0].signer, None);
        assert_eq!(s.pins.developers[ID], None);
    }

    #[test]
    fn a_tampered_entry_is_refused_before_the_manifest_is_read() {
        let mut s = setup();
        // The manifest is invalid too: the signature is checked first.
        let broken = with(json!({ "name": "" }));
        let zip = signed_zip(&broken, 1, &[], Some("export default {evil: 1};"));
        assert_eq!(
            s.install_zip(zip, min(0)),
            Err(InstallError::Package(PackageError::Signature(
                SignatureError::Tampered("index.js".to_owned())
            )))
        );
        assert_eq!(s.prompts(), []);
        assert_eq!(s.files.get(ID), None);
    }

    #[test]
    fn an_update_by_the_same_key_installs_and_keeps_the_pin() {
        let mut s = setup();
        install_signed(&mut s, "1.0.0", 1, &[]).unwrap();
        install_signed(&mut s, "2.0.0", 1, &[]).unwrap();
        assert_eq!(s.prompts()[1].signer, signer(1, false));
        assert_eq!(s.installed_version().as_deref(), Some("\"2.0.0\""));
    }

    #[test]
    fn an_update_by_a_rotated_key_installs_and_moves_the_pin() {
        let mut s = setup();
        install_signed(&mut s, "1.0.0", 1, &[]).unwrap();
        install_signed(&mut s, "2.0.0", 2, &[1]).unwrap();
        assert_eq!(s.prompts()[1].signer, signer(2, false));
        assert_eq!(s.pins.developers[ID], Some(key(2).public().to_string()));
    }

    #[test]
    fn an_unsigned_update_of_a_signed_plugin_is_refused_and_nothing_changes() {
        let mut s = setup();
        install_signed(&mut s, "1.0.0", 1, &[]).unwrap();
        refused(
            &mut s,
            zip(&version("2.0.0")),
            TrustError::Unsigned {
                pinned: key(1).public(),
            },
        );
        assert_eq!(s.installed_version().as_deref(), Some("\"1.0.0\""));
    }

    #[test]
    fn a_key_change_is_refused() {
        let mut s = setup();
        install_signed(&mut s, "1.0.0", 1, &[]).unwrap();
        refused(
            &mut s,
            signed_zip(&version("2.0.0"), 2, &[], None),
            TrustError::KeyChanged {
                pinned: key(1).public(),
                signer: key(2).public(),
            },
        );
    }

    #[test]
    fn an_unsigned_plugin_becomes_signed_by_its_update() {
        let mut s = setup();
        s.installed(&manifest(), &[]);
        install_signed(&mut s, "2.0.0", 1, &[]).unwrap();
        assert_eq!(s.prompts()[1].signer, signer(1, true));
        assert_eq!(s.pins.developers[ID], Some(key(1).public().to_string()));
    }

    #[test]
    fn a_signed_downgrade_still_needs_its_confirmation() {
        let mut s = setup();
        install_signed(&mut s, "2.0.0", 1, &[]).unwrap();
        install_signed(&mut s, "1.0.0", 1, &[]).unwrap();
        let prompt = &s.prompts()[1];
        assert_eq!(
            prompt.replaces,
            Some(Replaces {
                version: "2.0.0".into(),
                downgrade: true,
                paid: false
            })
        );
        assert_eq!(prompt.signer, signer(1, false));
    }

    #[test]
    fn a_revoked_key_installs_nothing() {
        let mut s = setup();
        s.pins.revoked.push(key(1).public());
        refused(
            &mut s,
            signed_zip(&version("1.0.0"), 1, &[], None),
            TrustError::Revoked(key(1).public()),
        );
    }

    #[test]
    fn an_install_waiting_behind_a_signed_one_is_checked_again_when_answered() {
        let mut s = setup();
        s.installed(&manifest(), &[]);
        s.install_zip(signed_zip(&version("2.0.0"), 1, &[], None), min(0))
            .unwrap();
        // Unsigned, queued while the plugin is still unsigned.
        s.install(&version("3.0.0"), min(0)).unwrap();
        s.decide(s.last_prompt(), &[], min(0)).unwrap();
        let waiting = s.last_prompt();
        assert_eq!(
            s.decide(waiting, &[], min(0)),
            Err(InstallError::Trust {
                plugin: ID.to_owned(),
                error: TrustError::Unsigned {
                    pinned: key(1).public()
                }
            })
        );
        assert_eq!(s.installed_version().as_deref(), Some("\"2.0.0\""));
        assert_eq!(s.installer.deadline(), None, "nothing else is asked");
    }

    #[test]
    fn a_refusal_names_the_plugin_and_says_what_to_do() {
        let error = InstallError::Trust {
            plugin: ID.to_owned(),
            error: TrustError::Revoked(key(1).public()),
        };
        assert_eq!(
            error.to_string(),
            format!(
                "{ID} can't be installed: the key {} was revoked: nothing it signed can be installed",
                key(1).public().fingerprint()
            )
        );
    }

    #[test]
    fn a_known_marketplaces_countersignature_is_named_in_the_prompt() {
        let market = key(9);
        let host = Arc::new(RecordingHost::new());
        let files = Arc::new(MemoryPluginFiles::default());
        let mut installer = Installer::new(HOST, host.clone(), files)
            .with_marketplaces(vec![("notcho marketplace".to_owned(), market.public())]);
        assert_eq!(
            installer.marketplaces(),
            [("notcho marketplace".to_owned(), market.public())]
        );
        let (package, _) =
            read_package_file_and_signature(&mut Cursor::new(zip(&manifest()))).unwrap();
        let mut file = sign(&package, ID, "1.0.0", &key(1));
        file.countersignature = Some(notcho_core::signature::countersign(&file, &market));
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [
            ("notcho.json", package.manifest),
            ("index.js", package.code),
            ("notcho.sig", file.to_json()),
        ] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data.as_bytes()).unwrap();
        }
        let zip = writer.finish().unwrap().into_inner();
        installer
            .install(
                &mut Cursor::new(zip),
                &Permissions::default(),
                &Pins::default(),
                &|_| false,
                min(0),
            )
            .unwrap();
        let Some(HostCall::Prompt(prompt)) = host.calls().pop() else {
            panic!("a prompt");
        };
        assert_eq!(
            prompt.signer.unwrap().marketplace.as_deref(),
            Some("notcho marketplace")
        );
    }
}

mod blocked {
    //! A marketplace's version block (ADR 0031's 2026-12-27 amendment): the versions it names
    //! don't install, checked again when the user answers.

    use super::*;
    use notcho_core::catalog::block;
    use notcho_core::signature::DeveloperKey;

    fn blocked(version: &str) -> InstallError {
        InstallError::Blocked {
            plugin: ID.to_owned(),
            version: version.to_owned(),
            reason: "malware".to_owned(),
        }
    }

    fn setup_blocking(range: &str) -> Setup {
        let mut s = setup();
        let market = DeveloperKey::from_seed([9; 32]);
        s.pins.blocks.push(block(&market, ID, range, "malware", 0));
        s
    }

    #[test]
    fn a_blocked_version_is_refused_and_another_installs() {
        let mut s = setup_blocking("1.3.0");
        let refused = s.install(&with(json!({ "version": "1.3.0" })), min(0));
        assert_eq!(refused, Err(blocked("1.3.0")));
        assert!(s.prompts().is_empty(), "nothing is asked");
        s.install(&with(json!({ "version": "1.3.1" })), min(0))
            .unwrap();
        // A block of another plugin's versions doesn't touch this one.
        let mut s = setup();
        let market = DeveloperKey::from_seed([9; 32]);
        s.pins
            .blocks
            .push(block(&market, "com.example.other", "*", "malware", 0));
        s.install(&with(json!({ "version": "1.3.0" })), min(0))
            .unwrap();
    }

    #[test]
    fn a_block_kept_while_the_prompt_is_up_refuses_the_answer() {
        let mut s = setup();
        s.install(&with(json!({ "version": "1.3.0" })), min(0))
            .unwrap();
        let market = DeveloperKey::from_seed([9; 32]);
        s.pins
            .blocks
            .push(block(&market, ID, "^1.3.0", "malware", 0));
        assert_eq!(
            s.decide(s.last_prompt(), &[], min(0)),
            Err(blocked("1.3.0"))
        );
    }

    #[test]
    fn a_refusal_gives_the_marketplace_s_reason() {
        assert_eq!(
            blocked("1.3.0")
                .to_string()
                .replace(['\u{2068}', '\u{2069}'], ""),
            format!("{ID} 1.3.0 can't be installed: the marketplace blocked it (malware)")
        );
    }
}
