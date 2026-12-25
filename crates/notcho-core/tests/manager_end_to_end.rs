//! The plugin manager on real files (spec §12.3, §13.5): an install lands on disk and in the
//! registry file, the next launch starts it from there with its grants and storage, an update keeps
//! its storage, and an uninstall leaves nothing behind. Sandboxes are the fake engine.

use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use notcho_core::clock::VirtualClock;
use notcho_core::host::{HostCall, RecordingHost};
use notcho_core::installer::{DirPluginFiles, Installer, PluginFiles};
use notcho_core::kv::{Entries, FileKvStore};
use notcho_core::lifecycle::{Effect, Lifecycle, PluginEvent};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::manager::{HostContext, Manager};
use notcho_core::permissions::Permissions;
use notcho_core::registry::Registry;
use notcho_core::sandbox::{FakeEngine, FakeJob};
use notcho_core::scheduler::ClockScheduler;
use notcho_protocol::bridge::{Environment, LoadInfo, Platform, Preferences};
use notcho_protocol::permission::Permission::Storage;
use notcho_protocol::permission::PermissionDecision;
use notcho_protocol::state::PublicState;
use serde_json::{Value as Json, json};
use tempfile::TempDir;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const ID: &str = "com.example.focus";

fn zip(version: &str) -> Vec<u8> {
    let manifest = json!({
        "schemaVersion": 1,
        "id": ID,
        "name": "Focus",
        "version": version,
        "category": "widget",
        "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" },
        "permissions": ["storage"],
        "build": { "sdk": "1.0.0", "abi": 1 }
    });
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("notcho.json", manifest.to_string()),
        ("index.js", format!("export default {{}}; // {version}")),
    ] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One run of the app over the data directory `root`.
struct App {
    manager: Manager,
    files: Arc<DirPluginFiles>,
    engine: FakeEngine,
    host: Arc<RecordingHost>,
    posted: Arc<Mutex<Vec<PluginEvent>>>,
    timers: ClockScheduler,
    permissions: Permissions,
}

impl App {
    fn launch(root: &Path) -> Self {
        let files = Arc::new(DirPluginFiles::new(root.join("plugins")));
        let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
        let logger = Arc::new(CapturingLogger::new(Level::Debug));
        let host = Arc::new(RecordingHost::new());
        let engine = FakeEngine::new([]);
        let posted = Arc::new(Mutex::new(Vec::new()));
        let mut permissions = Permissions::default();
        let store = Arc::new(FileKvStore::new(root.join("registry.json")));
        let registry = Registry::load(store, &*files, &*logger, &mut permissions).unwrap();
        let post = {
            let posted = posted.clone();
            Arc::new(move |event| lock(&posted).push(event))
        };
        let lifecycle = Lifecycle::new(
            Arc::new(engine.clone()),
            post,
            clock.clone(),
            logger.clone(),
        );
        let installer = Installer::new("1.0.0", host.clone(), files.clone());
        let context = HostContext {
            platform: Platform::Macos,
            environment: Environment::Test,
            preferences: Preferences::default(),
            features: Vec::new(),
            state: PublicState::Compact,
            display: serde_json::from_value(json!({
                "id": "built-in",
                "bounds": { "x": 0.0, "y": 0.0, "width": 1512.0, "height": 982.0 },
                "scale": 2.0,
                "notch": null,
                "menuBarHeight": 32.0,
                "isBuiltin": true,
            }))
            .unwrap(),
        };
        let manager = Manager::new(
            files.clone(),
            registry,
            installer,
            lifecycle,
            context,
            logger,
        );
        let mut app = Self {
            manager,
            files,
            engine,
            host,
            posted,
            timers: ClockScheduler::new(clock),
            permissions,
        };
        app.manager.launch(&mut app.permissions, &app.timers);
        app.pump();
        app
    }

    fn pump(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        loop {
            let events: Vec<_> = lock(&self.posted).drain(..).collect();
            if events.is_empty() {
                return effects;
            }
            for event in events {
                let handled = self
                    .manager
                    .on_event(event, &mut self.permissions, &self.timers);
                effects.extend(handled);
            }
        }
    }

    fn install(&mut self, version: &str) {
        self.manager
            .install(
                &mut Cursor::new(zip(version)),
                &self.permissions,
                Duration::ZERO,
                &self.timers,
            )
            .unwrap();
        let request = self
            .host
            .calls()
            .into_iter()
            .rev()
            .find_map(|call| match call {
                HostCall::Prompt(request) => Some(request.id),
                _ => None,
            })
            .unwrap();
        let decision = PermissionDecision {
            request_id: request,
            granted: vec![Storage],
        };
        self.manager
            .decide(
                decision,
                &mut self.permissions,
                Duration::ZERO,
                &self.timers,
            )
            .unwrap();
        self.pump();
    }

    fn on_loads(&self) -> Vec<LoadInfo> {
        let jobs = self.engine.jobs();
        jobs.into_iter()
            .filter_map(|job| match job {
                FakeJob::Call(name, args) if name == "onLoad" => {
                    Some(serde_json::from_value(args[0].clone()).unwrap())
                }
                _ => None,
            })
            .collect()
    }
}

#[test]
fn an_installed_plugin_survives_a_relaunch_and_an_uninstall_leaves_nothing() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("Application Support");

    let mut first = App::launch(&root);
    first.install("1.0.0");
    assert!(first.manager.lifecycle().is_running(ID));
    let stored = Entries::from([("count".to_owned(), json!(7))]);
    first.files.store(ID).flush(&stored).unwrap();
    first.install("1.1.0");
    assert_eq!(first.on_loads().len(), 2, "the update restarted it");
    let storage = first.on_loads()[1].storage.clone().unwrap();
    assert_eq!(storage.values["count"], json!(7), "the update kept storage");
    drop(first);

    let mut second = App::launch(&root);
    let info = &second.on_loads()[0];
    assert_eq!(info.plugin.version, "1.1.0");
    assert_eq!(info.storage.as_ref().unwrap().values["count"], json!(7));
    assert_eq!(second.permissions.granted(ID), [Storage]);
    second
        .manager
        .uninstall(ID, &mut second.permissions, &second.timers)
        .unwrap();
    assert_eq!(second.pump(), [Effect::Stopped(ID.to_owned())]);
    assert!(!root.join("plugins").join(ID).exists());
    let registry: Json =
        serde_json::from_str(&std::fs::read_to_string(root.join("registry.json")).unwrap())
            .unwrap();
    assert_eq!(registry["entries"], json!({}));
    drop(second);

    let third = App::launch(&root);
    assert!(third.on_loads().is_empty(), "nothing starts");
}
