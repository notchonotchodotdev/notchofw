//! Installing a package (spec §12.3): validate, prompt for every permission, copy all or nothing.

use std::io::{Cursor, Write};
use std::sync::Arc;
use std::time::Duration;

use notcho_core::host::{HostCall, RecordingHost};
use notcho_core::installer::{
    BRIDGE_ABI, InstallError, Installed, Installer, MemoryPluginFiles, PROMPT_TIMEOUT,
};
use notcho_core::package::PackageError;
use notcho_core::permissions::Permissions;
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission::{self, *};
use notcho_protocol::permission::{PermissionDecision, PermissionRequest};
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
    }
}

impl Setup {
    fn install(&mut self, manifest: &Value, now: Duration) -> Result<(), InstallError> {
        self.installer.install(&mut Cursor::new(zip(manifest)), now)
    }

    fn prompts(&self) -> Vec<PermissionRequest> {
        self.host
            .calls()
            .into_iter()
            .map(|call| match call {
                HostCall::Prompt(request) => request,
                other => panic!("only prompts expected, got {other:?}"),
            })
            .collect()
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
        self.installer.decide(
            PermissionDecision {
                request_id: id,
                granted: granted.to_vec(),
            },
            &mut self.permissions,
            now,
        )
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
    assert_eq!(s.installer.expire(min(11)), [ID]);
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
        s.installer.install(&mut Cursor::new(b"not a zip"), min(0)),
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
                host: HOST.into(),
            },
            "com.example.focus doesn't support this version of Notcho (1.2.0)",
        ),
        (
            InstallError::Abi {
                plugin: ID.into(),
                abi: Some(2),
            },
            "com.example.focus was built for bridge ABI 2; this Notcho supports ABI 1",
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
