//! Every entry point of the FFI surface, driven from Rust with fake ports, over the real
//! composition: files in a temporary data directory, the real QuickJS engine and the real clock.
//! The Swift tests in `hosts/macos/NotchoCoreFFI` drive the same surface through the bindings.

#![cfg(not(loom))]

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Write as _};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use notcho_core::handoff::HandoffFolder;
use notcho_core::installer::{DirPluginFiles, PluginFiles};
use notcho_core::kv::{FileKvStore, KvStore};
use notcho_core::package::Package;
use notcho_core::signature::PublicKey;
use notcho_devserver::handoff::{Host, Server, Side, proof};
use notcho_ffi::{
    Clipboard, Core, CoreConfig, CoreError, DeveloperEvents, DeveloperListener, Handoff,
    HandoffApp, HandoffEvents, LogLevel, LogPort, Notice, Notifier, PermissionPrompt,
    PermissionPrompter, PluginsObserver, Presenter, SettingsObserver, Severity, UrlOpener,
    versions,
};
use notcho_protocol::handoff::{Grants, HostRecord, Join, Register};
use serde_json::{Value as Json, json};
use tempfile::TempDir;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const DISPLAY: &str = r#"{"id": "37D8832A-2D66-02CA-B9F7-8F30A301B230",
    "bounds": {"x": 0, "y": 0, "width": 1512, "height": 982}, "scale": 2,
    "notch": {"x": 653, "y": 0, "width": 206, "height": 32},
    "menuBarHeight": 37, "isBuiltin": true}"#;

fn displays_changed() -> String {
    let display: Json = serde_json::from_str(DISPLAY).unwrap();
    json!({ "type": "displaysChanged", "value": [display] }).to_string()
}

/// What the fake host saw, in order, as text.
#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
    /// Set: `apply_state` waits until the sender sends or drops.
    gate: Mutex<Option<Receiver<()>>>,
    /// `apply_state` panics while this is above zero, counting down.
    panics: Mutex<u32>,
}

impl Fake {
    fn record(&self, call: String) {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(call);
    }

    fn calls(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn wait_for(&self, what: &str, found: impl Fn(&str) -> bool) -> String {
        // Generous: CI under coverage runs several times slower.
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(call) = self.calls().into_iter().find(|c| found(c)) {
                return call;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: {:?}",
                self.calls()
            );
            thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Presenter for Fake {
    fn apply_state(&self, frame: String) {
        let gate = self
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(gate) = gate {
            _ = gate.recv();
        }
        {
            let mut panics = self.panics.lock().unwrap_or_else(PoisonError::into_inner);
            if *panics > 0 {
                *panics -= 1;
                drop(panics);
                panic!("the presenter broke");
            }
        }
        self.record(format!("state {frame}"));
    }

    fn render(&self, frame: String) {
        self.record(format!("render {frame}"));
    }

    fn image(&self, plugin: String, src: String, width: u32, height: u32, _rgba: Vec<u8>) {
        self.record(format!("image {plugin} {src} {width}x{height}"));
    }

    fn forget_images(&self, plugin: String) {
        self.record(format!("forget {plugin}"));
    }
}

impl Clipboard for Fake {
    fn read_text(&self, request_id: u64) {
        self.record(format!("read {request_id}"));
    }

    fn write_text(&self, text: String) {
        self.record(format!("write {text}"));
    }
}

impl UrlOpener for Fake {
    fn open_url(&self, url: String) {
        self.record(format!("open {url}"));
    }
}

impl PermissionPrompter for Fake {
    fn prompt(&self, request: PermissionPrompt) {
        self.record(format!("prompt {request:?}"));
    }

    fn dismiss(&self, request_id: u64) {
        self.record(format!("dismiss {request_id}"));
    }
}

impl Notifier for Fake {
    fn notify(&self, notice: Notice) {
        self.record(format!("notice {notice:?}"));
    }
}

impl SettingsObserver for Fake {
    fn settings_changed(&self, settings: String) {
        self.record(format!("settings {settings}"));
    }
}

impl PluginsObserver for Fake {
    fn plugins_changed(&self, plugins: String) {
        self.record(format!("plugins {plugins}"));
    }

    fn store_changed(&self, store: String) {
        self.record(format!("store {store}"));
    }
}

impl LogPort for Fake {
    fn log(&self, level: LogLevel, plugin: Option<String>, message: String) {
        self.record(format!("log {level:?} {plugin:?} {message}"));
    }
}

fn config(data: &Path) -> CoreConfig {
    CoreConfig {
        data_dir: data.to_string_lossy().into_owned(),
        host_version: "1.0.0".to_owned(),
        display: DISPLAY.to_owned(),
        languages: vec!["en-CA".to_owned()],
        held: false,
    }
}

fn start(config: CoreConfig, host: &Arc<Fake>) -> Result<Arc<Core>, CoreError> {
    Core::new(
        config,
        host.clone(),
        host.clone(),
        host.clone(),
        host.clone(),
        host.clone(),
        host.clone(),
        host.clone(),
        host.clone(),
    )
}

fn started(data: &Path) -> (Arc<Core>, Arc<Fake>) {
    let host = Arc::new(Fake::default());
    let core = start(config(data), &host).unwrap();
    (core, host)
}

#[test]
fn versions_name_the_protocol_and_bridge_abi_this_core_speaks() {
    let versions = versions();
    assert_eq!(versions.core, env!("CARGO_PKG_VERSION"));
    assert_eq!(
        versions.protocol,
        notcho_protocol::wire::PROTOCOL_VERSIONS.to_vec()
    );
    assert_eq!(versions.bridge_abi, notcho_protocol::bridge::BRIDGE_ABI);
}

#[test]
fn the_displays_reach_the_presenter_as_a_state_frame() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    let call = host.wait_for("a state frame", |c| c.starts_with("state "));
    let frame: Json = serde_json::from_str(&call["state ".len()..]).unwrap();
    assert_eq!(frame["state"], json!({ "type": "idle" }));
    assert_eq!(frame["display"], "37D8832A-2D66-02CA-B9F7-8F30A301B230");
}

#[test]
fn a_relative_data_dir_is_refused() {
    let host = Arc::new(Fake::default());
    let mut config = config(Path::new("relative/data"));
    let refused = start(config.clone(), &host).err().unwrap();
    assert!(
        matches!(refused, CoreError::InvalidConfig { .. }),
        "{refused}"
    );
    config.data_dir = String::new();
    assert!(matches!(
        start(config, &host).err().unwrap(),
        CoreError::InvalidConfig { .. }
    ));
}

#[test]
fn a_language_the_core_has_no_catalog_for_renders_its_messages_in_english() {
    let host = Arc::new(Fake::default());
    for languages in [vec!["ja-JP".to_owned(), "de".to_owned()], Vec::new()] {
        let config = CoreConfig {
            languages,
            ..config(Path::new("relative"))
        };
        assert_eq!(
            start(config, &host).err().unwrap(),
            CoreError::InvalidConfig {
                message: "the data folder must be absolute: \u{2068}relative\u{2069}".to_owned()
            }
        );
    }
}

#[test]
fn an_invalid_display_is_refused() {
    let dir = TempDir::new().unwrap();
    let host = Arc::new(Fake::default());
    for display in ["not json", r#"{"id": "x"}"#] {
        let config = CoreConfig {
            display: display.to_owned(),
            ..config(dir.path())
        };
        let refused = start(config, &host).err().unwrap();
        assert!(
            refused.to_string().contains("display"),
            "{display}: {refused}"
        );
    }
}

#[test]
fn a_malformed_or_invalid_event_is_refused_and_the_core_runs_on() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let bad_geometry = json!({ "type": "displaysChanged", "value": [{
        "id": "A", "bounds": { "x": 0, "y": 0, "width": -1, "height": 1 }, "scale": 1,
        "menuBarHeight": 0, "isBuiltin": false }] });
    for event in [
        "{".to_owned(),
        "[]".to_owned(),
        json!({ "type": "focus", "value": "yes" }).to_string(),
        bad_geometry.to_string(),
    ] {
        let refused = core.send(event.clone()).err().unwrap();
        assert!(matches!(refused, CoreError::InvalidEvent { .. }), "{event}");
    }
    core.send(displays_changed()).unwrap();
    host.wait_for("a state frame", |c| c.starts_with("state "));
}

#[test]
fn an_event_from_a_newer_host_is_ignored() {
    let dir = TempDir::new().unwrap();
    let (core, _host) = started(dir.path());
    let newer = json!({ "type": "holographicTouch", "value": 3 }).to_string();
    assert_eq!(core.send(newer), Ok(()));
}

#[test]
fn calls_from_background_threads_all_arrive() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let senders: Vec<_> = (0..8)
        .map(|n| {
            let core = core.clone();
            thread::spawn(move || {
                let focus = json!({ "type": "focus", "value": n % 2 == 0 }).to_string();
                core.send(focus).unwrap();
            })
        })
        .collect();
    for sender in senders {
        sender.join().unwrap();
    }
    core.send(displays_changed()).unwrap();
    host.wait_for("a state frame", |c| c.starts_with("state "));
}

#[test]
fn a_full_inbox_refuses_the_event() {
    let dir = TempDir::new().unwrap();
    let host = Arc::new(Fake::default());
    let (open, gate): (Sender<()>, Receiver<()>) = mpsc::channel();
    *host.gate.lock().unwrap() = Some(gate);
    let core = start(config(dir.path()), &host).unwrap();
    // The actor blocks in the presenter; what is sent meanwhile queues up until the inbox is full.
    core.send(displays_changed()).unwrap();
    let focus = json!({ "type": "focus", "value": true }).to_string();
    let refused = (0..100_000)
        .map(|_| core.send(focus.clone()))
        .find(Result::is_err);
    assert_eq!(refused, Some(Err(CoreError::Full)));
    drop(open);
}

#[test]
fn after_shutdown_events_are_refused() {
    let dir = TempDir::new().unwrap();
    let (core, _host) = started(dir.path());
    core.shutdown();
    assert_eq!(core.send(displays_changed()), Err(CoreError::ShutDown));
    core.shutdown();
}

#[test]
fn dropping_the_core_ends_the_actor_and_frees_the_ports() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let held = Arc::downgrade(&host);
    drop(host);
    core.send(displays_changed()).unwrap();
    drop(core);
    let deadline = Instant::now() + Duration::from_secs(30);
    while held.upgrade().is_some() {
        assert!(Instant::now() < deadline, "the core kept its ports");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_panic_in_a_port_is_contained_and_the_host_is_told() {
    let dir = TempDir::new().unwrap();
    let host = Arc::new(Fake::default());
    *host.panics.lock().unwrap() = 1;
    let core = start(config(dir.path()), &host).unwrap();
    core.send(displays_changed()).unwrap();
    let notice = host.wait_for("the crash notice", |c| c.starts_with("notice "));
    assert!(notice.contains("Error"), "{notice}");
    assert!(
        notice.contains("the core crashed and restarted"),
        "{notice}"
    );
    host.wait_for("the panic in the log", |c| {
        c.starts_with("log Error None core panicked")
    });
    // The rebuilt core is handed the displays again, so the notch comes back by itself.
    let after = host.wait_for("a state frame after the crash", |c| c.starts_with("state "));
    let frame: Json = serde_json::from_str(&after["state ".len()..]).unwrap();
    // The frame the presenter broke on was 1; the rebuilt core carries on, so hosts' gates
    // don't drop its frames as old.
    assert_eq!(frame["seq"], 2, "{after}");
}

#[test]
fn an_unreadable_registry_is_reported_and_the_core_runs_without_plugins() {
    let dir = TempDir::new().unwrap();
    let registry = json!({ "schemaVersion": 99, "entries": {} });
    std::fs::write(dir.path().join("registry.json"), registry.to_string()).unwrap();
    let (core, host) = started(dir.path());
    // The core builds its logic at the host's first event.
    core.send(displays_changed()).unwrap();
    let notice = host.wait_for("the registry notice", |c| c.starts_with("notice "));
    assert!(notice.contains("plugin registry"), "{notice}");
    host.wait_for("a state frame", |c| c.starts_with("state "));
}

#[test]
fn the_device_key_is_made_once_and_kept_in_the_data_directory() {
    let dir = TempDir::new().unwrap();
    let kept = dir.path().join("device.json");
    let (core, _host) = started(dir.path());
    let made = std::fs::read_to_string(&kept).unwrap();
    assert!(made.contains("\"seed\""), "{made}");
    // Buy and restore open nothing for a plugin that isn't installed.
    core.open_license(PLUGIN.to_owned(), false).unwrap();
    core.shutdown();
    let (_core, _host) = started(dir.path());
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), made);
}

#[test]
fn a_device_key_that_cant_be_kept_is_logged_and_no_paid_plugin_runs() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("device.json")).unwrap();
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    host.wait_for("the device key's error", |c| {
        c.starts_with("log Error None paid plugins won't run: the device key couldn't be kept: ")
    });
}

const PLUGIN: &str = "com.example.hello";

/// Installs and enables a plugin whose `onLoad` logs what it was loaded with.
fn install_hello(data: &Path) {
    let files = DirPluginFiles::new(data.join("plugins"));
    let manifest = json!({
        "schemaVersion": 1, "id": PLUGIN, "name": "Hello", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" }, "permissions": [],
        "build": { "sdk": "1.0.0", "abi": 1 }
    });
    let code = "export default { onLoad(info) { console.log(`hello from ${info.platform} ${info.environment} ${info.features}`); } };";
    let package = Package {
        manifest: manifest.to_string(),
        code: code.to_owned(),
        source_map: None,
        assets: BTreeMap::new(),
    };
    files.replace(PLUGIN, &package).unwrap();
    FileKvStore::new(data.join("registry.json"))
        .flush(&BTreeMap::from([(
            PLUGIN.to_owned(),
            json!({ "enabled": true, "granted": [] }),
        )]))
        .unwrap();
}

#[test]
fn an_enabled_plugin_runs_in_the_real_sandbox_as_a_mac_plugin() {
    let dir = TempDir::new().unwrap();
    install_hello(dir.path());
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    let line = host.wait_for("the plugin's log", |c| c.contains("hello from"));
    assert_eq!(
        line,
        format!(
            "log Info Some(\"{PLUGIN}\") hello from macos app component.Pressable,component.Sparkline,prop.Text.marquee,prop.Stack.animation,prop.Icon.animation,component.Menu"
        )
    );
    core.shutdown();
}

#[test]
fn errors_read_as_what_went_wrong() {
    let invalid = CoreError::InvalidEvent {
        message: "bad".to_owned(),
    };
    assert_eq!(invalid.to_string(), "invalid host event: bad");
    let config = CoreError::InvalidConfig {
        message: "bad".to_owned(),
    };
    assert_eq!(config.to_string(), "invalid core config: bad");
    let network = CoreError::Network {
        message: "bad".to_owned(),
    };
    assert_eq!(network.to_string(), "the network clients: bad");
    let command = CoreError::InvalidCommand {
        message: "bad".to_owned(),
    };
    assert_eq!(command.to_string(), "invalid command: bad");
    assert_eq!(CoreError::Full.to_string(), "the core's inbox is full");
    assert_eq!(CoreError::ShutDown.to_string(), "the core has shut down");
    let developer = CoreError::Developer {
        message: "bad".to_owned(),
    };
    assert_eq!(developer.to_string(), "the developer connection: bad");
    let _: &dyn std::error::Error = &CoreError::Full;
    assert_eq!(Severity::Info, Severity::Info);
}

// ---- Host commands -----------------------------------------------------------------------------

/// A `.notchoplugin` of a plugin that declares `storage`, in `dir`.
fn package_file(dir: &Path) -> String {
    package_file_with(dir, &json!({}))
}

/// [`package_file`] with `extra`'s fields in its manifest.
fn package_file_with(dir: &Path, extra: &Json) -> String {
    let mut manifest = json!({
        "schemaVersion": 1, "id": "com.example.packaged", "name": "Packaged", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" }, "permissions": ["storage"],
        "build": { "sdk": "1.0.0", "abi": 1 }
    });
    for (field, value) in extra.as_object().unwrap() {
        manifest[field] = value.clone();
    }
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("notcho.json", manifest.to_string()),
        ("index.js", "export default {}".to_owned()),
    ] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data.as_bytes()).unwrap();
    }
    let path = dir.join("packaged.notchoplugin");
    std::fs::write(&path, writer.finish().unwrap().into_inner()).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn an_install_asks_the_user_for_the_permissions() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.install(package_file(dir.path())).unwrap();
    let prompt = host.wait_for("the prompt", |c| c.starts_with("prompt "));
    assert!(
        prompt.contains("com.example.packaged") && prompt.contains(r#"["storage"]"#),
        "{prompt}"
    );
}

#[test]
fn check_for_updates_fetches_each_installed_plugin_s_feed() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let feed = json!({ "updates": "https://feed.notcho.invalid/feed.json" });
    core.install(package_file_with(dir.path(), &feed)).unwrap();
    let prompt = host.wait_for("the prompt", |c| c.starts_with("prompt "));
    let answer = json!({ "type": "permissionDecision",
        "value": { "requestId": prompt_id(&prompt), "granted": [] } });
    core.send(answer.to_string()).unwrap();
    host.wait_for("the plugin installed", |_| {
        reported_plugins(&host)
            .last()
            .is_some_and(|plugins| plugins[0]["id"] == json!("com.example.packaged"))
    });
    core.check_for_updates().unwrap();
    // The name never resolves, and the answer comes back through the actor.
    let failed = host.wait_for("the check's answer", |c| {
        c.contains("not updated from its feed")
    });
    assert!(failed.contains("feed.notcho.invalid"), "{failed}");
}

#[test]
fn an_install_of_a_file_that_cannot_be_opened_is_refused_at_once() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    let missing = dir.path().join("missing.notchoplugin");
    let refused = core.install(missing.to_string_lossy().into_owned());
    assert!(
        matches!(refused, Err(CoreError::InvalidCommand { .. })),
        "{refused:?}"
    );
}

#[test]
fn an_install_of_a_folder_is_refused_at_once() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    let refused = core.install(dir.path().to_string_lossy().into_owned());
    assert!(
        matches!(refused, Err(CoreError::InvalidCommand { .. })),
        "{refused:?}"
    );
}

#[cfg(unix)]
#[test]
fn an_install_of_a_pipe_is_refused_at_once_without_waiting_for_a_writer() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    let pipe = dir.path().join("pipe.notchoplugin");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap();
    assert!(made.success());
    let refused = core.install(pipe.to_string_lossy().into_owned());
    assert!(
        matches!(&refused, Err(CoreError::InvalidCommand { message }) if message.contains("not a file")),
        "{refused:?}"
    );
}

#[cfg(unix)]
#[test]
fn an_install_of_a_file_that_cannot_be_read_is_refused_at_once() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    let locked = std::path::PathBuf::from(package_file(dir.path()));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let refused = core.install(locked.to_string_lossy().into_owned());
    assert!(
        matches!(refused, Err(CoreError::InvalidCommand { .. })),
        "{refused:?}"
    );
}

#[cfg(windows)]
#[test]
fn an_install_of_a_file_another_program_holds_exclusively_is_refused_at_once() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    let held = std::path::PathBuf::from(package_file(dir.path()));
    // Share mode 0: nobody else may open the file while this handle lives.
    let _handle = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&held)
        .unwrap();
    let refused = core.install(held.to_string_lossy().into_owned());
    assert!(
        matches!(refused, Err(CoreError::InvalidCommand { .. })),
        "{refused:?}"
    );
}

#[test]
fn an_install_of_a_file_larger_than_a_package_is_refused_at_once() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    let large = dir.path().join("large.notchoplugin");
    // One byte over the limit; set_len leaves it unwritten, and nothing of it is read.
    std::fs::File::create(&large)
        .unwrap()
        .set_len(notcho_core::package::MAX_COMPRESSED + 1)
        .unwrap();
    let refused = core.install(large.to_string_lossy().into_owned());
    assert!(
        matches!(&refused, Err(CoreError::InvalidCommand { message }) if message.contains("larger than")),
        "{refused:?}"
    );
}

#[test]
fn an_install_reads_the_package_before_it_returns() {
    let dir = TempDir::new().unwrap();
    let host = Arc::new(Fake::default());
    let (open, gate): (Sender<()>, Receiver<()>) = mpsc::channel();
    *host.gate.lock().unwrap() = Some(gate);
    let core = start(config(dir.path()), &host).unwrap();
    // The actor blocks in the presenter, so the install waits in the inbox.
    core.send(displays_changed()).unwrap();
    let package = package_file(dir.path());
    core.install(package.clone()).unwrap();
    // What the file holds once install has returned doesn't reach the install.
    std::fs::write(&package, "not a zip").unwrap();
    drop(open);
    let prompt = host.wait_for("the prompt", |c| c.starts_with("prompt "));
    assert!(prompt.contains("com.example.packaged"), "{prompt}");
}

#[test]
fn an_install_that_fails_is_an_error_notice() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let junk = dir.path().join("junk.notchoplugin");
    std::fs::write(&junk, "not a zip").unwrap();
    core.install(junk.to_string_lossy().into_owned()).unwrap();
    let notice = host.wait_for("the notice", |c| c.starts_with("notice "));
    assert!(
        notice.contains("Error") && notice.contains("not installed"),
        "{notice}"
    );
}

/// Waits until the core has run every command queued before: a change of setting it reports.
fn synced(core: &Core, host: &Fake, value: u32) {
    core.set_setting("compactWidth".to_owned(), value.to_string())
        .unwrap();
    host.wait_for("the commands before", |_| {
        reported_settings(host)
            .last()
            .is_some_and(|s| s["compactWidth"] == json!(f64::from(value)))
    });
}

#[test]
fn a_bundled_package_asks_like_any_other_and_is_never_offered_again_after_an_uninstall() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    let package = package_file(dir.path());
    core.install_bundled(package.clone(), false).unwrap();
    let prompt = host.wait_for("the prompt", |c| c.starts_with("prompt "));
    assert!(prompt.contains("preselected: []"), "{prompt}");
    let answer = json!({ "type": "permissionDecision",
        "value": { "requestId": prompt_id(&prompt), "granted": ["storage"] } });
    core.send(answer.to_string()).unwrap();
    host.wait_for("the plugin installed", |_| {
        reported_plugins(&host).last().is_some_and(|plugins| {
            plugins[0]["id"] == json!("com.example.packaged")
                && plugins[0]["enabled"] == json!(true)
                && plugins[0]["granted"] == json!(["storage"])
        })
    });
    core.uninstall("com.example.packaged".to_owned()).unwrap();
    host.wait_for("the plugin uninstalled", |_| {
        reported_plugins(&host).last() == Some(&json!([]))
    });
    // The next launch.
    drop(core);
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    core.install_bundled(package, false).unwrap();
    synced(&core, &host, 60);
    assert!(!host.calls().iter().any(|c| c.starts_with("prompt ")));
    assert!(
        !dir.path()
            .join("plugins")
            .join("com.example.packaged")
            .exists()
    );
}

#[test]
fn a_standalone_app_offers_its_declined_plugin_again() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    let package = package_file(dir.path());
    core.install_bundled(package.clone(), true).unwrap();
    let prompt = host.wait_for("the prompt", |c| c.starts_with("prompt "));
    let cancel =
        json!({ "type": "permissionCancelled", "value": { "requestId": prompt_id(&prompt) } });
    core.send(cancel.to_string()).unwrap();
    core.install_bundled(package, true).unwrap();
    host.wait_for("the second prompt", |_| {
        host.calls()
            .iter()
            .filter(|c| c.starts_with("prompt "))
            .count()
            == 2
    });
}

#[test]
fn a_bundled_package_that_cannot_be_opened_is_refused_at_once() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    let missing = dir.path().join("missing.notchoplugin");
    let refused = core.install_bundled(missing.to_string_lossy().into_owned(), false);
    assert!(
        matches!(refused, Err(CoreError::InvalidCommand { .. })),
        "{refused:?}"
    );
}

#[test]
fn an_uninstall_stops_the_plugin_and_deletes_it() {
    let dir = TempDir::new().unwrap();
    install_hello(dir.path());
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    host.wait_for("the plugin's log", |c| c.contains("hello from"));
    core.uninstall(PLUGIN.to_owned()).unwrap();
    let folder = dir.path().join("plugins").join(PLUGIN);
    let deadline = Instant::now() + Duration::from_secs(30);
    while folder.exists() {
        assert!(Instant::now() < deadline, "the plugin was never deleted");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn an_uninstall_that_fails_is_an_error_notice() {
    let dir = TempDir::new().unwrap();
    install_hello(dir.path());
    // Disabled, so nothing waits for it to stop; a file where the trash folder goes fails the
    // removal on every platform.
    FileKvStore::new(dir.path().join("registry.json"))
        .flush(&BTreeMap::from([(
            PLUGIN.to_owned(),
            json!({ "enabled": false, "granted": [] }),
        )]))
        .unwrap();
    std::fs::write(dir.path().join("plugins").join(".removed"), "").unwrap();
    let (core, host) = started(dir.path());
    core.uninstall(PLUGIN.to_owned()).unwrap();
    let notice = host.wait_for("the notice", |c| c.starts_with("notice "));
    assert!(
        notice.contains("Error") && notice.contains("not uninstalled"),
        "{notice}"
    );
}

#[test]
fn a_grant_is_stored_in_the_registry() {
    let dir = TempDir::new().unwrap();
    install_hello(dir.path());
    let (core, _) = started(dir.path());
    core.grant(
        PLUGIN.to_owned(),
        vec!["storage".to_owned(), "notch.alert".to_owned()],
    )
    .unwrap();
    let registry = dir.path().join("registry.json");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let stored = std::fs::read_to_string(&registry).unwrap_or_default();
        if stored.contains("notch.alert") && stored.contains("storage") {
            break;
        }
        assert!(Instant::now() < deadline, "never stored: {stored}");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_grant_naming_an_unknown_permission_is_refused_at_once() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    let refused = core.grant(PLUGIN.to_owned(), vec!["camera".to_owned()]);
    assert!(
        matches!(refused, Err(CoreError::InvalidCommand { .. })),
        "{refused:?}"
    );
}

#[test]
fn commands_after_shutdown_are_refused() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    core.shutdown();
    assert_eq!(
        core.install(package_file(dir.path())),
        Err(CoreError::ShutDown)
    );
    assert_eq!(core.uninstall(PLUGIN.to_owned()), Err(CoreError::ShutDown));
    assert_eq!(
        core.grant(PLUGIN.to_owned(), Vec::new()),
        Err(CoreError::ShutDown)
    );
}

#[test]
fn a_grant_that_cannot_be_stored_is_an_error_notice() {
    let dir = TempDir::new().unwrap();
    install_hello(dir.path());
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    host.wait_for("the plugin's log", |c| c.contains("hello from"));
    // The registry is loaded; a folder in its place makes the next write fail on every platform.
    let registry = dir.path().join("registry.json");
    std::fs::remove_file(&registry).unwrap();
    std::fs::create_dir(&registry).unwrap();
    core.grant(PLUGIN.to_owned(), vec!["storage".to_owned()])
        .unwrap();
    let notice = host.wait_for("the notice", |c| c.starts_with("notice "));
    assert!(
        notice.contains("Error") && notice.contains("grants not stored"),
        "{notice}"
    );
}

/// Waits until `path` holds text `found` accepts, and returns it.
fn wait_for_file(path: &Path, found: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let stored = std::fs::read_to_string(path).unwrap_or_default();
        if found(&stored) {
            return stored;
        }
        assert!(Instant::now() < deadline, "never stored: {stored}");
        thread::sleep(Duration::from_millis(2));
    }
}

/// Stores `PLUGIN` as installed and `enabled` or not.
fn set_enabled(data: &Path, enabled: bool) {
    FileKvStore::new(data.join("registry.json"))
        .flush(&BTreeMap::from([(
            PLUGIN.to_owned(),
            json!({ "enabled": enabled, "granted": [] }),
        )]))
        .unwrap();
}

#[test]
fn enabling_a_plugin_starts_it_and_disabling_stores_it_off() {
    let dir = TempDir::new().unwrap();
    install_hello(dir.path());
    set_enabled(dir.path(), false);
    let (core, host) = started(dir.path());
    core.enable(PLUGIN.to_owned()).unwrap();
    host.wait_for("the plugin's log", |c| c.contains("hello from"));
    core.disable(PLUGIN.to_owned()).unwrap();
    wait_for_file(&dir.path().join("registry.json"), |s| {
        s.contains(r#""enabled":false"#)
    });
}

#[test]
fn enabling_a_plugin_that_is_not_installed_is_an_error_notice() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.enable(PLUGIN.to_owned()).unwrap();
    let notice = host.wait_for("the notice", |c| c.starts_with("notice "));
    assert!(
        notice.contains("Error") && notice.contains("not enabled"),
        "{notice}"
    );
    core.disable(PLUGIN.to_owned()).unwrap();
    host.wait_for("the second notice", |c| c.contains("not disabled"));
}

#[test]
fn a_setting_is_saved_and_reordering_is_the_priority_order_setting() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    core.set_setting("compactWidth".to_owned(), "60".to_owned())
        .unwrap();
    core.set_setting("priorityOrder".to_owned(), r#"["b", "a"]"#.to_owned())
        .unwrap();
    let stored = wait_for_file(&dir.path().join("settings.json"), |s| {
        s.contains("priorityOrder")
    });
    let stored: Json = serde_json::from_str(&stored).unwrap();
    assert_eq!(stored["compactWidth"], json!(60.0));
    assert_eq!(stored["priorityOrder"], json!(["b", "a"]));
}

#[test]
fn a_bad_setting_key_or_value_is_refused_at_once() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    for (key, value) in [
        ("launchAtLogin", "true"),
        ("compactWidth", "500"),
        ("compactWidth", "not json"),
    ] {
        let refused = core.set_setting(key.to_owned(), value.to_owned());
        assert!(
            matches!(refused, Err(CoreError::InvalidCommand { .. })),
            "{key} {value}: {refused:?}"
        );
    }
}

/// The manifest of a side-loaded plugin whose `onLoad` logs `build`.
fn dev_manifest() -> String {
    json!({
        "schemaVersion": 1, "id": "com.example.dev", "name": "Dev", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" }, "permissions": []
    })
    .to_string()
}

fn dev_bundle(build: &str) -> String {
    format!("export default {{ onLoad() {{ console.log('build {build}'); }} }};")
}

fn no_assets() -> HashMap<String, Vec<u8>> {
    HashMap::new()
}

#[test]
fn a_dev_load_runs_reloads_and_unloads() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.load_dev(dev_manifest(), dev_bundle("a"), None, no_assets())
        .unwrap();
    host.wait_for("the first build", |c| c.contains("build a"));
    // Loaded already, so this reloads it.
    core.load_dev(
        dev_manifest(),
        dev_bundle("b"),
        Some("{}".to_owned()),
        no_assets(),
    )
    .unwrap();
    host.wait_for("the second build", |c| c.contains("build b"));
    core.unload("com.example.dev".to_owned()).unwrap();
    // Unloaded, so a second unload has nothing to stop.
    core.unload("com.example.dev".to_owned()).unwrap();
    let notice = host.wait_for("the notice", |c| c.starts_with("notice "));
    assert!(
        notice.contains("Error") && notice.contains("not unloaded"),
        "{notice}"
    );
    assert!(
        !dir.path().join("plugins").join("com.example.dev").exists(),
        "nothing is installed"
    );
}

#[test]
fn a_dev_load_with_an_invalid_manifest_is_refused_at_once() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    for manifest in ["not json", "{}"] {
        let refused = core.load_dev(manifest.to_owned(), dev_bundle("a"), None, no_assets());
        assert!(
            matches!(refused, Err(CoreError::InvalidCommand { .. })),
            "{refused:?}"
        );
    }
}

#[test]
fn a_dev_load_a_newer_notcho_needs_names_the_engines_mismatch_before_an_unknown_value() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    let refused = |engines: &str| {
        let mut manifest: Json = serde_json::from_str(&dev_manifest()).unwrap();
        manifest["category"] = json!("hologram");
        manifest["engines"]["notcho"] = json!(engines);
        match core.load_dev(manifest.to_string(), dev_bundle("a"), None, no_assets()) {
            Err(CoreError::InvalidCommand { message }) => message,
            other => panic!("{other:?}"),
        }
    };
    // The host passed its languages, so what the core doesn't own is isolated (ADR 0021).
    let isolated = |text: &str| format!("\u{2068}{text}\u{2069}");
    assert_eq!(
        refused("^99.0.0"),
        format!(
            "the manifest: {}",
            isolated(&format!(
                "{} needs notcho {}; this is notcho {}",
                isolated("com.example.dev"),
                isolated("^99.0.0"),
                isolated("1.0.0")
            ))
        )
    );
    assert!(refused("^1.0.0").contains("hologram"));
}

/// A 1 × 1 and a 2 × 1 PNG.
const ONE_PIXEL: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240, 31, 0,
    5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
const TWO_PIXELS: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 244, 34, 127, 138, 0, 0, 0, 14, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240, 31,
    132, 1, 17, 247, 3, 253, 227, 197, 245, 239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

/// A bundle that draws `assets/a.png` in its expanded slot.
const IMAGE_BUNDLE: &str = "export default { onLoad(host) { host.render({ revision: 1, slots: \
    { expanded: { type: 'Image', props: { src: 'assets/a.png', width: 8, height: 8 } } } }); } };";

fn image_assets(png: &[u8]) -> HashMap<String, Vec<u8>> {
    HashMap::from([("assets/a.png".to_owned(), png.to_vec())])
}

#[test]
fn a_dev_loads_images_reach_the_presenter_and_a_reload_replaces_them() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    let load = |png| {
        core.load_dev(
            dev_manifest(),
            IMAGE_BUNDLE.to_owned(),
            None,
            image_assets(png),
        )
    };
    load(ONE_PIXEL).unwrap();
    host.wait_for("the first image", |c| {
        c == "image com.example.dev assets/a.png 1x1"
    });
    load(TWO_PIXELS).unwrap();
    let second = "image com.example.dev assets/a.png 2x1";
    host.wait_for("the reloaded image", |c| c == second);
    let calls = host.calls();
    let forget = calls.iter().position(|c| c == "forget com.example.dev");
    let image = calls.iter().position(|c| c == second);
    assert!(forget.is_some() && forget < image, "{calls:?}");
}

#[test]
fn a_dev_load_with_assets_a_package_cant_hold_is_an_error_notice() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let assets = HashMap::from([("notes.txt".to_owned(), b"hi".to_vec())]);
    core.load_dev(dev_manifest(), dev_bundle("a"), None, assets)
        .unwrap();
    let notice = host.wait_for("the notice", |c| c.contains("not loaded"));
    assert!(notice.contains("notes.txt"), "{notice}");
    assert!(
        !host.calls().iter().any(|c| c.contains("build a")),
        "the plugin never ran"
    );
}

#[test]
fn every_command_after_shutdown_is_refused() {
    let dir = TempDir::new().unwrap();
    let (core, _) = started(dir.path());
    core.shutdown();
    let plugin = || PLUGIN.to_owned();
    for refused in [
        core.enable(plugin()),
        core.disable(plugin()),
        core.set_setting("compactWidth".to_owned(), "60".to_owned()),
        core.load_dev(dev_manifest(), dev_bundle("a"), None, no_assets()),
        core.unload(plugin()),
    ] {
        assert_eq!(refused, Err(CoreError::ShutDown));
    }
}

#[test]
fn a_full_inbox_never_refuses_a_command() {
    let dir = TempDir::new().unwrap();
    install_hello(dir.path());
    set_enabled(dir.path(), false);
    let host = Arc::new(Fake::default());
    let (open, gate): (Sender<()>, Receiver<()>) = mpsc::channel();
    *host.gate.lock().unwrap() = Some(gate);
    let core = start(config(dir.path()), &host).unwrap();
    core.send(displays_changed()).unwrap();
    let focus = json!({ "type": "focus", "value": true }).to_string();
    let full = (0..100_000).find(|_| core.send(focus.clone()).is_err());
    assert!(full.is_some(), "the inbox filled up");
    core.enable(PLUGIN.to_owned()).unwrap();
    core.set_setting("compactWidth".to_owned(), "60".to_owned())
        .unwrap();
    drop(open);
    host.wait_for("the plugin's log", |c| c.contains("hello from"));
}

#[test]
fn a_command_queued_behind_a_crash_runs_on_the_rebuilt_core() {
    let dir = TempDir::new().unwrap();
    install_hello(dir.path());
    set_enabled(dir.path(), false);
    let host = Arc::new(Fake::default());
    let (open, gate): (Sender<()>, Receiver<()>) = mpsc::channel();
    *host.gate.lock().unwrap() = Some(gate);
    *host.panics.lock().unwrap() = 1;
    let core = start(config(dir.path()), &host).unwrap();
    // The actor waits in the presenter, which then panics: the enable is queued behind the crash.
    core.send(displays_changed()).unwrap();
    core.enable(PLUGIN.to_owned()).unwrap();
    drop(open);
    host.wait_for("the crash notice", |c| c.contains("crashed and restarted"));
    host.wait_for("the plugin's log", |c| c.contains("hello from"));
}

#[test]
fn an_install_prompt_answered_after_a_crash_installs_nothing() {
    let dir = TempDir::new().unwrap();
    let host = Arc::new(Fake::default());
    let core = start(config(dir.path()), &host).unwrap();
    core.install(package_file(dir.path())).unwrap();
    let prompt = host.wait_for("the prompt", |c| c.starts_with("prompt "));
    let request = prompt
        .split("id: ")
        .nth(1)
        .and_then(|rest| rest.split([',', ' ']).next())
        .unwrap()
        .to_owned();
    // The core crashes with the prompt open; the rebuilt core has no install waiting.
    *host.panics.lock().unwrap() = 1;
    core.send(displays_changed()).unwrap();
    host.wait_for("the crash notice", |c| c.contains("crashed and restarted"));
    let decision = json!({ "type": "permissionDecision", "value": {
        "requestId": request.parse::<u64>().unwrap(), "granted": ["storage"] } });
    core.send(decision.to_string()).unwrap();
    host.wait_for("the refusal in the log", |c| {
        c.contains("install not completed")
    });
    assert!(
        !dir.path()
            .join("plugins")
            .join("com.example.packaged")
            .exists(),
        "nothing was installed"
    );
}

/// The request id in a recorded `prompt` call.
fn prompt_id(prompt: &str) -> u64 {
    let id = prompt
        .split("id: ")
        .nth(1)
        .and_then(|rest| rest.split(',').next());
    id.and_then(|id| id.parse().ok()).expect(prompt)
}

#[test]
fn a_prompt_left_open_across_a_crash_cannot_answer_the_rebuilt_cores_prompt() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.install(package_file(dir.path())).unwrap();
    let stale = prompt_id(&host.wait_for("the first prompt", |c| c.starts_with("prompt ")));
    *host.panics.lock().unwrap() = 1;
    core.send(displays_changed()).unwrap();
    host.wait_for("the crash notice", |c| c.contains("crashed and restarted"));
    core.install(package_file(dir.path())).unwrap();
    let prompts = || -> Vec<u64> {
        let calls = host.calls();
        calls
            .iter()
            .filter(|c| c.starts_with("prompt "))
            .map(|c| prompt_id(c))
            .collect()
    };
    host.wait_for("the rebuilt core's prompt", |_| prompts().len() == 2);
    assert_ne!(prompts()[1], stale, "request ids restarted after the crash");
    let answer = json!({ "type": "permissionDecision",
        "value": { "requestId": stale, "granted": ["storage"] } });
    core.send(answer.to_string()).unwrap();
    host.wait_for("the stale answer refused", |c| {
        c.contains(&format!(
            "no install is waiting for permission request {stale}"
        ))
    });
}

#[test]
fn a_declined_install_prompt_asks_the_next_install_of_the_same_plugin_at_once() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.install(package_file(dir.path())).unwrap();
    core.install(package_file(dir.path())).unwrap();
    let first = prompt_id(&host.wait_for("the first prompt", |c| c.starts_with("prompt ")));
    let declined = json!({ "type": "permissionCancelled", "value": { "requestId": first } });
    core.send(declined.to_string()).unwrap();
    host.wait_for("the waiting install's prompt", |_| {
        host.calls()
            .iter()
            .filter(|c| c.starts_with("prompt "))
            .count()
            == 2
    });
    assert!(
        !dir.path()
            .join("plugins")
            .join("com.example.packaged")
            .exists(),
        "nothing was installed"
    );
}

#[test]
fn a_prompt_open_when_the_core_crashes_is_dismissed_and_the_rebuilt_cores_are_not() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.install(package_file(dir.path())).unwrap();
    let open = prompt_id(&host.wait_for("the prompt", |c| c.starts_with("prompt ")));
    *host.panics.lock().unwrap() = 1;
    core.send(displays_changed()).unwrap();
    host.wait_for("the open prompt dismissed", |c| {
        c == format!("dismiss {open}")
    });
    core.install(package_file(dir.path())).unwrap();
    let prompts = || -> Vec<u64> {
        let calls = host.calls();
        calls
            .iter()
            .filter(|c| c.starts_with("prompt "))
            .map(|c| prompt_id(c))
            .collect()
    };
    host.wait_for("the rebuilt core's prompt", |_| prompts().len() == 2);
    // A second crash dismisses only what the rebuilt core asked.
    *host.panics.lock().unwrap() = 1;
    let mut display: Json = serde_json::from_str(DISPLAY).unwrap();
    display["notch"]["width"] = json!(200);
    let moved = json!({ "type": "displaysChanged", "value": [display] });
    core.send(moved.to_string()).unwrap();
    let second = prompts()[1];
    host.wait_for("its prompt dismissed", |c| c == format!("dismiss {second}"));
    let dismissed = host
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("dismiss "))
        .count();
    assert_eq!(dismissed, 2, "{:?}", host.calls());
}

/// The settings the host was told about, oldest first.
fn reported_settings(host: &Fake) -> Vec<Json> {
    let calls = host.calls();
    calls
        .iter()
        .filter_map(|c| c.strip_prefix("settings "))
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

#[test]
fn the_host_hears_the_stored_settings_at_start_and_each_change() {
    let dir = TempDir::new().unwrap();
    let stored = json!({ "hotkey": { "key": "K", "modifiers": ["command"] } });
    std::fs::write(dir.path().join("settings.json"), stored.to_string()).unwrap();
    let (core, host) = started(dir.path());
    // The core is built for its first input.
    core.send(displays_changed()).unwrap();
    host.wait_for("the settings at start", |c| c.starts_with("settings "));
    let [start] = reported_settings(&host).try_into().unwrap();
    assert_eq!(
        start["hotkey"],
        json!({ "key": "K", "modifiers": ["command"] })
    );
    assert_eq!(start["hideFromSharing"], json!(false));
    core.set_setting("hideFromSharing".to_owned(), "true".to_owned())
        .unwrap();
    // Unchanged, so the host isn't told again.
    core.set_setting("hideFromSharing".to_owned(), "true".to_owned())
        .unwrap();
    core.set_setting("compactWidth".to_owned(), "60".to_owned())
        .unwrap();
    host.wait_for("the last change", |_| {
        reported_settings(&host).last().unwrap()["compactWidth"] == json!(60.0)
    });
    let reported = reported_settings(&host);
    assert_eq!(reported.len(), 3, "{reported:?}");
    assert_eq!(reported[1]["hideFromSharing"], json!(true));
    assert_eq!(reported[2]["hideFromSharing"], json!(true));
}

#[test]
fn a_prompt_open_when_the_core_stops_for_good_is_dismissed() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    host.wait_for("the first frame", |c| c.starts_with("state "));
    // Three crashes in a row: each rebuilt core is handed the displays again, and breaks on them.
    *host.panics.lock().unwrap() = 3;
    let mut display: Json = serde_json::from_str(DISPLAY).unwrap();
    display["notch"]["width"] = json!(200);
    let moved = json!({ "type": "displaysChanged", "value": [display] });
    core.send(moved.to_string()).unwrap();
    host.wait_for("the third crash", |_| {
        host.calls()
            .iter()
            .filter(|c| c.contains("crashed and restarted"))
            .count()
            == 3
    });
    // The fourth core asks, then crashes too, and the core stops for good.
    core.install(package_file(dir.path())).unwrap();
    let open = prompt_id(&host.wait_for("the prompt", |c| c.starts_with("prompt ")));
    *host.panics.lock().unwrap() = 1;
    core.send(displays_changed()).unwrap();
    host.wait_for("the stop notice", |c| c.contains("and stopped"));
    host.wait_for("the open prompt dismissed", |c| {
        c == format!("dismiss {open}")
    });
}

/// The installed plugins the host was told about, oldest first.
fn reported_plugins(host: &Fake) -> Vec<Json> {
    let calls = host.calls();
    calls
        .iter()
        .filter_map(|c| c.strip_prefix("plugins "))
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

fn reported_stores(host: &Fake) -> Vec<Json> {
    let calls = host.calls();
    calls
        .iter()
        .filter_map(|c| c.strip_prefix("store "))
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

#[test]
fn the_host_hears_the_store_at_start_and_each_change() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    host.wait_for("the closed store", |c| c.starts_with("store "));
    assert_eq!(reported_stores(&host)[0]["state"], json!("closed"));
    // This notcho ships no marketplace key yet: the store shows no unverified listing.
    core.open_store().unwrap();
    host.wait_for("the unavailable store", |_| {
        reported_stores(&host)
            .last()
            .is_some_and(|s| s["state"] == json!("unavailable"))
    });
    core.search_store("focus".to_owned(), Some("widgets".to_owned()))
        .unwrap();
    host.wait_for("the search", |_| {
        reported_stores(&host)
            .last()
            .is_some_and(|s| s["query"] == json!("focus") && s["category"] == json!("widgets"))
    });
    synced(&core, &host, 40);
    let stores = reported_stores(&host);
    assert_eq!(stores.len(), 3, "only changes are told: {stores:?}");
}

#[test]
fn installing_a_plugin_the_store_doesn_t_list_is_an_error_notice() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    core.install_from_store("com.example.missing".to_owned())
        .unwrap();
    let notice = host.wait_for("the notice", |c| c.starts_with("notice "));
    assert!(
        notice.contains("Error")
            && notice.contains("doesn't list")
            && notice.contains("com.example.missing"),
        "{notice}"
    );
}

#[test]
fn the_host_hears_the_installed_plugins_at_start_and_each_change() {
    let dir = TempDir::new().unwrap();
    install_hello(dir.path());
    let (core, host) = started(dir.path());
    core.send(displays_changed()).unwrap();
    host.wait_for("the plugins at start", |c| c.starts_with("plugins "));
    assert_eq!(
        reported_plugins(&host),
        [json!([{
            "id": PLUGIN, "name": "Hello", "version": "1.0.0", "enabled": true,
            "requested": [], "granted": [], "error": null, "revoked": false, "blocked": false
        }])]
    );
    // Neither changes the plugins, so the host isn't told again.
    core.send(displays_changed()).unwrap();
    core.set_setting("compactWidth".to_owned(), "60".to_owned())
        .unwrap();
    core.disable(PLUGIN.to_owned()).unwrap();
    host.wait_for("the disabled plugin", |_| {
        reported_plugins(&host).last().unwrap()[0]["enabled"] == json!(false)
    });
    // An event's change too: the install the user's decision completes.
    core.install(package_file(dir.path())).unwrap();
    let prompt = host.wait_for("the prompt", |c| c.starts_with("prompt "));
    let decision = json!({ "type": "permissionDecision",
        "value": { "requestId": prompt_id(&prompt), "granted": [] } });
    core.send(decision.to_string()).unwrap();
    host.wait_for("the installed plugin", |_| {
        reported_plugins(&host)
            .last()
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            == 2
    });
    assert_eq!(reported_plugins(&host).len(), 3, "{:?}", host.calls());
}

/// Hears the developer connection's sessions.
struct Sessions(Mutex<Sender<String>>);

impl DeveloperEvents for Sessions {
    fn asked(&self, session: String, plugin: String, name: String) {
        _ = self
            .0
            .lock()
            .unwrap()
            .send(format!("asked {session} {plugin} {name}"));
    }
    fn ended(&self, session: String) {
        _ = self.0.lock().unwrap().send(format!("ended {session}"));
    }
}

fn sessions() -> (Arc<Sessions>, Receiver<String>) {
    let (sender, heard) = mpsc::channel();
    (Arc::new(Sessions(Mutex::new(sender))), heard)
}

fn heard(sessions: &Receiver<String>) -> String {
    sessions.recv_timeout(Duration::from_secs(30)).unwrap()
}

/// Connects as `notcho dev --app` does, through `developer.json`, and sends a `dev.load`.
type DevSocket = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>;

fn developer_load(folder: &Path, manifest: &str, bundle: &str) -> DevSocket {
    let manifest: Json = serde_json::from_str(manifest).unwrap();
    developer_send(folder, json!({ "manifest": manifest, "bundle": bundle }))
}

/// Connects as `developer_load` does and sends a `dev.load` of `payload`.
fn developer_send(folder: &Path, payload: Json) -> DevSocket {
    let file: Json =
        serde_json::from_str(&std::fs::read_to_string(folder.join("developer.json")).unwrap())
            .unwrap();
    let url = format!(
        "ws://127.0.0.1:{}/developer?token={}",
        file["port"],
        file["token"].as_str().unwrap()
    );
    let (mut socket, _) = tungstenite::connect(url).unwrap();
    let load = json!({ "v": 1, "id": "1", "type": "dev.load", "payload": payload });
    socket
        .send(tungstenite::Message::text(load.to_string()))
        .unwrap();
    socket
}

fn answered(socket: &mut DevSocket) -> Json {
    loop {
        if let tungstenite::Message::Text(text) = socket.read().unwrap() {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

#[test]
fn the_developer_connection_side_loads_into_the_core_once_allowed_and_unloads_on_disconnect() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let folder = dir.path().join("Application Support");
    let (events, heard_from) = sessions();
    let listener =
        DeveloperListener::start(folder.to_string_lossy().into_owned(), core.clone(), events)
            .unwrap();
    let mut socket = developer_load(&folder, &dev_manifest(), &dev_bundle("a"));
    let asked = heard(&heard_from);
    let session = asked
        .strip_prefix("asked ")
        .unwrap()
        .strip_suffix(" com.example.dev Dev")
        .unwrap()
        .to_owned();
    listener.answer(session.clone(), "com.example.dev".to_owned(), true);
    host.wait_for("the build", |c| c.contains("build a"));
    assert_eq!(answered(&mut socket)["type"], "dev.load");
    listener.disconnect(session.clone());
    assert_eq!(heard(&heard_from), format!("ended {session}"));
    // The disconnect unloaded it, so this has nothing to stop.
    core.unload("com.example.dev".to_owned()).unwrap();
    let notice = host.wait_for("the notice", |c| c.starts_with("notice "));
    assert!(notice.contains("not unloaded"), "{notice}");
    listener.stop();
    assert!(!folder.join("developer.json").exists());
}

#[test]
fn a_developer_reload_keeps_the_last_copy_s_stores_and_a_restart_starts_afresh() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let folder = dir.path().join("Application Support");
    let (events, heard_from) = sessions();
    let path = folder.to_string_lossy().into_owned();
    let listener = DeveloperListener::start(path, core.clone(), events).unwrap();
    // Logs what it was handed, and keeps a count for the next copy. It logs on a timer, which
    // fires once its `onLoad` has answered: a reload sent while a copy is still in its `onLoad`
    // stops it at once, without the `onUnload` whose count the next copy would get.
    let bundle = "export default { onLoad(host) { const stores = JSON.stringify(host.stores ?? null); setTimeout(() => console.log('stores ' + stores), 0); }, onUnload() { return { count: 3 }; } };";
    let mut socket = developer_load(&folder, &dev_manifest(), bundle);
    let session = heard(&heard_from).split(' ').nth(1).unwrap().to_owned();
    listener.answer(session, "com.example.dev".to_owned(), true);
    assert_eq!(answered(&mut socket)["type"], "dev.load");
    let stores = |count: usize| {
        let says = move |c: &str| c.contains("stores ");
        host.wait_for("a copy", |_| {
            host.calls().iter().filter(|c| says(c)).count() >= count
        });
        let all: Vec<String> = host.calls().into_iter().filter(|c| says(c)).collect();
        all[count - 1].clone()
    };
    assert!(stores(1).ends_with("stores null"), "a first load has none");
    let manifest: Json = serde_json::from_str(&dev_manifest()).unwrap();
    for (id, restart, kept) in [
        ("2", false, "stores {\"count\":3}"),
        ("3", true, "stores null"),
    ] {
        let payload = json!({ "manifest": manifest, "bundle": bundle, "restart": restart });
        let load = json!({ "v": 1, "id": id, "type": "dev.load", "payload": payload });
        socket
            .send(tungstenite::Message::text(load.to_string()))
            .unwrap();
        // The session also hears the plugin's reports; the answer comes among them.
        heard_until(&mut socket, "dev.load");
        let count = if restart { 3 } else { 2 };
        assert!(stores(count).ends_with(kept), "{}", stores(count));
    }
    listener.stop();
}

/// Reads what `socket` hears until a message of type `kind`, which is last: each message's type
/// and payload. Fails after 30 s.
fn heard_until(socket: &mut DevSocket, kind: &str) -> Vec<(String, Json)> {
    if let tungstenite::stream::MaybeTlsStream::Plain(stream) = socket.get_ref() {
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
    }
    let mut heard = Vec::new();
    while heard.last().is_none_or(|(k, _)| k != kind) {
        let message = answered(socket);
        let kind = message["type"].as_str().unwrap().to_owned();
        heard.push((kind, message["payload"].clone()));
    }
    heard
}

/// Starts the developer connection and side-loads `bundle` through an allowed session.
fn side_loaded(dir: &Path, bundle: &str) -> (Arc<Core>, Arc<DeveloperListener>, DevSocket) {
    let (core, _host) = started(dir);
    let (events, heard_from) = sessions();
    let path = dir.to_string_lossy().into_owned();
    let listener = DeveloperListener::start(path, core.clone(), events).unwrap();
    let socket = developer_load(dir, &dev_manifest(), bundle);
    let session = heard(&heard_from).split(' ').nth(1).unwrap().to_owned();
    listener.answer(session, "com.example.dev".to_owned(), true);
    (core, listener, socket)
}

#[test]
fn a_side_loaded_plugin_s_start_logs_and_unload_reach_its_session() {
    let dir = TempDir::new().unwrap();
    let (core, _listener, mut socket) = side_loaded(dir.path(), &dev_bundle("a"));
    let mut heard = heard_until(&mut socket, "plugin.loaded");
    assert_eq!(heard[0].0, "dev.load", "answered first: {heard:?}");
    core.unload("com.example.dev".to_owned()).unwrap();
    heard.extend(heard_until(&mut socket, "plugin.unloaded"));
    // The console line comes from the sandbox's thread, the others from the core's.
    let has = |kind: &str, payload: Json| heard.contains(&(kind.to_owned(), payload));
    let plugin = "com.example.dev";
    assert!(has(
        "plugin.loaded",
        json!({ "plugin": plugin, "version": "1.0.0" })
    ));
    let line = json!({ "plugin": plugin, "level": "info", "message": "build a" });
    assert!(has("plugin.log", line), "{heard:?}");
    assert_eq!(heard.last().unwrap().1, json!({ "plugin": plugin }));
}

#[test]
fn a_bundle_that_throws_is_a_plugin_error_for_its_session() {
    let dir = TempDir::new().unwrap();
    let bundle = "throw new Error('boom');";
    let (_core, _listener, mut socket) = side_loaded(dir.path(), bundle);
    let heard = heard_until(&mut socket, "plugin.error");
    let (_, error) = heard.last().unwrap();
    assert_eq!(error["plugin"], "com.example.dev");
    assert!(
        error["message"].as_str().unwrap().contains("boom"),
        "{error}"
    );
    assert!(
        heard.iter().all(|(kind, _)| kind != "plugin.loaded"),
        "it never joined the stage: {heard:?}"
    );
}

#[test]
fn a_plugin_failing_after_its_load_is_a_plugin_error_for_its_session() {
    let dir = TempDir::new().unwrap();
    let bundle =
        "export default { onLoad() { setTimeout(() => { throw new Error('later'); }, 1); } };";
    let (_core, _listener, mut socket) = side_loaded(dir.path(), bundle);
    heard_until(&mut socket, "plugin.loaded");
    let heard = heard_until(&mut socket, "plugin.error");
    let message = heard.last().unwrap().1["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(message.contains("later"), "{message}");
}

#[test]
fn a_reload_that_fails_tells_its_session_the_old_copy_left_and_why() {
    let dir = TempDir::new().unwrap();
    let (_core, _listener, mut socket) = side_loaded(dir.path(), &dev_bundle("a"));
    heard_until(&mut socket, "plugin.loaded");
    let manifest: Json = serde_json::from_str(&dev_manifest()).unwrap();
    let payload = json!({ "manifest": manifest, "bundle": "throw new Error('broken reload');" });
    let reload = json!({ "v": 1, "id": "2", "type": "dev.load", "payload": payload });
    socket
        .send(tungstenite::Message::text(reload.to_string()))
        .unwrap();
    let heard = heard_until(&mut socket, "plugin.error");
    let kinds: Vec<&str> = heard.iter().map(|(kind, _)| kind.as_str()).collect();
    assert!(kinds.contains(&"plugin.unloaded"), "{kinds:?}");
    assert!(kinds.contains(&"dev.load"), "{kinds:?}");
    let message = heard.last().unwrap().1["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(message.contains("broken reload"), "{message}");
}

#[test]
fn a_load_the_core_refuses_is_answered_load_refused() {
    let dir = TempDir::new().unwrap();
    let (core, _host) = started(dir.path());
    let (events, heard_from) = sessions();
    let path = dir.path().to_string_lossy().into_owned();
    let listener = DeveloperListener::start(path, core.clone(), events).unwrap();
    core.shutdown();
    let mut socket = developer_load(dir.path(), &dev_manifest(), &dev_bundle("a"));
    let session = heard(&heard_from).split(' ').nth(1).unwrap().to_owned();
    listener.answer(session, "com.example.dev".to_owned(), true);
    let answer = answered(&mut socket);
    assert_eq!(answer["payload"]["code"], "load-refused");
    assert_eq!(answer["payload"]["message"], "the core has shut down");
}

#[test]
fn a_session_closing_after_a_load_the_core_refused_posts_no_unload_notice() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let (events, heard_from) = sessions();
    let path = dir.path().to_string_lossy().into_owned();
    let listener = DeveloperListener::start(path, core.clone(), events).unwrap();
    let manifest: Json = serde_json::from_str(&dev_manifest()).unwrap();
    // A package holds images under `assets/` only, which the core checks once the load runs.
    let assets = json!({ "notes.txt": "aGk=" });
    let payload = json!({ "manifest": manifest, "bundle": dev_bundle("a"), "assets": assets });
    let mut socket = developer_send(dir.path(), payload);
    let session = heard(&heard_from).split(' ').nth(1).unwrap().to_owned();
    listener.answer(session.clone(), "com.example.dev".to_owned(), true);
    // Answered once the core has run it, with why it refused.
    let answer = answered(&mut socket);
    assert_eq!(answer["payload"]["code"], "load-refused");
    let why = answer["payload"]["message"].as_str().unwrap();
    assert!(why.contains("notes.txt"), "{why}");
    host.wait_for("the refusal", |c| c.contains("not loaded"));
    listener.disconnect(session.clone());
    assert_eq!(heard(&heard_from), format!("ended {session}"));
    // Commands run in turn, so this one's notice comes after any the disconnect caused.
    core.unload("com.example.other".to_owned()).unwrap();
    host.wait_for("the later notice", |c| c.contains("com.example.other"));
    let unloads: Vec<_> = host
        .calls()
        .into_iter()
        .filter(|c| c.contains("not unloaded"))
        .collect();
    assert_eq!(unloads.len(), 1, "{unloads:?}");
}

#[test]
fn a_session_whose_load_the_core_refused_leaves_another_session_s_build_running() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let (events, heard_from) = sessions();
    let path = dir.path().to_string_lossy().into_owned();
    let listener = DeveloperListener::start(path, core.clone(), events).unwrap();
    let mut first = developer_load(dir.path(), &dev_manifest(), &dev_bundle("a"));
    let one = heard(&heard_from).split(' ').nth(1).unwrap().to_owned();
    listener.answer(one, "com.example.dev".to_owned(), true);
    assert_eq!(answered(&mut first)["type"], "dev.load");
    host.wait_for("the first build", |c| c.contains("build a"));
    let manifest: Json = serde_json::from_str(&dev_manifest()).unwrap();
    let assets = json!({ "notes.txt": "aGk=" });
    let payload = json!({ "manifest": manifest, "bundle": dev_bundle("b"), "assets": assets });
    let mut second = developer_send(dir.path(), payload);
    let two = heard(&heard_from).split(' ').nth(1).unwrap().to_owned();
    listener.answer(two.clone(), "com.example.dev".to_owned(), true);
    assert_eq!(answered(&mut second)["payload"]["code"], "load-refused");
    listener.disconnect(two.clone());
    assert_eq!(heard(&heard_from), format!("ended {two}"));
    // The first session's build still runs, so this unload stops it without a notice.
    core.unload("com.example.dev".to_owned()).unwrap();
    core.unload("com.example.other".to_owned()).unwrap();
    host.wait_for("the later notice", |c| c.contains("com.example.other"));
    let unloads: Vec<_> = host
        .calls()
        .into_iter()
        .filter(|c| c.contains("not unloaded"))
        .collect();
    assert_eq!(unloads.len(), 1, "{unloads:?}");
}

#[test]
fn the_developer_connection_does_not_keep_the_core_alive() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let (events, heard_from) = sessions();
    let path = dir.path().to_string_lossy().into_owned();
    let listener = DeveloperListener::start(path, core.clone(), events).unwrap();
    let mut socket = developer_load(dir.path(), &dev_manifest(), &dev_bundle("a"));
    let session = heard(&heard_from).split(' ').nth(1).unwrap().to_owned();
    listener.answer(session.clone(), "com.example.dev".to_owned(), true);
    host.wait_for("the build", |c| c.contains("build a"));
    assert_eq!(answered(&mut socket)["type"], "dev.load");
    let weak = Arc::downgrade(&core);
    drop(core);
    assert!(weak.upgrade().is_none(), "the listener holds the core");
    // Its session closing has nothing left to unload from.
    listener.disconnect(session.clone());
    assert_eq!(heard(&heard_from), format!("ended {session}"));
    let mut socket = developer_load(dir.path(), &dev_manifest(), &dev_bundle("b"));
    let session = heard(&heard_from).split(' ').nth(1).unwrap().to_owned();
    listener.answer(session, "com.example.dev".to_owned(), true);
    let answer = answered(&mut socket);
    assert_eq!(answer["payload"]["code"], "load-refused");
    assert_eq!(answer["payload"]["message"], "the core has shut down");
}

#[test]
fn a_developer_connection_that_cannot_write_its_file_fails_to_start() {
    let dir = TempDir::new().unwrap();
    let (core, _host) = started(dir.path());
    let blocker = dir.path().join("a file");
    std::fs::write(&blocker, "").unwrap();
    let (events, _heard) = sessions();
    let inside = blocker.join("inside").to_string_lossy().into_owned();
    let started = DeveloperListener::start(inside, core, events);
    assert!(matches!(started.err(), Some(CoreError::Developer { .. })));
}

// ---- The hosting handoff (T-2304, spec §15.8) ------------------------------------------------

impl HandoffEvents for Fake {
    fn hosting(&self, hosting: bool) {
        self.record(format!("hosting {hosting}"));
    }

    fn notice(&self, notice: Notice) {
        self.record(format!("handoff notice {}", notice.message));
    }

    fn outdated(&self, notice: Notice) {
        self.record(format!("handoff outdated {}", notice.message));
    }
}

const GUEST: &str = "com.example.guest";

/// `text` without the isolation marks Fluent puts around each argument.
fn plain(text: &str) -> String {
    text.replace(['\u{2068}', '\u{2069}'], "")
}

/// A guest's plugin: it stores a count as it loads, and says so.
fn guest_manifest(engines: &str) -> Json {
    json!({
        "schemaVersion": 1, "id": GUEST, "name": "Pomodoro", "version": "1.0.0",
        "category": "widget", "presentation": "on-demand",
        "engines": { "notcho": engines }, "permissions": ["storage"],
        "build": { "sdk": "1.0.0", "abi": 1 }
    })
}

const GUEST_BUNDLE: &str = r#"export default { async onLoad(host) { await host.call("storage.set", { key: "count", value: 3 }); console.log("guest ran"); } };"#;

fn zipped(manifest: &Json, bundle: &str) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("notcho.json", manifest.to_string()),
        ("index.js", bundle.to_owned()),
    ] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// A standalone app's data: its plugin installed and enabled with nothing granted, and its
/// bundled package; the package's path.
fn standalone(data: &Path, engines: &str) -> String {
    let manifest = guest_manifest(engines);
    let package = Package {
        manifest: manifest.to_string(),
        code: GUEST_BUNDLE.to_owned(),
        source_map: None,
        assets: BTreeMap::new(),
    };
    DirPluginFiles::new(data.join("plugins"))
        .replace(GUEST, &package)
        .unwrap();
    FileKvStore::new(data.join("registry.json"))
        .flush(&BTreeMap::from([(
            GUEST.to_owned(),
            json!({ "enabled": true, "granted": ["storage"] }),
        )]))
        .unwrap();
    let path = data.join("Pomodoro.notchoplugin");
    std::fs::write(&path, zipped(&manifest, GUEST_BUNDLE)).unwrap();
    path.to_string_lossy().into_owned()
}

/// An app's core in `data` (held when it is a standalone app) at runtime `version`.
fn app_core(data: &Path, version: &str, held: bool) -> (Arc<Core>, Arc<Fake>) {
    let host = Arc::new(Fake::default());
    let config = CoreConfig {
        host_version: version.to_owned(),
        held,
        ..config(data)
    };
    (start(config, &host).unwrap(), host)
}

fn handoff(
    core: &Arc<Core>,
    home: &Path,
    name: &str,
    package: Option<String>,
    events: &Arc<Fake>,
) -> Arc<Handoff> {
    let app = HandoffApp {
        name: name.to_owned(),
        bundle_id: format!("dev.example.{name}"),
        home: Some(home.to_string_lossy().into_owned()),
        package,
        development: false,
    };
    Handoff::start(core.clone(), app, events.clone()).unwrap()
}

/// A development build (`notcho dev --standalone`) of the standalone app whose data is `data`.
fn development_build(data: &Path, home: &Path) -> (Arc<Core>, Arc<Fake>, Arc<Handoff>) {
    let package = standalone(data, "^1.0.0");
    let (core, host) = app_core(data, "1.0.0", true);
    let app = HandoffApp {
        name: "Pomodoro".to_owned(),
        bundle_id: "dev.example.Pomodoro".to_owned(),
        home: Some(home.to_string_lossy().into_owned()),
        package: Some(package),
        development: true,
    };
    let handoff = Handoff::start(core.clone(), app, host.clone()).unwrap();
    (core, host, handoff)
}

/// notcho.app (no package of its own) hosting in `home`, in Developer Mode when `developer`.
fn host_app(dir: &Path, home: &Path, developer: bool) -> (Arc<Core>, Arc<Fake>, Arc<Handoff>) {
    let started = notcho_app(dir, home, "1.0.0", developer);
    started.1.wait_for("it hosts", |c| c == "hosting true");
    started
}

/// notcho.app at runtime `version`, started in `home` with its core held, as the app starts it.
fn notcho_app(
    dir: &Path,
    home: &Path,
    version: &str,
    developer: bool,
) -> (Arc<Core>, Arc<Fake>, Arc<Handoff>) {
    let (core, host) = app_core(&dir.join("host"), version, true);
    developer_mode(&core, &host, developer);
    let handoff = handoff(&core, home, "Host", None, &host);
    (core, host, handoff)
}

/// A standalone app called Pomodoro at runtime `version`, its plugin needing notcho `engines`,
/// started in `home` with its data in `dir`/`name`.
fn pomodoro(
    dir: &Path,
    home: &Path,
    version: &str,
    engines: &str,
) -> (Arc<Core>, Arc<Fake>, Arc<Handoff>) {
    let data = dir.join(format!("pomodoro {version}"));
    let package = standalone(&data, engines);
    let (core, app) = app_core(&data, version, true);
    developer_mode(&core, &app, true);
    let handoff = handoff(&core, home, "Pomodoro", Some(package), &app);
    (core, app, handoff)
}

/// Developer Mode is off at every start (spec §13.4): the user turns it on.
fn developer_mode(core: &Core, host: &Fake, on: bool) {
    core.set_setting("developerConnection".to_owned(), on.to_string())
        .unwrap();
    host.wait_for("Developer Mode", |_| {
        reported_settings(host)
            .last()
            .is_some_and(|s| s["developerConnection"] == json!(on))
    });
}

fn guest_listed(host: &Fake) -> Option<Json> {
    let last = reported_plugins(host).pop()?;
    last.as_array()?
        .iter()
        .find(|p| p["id"] == json!(GUEST))
        .cloned()
}

#[test]
fn a_standalone_app_alone_hosts_its_plugin_held_until_then() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("app");
    let package = standalone(&data, "^1.0.0");
    let (core, host) = app_core(&data, "1.0.0", true);
    synced(&core, &host, 60);
    assert!(
        !host.calls().iter().any(|c| c.contains("guest ran")),
        "held"
    );
    let _handoff = handoff(&core, dir.path(), "Pomodoro", Some(package), &host);
    host.wait_for("it hosts", |c| c == "hosting true");
    host.wait_for("its plugin runs", |c| c.contains("guest ran"));
    let folder = dir
        .path()
        .join(HandoffFolder::in_home_on(std::env::consts::OS));
    let record: Json =
        serde_json::from_str(&std::fs::read_to_string(folder.join("host.json")).unwrap()).unwrap();
    assert_eq!(record["bundleId"], "dev.example.Pomodoro");
    assert_eq!(record["pid"], std::process::id());
    assert_eq!(record["runtime"], "1.0.0");
}

#[test]
fn a_guest_hands_its_plugin_over_gets_its_storage_back_and_takes_over_when_the_host_quits() {
    let dir = TempDir::new().unwrap();
    let (_host_core, host, host_handoff) = host_app(dir.path(), dir.path(), true);
    let data = dir.path().join("guest");
    let package = standalone(&data, "^1.0.0");
    let (guest_core, guest) = app_core(&data, "1.0.0", true);
    let guest_handoff = handoff(&guest_core, dir.path(), "Pomodoro", Some(package), &guest);
    host.wait_for("the guest's plugin runs here", |c| c.contains("guest ran"));
    let listed = guest_listed(&host).unwrap();
    assert_eq!(listed["from"], "Pomodoro");
    assert_eq!(listed["granted"], json!(["storage"]));
    // The host's committed write lands in the guest's own container.
    let stored = data.join("plugins").join(GUEST).join("storage.json");
    wait_for_file(&stored, |text| text.contains("\"count\""));
    // The user takes storage back in the guest: the host holds that too.
    guest_core.grant(GUEST.to_owned(), Vec::new()).unwrap();
    host.wait_for("the new grants", |_| {
        guest_listed(&host).is_some_and(|p| p["granted"] == json!([]))
    });
    guest_core
        .grant(GUEST.to_owned(), vec!["storage".to_owned()])
        .unwrap();
    assert!(
        !guest.calls().iter().any(|c| c.contains("guest ran")),
        "the guest runs nothing itself"
    );
    // The host quits: the guest takes over and runs its plugin itself.
    host_handoff.stop();
    guest.wait_for("it hosts", |c| c == "hosting true");
    guest.wait_for("its plugin runs", |c| c.contains("guest ran"));
    drop(guest_handoff);
}

#[test]
fn a_guest_hands_its_paid_plugin_over_with_the_device_key_it_proves() {
    // NOT-537, NOT-543: the guest hands over the token it holds only once its own check lets it
    // run (no license key ships yet, so this one doesn't), and proves its device key, which the
    // host checks a token against and Settings shows.
    let dir = TempDir::new().unwrap();
    let (host_core, host, _host_handoff) = host_app(dir.path(), dir.path(), true);
    let data = dir.path().join("guest");
    let mut manifest = guest_manifest("^1.0.0");
    manifest["license"] = json!({ "marketplace": "market.notchonotcho.dev" });
    let package = Package {
        manifest: manifest.to_string(),
        code: GUEST_BUNDLE.to_owned(),
        source_map: None,
        assets: BTreeMap::new(),
    };
    DirPluginFiles::new(data.join("plugins"))
        .replace(GUEST, &package)
        .unwrap();
    let token = json!({ "v": 1, "license": {}, "key": "ed25519:x", "signature": "x" });
    FileKvStore::new(data.join("registry.json"))
        .flush(&BTreeMap::from([(
            GUEST.to_owned(),
            json!({ "enabled": true, "granted": ["storage"], "license": token.to_string() }),
        )]))
        .unwrap();
    let path = data.join("Pomodoro.notchoplugin");
    std::fs::write(&path, zipped(&manifest, GUEST_BUNDLE)).unwrap();
    let (guest_core, guest) = app_core(&data, "1.0.0", true);
    let path = Some(path.to_string_lossy().into_owned());
    let _guest_handoff = handoff(&guest_core, dir.path(), "Pomodoro", path, &guest);
    host.wait_for("its device key reached the host", |_| {
        guest_listed(&host).is_some_and(|p| p["license"] == "missing" && p["device"].is_string())
    });
    let own = guest_listed(&guest).unwrap();
    assert_eq!(own["license"], "invalid", "{own}");
    assert_eq!(guest_listed(&host).unwrap()["device"], own["device"]);
    // Restore Purchase… for it on the host: the guest opens the page with its own device key
    // (NOT-540), and the host opens none.
    host_core.open_license(GUEST.to_owned(), true).unwrap();
    let opened = guest.wait_for("the guest opens its page", |c| c.starts_with("open "));
    assert!(
        opened.contains(&format!("/restore/{GUEST}?device=ed25519:")),
        "{opened}"
    );
    assert!(!host.calls().iter().any(|c| c.starts_with("open ")));
}

#[test]
fn a_guest_that_quits_takes_its_plugin_back() {
    let dir = TempDir::new().unwrap();
    let (_host_core, host, _host_handoff) = host_app(dir.path(), dir.path(), true);
    let data = dir.path().join("guest");
    let package = standalone(&data, "^1.0.0");
    let (guest_core, _guest) = app_core(&data, "1.0.0", true);
    let guest_handoff = handoff(&guest_core, dir.path(), "Pomodoro", Some(package), &host);
    host.wait_for("the guest's plugin runs here", |c| c.contains("guest ran"));
    // Dropping the handoff, as the app quits, hands it back.
    drop(guest_handoff);
    host.wait_for("it is gone", |_| {
        reported_plugins(&host)
            .last()
            .is_some_and(|p| p == &json!([]))
    });
}

#[test]
fn an_unsigned_plugin_outside_developer_mode_is_refused_and_the_guest_says_why() {
    let dir = TempDir::new().unwrap();
    let (_host_core, host, _host_handoff) = host_app(dir.path(), dir.path(), false);
    let data = dir.path().join("guest");
    let package = standalone(&data, "^1.0.0");
    let (guest_core, guest) = app_core(&data, "1.0.0", true);
    let _guest_handoff = handoff(&guest_core, dir.path(), "Pomodoro", Some(package), &guest);
    let notice = guest.wait_for("the refusal", |c| c.starts_with("handoff notice "));
    assert!(notice.contains("isn't signed"), "{notice}");
    assert!(guest_listed(&host).is_none());
}

#[test]
fn an_older_notcho_app_never_yields_to_a_newer_guest_it_cant_run_and_is_the_one_to_update() {
    let dir = TempDir::new().unwrap();
    let (_host_core, host, _host_handoff) = host_app(dir.path(), dir.path(), true);
    let (_guest_core, guest, _guest_handoff) = pomodoro(dir.path(), dir.path(), "1.1.0", "^1.1.0");
    let told = guest.wait_for("why", |c| c.starts_with("handoff notice "));
    assert_eq!(
        plain(&told),
        "handoff notice Pomodoro isn't shown until Host is updated: com.example.guest needs notcho ^1.1.0; this is notcho 1.0.0"
    );
    let update = host.wait_for("the update", |c| c.starts_with("handoff outdated "));
    assert_eq!(
        plain(&update),
        "handoff outdated update Host to share the notch with Pomodoro: com.example.guest needs notcho ^1.1.0; this is notcho 1.0.0"
    );
    synced(&_host_core, &host, 67);
    assert!(
        !host.calls().contains(&"hosting false".to_owned()),
        "no yield"
    );
    assert!(
        !guest.calls().iter().any(|c| c.starts_with("hosting")),
        "one notch"
    );
    assert!(guest_listed(&host).is_none(), "not shown until updated");
}

#[test]
fn a_guest_older_than_notcho_app_whose_plugin_cant_run_there_is_the_one_to_update() {
    let dir = TempDir::new().unwrap();
    let (_host_core, host, _host_handoff) = notcho_app(dir.path(), dir.path(), "1.1.0", true);
    host.wait_for("it hosts", |c| c == "hosting true");
    let (_guest_core, guest, _guest_handoff) = pomodoro(dir.path(), dir.path(), "1.0.0", "~1.0.0");
    let update = guest.wait_for("the update", |c| c.starts_with("handoff outdated "));
    assert_eq!(
        plain(&update),
        "handoff outdated update Pomodoro to share the notch: com.example.guest needs notcho ~1.0.0; this is notcho 1.1.0"
    );
    assert!(
        !host
            .calls()
            .iter()
            .any(|c| c.starts_with("handoff outdated"))
    );
}

#[test]
fn notcho_app_opened_after_a_standalone_app_takes_over_and_shows_its_plugin() {
    let dir = TempDir::new().unwrap();
    let (_app_core, app, app_handoff) = pomodoro(dir.path(), dir.path(), "1.2.0", "^1.0.0");
    app.wait_for("it hosts", |c| c == "hosting true");
    let (_notcho_core, notcho, _notcho_handoff) = notcho_app(dir.path(), dir.path(), "1.0.0", true);
    app.wait_for("it yields", |c| c == "hosting false");
    notcho.wait_for("notcho.app hosts", |c| c == "hosting true");
    notcho.wait_for("the standalone app's plugin runs here", |c| {
        c.contains("guest ran")
    });
    assert_eq!(guest_listed(&notcho).unwrap()["from"], "Pomodoro");
    // notcho.app quits: the standalone app draws again, its own plugin with it.
    drop(_notcho_handoff);
    let calls = || app.calls().iter().filter(|c| *c == "hosting true").count();
    app.wait_for("it hosts again", |_| calls() == 2);
    drop(app_handoff);
}

#[test]
fn a_standalone_app_that_quits_while_it_yields_to_notcho_app_never_elects_again() {
    let dir = TempDir::new().unwrap();
    let (_app_core, app, app_handoff) = pomodoro(dir.path(), dir.path(), "1.0.0", "^1.0.0");
    app.wait_for("it hosts", |c| c == "hosting true");
    let (notcho_core, notcho, _notcho_handoff) = notcho_app(dir.path(), dir.path(), "1.0.0", true);
    app.wait_for("it yields", |c| c == "hosting false");
    drop(app_handoff);
    notcho.wait_for("notcho.app hosts", |c| c == "hosting true");
    // Past the yield's grace: the app that quit hands nothing over.
    thread::sleep(Duration::from_millis(1500));
    synced(&notcho_core, &notcho, 69);
    assert!(guest_listed(&notcho).is_none());
}

#[test]
fn notcho_app_across_a_major_version_draws_nothing_and_says_which_app_to_update() {
    let dir = TempDir::new().unwrap();
    let (_app_core, app, app_handoff) = pomodoro(dir.path(), dir.path(), "1.2.0", "^1.0.0");
    app.wait_for("it hosts", |c| c == "hosting true");
    // A newer notcho.app joins so the older app updates; it waits, holding its plugins.
    let (notcho_core, notcho, notcho_handoff) = notcho_app(dir.path(), dir.path(), "2.0.0", true);
    let told = notcho.wait_for("why", |c| c.starts_with("handoff notice "));
    assert_eq!(
        plain(&told),
        "handoff notice Host isn't shown until Pomodoro is updated: notcho 2.0.0 can't share the notch with notcho 1.2.0"
    );
    let update = app.wait_for("the update", |c| c.starts_with("handoff outdated "));
    assert_eq!(
        plain(&update),
        "handoff outdated update Pomodoro to share the notch with Host: notcho 2.0.0 can't share the notch with notcho 1.2.0"
    );
    synced(&notcho_core, &notcho, 68);
    assert!(
        !notcho.calls().iter().any(|c| c.starts_with("hosting")),
        "one notch"
    );
    // The drawing app quits (or crashes): notcho.app takes over.
    drop(app_handoff);
    notcho.wait_for("it hosts", |c| c == "hosting true");
    drop(notcho_handoff);
    // An older notcho.app, beside a newer major's host, is the one to update, and says so.
    let (_new_core, new, _new_handoff) = pomodoro(dir.path(), dir.path(), "2.0.0", "^2.0.0");
    new.wait_for("it hosts", |c| c == "hosting true");
    let older = dir.path().join("older");
    let (_old_core, old, _old_handoff) = notcho_app(&older, dir.path(), "1.0.0", true);
    let update = old.wait_for("the update", |c| c.starts_with("handoff outdated "));
    assert_eq!(
        plain(&update),
        "handoff outdated update Host to share the notch: notcho 1.0.0 can't share the notch with notcho 2.0.0"
    );
}

#[test]
fn a_standalone_host_that_yields_holds_its_own_plugin_again() {
    let dir = TempDir::new().unwrap();
    let first = dir.path().join("first");
    let package = standalone(&first, "^1.0.0");
    let (first_core, first_host) = app_core(&first, "1.0.0", true);
    developer_mode(&first_core, &first_host, true);
    let _first_handoff = handoff(&first_core, dir.path(), "Old", Some(package), &first_host);
    first_host.wait_for("its plugin runs", |c| c.contains("guest ran"));
    let second = dir.path().join("second");
    let mut manifest = guest_manifest("^1.1.0");
    manifest["id"] = "com.example.newer".into();
    let path = second.join("Newer.notchoplugin");
    std::fs::create_dir_all(&second).unwrap();
    std::fs::write(&path, zipped(&manifest, GUEST_BUNDLE)).unwrap();
    let package = Package {
        manifest: manifest.to_string(),
        code: GUEST_BUNDLE.to_owned(),
        source_map: None,
        assets: BTreeMap::new(),
    };
    DirPluginFiles::new(second.join("plugins"))
        .replace("com.example.newer", &package)
        .unwrap();
    FileKvStore::new(second.join("registry.json"))
        .flush(&BTreeMap::from([(
            "com.example.newer".to_owned(),
            json!({ "enabled": true, "granted": ["storage"] }),
        )]))
        .unwrap();
    let (second_core, second_host) = app_core(&second, "1.1.0", true);
    developer_mode(&second_core, &second_host, true);
    let _second_handoff = handoff(
        &second_core,
        dir.path(),
        "Newer",
        Some(path.to_string_lossy().into_owned()),
        &second_host,
    );
    first_host.wait_for("it yields", |c| c == "hosting false");
    second_host.wait_for("the newer app hosts", |c| c == "hosting true");
    // The old host's own plugin now runs in the new host, from the old app.
    second_host.wait_for("the old app's plugin", |_| {
        guest_listed(&second_host).is_some_and(|p| p["from"] == json!("Old"))
    });
}

#[test]
fn a_development_build_hosts_its_own_plugin_while_another_app_hosts() {
    let dir = TempDir::new().unwrap();
    let (_host_core, host, _host_handoff) = host_app(dir.path(), dir.path(), true);
    let (_dev_core, dev, _dev_handoff) = development_build(&dir.path().join("dev"), dir.path());
    dev.wait_for("it draws its own notch", |c| c == "hosting true");
    dev.wait_for("its plugin runs in its own core", |c| {
        c.contains("guest ran")
    });
    synced(&_host_core, &host, 63);
    assert!(guest_listed(&host).is_none(), "nothing handed over");
}

#[test]
fn a_development_build_takes_no_part_so_another_app_hosts_beside_it() {
    let dir = TempDir::new().unwrap();
    let (_dev_core, dev, dev_handoff) = development_build(&dir.path().join("dev"), dir.path());
    dev.wait_for("its plugin runs", |c| c.contains("guest ran"));
    let folder = dir
        .path()
        .join(HandoffFolder::in_home_on(std::env::consts::OS));
    assert!(!folder.join("host.json").exists(), "it announces nothing");
    // Another app finds no host and takes the lock; the development build quitting changes nothing.
    let (_core, host, _handoff) = host_app(dir.path(), dir.path(), true);
    drop(dev_handoff);
    synced(&_core, &host, 64);
    assert!(!host.calls().contains(&"hosting false".to_owned()));
}

#[test]
fn a_standalone_app_whose_handoff_cannot_start_hosts_its_own_plugin_alone() {
    let dir = TempDir::new().unwrap();
    // No home folder (`getpwuid` failed), or a bundled package that can't be read.
    let unreadable = dir.path().join("missing.notchoplugin");
    let unreadable = Some(unreadable.to_string_lossy().into_owned());
    for (n, (home, package)) in [(None, None), (Some(dir.path()), unreadable)]
        .into_iter()
        .enumerate()
    {
        let data = dir.path().join(format!("app {n}"));
        let own = standalone(&data, "^1.0.0");
        let (core, host) = app_core(&data, "1.0.0", true);
        let homeless = home.is_none();
        let app = HandoffApp {
            name: "Pomodoro".to_owned(),
            bundle_id: "dev.example.Pomodoro".to_owned(),
            home: home.map(|h: &Path| h.to_string_lossy().into_owned()),
            package: package.or(Some(own)),
            development: false,
        };
        let Err(error) = Handoff::start(core.clone(), app, host.clone()) else {
            panic!("the handoff started");
        };
        // The app logs why.
        assert!(
            !homeless || format!("{error:?}").contains("no home folder"),
            "{error:?}"
        );
        host.wait_for("it draws its own notch", |c| c == "hosting true");
        host.wait_for("its core is no longer held", |c| c.contains("guest ran"));
    }
    // A runtime that isn't semver: it draws all the same.
    let (odd, odd_host) = app_core(&dir.path().join("odd"), "one", true);
    let app = HandoffApp {
        name: "Pomodoro".to_owned(),
        bundle_id: "dev.example.Pomodoro".to_owned(),
        home: Some(dir.path().to_string_lossy().into_owned()),
        package: None,
        development: false,
    };
    assert!(Handoff::start(odd, app, odd_host.clone()).is_err());
    odd_host.wait_for("it draws", |c| c == "hosting true");
}

#[test]
fn a_standalone_app_whose_shared_folder_cannot_be_used_hosts_alone_and_says_why() {
    let dir = TempDir::new().unwrap();
    // The shared folder's first part (`Library`, `AppData` or `.local`) is a file: it can't be made.
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let first = HandoffFolder::in_home_on(std::env::consts::OS)
        .split('/')
        .next()
        .unwrap();
    std::fs::write(home.join(first), "").unwrap();
    let data = dir.path().join("app");
    let package = standalone(&data, "^1.0.0");
    let (core, host) = app_core(&data, "1.0.0", true);
    let _handoff = handoff(&core, &home, "Pomodoro", Some(package), &host);
    let notice = host.wait_for("why", |c| c.starts_with("handoff notice "));
    assert!(
        notice.contains("the handoff channel didn't start"),
        "{notice}"
    );
    host.wait_for("it draws its own notch", |c| c == "hosting true");
    host.wait_for("its core is no longer held", |c| c.contains("guest ran"));
    // Its plugin, listed, registers with no client.
    synced(&core, &host, 65);
    let notices = host.calls();
    let notices = notices.iter().filter(|c| c.starts_with("handoff notice "));
    assert_eq!(notices.count(), 1, "told once");
}

#[test]
fn a_host_that_cannot_write_host_json_leaves_no_stale_record_and_says_so_once() {
    let folder = |home: &Path| home.join(HandoffFolder::in_home_on(std::env::consts::OS));
    // The last host's record stays where the new host can't write its own (the temporary file's
    // place is taken), or can't even be removed (a folder with something in it).
    let blocked: [fn(&Path); 2] = [
        |folder| {
            std::fs::write(folder.join("host.json"), "{}").unwrap();
            std::fs::create_dir(folder.join("host.json.tmp")).unwrap();
        },
        |folder| std::fs::create_dir_all(folder.join("host.json/inside")).unwrap(),
    ];
    for (i, block) in blocked.into_iter().enumerate() {
        let dir = TempDir::new().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(folder(&home)).unwrap();
        block(&folder(&home));
        let (core, host) = app_core(&dir.path().join("host"), "1.0.0", false);
        let _handoff = handoff(&core, &home, "Host", None, &host);
        let notice = host.wait_for("why", |c| c.starts_with("handoff notice "));
        assert!(
            notice.contains("the handoff channel didn't start"),
            "{notice}"
        );
        host.wait_for("it hosts all the same", |c| c == "hosting true");
        if i == 0 {
            assert!(
                !folder(&home).join("host.json").exists(),
                "the stale record is gone"
            );
        }
        synced(&core, &host, 66);
        let calls = host.calls();
        let notices = calls.iter().filter(|c| c.starts_with("handoff notice "));
        assert_eq!(notices.count(), 1, "told once");
    }
}

/// A raw guest connection to the host whose `host.json` is in `home`, past its `hello`.
fn raw_guest(home: &Path) -> DevSocket {
    let folder = home.join(HandoffFolder::in_home_on(std::env::consts::OS));
    let record: Json =
        serde_json::from_str(&std::fs::read_to_string(folder.join("host.json")).unwrap()).unwrap();
    let (mut socket, _) =
        tungstenite::connect(format!("ws://127.0.0.1:{}/handoff", record["port"])).unwrap();
    let nonce = "0".repeat(64);
    let proof = proof(record["token"].as_str().unwrap(), Side::Guest, &nonce);
    let hello = json!({ "v": 1, "type": "hello", "payload": { "versions": [1], "nonce": nonce, "proof": proof } });
    socket
        .send(tungstenite::Message::text(hello.to_string()))
        .unwrap();
    assert_eq!(answered(&mut socket)["type"], "hello");
    socket
}

fn raw_register(socket: &mut DevSocket, id: &str, package: Option<String>) {
    let mut manifest = guest_manifest("^1.0.0");
    manifest["id"] = id.into();
    let package = package.unwrap_or_else(|| {
        notcho_protocol::handoff::Register::encode(&zipped(&manifest, GUEST_BUNDLE))
    });
    let payload = json!({
        "package": package, "grants": ["storage"], "storage": {},
        "app": { "name": "Raw", "bundleId": "dev.example.raw" }, "runtime": "1.0.0", "abi": 1
    });
    let register = json!({ "v": 1, "type": "handoff.register", "payload": payload });
    socket
        .send(tungstenite::Message::text(register.to_string()))
        .unwrap();
}

fn notice_of(socket: &mut DevSocket) -> String {
    loop {
        let message = answered(socket);
        if message["type"] == "handoff.notice" {
            return message["payload"]["message"].as_str().unwrap().to_owned();
        }
    }
}

#[test]
fn the_host_refuses_a_bad_register_and_a_plugin_another_source_runs() {
    let dir = TempDir::new().unwrap();
    install_hello(&dir.path().join("host"));
    let (_core, host, _handoff) = host_app(dir.path(), dir.path(), true);
    let mut socket = raw_guest(dir.path());
    raw_register(&mut socket, GUEST, Some("not base64!".into()));
    assert!(notice_of(&mut socket).contains("its handoff message is invalid"));
    // A second notcho.app joining is told another one draws; a join that isn't valid, why.
    let join = |runtime: &str| {
        let payload = json!({ "app": { "name": "Other", "bundleId": "dev.example.other" }, "runtime": runtime, "abi": 1 });
        json!({ "v": 1, "type": "handoff.join", "payload": payload }).to_string()
    };
    socket.send(tungstenite::Message::text(join("x"))).unwrap();
    assert!(notice_of(&mut socket).contains("its handoff message is invalid"));
    socket
        .send(tungstenite::Message::text(join("1.0.0")))
        .unwrap();
    assert!(notice_of(&mut socket).contains("another notcho draws the notch"));
    raw_register(&mut socket, PLUGIN, None);
    let taken = notice_of(&mut socket);
    assert!(
        taken.contains("already runs here from") && taken.contains("Host"),
        "{taken}"
    );
    // A plugin its connection takes back goes while the connection stays.
    raw_register(&mut socket, "com.example.second", None);
    host.wait_for("the second runs here", |_| {
        reported_plugins(&host)
            .last()
            .is_some_and(|p| p.to_string().contains("com.example.second"))
    });
    let unregister = json!({ "v": 1, "type": "handoff.unregister", "payload": { "plugin": "com.example.second" } });
    socket
        .send(tungstenite::Message::text(unregister.to_string()))
        .unwrap();
    host.wait_for("the second is gone", |_| {
        reported_plugins(&host)
            .last()
            .is_some_and(|p| !p.to_string().contains("com.example.second"))
    });
    raw_register(&mut socket, GUEST, None);
    host.wait_for("the guest's plugin runs here", |c| c.contains("guest ran"));
    let mut other = raw_guest(dir.path());
    raw_register(&mut other, GUEST, None);
    assert!(notice_of(&mut other).contains("from \u{2068}Raw\u{2069}"));
    // Grants for a plugin another connection registered change nothing.
    let grants =
        json!({ "v": 1, "type": "handoff.grants", "payload": { "plugin": GUEST, "granted": [] } });
    other
        .send(tungstenite::Message::text(grants.to_string()))
        .unwrap();
    let unregister =
        json!({ "v": 1, "type": "handoff.unregister", "payload": { "plugin": GUEST } });
    other
        .send(tungstenite::Message::text(unregister.to_string()))
        .unwrap();
    synced(&_core, &host, 62);
    assert_eq!(guest_listed(&host).unwrap()["granted"], json!(["storage"]));
    // The guest's own grants apply, held to what it declares.
    let grants = json!({ "v": 1, "type": "handoff.grants", "payload": { "plugin": GUEST, "granted": ["storage", "clipboard.read"] } });
    socket
        .send(tungstenite::Message::text(grants.to_string()))
        .unwrap();
    // Its connection drops without an unregister: its plugin goes all the same.
    drop(socket);
    host.wait_for("it is gone", |_| {
        guest_listed(&host).is_none() && !reported_plugins(&host).is_empty()
    });
}

#[test]
fn a_handoff_of_a_package_that_cannot_be_read_or_a_runtime_that_isnt_semver_is_refused() {
    let dir = TempDir::new().unwrap();
    let (core, host) = started(dir.path());
    let app = |package: Option<String>| HandoffApp {
        name: "Pomodoro".to_owned(),
        bundle_id: "dev.example.pomodoro".to_owned(),
        home: Some(dir.path().to_string_lossy().into_owned()),
        package,
        development: false,
    };
    let missing = dir
        .path()
        .join("missing.notchoplugin")
        .to_string_lossy()
        .into_owned();
    assert!(Handoff::start(core.clone(), app(Some(missing)), host.clone()).is_err());
    let not_zip = dir.path().join("bad.notchoplugin");
    std::fs::write(&not_zip, b"not a zip").unwrap();
    let not_zip = not_zip.to_string_lossy().into_owned();
    assert!(Handoff::start(core.clone(), app(Some(not_zip)), host.clone()).is_err());
    let bad_manifest = dir.path().join("manifest.notchoplugin");
    std::fs::write(&bad_manifest, zipped(&json!({ "id": "x" }), "")).unwrap();
    let bad_manifest = bad_manifest.to_string_lossy().into_owned();
    assert!(Handoff::start(core, app(Some(bad_manifest)), host.clone()).is_err());
    let (odd, odd_host) = app_core(&dir.path().join("odd"), "one", false);
    assert!(matches!(
        Handoff::start(odd, app(None), odd_host),
        Err(CoreError::InvalidConfig { .. })
    ));
}

#[test]
fn a_host_whose_record_cannot_be_written_hosts_its_own_plugins_and_says_why() {
    let dir = TempDir::new().unwrap();
    let folder = dir
        .path()
        .join(HandoffFolder::in_home_on(std::env::consts::OS));
    // `host.json` can't be replaced by a file.
    std::fs::create_dir_all(folder.join("host.json")).unwrap();
    let (core, host) = app_core(&dir.path().join("host"), "1.0.0", false);
    let _handoff = handoff(&core, dir.path(), "Host", None, &host);
    let notice = host.wait_for("why", |c| c.starts_with("handoff notice "));
    assert!(
        notice.contains("the handoff channel didn't start"),
        "{notice}"
    );
    host.wait_for("it hosts all the same", |c| c == "hosting true");
}

/// A host that only says which apps registered.
struct Registers(Mutex<Sender<String>>);

impl Host for Registers {
    fn register(&self, _: u64, register: Register, _: Option<PublicKey>) {
        _ = self.0.lock().unwrap().send(register.app.name);
    }
    fn unregister(&self, _: u64, _: String) {}
    fn grants(&self, _: u64, _: Grants) {}
    fn join(&self, _: u64, _: Join) {}
    fn disconnected(&self, _: u64) {}
}

#[test]
fn an_app_that_reaches_no_host_draws_its_own_and_says_why_until_it_reaches_one() {
    let dir = TempDir::new().unwrap();
    // Another app holds the lock and never says where it is: a stuck election, or an app that
    // isn't this notcho's.
    let folder = HandoffFolder::in_home(dir.path());
    let lock = folder.try_lock().unwrap().unwrap();
    let (core, app, _handoff) = pomodoro(dir.path(), dir.path(), "1.0.0", "^1.0.0");
    let told = app.wait_for("why", |c| c.starts_with("handoff notice "));
    assert_eq!(
        plain(&told),
        "handoff notice notcho can't reach the app that shares the notch, so this app draws its own until it can; it keeps trying"
    );
    app.wait_for("it draws", |c| c == "hosting true");
    app.wait_for("its own plugin runs", |c| c.contains("guest ran"));
    // The host answers after all: the app is its guest again, its plugin handed over and its notch
    // no longer drawn.
    let (sender, registered) = mpsc::channel();
    let token = "ab".repeat(32);
    let server = Server::start(&token, Arc::new(Registers(Mutex::new(sender)))).unwrap();
    let record = HostRecord {
        port: server.port(),
        token,
        runtime: "1.0.0".into(),
        abi: 1,
        bundle_id: "dev.example.stuck".into(),
        pid: 1,
    };
    folder.write_record(&lock, &record).unwrap();
    let from = registered.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(from, "Pomodoro");
    app.wait_for("it no longer draws", |c| c == "hosting false");
    synced(&core, &app, 70);
    let told = app.calls();
    let notices = told.iter().filter(|c| c.starts_with("handoff notice "));
    assert_eq!(notices.count(), 1, "told once: {told:?}");
}

#[test]
fn an_app_prompts_to_update_once_per_launch_for_each_app_and_version() {
    let dir = TempDir::new().unwrap();
    let (host_core, host, _host_handoff) = host_app(dir.path(), dir.path(), true);
    let prompts = || {
        host.calls()
            .iter()
            .filter(|c| c.starts_with("handoff outdated "))
            .count()
    };
    // The same guest registers twice (it reconnects, or starts again): prompted once.
    for _ in 0..2 {
        let (_core, guest, handoff) = pomodoro(dir.path(), dir.path(), "1.1.0", "^1.1.0");
        guest.wait_for("why", |c| c.starts_with("handoff notice "));
        drop(handoff);
    }
    synced(&host_core, &host, 71);
    assert_eq!(prompts(), 1);
    // A newer version of it prompts again.
    let (_core, guest, _handoff) = pomodoro(dir.path(), dir.path(), "1.2.0", "^1.2.0");
    guest.wait_for("why", |c| c.starts_with("handoff notice "));
    host.wait_for("the new prompt", |_| prompts() == 2);
}
