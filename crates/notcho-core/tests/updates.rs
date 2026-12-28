//! Update feeds through the core (ADR 0031's amendment, spec §13.6): the checks a minute after
//! launch, daily and on demand, the feed's trust, the download and the update prompt it ends in.
//! The network is the in-memory client; answers are handed back as the actor would.

use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use notcho_core::actor::{Input, Logic};
use notcho_core::catalog::{
    Block, CATALOG_LIMIT, Listing, REVOCATIONS_LIMIT, RevocationList, block, sign_catalog, unblock,
};
use notcho_core::clock::VirtualClock;
use notcho_core::driver::Driver;
use notcho_core::feed::{FEED_LIMIT, FeedFile, Release, sign_feed};
use notcho_core::host::{HostCall, RecordingHost, Severity, Url};
use notcho_core::installer::{Installer, MemoryPluginFiles, PROMPT_TIMEOUT, PluginFiles};
use notcho_core::kv::{Entries, KvError, KvStore, MemoryKvStore};
use notcho_core::license::{Licenses, revoke_license};
use notcho_core::lifecycle::Lifecycle;
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::manager::{HostContext, Manager};
use notcho_core::network::{HttpError, HttpRequest, HttpResponse, MemoryHttpClient};
use notcho_core::package::{Package, read_package_file_and_signature};
use notcho_core::permissions::Permissions;
use notcho_core::presentation::Sequence;
use notcho_core::registry::Registry;
use notcho_core::sandbox::FakeEngine;
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::services::settings::SettingsService;
use notcho_core::settings::MemorySettingsRepo;
use notcho_core::signature::{DeveloperKey, hash, revoke, sign};
use notcho_core::store::{StoreAction, StoreError, StoreState};
use notcho_core::updates::{
    Answer, CHECK_EVERY, DOWNLOAD_TIMEOUT, FEED_TIMEOUT, FIRST_CHECK, MARKET_URL, MARKET_VAR,
    MAX_REDIRECTS, Updates,
};
use notcho_protocol::bridge::{Environment, Platform, Preferences};
use notcho_protocol::event::HostEvent;
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect};
use notcho_protocol::permission::{PermissionDecision, PermissionRequest};
use notcho_protocol::state::PublicState;
use serde_json::{Value as Json, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const A: &str = "com.example.a";
const B: &str = "com.example.b";
const FEED: &str = "https://example.com/a/feed.json";
const MARKET: &str = "market.notchonotcho.dev";
/// When the test feeds expire: a day after the rig's clock starts, at 1970.
const EXPIRES: u64 = 86_400;

fn key(n: u8) -> DeveloperKey {
    DeveloperKey::from_seed([n; 32])
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn manifest(id: &str, version: &str, feed: Option<&str>) -> Json {
    let mut manifest = json!({
        "schemaVersion": 1, "id": id, "name": "Test", "version": version,
        "category": "widget", "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" }, "build": { "sdk": "1.0.0", "abi": 1 }
    });
    if let Some(feed) = feed {
        manifest["updates"] = json!(feed);
    }
    manifest
}

/// `manifest`'s package, signed by key `n` unless `None`.
fn zip(manifest: &Json, signer: Option<u8>) -> Vec<u8> {
    let entries = |extra: Option<String>| {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let mut files = vec![
            ("notcho.json", manifest.to_string()),
            ("index.js", "export default {}".to_owned()),
        ];
        files.extend(extra.map(|sig| ("notcho.sig", sig)));
        for (name, data) in files {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    };
    let unsigned = entries(None);
    let Some(n) = signer else { return unsigned };
    let (package, _) = read_package_file_and_signature(&mut Cursor::new(unsigned)).unwrap();
    let id = manifest["id"].as_str().unwrap();
    let version = manifest["version"].as_str().unwrap();
    entries(Some(sign(&package, id, version, &key(n)).to_json()))
}

fn release(version: &str, bytes: &[u8]) -> Release {
    Release {
        version: version.to_owned(),
        notcho: "^1.0.0".to_owned(),
        url: format!("https://example.com/a/{version}.notchoplugin"),
        sha256: hash(bytes),
        size: bytes.len() as u64,
    }
}

fn ok(body: impl Into<Vec<u8>>) -> Result<HttpResponse, HttpError> {
    Ok(HttpResponse {
        status: 200,
        headers: Vec::new(),
        body: body.into(),
    })
}

fn redirect(to: &str) -> Result<HttpResponse, HttpError> {
    Ok(HttpResponse {
        status: 302,
        headers: vec![("Location".into(), to.into())],
        body: Vec::new(),
    })
}

fn laptop() -> DisplayInfo {
    let bounds = Rect::new(0.0, 0.0, 1512.0, 982.0).unwrap();
    let notch = Rect::new(653.0, 0.0, 206.0, 32.0).unwrap();
    DisplayInfo::new(
        DisplayId::new("laptop").unwrap(),
        bounds,
        2.0,
        Some(notch),
        37.0,
        true,
    )
    .unwrap()
}

/// The registry's store, which fails to save while `unwritable`.
#[derive(Default)]
struct Store {
    inner: MemoryKvStore,
    unwritable: AtomicBool,
    saves: AtomicUsize,
}

impl KvStore for Store {
    fn load(&self) -> Result<Entries, KvError> {
        self.inner.load()
    }

    fn flush(&self, entries: &Entries) -> Result<(), KvError> {
        if self.unwritable.load(Ordering::Relaxed) {
            return Err(KvError::Io(std::io::ErrorKind::PermissionDenied.into()));
        }
        self.saves.fetch_add(1, Ordering::Relaxed);
        self.inner.flush(entries)
    }
}

struct Rig {
    store: Arc<Store>,
    driver: Driver,
    client: Arc<MemoryHttpClient>,
    answers: Arc<Mutex<Vec<Answer>>>,
    clock: Arc<VirtualClock>,
    timers: Arc<ClockScheduler>,
    logger: Arc<CapturingLogger>,
    host: Arc<RecordingHost>,
    /// What the core's answers to checks and their answers asked of hosts.
    calls: Vec<HostCall>,
}

/// Each installed plugin: its manifest and the key it is pinned to (`None`: installed unsigned).
type Installed<'a> = &'a [(Json, Option<u8>)];

fn rig(installed: Installed) -> Rig {
    rig_with(installed, false, true)
}

fn rig_held(installed: Installed, held: bool) -> Rig {
    rig_with(installed, held, true)
}

/// A rig whose core is `held` as a guest app's, and checks feeds only when `wired`.
fn rig_with(installed: Installed, held: bool, wired: bool) -> Rig {
    rig_blocking(installed, held, wired, &[])
}

/// `rig_with` whose registry keeps the marketplaces' `blocks`.
fn rig_blocking(installed: Installed, held: bool, wired: bool, blocks: &[Block]) -> Rig {
    rig_full(installed, held, wired, blocks, None)
}

/// `rig_blocking` that knows the marketplace at `market`: key 9 its marketplace key, key 8 its
/// license key, and its revocation list fetched with the checks.
fn rig_full(
    installed: Installed,
    held: bool,
    wired: bool,
    blocks: &[Block],
    market: Option<&str>,
) -> Rig {
    rig_keyed(installed, held, wired, blocks, market, market.is_some())
}

/// `rig_full` whose installer knows the marketplace's keys only when `keyed`.
fn rig_keyed(
    installed: Installed,
    held: bool,
    wired: bool,
    blocks: &[Block],
    market: Option<&str>,
    keyed: bool,
) -> Rig {
    let files = Arc::new(MemoryPluginFiles::default());
    let mut stored = Entries::new();
    if !blocks.is_empty() {
        stored.insert("#blocks".to_owned(), serde_json::to_value(blocks).unwrap());
    }
    for (manifest, pinned) in installed {
        let id = manifest["id"].as_str().unwrap();
        let package = Package {
            manifest: manifest.to_string(),
            code: "export default {}".to_owned(),
            source_map: None,
            assets: BTreeMap::new(),
        };
        files.replace(id, &package).unwrap();
        let developer = pinned.map(|n| key(n).public().to_string());
        stored.insert(
            id.to_owned(),
            json!({ "enabled": false, "granted": [], "developer": developer }),
        );
    }
    let store = Arc::new(Store::default());
    store.flush(&stored).unwrap();
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let timers = Arc::new(ClockScheduler::new(clock.clone()));
    let logger = Arc::new(CapturingLogger::new(Level::Debug));
    let host = Arc::new(RecordingHost::new());
    let mut permissions = Permissions::default();
    let registry = Registry::load(store.clone(), &*files, &*logger, &mut permissions).unwrap();
    let lifecycle = Lifecycle::new(
        Arc::new(FakeEngine::new([])),
        Arc::new(|_| {}),
        clock.clone(),
        logger.clone(),
    );
    let context = HostContext {
        platform: Platform::Macos,
        environment: Environment::Test,
        preferences: Preferences::default(),
        features: Vec::new(),
        state: PublicState::Compact,
        display: laptop(),
    };
    let client = Arc::new(MemoryHttpClient::default());
    let answers = Arc::new(Mutex::new(Vec::new()));
    let post = {
        let answers = answers.clone();
        Arc::new(move |answer| lock(&answers).push(answer))
    };
    let mut updates = Updates::new(client.clone(), post, Arc::new(AtomicU64::new(0)));
    let mut installer = Installer::new("1.0.0", host.clone(), files.clone());
    if let Some(market) = market {
        updates = updates.with_market(market);
    }
    if keyed {
        installer = installer.with_marketplaces(vec![(MARKET.to_owned(), key(9).public())]);
    }
    let mut manager = Manager::new(
        files,
        registry,
        installer,
        lifecycle,
        context,
        logger.clone(),
    );
    if market.is_some() {
        manager = manager.with_licenses(Licenses {
            device: Arc::new(key(5)),
            clock: clock.clone(),
            keys: BTreeMap::from([(MARKET.to_owned(), vec![key(8).public()])]),
        });
    }
    if wired {
        manager = manager.with_updates(updates);
    }
    manager.hold(held, &mut permissions, &*timers);
    let settings = SettingsService::load(Arc::new(MemorySettingsRepo::default()), host.clone());
    let driver = Driver::new(
        manager,
        permissions,
        settings,
        clock.clone(),
        logger.clone(),
        &*timers,
        Sequence::default(),
    );
    Rig {
        store,
        driver,
        client,
        answers,
        clock,
        timers,
        logger,
        host,
        calls: Vec::new(),
    }
}

impl Rig {
    fn requests(&self) -> Vec<HttpRequest> {
        self.client.requests()
    }

    fn urls(&self) -> Vec<String> {
        self.requests().iter().map(|r| r.url.to_string()).collect()
    }

    /// Answers request `index` and hands the answer to the core, as the actor would.
    fn respond(&mut self, index: usize, result: Result<HttpResponse, HttpError>) {
        assert!(self.client.respond(index, result), "request {index} waits");
        let answers: Vec<_> = lock(&self.answers).drain(..).collect();
        for answer in answers {
            let calls = self.driver.updated(answer, &*self.timers);
            self.calls.extend(calls);
        }
    }

    /// Checks for updates now, as the host's Check for Plugin Updates… does.
    fn check(&mut self) {
        let calls = self.driver.check_updates(&*self.timers);
        self.calls.extend(calls);
    }

    /// The notices hosts were asked to show, as `(severity, text)`.
    fn notices(&self) -> Vec<(Severity, String)> {
        self.calls
            .iter()
            .filter_map(|call| match call {
                HostCall::Notify(notice) => Some((
                    notice.severity,
                    notice.message.replace(['\u{2068}', '\u{2069}'], ""),
                )),
                _ => None,
            })
            .collect()
    }

    fn advance(&mut self, by: Duration) {
        self.clock.advance(by);
        let mut due = Vec::new();
        self.timers.fire_due(&mut |id| due.push(id));
        for id in due {
            let calls = self.driver.handle(Input::Timer(id), &*self.timers);
            self.calls.extend(calls);
        }
    }

    fn prompts(&self) -> Vec<PermissionRequest> {
        self.host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::Prompt(request) => Some(request),
                _ => None,
            })
            .collect()
    }

    fn warnings(&self) -> Vec<String> {
        self.logger
            .records()
            .into_iter()
            .filter(|r| r.level == Level::Warn)
            .map(|r| r.message.replace(['\u{2068}', '\u{2069}'], ""))
            .collect()
    }

    fn cancel(&mut self, request: &PermissionRequest) {
        let cancelled = HostEvent::PermissionCancelled {
            request_id: request.id,
        };
        self.driver.handle(Input::Host(cancelled), &*self.timers);
    }

    fn declined(&self, plugin: &str) -> Option<String> {
        let entry = self.driver.manager().registry().get(plugin);
        entry.and_then(|entry| entry.declined.clone())
    }

    fn installed(&self, plugin: &str) -> Option<String> {
        self.driver
            .manager()
            .installed_version(plugin)
            .map(ToString::to_string)
    }
}

/// `A` 1.0.0 with a feed, pinned to key 1, and `B` without one.
fn pinned() -> Rig {
    rig(&[
        (manifest(A, "1.0.0", Some(FEED)), Some(1)),
        (manifest(B, "1.0.0", None), Some(1)),
    ])
}

fn feed_of(versions: &[Release], n: u8) -> Vec<u8> {
    sign_feed(A, versions, EXPIRES, &key(n))
        .to_json()
        .into_bytes()
}

#[test]
fn the_first_check_runs_a_minute_after_launch_then_daily() {
    let mut rig = pinned();
    rig.advance(FIRST_CHECK - Duration::from_millis(1));
    assert!(rig.requests().is_empty(), "not before a minute");
    rig.advance(Duration::from_millis(1));
    let requests = rig.requests();
    assert_eq!(rig.urls(), [FEED], "only the plugin with a feed");
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].timeout, FEED_TIMEOUT);
    assert_eq!(requests[0].max_body, FEED_LIMIT);
    assert!(requests[0].headers.is_empty() && requests[0].body.is_empty());

    rig.respond(0, Err(HttpError::TimedOut));
    rig.advance(CHECK_EVERY - Duration::from_millis(1));
    assert_eq!(rig.requests().len(), 1);
    rig.advance(Duration::from_millis(1));
    assert_eq!(rig.urls(), [FEED, FEED], "again a day later");
}

#[test]
fn a_check_on_demand_skips_a_plugin_still_being_checked() {
    let mut rig = pinned();
    rig.check();
    rig.check();
    assert_eq!(rig.urls(), [FEED]);
    rig.respond(0, Err(HttpError::Failed("refused".into())));
    rig.check();
    assert_eq!(rig.urls(), [FEED, FEED], "checked again once answered");
}

#[test]
fn a_guest_app_s_core_checks_nothing() {
    let mut rig = rig_held(&[(manifest(A, "1.0.0", Some(FEED)), Some(1))], true);
    rig.check();
    rig.advance(FIRST_CHECK);
    assert!(rig.requests().is_empty());
}

/// An answer to another core's check.
fn stray_answer() -> Answer {
    let mut other = pinned();
    other.check();
    assert!(other.client.respond(0, ok(Vec::new())));
    lock(&other.answers).pop().unwrap()
}

#[test]
fn a_core_ignores_answers_it_didn_t_ask_for_and_without_updates_checks_nothing() {
    // A rebuilt core, say, gets its predecessor's answer.
    let mut rig = pinned();
    assert!(rig.driver.updated(stray_answer(), &*rig.timers).is_empty());
    assert!(rig.requests().is_empty() && rig.warnings().is_empty());

    let mut unwired = rig_with(&[(manifest(A, "1.0.0", Some(FEED)), Some(1))], false, false);
    unwired.check();
    unwired.advance(FIRST_CHECK);
    assert!(
        unwired
            .driver
            .updated(stray_answer(), &*unwired.timers)
            .is_empty()
    );
    assert!(unwired.requests().is_empty() && unwired.warnings().is_empty());
}

/// Checks `rig` and answers the feed with `feed`.
fn checked(rig: &mut Rig, feed: Vec<u8>) {
    rig.check();
    rig.respond(0, ok(feed));
}

#[test]
fn a_newer_version_is_downloaded_with_its_own_cap_and_installed_through_the_prompt() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    let newer = release("1.1.0", &package);
    checked(
        &mut rig,
        feed_of(&[release("0.9.0", &package), newer.clone()], 1),
    );
    let download = &rig.requests()[1];
    assert_eq!(download.url.as_str(), newer.url);
    assert_eq!(download.max_body, package.len());
    assert_eq!(download.timeout, DOWNLOAD_TIMEOUT);
    assert!(
        rig.prompts().is_empty(),
        "nothing asked before the download"
    );

    rig.respond(1, ok(package));
    let prompts = rig.prompts();
    assert_eq!(prompts.len(), 1, "{:?}", rig.warnings());
    let request = &prompts[0];
    assert_eq!(request.version, "1.1.0");
    assert_eq!(request.replaces.as_ref().unwrap().version, "1.0.0");
    assert_eq!(
        request.signer.as_ref().unwrap().fingerprint,
        key(1).public().fingerprint()
    );
    assert_eq!(rig.installed(A).as_deref(), Some("1.0.0"), "until approved");
    rig.check();
    assert_eq!(rig.requests().len(), 2, "not checked while asking");

    let decision = PermissionDecision {
        request_id: request.id,
        granted: Vec::new(),
    };
    rig.driver.handle(
        Input::Host(HostEvent::PermissionDecision(decision)),
        &*rig.timers,
    );
    assert_eq!(rig.installed(A).as_deref(), Some("1.1.0"));
}

/// Checks `rig` again and answers the feed, request `index`, with `feed`.
fn checked_again(rig: &mut Rig, index: usize, feed: Vec<u8>) {
    rig.check();
    rig.respond(index, ok(feed));
}

#[test]
fn a_declined_update_isn_t_offered_again_until_a_newer_version_appears() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    let feed = feed_of(&[release("1.1.0", &package)], 1);
    checked(&mut rig, feed.clone());
    rig.respond(1, ok(package.clone()));
    rig.cancel(&rig.prompts()[0]);
    assert_eq!(rig.declined(A).as_deref(), Some("1.1.0"), "remembered");

    checked_again(&mut rig, 2, feed);
    assert_eq!(rig.requests().len(), 3, "1.1.0 isn't downloaded again");
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());

    let newer = zip(&manifest(A, "1.2.0", Some(FEED)), Some(1));
    let both = [release("1.1.0", &package), release("1.2.0", &newer)];
    checked_again(&mut rig, 3, feed_of(&both, 1));
    assert_eq!(rig.urls()[4], both[1].url, "a newer one is");
    rig.respond(4, ok(newer));
    assert_eq!(rig.prompts()[1].version, "1.2.0");
}

#[test]
fn a_declined_version_is_kept_in_the_registry_across_launches() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    checked(&mut rig, feed_of(&[release("1.1.0", &package)], 1));
    rig.respond(1, ok(package));
    rig.cancel(&rig.prompts()[0]);
    let stored = rig.driver.manager().registry().get(A).unwrap();
    let json = serde_json::to_value(stored).unwrap();
    assert_eq!(json["declined"], "1.1.0");
    let read: notcho_core::registry::Entry = serde_json::from_value(json!({
        "enabled": true, "granted": []
    }))
    .unwrap();
    assert_eq!(read.declined, None, "an entry from before reads");
}

#[test]
fn a_declined_version_the_registry_can_t_save_is_logged() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    checked(&mut rig, feed_of(&[release("1.1.0", &package)], 1));
    rig.respond(1, ok(package));
    rig.store.unwritable.store(true, Ordering::Relaxed);
    rig.cancel(&rig.prompts()[0]);
    assert_eq!(rig.declined(A), None);
    assert!(
        rig.warnings()[0].starts_with("declined update not remembered: "),
        "{:?}",
        rig.warnings()
    );
}

#[test]
fn an_update_left_unanswered_is_offered_again() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    let feed = feed_of(&[release("1.1.0", &package)], 1);
    checked(&mut rig, feed.clone());
    rig.respond(1, ok(package));
    rig.advance(PROMPT_TIMEOUT);
    assert_eq!(rig.declined(A), None, "not answered, not declined");
    checked_again(&mut rig, 2, feed);
    assert_eq!(rig.requests().len(), 4, "downloaded again");
}

#[test]
fn declining_another_install_of_the_plugin_doesn_t_decline_the_feed_s() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    rig.check();
    // The user opens another package of it while the check runs.
    let manual = zip(&manifest(A, "1.0.5", Some(FEED)), Some(1));
    rig.driver.install(&mut &*manual, &*rig.timers).unwrap();
    rig.respond(0, ok(feed_of(&[release("1.1.0", &package)], 1)));
    rig.respond(1, ok(package));
    assert_eq!(rig.prompts().len(), 1, "the feed's waits behind it");
    rig.cancel(&rig.prompts()[0]);
    assert_eq!(rig.declined(A), None);
    let feed_prompt = rig.prompts()[1].clone();
    assert_eq!(feed_prompt.version, "1.1.0");
    rig.cancel(&feed_prompt);
    assert_eq!(rig.declined(A).as_deref(), Some("1.1.0"));
}

#[test]
fn approving_another_install_of_the_plugin_leaves_the_feed_s_offer_open() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    rig.check();
    let manual = zip(&manifest(A, "1.0.5", Some(FEED)), Some(1));
    rig.driver.install(&mut &*manual, &*rig.timers).unwrap();
    rig.respond(0, ok(feed_of(&[release("1.1.0", &package)], 1)));
    rig.respond(1, ok(package));
    let decision = PermissionDecision {
        request_id: rig.prompts()[0].id,
        granted: Vec::new(),
    };
    rig.driver.handle(
        Input::Host(HostEvent::PermissionDecision(decision)),
        &*rig.timers,
    );
    assert_eq!(rig.installed(A).as_deref(), Some("1.0.5"));
    rig.cancel(&rig.prompts()[1].clone());
    assert_eq!(
        rig.declined(A).as_deref(),
        Some("1.1.0"),
        "the feed's still"
    );
}

/// Opens `package` as the user would, and cancels its prompt.
fn cancel_manual(rig: &mut Rig, package: &[u8]) {
    rig.driver.install(&mut &*package, &*rig.timers).unwrap();
    let prompt = rig.prompts().pop().unwrap();
    rig.cancel(&prompt);
}

#[test]
fn a_feed_s_offer_answered_by_an_approval_or_an_uninstall_declines_nothing_later() {
    // Approved: a later manual install of that version, cancelled, isn't the feed's.
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    checked(&mut rig, feed_of(&[release("1.1.0", &package)], 1));
    rig.respond(1, ok(package.clone()));
    let decision = PermissionDecision {
        request_id: rig.prompts()[0].id,
        granted: Vec::new(),
    };
    rig.driver.handle(
        Input::Host(HostEvent::PermissionDecision(decision)),
        &*rig.timers,
    );
    assert_eq!(rig.installed(A).as_deref(), Some("1.1.0"));
    cancel_manual(&mut rig, &package);
    assert_eq!(rig.declined(A), None);

    // Uninstalled while asked: installed again by hand and cancelled, nothing is declined.
    let mut rig = pinned();
    checked(&mut rig, feed_of(&[release("1.1.0", &package)], 1));
    rig.respond(1, ok(package.clone()));
    rig.driver.uninstall(A, &*rig.timers).unwrap();
    let first = zip(&manifest(A, "1.0.0", Some(FEED)), Some(1));
    rig.driver.install(&mut &*first, &*rig.timers).unwrap();
    let decision = PermissionDecision {
        request_id: rig.prompts().pop().unwrap().id,
        granted: Vec::new(),
    };
    rig.driver.handle(
        Input::Host(HostEvent::PermissionDecision(decision)),
        &*rig.timers,
    );
    cancel_manual(&mut rig, &package);
    assert_eq!(rig.declined(A), None);
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn a_plugin_installed_unsigned_takes_a_signed_update_from_its_feed() {
    let mut rig = rig(&[(manifest(A, "1.0.0", Some(FEED)), None)]);
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(2));
    checked(&mut rig, feed_of(&[release("1.1.0", &package)], 2));
    rig.respond(1, ok(package));
    let signer = rig.prompts()[0].signer.clone().unwrap();
    assert!(signer.newly_signed);
}

#[test]
fn nothing_is_downloaded_when_no_newer_version_runs_here() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.0.0", None), Some(1));
    let mut later = release("2.0.0", &package);
    later.notcho = "^2.0.0".into();
    checked(&mut rig, feed_of(&[release("1.0.0", &package), later], 1));
    assert_eq!(rig.requests().len(), 1);
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn a_blocked_version_is_skipped_for_the_newest_one_not_blocked() {
    let installed = [
        (manifest(A, "1.0.0", Some(FEED)), Some(1)),
        (manifest(B, "1.0.0", None), Some(1)),
    ];
    let blocked = [block(&key(9), A, ">=1.2.0", "malware", 0)];
    let mut rig = rig_blocking(&installed, false, true, &blocked);
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    let allowed = release("1.1.0", &package);
    let newest = release("1.2.0", &package);
    checked(&mut rig, feed_of(&[allowed.clone(), newest.clone()], 1));
    assert_eq!(rig.urls()[1], allowed.url);

    // Only blocked versions above the installed one: nothing is downloaded.
    let mut rig = rig_blocking(&installed, false, true, &blocked);
    checked(&mut rig, feed_of(&[newest], 1));
    assert_eq!(rig.requests().len(), 1);
}

#[test]
fn a_failed_check_is_logged_and_changes_nothing() {
    let cases: [(Result<HttpResponse, HttpError>, &str); 4] = [
        (
            Err(HttpError::TimedOut),
            "not updated from its feed: https://example.com/a/feed.json couldn't be fetched: the request timed out",
        ),
        (
            Ok(HttpResponse {
                status: 404,
                headers: Vec::new(),
                body: Vec::new(),
            }),
            "not updated from its feed: https://example.com/a/feed.json answered HTTP 404",
        ),
        (
            ok(feed_of(&[], 2)),
            "not updated from its feed: the update feed isn't trusted",
        ),
        (
            ok(b"{}".to_vec()),
            "not updated from its feed: the update feed is not valid",
        ),
    ];
    for (answer, logged) in cases {
        let mut rig = pinned();
        rig.check();
        rig.respond(0, answer);
        assert_eq!(rig.requests().len(), 1);
        let warnings = rig.warnings();
        assert!(
            warnings.iter().any(|w| w.starts_with(logged)),
            "{warnings:?}"
        );
        assert_eq!(rig.installed(A).as_deref(), Some("1.0.0"));
    }
}

#[test]
fn an_expired_feed_is_logged_and_nothing_is_downloaded() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    rig.clock
        .set_wall(SystemTime::UNIX_EPOCH + Duration::from_secs(EXPIRES));
    checked(&mut rig, feed_of(&[release("1.1.0", &package)], 1));
    assert_eq!(rig.requests().len(), 1, "no download");
    assert!(
        rig.warnings()[0].contains("the update feed expired at 86400"),
        "{:?}",
        rig.warnings()
    );
}

#[test]
fn redirects_are_followed_to_https_only_and_only_so_far() {
    let mut rig = pinned();
    rig.check();
    rig.respond(0, redirect("/a/moved.json"));
    assert_eq!(rig.urls()[1], "https://example.com/a/moved.json");
    assert_eq!(rig.requests()[1].max_body, FEED_LIMIT, "still a feed");
    for hop in 1..=MAX_REDIRECTS {
        rig.respond(hop, redirect(&format!("https://cdn.example/{hop}")));
    }
    assert_eq!(rig.requests().len(), MAX_REDIRECTS + 1);
    assert!(rig.warnings()[0].contains("redirects more than 5 times"));

    for bad in [
        redirect("http://example.com/feed.json"),
        Ok(HttpResponse {
            status: 301,
            headers: Vec::new(),
            body: Vec::new(),
        }),
    ] {
        let mut rig = pinned();
        rig.check();
        rig.respond(0, bad);
        assert_eq!(rig.requests().len(), 1);
        assert!(rig.warnings()[0].contains("or not to an https URL"));
    }
}

#[test]
fn a_feed_s_revocations_reach_the_registry_before_its_signature_is_trusted() {
    let mut rig = pinned();
    let mut file = sign_feed(A, &[], EXPIRES, &key(1));
    file.revocations = vec![
        revoke(&key(1), &key(1).public()),
        revoke(&key(3), &key(4).public()),
    ];
    checked(&mut rig, file.to_json().into_bytes());
    let registry = rig.driver.manager().registry();
    assert_eq!(
        registry.revoked(),
        [key(1).public()],
        "the forged one is dropped"
    );
    assert!(
        rig.warnings()[0].contains("was revoked"),
        "{:?}",
        rig.warnings()
    );
}

#[test]
fn a_download_that_doesn_t_match_its_feed_is_not_installed() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", None), Some(1));
    let mut newer = release("1.1.0", &package);
    newer.sha256 = hash(b"something else");
    checked(&mut rig, feed_of(&[newer], 1));
    rig.respond(1, ok(package));
    assert!(rig.prompts().is_empty());
    assert!(
        rig.warnings()[0].contains("the update's SHA-256 isn't the one its feed gives"),
        "{:?}",
        rig.warnings()
    );
}

#[test]
fn an_update_its_installer_refuses_is_logged() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", None), None);
    checked(&mut rig, feed_of(&[release("1.1.0", &package)], 1));
    rig.respond(1, ok(package));
    assert!(
        rig.prompts().is_empty(),
        "an unsigned update of a pinned plugin"
    );
    assert!(
        rig.warnings()[0].contains("isn't signed"),
        "{:?}",
        rig.warnings()
    );
}

#[test]
fn a_plugin_uninstalled_meanwhile_is_left_alone() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", None), Some(1));
    checked(&mut rig, feed_of(&[release("1.1.0", &package)], 1));
    rig.driver.uninstall(A, &*rig.timers).unwrap();
    rig.respond(1, ok(package));
    assert!(rig.prompts().is_empty());
    assert_eq!(rig.installed(A), None);

    let mut rig = pinned();
    rig.check();
    rig.driver.uninstall(A, &*rig.timers).unwrap();
    let feed = FeedFile::parse(&feed_of(&[release("1.1.0", b"x")], 1)).unwrap();
    rig.respond(0, ok(feed.to_json()));
    assert_eq!(rig.requests().len(), 1, "no download");
}

#[test]
fn only_https_urls_with_a_host_name_are_fetched() {
    for feed in [
        "https://10.0.0.1/feed.json",
        "https://[::1]/feed.json",
        "https://[oops/feed.json",
    ] {
        let mut rig = rig(&[(manifest(A, "1.0.0", Some(feed)), Some(1))]);
        rig.check();
        assert!(rig.requests().is_empty(), "{feed}");
        let warnings = rig.warnings();
        assert!(
            warnings[0].ends_with(&format!("{feed} is not an https URL with a host name")),
            "{warnings:?}"
        );
    }

    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", None), Some(1));
    let mut newer = release("1.1.0", &package);
    newer.url = "https://192.168.1.2/a.notchoplugin".into();
    checked(&mut rig, feed_of(&[newer], 1));
    assert_eq!(rig.requests().len(), 1, "no download");
    assert!(
        rig.warnings()[0].contains("the update feed is not valid: versions[0]: `https://192.168.1.2/a.notchoplugin` is not an https URL with a host name"),
        "{:?}",
        rig.warnings()
    );

    let mut rig = pinned();
    rig.check();
    rig.respond(0, redirect("https://127.0.0.1/feed.json"));
    assert_eq!(rig.requests().len(), 1, "not followed");
    assert!(
        rig.warnings()[0].contains("redirects"),
        "{:?}",
        rig.warnings()
    );
}

#[test]
fn the_checks_keep_to_their_published_limits() {
    assert_eq!(FIRST_CHECK, Duration::from_secs(60));
    assert_eq!(CHECK_EVERY, Duration::from_secs(86_400));
    assert_eq!(FEED_TIMEOUT, Duration::from_secs(30));
    assert_eq!(DOWNLOAD_TIMEOUT, Duration::from_secs(300));
    assert_eq!(MAX_REDIRECTS, 5);
    assert_eq!(FEED_LIMIT, 262_144);
}

#[test]
fn another_timer_starts_no_check() {
    let mut rig = pinned();
    rig.timers.set_timeout(Duration::from_secs(1));
    rig.advance(Duration::from_secs(1));
    assert!(rig.requests().is_empty());
}

// ---- Check for Plugin Updates…: what an on-demand check says once every plugin is checked ------

const NOTHING_NEW: &str = "No plugin updates: every plugin with an update feed is up to date";
const SOME_FAILED: &str = "Not every plugin could be checked for updates; the log says why";

#[test]
fn a_check_on_demand_says_when_nothing_is_new() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.0.0", None), Some(1));
    rig.check();
    assert!(rig.notices().is_empty(), "not before the feed answers");
    rig.respond(0, ok(feed_of(&[release("1.0.0", &package)], 1)));
    assert_eq!(rig.notices(), [(Severity::Info, NOTHING_NEW.to_owned())]);
}

#[test]
fn a_check_on_demand_says_when_a_plugin_couldn_t_be_checked() {
    let super_rig = rig;
    let mut rig = rig(&[
        (manifest(A, "1.0.0", Some(FEED)), Some(1)),
        (
            manifest(B, "1.0.0", Some("https://example.com/b/feed.json")),
            Some(1),
        ),
    ]);
    rig.check();
    rig.respond(0, Err(HttpError::TimedOut));
    assert!(rig.notices().is_empty(), "B is still being checked");
    rig.respond(1, ok(sign_feed(B, &[], EXPIRES, &key(1)).to_json()));
    assert_eq!(rig.notices(), [(Severity::Warning, SOME_FAILED.to_owned())]);

    let mut unaskable = super_rig(&[(manifest(A, "1.0.0", Some("https://10.0.0.1/f")), Some(1))]);
    unaskable.check();
    assert_eq!(
        unaskable.notices(),
        [(Severity::Warning, SOME_FAILED.to_owned())],
        "a feed it can't even ask"
    );
}

#[test]
fn a_check_on_demand_that_finds_an_update_lets_the_prompt_say_so() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    rig.check();
    rig.respond(0, ok(feed_of(&[release("1.1.0", &package)], 1)));
    assert!(rig.notices().is_empty(), "the download runs");
    rig.respond(1, ok(package));
    assert_eq!(rig.prompts().len(), 1);
    assert!(rig.notices().is_empty());
}

#[test]
fn a_check_on_demand_that_skips_a_plugin_whose_prompt_is_open_doesn_t_say_nothing_is_new() {
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    rig.check();
    rig.respond(0, ok(feed_of(&[release("1.1.0", &package)], 1)));
    rig.respond(1, ok(package));
    assert_eq!(rig.prompts().len(), 1);
    rig.check();
    assert_eq!(rig.requests().len(), 2, "A's prompt is open: skipped");
    assert!(rig.notices().is_empty(), "its prompt says there is one");
}

#[test]
fn a_check_on_demand_without_any_feed_says_nothing_is_new_at_once() {
    let mut rig = rig(&[(manifest(B, "1.0.0", None), Some(1))]);
    rig.check();
    assert_eq!(rig.notices(), [(Severity::Info, NOTHING_NEW.to_owned())]);
}

#[test]
fn a_check_on_demand_waits_for_one_already_running_and_says_it_once() {
    let mut rig = pinned();
    rig.advance(FIRST_CHECK);
    rig.check();
    rig.check();
    assert_eq!(rig.requests().len(), 1, "the daily check's request serves");
    rig.respond(0, Err(HttpError::TimedOut));
    assert_eq!(rig.notices(), [(Severity::Warning, SOME_FAILED.to_owned())]);
}

#[test]
fn the_daily_check_says_nothing() {
    let mut rig = pinned();
    rig.advance(FIRST_CHECK);
    rig.respond(0, Err(HttpError::TimedOut));
    assert!(rig.notices().is_empty());
}

#[test]
fn a_check_on_demand_a_guest_app_or_a_core_without_updates_can_t_run_says_why() {
    let mut guest = rig_held(&[(manifest(A, "1.0.0", Some(FEED)), Some(1))], true);
    guest.check();
    let why = "Plugin updates aren't checked while another app draws the notch";
    assert_eq!(guest.notices(), [(Severity::Info, why.to_owned())]);
    guest.advance(FIRST_CHECK);
    assert_eq!(guest.notices().len(), 1, "the daily check says nothing");

    let mut unwired = rig_with(&[(manifest(A, "1.0.0", Some(FEED)), Some(1))], false, false);
    unwired.check();
    let why = "This app doesn't check for plugin updates";
    assert_eq!(unwired.notices(), [(Severity::Info, why.to_owned())]);
}

#[test]
fn the_daily_check_meanwhile_doesn_t_end_the_user_s() {
    let mut rig = rig(&[
        (manifest(A, "1.0.0", Some(FEED)), Some(1)),
        (
            manifest(B, "1.0.0", Some("https://example.com/b/feed.json")),
            Some(1),
        ),
    ]);
    rig.check();
    rig.respond(0, Err(HttpError::TimedOut));
    rig.advance(FIRST_CHECK);
    assert_eq!(rig.urls()[2], FEED, "A again, B is still being checked");
    rig.respond(2, ok(feed_of(&[], 1)));
    assert!(rig.notices().is_empty(), "B is still being checked");
    rig.respond(1, ok(sign_feed(B, &[], EXPIRES, &key(1)).to_json()));
    assert_eq!(rig.notices(), [(Severity::Warning, SOME_FAILED.to_owned())]);
}

#[test]
fn an_answer_arriving_after_the_app_becomes_a_guest_is_dropped() {
    // A download that arrives once the core no longer draws would prompt unseen.
    let mut rig = pinned();
    let package = zip(&manifest(A, "1.1.0", Some(FEED)), Some(1));
    checked(&mut rig, feed_of(&[release("1.1.0", &package)], 1));
    rig.driver.hold(true, &*rig.timers);
    rig.respond(1, ok(package));
    assert!(rig.prompts().is_empty() && rig.warnings().is_empty());

    // A check asked for and cut short by the hold says nothing, then or later.
    let mut rig = pinned();
    rig.check();
    rig.driver.hold(true, &*rig.timers);
    rig.respond(0, Err(HttpError::TimedOut));
    rig.driver.hold(false, &*rig.timers);
    assert!(rig.notices().is_empty() && rig.warnings().is_empty());
    rig.advance(FIRST_CHECK);
    assert_eq!(rig.urls(), [FEED, FEED], "checked again once it hosts");
    rig.respond(1, Err(HttpError::TimedOut));
    assert!(rig.notices().is_empty(), "the daily check says nothing");
}

#[test]
fn a_standalone_app_s_own_plugin_updates_with_the_app_not_its_feed() {
    let own = zip(&manifest(A, "1.0.0", Some(FEED)), Some(1));
    let mut rig = pinned();
    let offered = Arc::new(MemoryKvStore::default());
    rig.driver
        .install_bundled(&own, offered, true, &*rig.timers);
    rig.check();
    rig.advance(FIRST_CHECK);
    assert!(rig.requests().is_empty(), "{:?}", rig.urls());
    assert_eq!(rig.notices(), [(Severity::Info, NOTHING_NEW.to_owned())]);

    // notcho.app's bundled plugins still update from their feeds.
    let mut rig = pinned();
    let offered = Arc::new(MemoryKvStore::default());
    rig.driver
        .install_bundled(&own, offered, false, &*rig.timers);
    rig.check();
    assert_eq!(rig.urls(), [FEED]);
}

// ---- The marketplace's revocation list (ADR 0032 §5): fetched with the checks, then applied ----

const LIST: &str = "https://market.example.com/v1/revocations";

/// `A` 1.0.0 with a feed, pinned to key 2 and enabled, on a core that knows the marketplace.
fn marketed(market: &str) -> Rig {
    let mut rig = rig_full(
        &[(manifest(A, "1.0.0", Some(FEED)), Some(2))],
        false,
        true,
        &[],
        Some(market),
    );
    let calls = rig.driver.enable(A, &*rig.timers).unwrap();
    rig.calls.extend(calls);
    rig
}

fn list(list: &RevocationList) -> Vec<u8> {
    serde_json::to_vec(list).unwrap()
}

/// A list revoking key 3, blocking `A` 1.0.0 and revoking license `lic_1`, all signed by the
/// marketplace's keys.
fn full_list() -> RevocationList {
    RevocationList {
        v: 1,
        revocations: vec![revoke(&key(9), &key(3).public())],
        blocks: vec![block(&key(9), A, "1.0.0", "malware", 0)],
        licenses: vec![revoke_license(&key(8), "lic_1", "refunded")],
        ..RevocationList::default()
    }
}

/// The warnings hosts were asked to show: the fake engine's plugin also crashes, which isn't one.
fn warned(rig: &Rig) -> Vec<(Severity, String)> {
    (rig.notices().into_iter())
        .filter(|(severity, _)| *severity == Severity::Warning)
        .collect()
}

/// The list's URL among the requests, by index.
fn list_requests(rig: &Rig) -> Vec<usize> {
    (rig.urls().iter().enumerate())
        .filter(|(_, url)| url.as_str() == LIST)
        .map(|(at, _)| at)
        .collect()
}

#[test]
fn the_marketplace_is_market_notchonotcho_dev_unless_the_environment_names_another() {
    assert_eq!(MARKET_URL, "https://market.notchonotcho.dev");
    assert_eq!(MARKET_VAR, "NOTCHO_MARKET_URL");
    assert_eq!(REVOCATIONS_LIMIT, 4 * 1024 * 1024);
}

#[test]
fn the_list_is_fetched_anonymously_with_the_first_check_then_daily() {
    let mut rig = marketed("https://market.example.com/");
    rig.advance(FIRST_CHECK - Duration::from_millis(1));
    assert!(rig.requests().is_empty());
    rig.advance(Duration::from_millis(1));
    assert_eq!(rig.urls(), [LIST, FEED], "a trailing slash is trimmed");
    let request = &rig.requests()[0];
    assert_eq!(request.method, "GET");
    assert!(request.headers.is_empty() && request.body.is_empty());
    assert_eq!(request.timeout, FEED_TIMEOUT);
    assert_eq!(request.max_body, REVOCATIONS_LIMIT);

    rig.respond(0, Err(HttpError::TimedOut));
    assert!(
        rig.warnings()
            .contains(&format!("the marketplace's revocation list wasn't read: {LIST} couldn't be fetched: the request timed out")),
        "{:?}",
        rig.warnings()
    );
    rig.advance(CHECK_EVERY);
    assert_eq!(list_requests(&rig), [0, 2], "tried again a day later");
}

#[test]
fn the_list_isn_t_fetched_again_while_one_is_in_flight_nor_on_demand() {
    let mut rig = marketed("https://market.example.com");
    rig.check();
    assert!(
        list_requests(&rig).is_empty(),
        "Check for Plugin Updates… fetches feeds only"
    );
    rig.advance(FIRST_CHECK);
    rig.advance(CHECK_EVERY);
    assert_eq!(list_requests(&rig).len(), 1, "the first is still in flight");
}

#[test]
fn the_list_s_entries_are_applied_key_revocations_blocks_and_licenses() {
    let mut rig = marketed("https://market.example.com");
    rig.advance(FIRST_CHECK);
    rig.respond(0, ok(list(&full_list())));
    let registry = rig.driver.manager().registry();
    assert_eq!(registry.revoked(), [key(3).public()]);
    assert_eq!(registry.blocks(), full_list().blocks.as_slice());
    assert_eq!(registry.revoked_licenses(), ["lic_1"]);
    let plugins = rig.driver.manager().plugins(&[]);
    assert!(!plugins[0].enabled && plugins[0].blocked, "{plugins:?}");
    assert_eq!(
        warned(&rig),
        [(
            Severity::Warning,
            "disabled: the marketplace blocked this version (malware); update or uninstall it in Settings".to_owned()
        )]
    );

    // The same list, or an older one with fewer entries, the next day changes nothing.
    rig.calls.clear();
    let calls = rig.driver.enable(A, &*rig.timers).unwrap();
    rig.calls.extend(calls);
    rig.advance(CHECK_EVERY);
    let again = list_requests(&rig)[1];
    let mut older = full_list();
    older.licenses.clear();
    rig.respond(again, ok(list(&older)));
    assert!(warned(&rig).is_empty(), "{:?}", rig.notices());
    assert!(
        rig.driver.manager().plugins(&[])[0].enabled,
        "the user's choice stands"
    );
    assert_eq!(
        rig.driver.manager().registry().revoked_licenses(),
        ["lic_1"]
    );
}

#[test]
fn a_list_s_license_revocations_are_kept_with_one_save() {
    // A list of many is applied in memory and saved once, not once per entry (NOT-545).
    let mut rig = marketed("https://market.example.com");
    rig.advance(FIRST_CHECK);
    let mut licenses: Vec<_> = (0..50)
        .map(|n| revoke_license(&key(8), &format!("lic_{n}"), "refunded"))
        .collect();
    licenses.push(revoke_license(&key(8), "lic_7", "again"));
    licenses.push(revoke_license(&key(4), "lic_x", "forged"));
    let listed = RevocationList {
        v: 1,
        licenses,
        ..RevocationList::default()
    };
    let before = rig.store.saves.load(Ordering::Relaxed);
    rig.respond(0, ok(list(&listed)));
    assert_eq!(rig.store.saves.load(Ordering::Relaxed), before + 1);
    let revoked = rig.driver.manager().registry().revoked_licenses();
    assert_eq!(revoked.len(), 50, "each once, the forged one dropped");
    assert_eq!(revoked[7], "lic_7");
    // The same list again saves nothing.
    rig.advance(CHECK_EVERY);
    let again = list_requests(&rig)[1];
    rig.respond(again, ok(list(&listed)));
    assert_eq!(rig.store.saves.load(Ordering::Relaxed), before + 1);
}

#[test]
fn a_list_s_license_revocations_that_cannot_be_saved_are_kept_by_the_next_list() {
    let mut rig = marketed("https://market.example.com");
    rig.advance(FIRST_CHECK);
    rig.store.unwritable.store(true, Ordering::Relaxed);
    let licensed = RevocationList {
        v: 1,
        licenses: vec![revoke_license(&key(8), "lic_1", "refunded")],
        ..RevocationList::default()
    };
    rig.respond(0, ok(list(&licensed)));
    assert!(
        rig.driver
            .manager()
            .registry()
            .revoked_licenses()
            .is_empty()
    );
    rig.store.unwritable.store(false, Ordering::Relaxed);
    rig.advance(CHECK_EVERY);
    let again = list_requests(&rig)[1];
    rig.respond(again, ok(list(&licensed)));
    assert_eq!(
        rig.driver.manager().registry().revoked_licenses(),
        ["lic_1"]
    );
}

#[test]
fn a_list_s_unblocks_apply_before_its_blocks() {
    // A list that still carries a block beside its unblock (one replayed with a newer list's
    // unblocks) disables nothing.
    let mut rig = marketed("https://market.example.com");
    rig.advance(FIRST_CHECK);
    let lifted = block(&key(9), A, "1.0.0", "malware", 0);
    let mut listed = full_list();
    listed.blocks = vec![lifted.clone()];
    listed.unblocks = vec![unblock(&key(9), &lifted), unblock(&key(4), &lifted)];
    rig.respond(0, ok(list(&listed)));
    let registry = rig.driver.manager().registry();
    assert!(registry.blocks().is_empty());
    assert_eq!(
        registry.unblocks(),
        &listed.unblocks[..1],
        "a forged one is dropped"
    );
    assert!(warned(&rig).is_empty(), "{:?}", rig.notices());
    assert!(rig.driver.manager().plugins(&[])[0].enabled);
}

#[test]
fn entries_no_known_key_signed_are_dropped_and_the_rest_applied() {
    let mut rig = marketed("https://market.example.com");
    rig.advance(FIRST_CHECK);
    let mut forged = full_list();
    forged
        .revocations
        .insert(0, revoke(&key(4), &key(3).public()));
    forged.blocks.insert(0, block(&key(4), A, "*", "forged", 0));
    forged
        .licenses
        .insert(0, revoke_license(&key(4), "lic_0", "forged"));
    rig.respond(0, ok(list(&forged)));
    let registry = rig.driver.manager().registry();
    assert_eq!(registry.revoked(), [key(3).public()]);
    assert_eq!(registry.blocks(), full_list().blocks.as_slice());
    assert_eq!(registry.revoked_licenses(), ["lic_1"]);
}

#[test]
fn a_list_that_doesn_t_read_or_answers_an_error_is_logged_and_changes_nothing() {
    for (answer, why) in [
        (
            ok("{"),
            "the document is not valid: EOF while parsing an object at line 1 column 1",
        ),
        (
            ok(r#"{"v":2}"#),
            "the document is version 2: a newer notcho is needed to read it",
        ),
        (
            ok(vec![b' '; REVOCATIONS_LIMIT + 1]),
            "the document is too large",
        ),
        (
            Ok(HttpResponse {
                status: 503,
                headers: Vec::new(),
                body: Vec::new(),
            }),
            "https://market.example.com/v1/revocations answered HTTP 503",
        ),
    ] {
        let mut rig = marketed("https://market.example.com");
        rig.advance(FIRST_CHECK);
        rig.respond(0, answer);
        let warnings = rig.warnings();
        assert!(
            warnings.contains(&format!(
                "the marketplace's revocation list wasn't read: {why}"
            )),
            "{warnings:?}"
        );
        assert!(rig.driver.manager().registry().blocks().is_empty());
    }
}

#[test]
fn the_list_follows_redirects_as_feeds_do() {
    let mut rig = marketed("https://market.example.com");
    rig.advance(FIRST_CHECK);
    rig.respond(0, redirect("https://cdn.example.com/revocations.json"));
    assert_eq!(rig.urls()[2], "https://cdn.example.com/revocations.json");
    assert_eq!(rig.requests()[2].max_body, REVOCATIONS_LIMIT);
    rig.respond(2, ok(list(&full_list())));
    assert_eq!(
        rig.driver.manager().registry().revoked_licenses(),
        ["lic_1"]
    );
}

#[test]
fn a_marketplace_url_that_isn_t_https_with_a_host_name_is_logged_and_not_fetched() {
    for market in ["http://localhost:8080", "https://10.0.0.1", "not a url"] {
        let mut rig = marketed(market);
        rig.advance(FIRST_CHECK);
        assert_eq!(rig.urls(), [FEED], "{market}");
        let wanted = format!(
            "the marketplace's revocation list wasn't read: {market}/v1/revocations is not an https URL with a host name"
        );
        assert!(rig.warnings().contains(&wanted), "{:?}", rig.warnings());
    }
}

#[test]
fn buy_and_restore_open_a_paid_plugin_s_pages() {
    let mut paid = manifest(A, "1.0.0", None);
    paid["license"] = json!({ "marketplace": MARKET });
    let mut rig = rig_full(
        &[(paid, Some(2)), (manifest(B, "1.0.0", None), Some(2))],
        false,
        true,
        &[],
        Some("https://market.example.com"),
    );
    let buy = format!(
        "https://market.example.com/buy/com.example.a?device={}",
        key(5).public()
    );
    assert_eq!(
        rig.driver.open_license(A, false, &*rig.timers),
        [HostCall::Open(Url::parse(&buy).unwrap())]
    );
    let restore = format!(
        "https://market.example.com/restore/com.example.a?device={}",
        key(5).public()
    );
    assert_eq!(
        rig.driver.open_license(A, true, &*rig.timers),
        [HostCall::Open(Url::parse(&restore).unwrap())]
    );
    assert!(
        rig.driver.open_license(B, false, &*rig.timers).is_empty(),
        "free"
    );
}

#[test]
fn a_guest_app_s_core_fetches_no_list() {
    let mut rig = rig_full(&[], true, true, &[], Some("https://market.example.com"));
    rig.advance(FIRST_CHECK);
    assert!(rig.requests().is_empty());
}

#[test]
fn a_list_answering_after_the_app_becomes_a_guest_is_dropped() {
    let mut rig = marketed("https://market.example.com");
    rig.advance(FIRST_CHECK);
    let calls = rig.driver.hold(true, &*rig.timers);
    rig.calls.extend(calls);
    rig.respond(0, ok(list(&full_list())));
    assert!(rig.driver.manager().registry().blocks().is_empty());
}

// ---- The in-app store (ADR 0032 §8): the catalog fetched when it opens, installs through it ----

const CATALOG: &str = "https://market.example.com/v1/catalog";

/// `A` 1.0.0 pinned to key 1, on a core that knows the marketplace and its keys.
fn shop() -> Rig {
    rig_full(
        &[(manifest(A, "1.0.0", None), Some(1))],
        false,
        true,
        &[],
        Some("https://market.example.com"),
    )
}

/// A catalog listing `A` 1.1.0 and `B` 1.0.0 as `packages` are, signed by key `n`.
fn catalog_of(a: &[u8], b: &[u8], n: u8) -> Vec<u8> {
    let listing = |id: &str, version: &str, package: &[u8]| Listing {
        id: id.to_owned(),
        developer: key(1).public().fingerprint(),
        release: Release {
            url: format!("https://market.example.com/p/{id}-{version}.notchoplugin"),
            ..release(version, package)
        },
    };
    let listings = [listing(A, "1.1.0", a), listing(B, "1.0.0", b)];
    sign_catalog(&listings, EXPIRES, &key(n))
        .to_json()
        .into_bytes()
}

fn a_package() -> Vec<u8> {
    zip(&manifest(A, "1.1.0", None), Some(1))
}

fn b_package() -> Vec<u8> {
    zip(&manifest(B, "1.0.0", None), Some(1))
}

/// `shop` with the store open and its catalog arrived.
fn opened() -> Rig {
    let mut rig = shop();
    rig.driver.open_store();
    rig.respond(0, ok(catalog_of(&a_package(), &b_package(), 9)));
    rig
}

fn state(rig: &Rig) -> StoreState {
    rig.driver.manager().store_view().state
}

fn errors(rig: &Rig) -> Vec<String> {
    (rig.notices().into_iter())
        .filter(|(severity, _)| *severity == Severity::Error)
        .map(|(_, text)| text)
        .collect()
}

#[test]
fn opening_the_store_fetches_the_catalog_anonymously_once() {
    let mut rig = shop();
    assert_eq!(state(&rig), StoreState::Closed);
    let before = rig.driver.manager().store_revision();
    rig.driver.open_store();
    assert_eq!(rig.urls(), [CATALOG]);
    let request = &rig.requests()[0];
    assert_eq!(request.method, "GET");
    assert_eq!(request.timeout, FEED_TIMEOUT);
    assert_eq!(request.max_body, CATALOG_LIMIT);
    assert!(request.headers.is_empty() && request.body.is_empty());
    assert_eq!(state(&rig), StoreState::Loading);
    assert!(rig.driver.manager().store_revision() > before);
    rig.driver.open_store();
    assert_eq!(rig.requests().len(), 1, "not again while it loads");
}

#[test]
fn a_verified_catalog_is_shown_and_kept_until_it_expires() {
    let mut rig = opened();
    let view = rig.driver.manager().store_view();
    assert_eq!(view.state, StoreState::Ready);
    assert_eq!(view.marketplace.as_deref(), Some(MARKET));
    let actions: Vec<_> = view
        .listings
        .iter()
        .map(|l| (l.id.as_str(), l.action))
        .collect();
    assert_eq!(
        actions,
        [(A, StoreAction::Update), (B, StoreAction::Install)]
    );
    assert_eq!(view.listings[0].installed.as_deref(), Some("1.0.0"));
    rig.driver.open_store();
    assert_eq!(rig.requests().len(), 1, "a fresh catalog is kept");
    rig.clock.advance(Duration::from_secs(EXPIRES));
    rig.driver.open_store();
    assert_eq!(
        rig.urls(),
        [CATALOG, CATALOG],
        "an expired one is fetched again"
    );
}

#[test]
fn a_search_narrows_the_listings() {
    let mut rig = opened();
    rig.driver.search_store("B".to_owned(), None);
    let view = rig.driver.manager().store_view();
    assert_eq!(view.query, "B");
    let ids: Vec<_> = view.listings.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids, [B]);
}

#[test]
fn the_store_is_unavailable_without_marketplace_keys_a_marketplace_or_the_network() {
    let market = Some("https://market.example.com");
    let rigs = [
        rig_keyed(&[], false, true, &[], market, false),
        rig_keyed(&[], false, true, &[], None, true),
        rig_keyed(&[], false, false, &[], market, true),
        rig_keyed(&[], true, true, &[], market, true),
    ];
    for mut rig in rigs {
        rig.driver.open_store();
        assert!(rig.requests().is_empty());
        assert_eq!(state(&rig), StoreState::Unavailable);
    }
}

#[test]
fn a_catalog_that_doesn_t_arrive_or_isn_t_trusted_fails_until_opened_again() {
    let mut rig = shop();
    rig.driver.open_store();
    rig.respond(0, Err(HttpError::TimedOut));
    let view = rig.driver.manager().store_view();
    assert_eq!(view.state, StoreState::Failed);
    assert!(view.error.unwrap().contains(CATALOG));
    rig.driver.open_store();
    rig.respond(1, ok(catalog_of(&a_package(), &b_package(), 7)));
    let view = rig.driver.manager().store_view();
    assert_eq!(view.state, StoreState::Failed);
    assert!(view.error.unwrap().contains("isn't a marketplace key"));
    assert!(view.listings.is_empty(), "no unverified listing is shown");
    rig.driver.open_store();
    rig.respond(2, ok(catalog_of(&a_package(), &b_package(), 9)));
    assert_eq!(state(&rig), StoreState::Ready);
}

#[test]
fn a_marketplace_url_that_isn_t_https_fails_the_store() {
    let mut rig = rig_full(&[], false, true, &[], Some("http://localhost:8080"));
    rig.driver.open_store();
    assert!(rig.requests().is_empty());
    let view = rig.driver.manager().store_view();
    assert_eq!(view.state, StoreState::Failed);
    assert_eq!(
        view.error.unwrap().replace(['\u{2068}', '\u{2069}'], ""),
        "http://localhost:8080/v1/catalog is not an https URL with a host name"
    );
}

#[test]
fn installing_from_the_store_downloads_the_listing_then_asks_as_any_install() {
    let mut rig = opened();
    let package = b_package();
    rig.driver.install_from_store(B).unwrap();
    let download = &rig.requests()[1];
    assert_eq!(
        download.url.as_str(),
        "https://market.example.com/p/com.example.b-1.0.0.notchoplugin"
    );
    assert_eq!(download.max_body, package.len());
    assert_eq!(download.timeout, DOWNLOAD_TIMEOUT);
    rig.driver.install_from_store(B).unwrap();
    assert_eq!(rig.requests().len(), 2, "not again while it downloads");
    assert!(
        rig.prompts().is_empty(),
        "nothing asked before the download"
    );

    rig.respond(1, ok(package));
    let prompts = rig.prompts();
    assert_eq!(prompts.len(), 1, "{:?}", rig.notices());
    assert_eq!(prompts[0].plugin, B);
    assert!(prompts[0].replaces.is_none());
    rig.driver.install_from_store(B).unwrap();
    assert_eq!(rig.requests().len(), 2, "not again while it asks");

    let decision = PermissionDecision {
        request_id: prompts[0].id,
        granted: Vec::new(),
    };
    rig.driver.handle(
        Input::Host(HostEvent::PermissionDecision(decision)),
        &*rig.timers,
    );
    assert_eq!(rig.installed(B).as_deref(), Some("1.0.0"));
    let view = rig.driver.manager().store_view();
    assert_eq!(view.listings[1].action, StoreAction::Installed);
}

#[test]
fn updating_from_the_store_asks_as_an_update() {
    let mut rig = opened();
    rig.driver.install_from_store(A).unwrap();
    rig.respond(1, ok(a_package()));
    let prompts = rig.prompts();
    assert_eq!(prompts[0].version, "1.1.0");
    assert_eq!(prompts[0].replaces.as_ref().unwrap().version, "1.0.0");
}

#[test]
fn a_plugin_the_catalog_doesn_t_list_isn_t_installed() {
    let mut rig = shop();
    assert_eq!(
        rig.driver.install_from_store(B),
        Err(StoreError::NotListed(B.to_owned())),
        "no catalog yet"
    );
    let mut rig = opened();
    let missing = "com.example.missing";
    assert_eq!(
        rig.driver.install_from_store(missing),
        Err(StoreError::NotListed(missing.to_owned()))
    );
    assert_eq!(rig.requests().len(), 1);
}

#[test]
fn a_download_that_fails_or_doesn_t_match_its_listing_is_an_error_notice() {
    let mut rig = opened();
    rig.driver.install_from_store(B).unwrap();
    rig.respond(1, Err(HttpError::TimedOut));
    rig.driver.install_from_store(B).unwrap();
    let mut other = b_package();
    other[0] ^= 1;
    rig.respond(2, ok(other));
    assert!(rig.prompts().is_empty());
    let errors = errors(&rig);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(
        errors[0].starts_with("not installed from the store: "),
        "{errors:?}"
    );
    assert!(
        errors[0].contains("com.example.b-1.0.0.notchoplugin"),
        "{errors:?}"
    );
    assert_eq!(
        errors[1],
        "not installed from the store: the download's SHA-256 isn't the one the store gives"
    );
}

#[test]
fn a_package_the_installer_refuses_is_an_error_notice() {
    let mut rig = shop();
    // Signed by key 2, while `A` is pinned to key 1.
    let package = zip(&manifest(A, "1.1.0", None), Some(2));
    rig.driver.open_store();
    rig.respond(0, ok(catalog_of(&package, &b_package(), 9)));
    rig.driver.install_from_store(A).unwrap();
    rig.respond(1, ok(package));
    assert!(rig.prompts().is_empty());
    let errors = errors(&rig);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].starts_with("not installed from the store: "),
        "{errors:?}"
    );
}

#[test]
fn becoming_a_guest_forgets_the_store_s_fetches() {
    let mut rig = shop();
    rig.driver.open_store();
    let calls = rig.driver.hold(true, &*rig.timers);
    rig.calls.extend(calls);
    assert_eq!(state(&rig), StoreState::Closed);
    rig.respond(0, ok(catalog_of(&a_package(), &b_package(), 9)));
    assert_eq!(state(&rig), StoreState::Closed, "its answer is dropped");

    let mut rig = opened();
    rig.driver.install_from_store(B).unwrap();
    let calls = rig.driver.hold(true, &*rig.timers);
    rig.calls.extend(calls);
    rig.respond(1, ok(b_package()));
    assert!(rig.prompts().is_empty());
    assert!(errors(&rig).is_empty());
}
