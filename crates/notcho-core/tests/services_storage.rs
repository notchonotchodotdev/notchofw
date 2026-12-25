//! The storage service (spec §11.5): the snapshot loaded before `onLoad`, `storage.set` and
//! `storage.delete` checked like the SDK checks them, and writes flushed 250 ms after the first
//! unsaved one, and on unload.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::kv::{Entries, KvError, KvStore};
use notcho_core::log::{CapturedRecord, CapturingLogger, Level};
use notcho_core::permissions::Permissions;
use notcho_core::scheduler::{ClockScheduler, Scheduler, TimerId};
use notcho_core::services::clipboard::Clipboard;
use notcho_core::services::storage::{
    BACKOFF_STEP_BYTES, FLUSH_DELAY, MAX_KEY_LENGTH, QUOTA_BYTES, Storage,
};
use notcho_core::services::{Plugin, Served, serve};
use notcho_protocol::bridge::{
    HostApi, HostCall, HostError, HostErrorName, HostOutcome, HostReply, StorageEntry,
};
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission;
use serde_json::{Value, json};

const PLUGIN: &str = "com.example.focus";

/// A store whose next loads and flushes can be made to fail.
#[derive(Default)]
struct FakeStore {
    entries: Mutex<Entries>,
    load_error: Mutex<Option<fn() -> KvError>>,
    failing_flushes: AtomicUsize,
    flushes: AtomicUsize,
}

impl FakeStore {
    fn with(pairs: &[(&str, Value)]) -> Arc<Self> {
        let store = Self::default();
        *store.entries.lock().unwrap() = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect();
        Arc::new(store)
    }

    fn stored(&self) -> Entries {
        self.entries.lock().unwrap().clone()
    }

    fn flushes(&self) -> usize {
        self.flushes.load(Ordering::SeqCst)
    }
}

impl KvStore for FakeStore {
    fn load(&self) -> Result<Entries, KvError> {
        match *self.load_error.lock().unwrap() {
            Some(error) => Err(error()),
            None => Ok(self.stored()),
        }
    }

    fn flush(&self, entries: &Entries) -> Result<(), KvError> {
        self.flushes.fetch_add(1, Ordering::SeqCst);
        let failing = self.failing_flushes.load(Ordering::SeqCst);
        if failing > 0 {
            self.failing_flushes.store(failing - 1, Ordering::SeqCst);
            return Err(KvError::Io(std::io::Error::other("disk full")));
        }
        *self.entries.lock().unwrap() = entries.clone();
        Ok(())
    }
}

struct World {
    clock: Arc<VirtualClock>,
    timers: ClockScheduler,
    store: Arc<FakeStore>,
    logger: Arc<CapturingLogger>,
    storage: Storage,
    permissions: Permissions,
}

impl World {
    fn new(pairs: &[(&str, Value)]) -> Self {
        let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
        let store = FakeStore::with(pairs);
        let logger = Arc::new(CapturingLogger::new(Level::Debug));
        let storage = Storage::load(PLUGIN, store.clone(), logger.clone()).unwrap();
        let mut permissions = Permissions::default();
        permissions.set_grants(PLUGIN, vec![Permission::Storage]);
        Self {
            timers: ClockScheduler::new(clock.clone()),
            clock,
            store,
            logger,
            storage,
            permissions,
        }
    }

    fn call(&mut self, api: HostApi, args: Value) -> Option<HostReply> {
        let plugin = Plugin {
            id: PLUGIN,
            declared: &[Permission::Storage],
            storage: Some(&mut self.storage),
        };
        let call = HostCall {
            id: RequestId(7),
            api,
            args,
        };
        serve(
            call,
            plugin,
            &self.permissions,
            &mut Clipboard::default(),
            self.clock.monotonic(),
            &self.timers,
        )
        .map(only_reply)
    }

    /// The outcome of a call this service serves: `Ok(value)` or the error's name.
    fn outcome(&mut self, api: HostApi, args: Value) -> Result<Value, HostErrorName> {
        let reply = self.call(api, args).expect("a storage call is served");
        assert_eq!(reply.id, RequestId(7), "the reply carries the call's id");
        match reply.outcome {
            HostOutcome::Ok(value) => Ok(value),
            HostOutcome::Error(HostError { name, .. }) => Err(name),
        }
    }

    fn set(&mut self, key: &str, value: Value) -> Result<Value, HostErrorName> {
        self.outcome(HostApi::StorageSet, json!({ "key": key, "value": value }))
    }

    fn delete(&mut self, key: &str) -> Result<Value, HostErrorName> {
        self.outcome(HostApi::StorageDelete, json!(key))
    }

    fn values(&self) -> Value {
        Value::Object(self.storage.snapshot().values)
    }

    /// Lets `by` pass and hands every due timer to the storage.
    fn advance(&mut self, by: Duration) {
        self.clock.advance(by);
        let storage = &mut self.storage;
        self.timers.fire_due(&mut |id| {
            assert!(storage.on_timer(id), "only storage timers are armed");
        });
    }

    fn errors(&self) -> Vec<CapturedRecord> {
        self.logger.records()
    }
}

/// A storage call's reply; storage never calls a host port.
fn only_reply(served: Served) -> HostReply {
    assert_eq!(served.effect, None);
    served.reply.expect("storage replies at once")
}

fn stored(pairs: &[(&str, Value)]) -> Entries {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

#[test]
fn the_limits_are_the_spec_s() {
    assert_eq!(QUOTA_BYTES, 5 * 1024 * 1024);
    assert_eq!(FLUSH_DELAY, Duration::from_millis(250));
    assert_eq!(BACKOFF_STEP_BYTES, 256 * 1024);
    assert_eq!(MAX_KEY_LENGTH, 256);
}

#[test]
fn the_snapshot_is_the_whole_store_with_the_quota() {
    let world = World::new(&[("count", json!(3)), ("name", json!({ "a": [1, 2] }))]);
    let snapshot = world.storage.snapshot();
    assert_eq!(snapshot.quota_bytes, QUOTA_BYTES);
    assert_eq!(
        Value::Object(snapshot.values),
        json!({ "count": 3, "name": { "a": [1, 2] } })
    );
}

#[test]
fn an_empty_store_loads_as_an_empty_snapshot() {
    assert_eq!(World::new(&[]).values(), json!({}));
}

#[test]
fn a_corrupt_store_loads_empty_with_a_warning() {
    let store = FakeStore::with(&[]);
    *store.load_error.lock().unwrap() = Some(|| KvError::Corrupt {
        backup: PathBuf::from("store.json.corrupt"),
        reason: "not JSON".to_owned(),
    });
    let logger = Arc::new(CapturingLogger::new(Level::Debug));
    let storage = Storage::load(PLUGIN, store, logger.clone()).unwrap();
    assert_eq!(Value::Object(storage.snapshot().values), json!({}));
    let records = logger.records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].level, Level::Warn);
    assert_eq!(records[0].plugin.as_deref(), Some(PLUGIN));
    assert!(records[0].message.contains("not JSON"), "{records:?}");
}

#[test]
fn a_store_that_cannot_be_read_fails_the_load() {
    for error in [
        (|| KvError::UnsupportedVersion(9)) as fn() -> KvError,
        || KvError::Io(std::io::Error::other("denied")),
    ] {
        let store = FakeStore::with(&[]);
        *store.load_error.lock().unwrap() = Some(error);
        let logger = Arc::new(CapturingLogger::new(Level::Debug));
        assert!(Storage::load(PLUGIN, store, logger).is_err());
    }
}

#[test]
fn a_set_replies_at_once_and_updates_the_snapshot() {
    let mut world = World::new(&[]);
    assert_eq!(world.set("count", json!(1)), Ok(Value::Null));
    assert_eq!(world.values(), json!({ "count": 1 }));
    assert_eq!(world.store.flushes(), 0, "the disk write waits");
}

#[test]
fn a_delete_removes_the_key() {
    let mut world = World::new(&[("count", json!(1)), ("name", json!("x"))]);
    assert_eq!(world.delete("count"), Ok(Value::Null));
    assert_eq!(world.values(), json!({ "name": "x" }));
}

#[test]
fn deleting_a_missing_key_succeeds() {
    let mut world = World::new(&[]);
    assert_eq!(world.delete("nothing"), Ok(Value::Null));
    assert_eq!(world.values(), json!({}));
}

#[test]
fn writes_flush_250_ms_after_the_first_unsaved_one() {
    let mut world = World::new(&[]);
    world.set("a", json!(1)).unwrap();
    world.advance(Duration::from_millis(200));
    world.set("b", json!(2)).unwrap();
    world.advance(Duration::from_millis(49));
    assert_eq!(world.store.flushes(), 0);
    world.advance(Duration::from_millis(1));
    assert_eq!(world.store.flushes(), 1);
    assert_eq!(
        world.store.stored(),
        stored(&[("a", json!(1)), ("b", json!(2))])
    );
    assert_eq!(world.timers.next_deadline(), None, "nothing left to flush");
}

#[test]
fn a_write_after_a_flush_arms_a_new_one() {
    let mut world = World::new(&[]);
    world.set("a", json!(1)).unwrap();
    world.advance(FLUSH_DELAY);
    world.delete("a").unwrap();
    world.advance(FLUSH_DELAY);
    assert_eq!(world.store.flushes(), 2);
    assert_eq!(world.store.stored(), Entries::new());
}

#[test]
fn rapid_sets_and_deletes_of_one_key_flush_once_with_the_last() {
    let mut world = World::new(&[]);
    for i in 0..50 {
        world.set("k", json!(i)).unwrap();
        world.delete("k").unwrap();
    }
    world.set("k", json!("last")).unwrap();
    world.advance(FLUSH_DELAY);
    assert_eq!(world.store.flushes(), 1);
    assert_eq!(world.store.stored(), stored(&[("k", json!("last"))]));
}

#[test]
fn unloading_during_the_debounce_flushes_at_once() {
    let mut world = World::new(&[]);
    world.set("a", json!(1)).unwrap();
    let timers = &world.timers;
    world.storage.unload(timers);
    assert_eq!(world.store.flushes(), 1);
    assert_eq!(world.store.stored(), stored(&[("a", json!(1))]));
    assert_eq!(
        world.timers.next_deadline(),
        None,
        "the flush timer is cancelled"
    );
}

#[test]
fn unloading_with_nothing_unsaved_writes_nothing() {
    let mut world = World::new(&[("a", json!(1))]);
    let timers = &world.timers;
    world.storage.unload(timers);
    world.set("b", json!(2)).unwrap();
    world.advance(FLUSH_DELAY);
    let timers = &world.timers;
    world.storage.unload(timers);
    assert_eq!(world.store.flushes(), 1, "only the timer's flush");
}

#[test]
fn a_timer_that_is_not_the_flush_is_not_taken() {
    let mut world = World::new(&[]);
    let other = world.timers.set_timeout(Duration::from_secs(1));
    world.set("a", json!(1)).unwrap();
    assert!(!world.storage.on_timer(other));
    assert_eq!(world.store.flushes(), 0);
}

#[test]
fn a_stale_flush_timer_does_nothing_after_unload() {
    let mut world = World::new(&[]);
    let mut armed = None;
    world.set("a", json!(1)).unwrap();
    world.clock.advance(FLUSH_DELAY);
    world.timers.fire_due(&mut |id: TimerId| armed = Some(id));
    let timers = &world.timers;
    world.storage.unload(timers);
    assert!(!world.storage.on_timer(armed.unwrap()));
    assert_eq!(world.store.flushes(), 1);
}

#[test]
fn a_failed_flush_is_retried_once() {
    let mut world = World::new(&[]);
    world.store.failing_flushes.store(1, Ordering::SeqCst);
    world.set("a", json!(1)).unwrap();
    world.advance(FLUSH_DELAY);
    assert_eq!(world.store.flushes(), 2);
    assert_eq!(world.store.stored(), stored(&[("a", json!(1))]));
    assert!(world.errors().is_empty(), "{:?}", world.errors());
}

#[test]
fn a_flush_that_fails_twice_is_logged_and_memory_keeps_the_value() {
    let mut world = World::new(&[]);
    world.store.failing_flushes.store(2, Ordering::SeqCst);
    world.set("a", json!(1)).unwrap();
    world.advance(FLUSH_DELAY);
    assert_eq!(world.store.flushes(), 2);
    assert_eq!(world.store.stored(), Entries::new());
    assert_eq!(world.values(), json!({ "a": 1 }), "memory keeps the value");
    let errors = world.errors();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].level, Level::Error);
    assert_eq!(errors[0].plugin.as_deref(), Some(PLUGIN));
    assert!(errors[0].message.contains("disk full"), "{errors:?}");
    let timers = &world.timers;
    world.storage.unload(timers);
    assert_eq!(
        world.store.stored(),
        stored(&[("a", json!(1))]),
        "unload saves it"
    );
}

#[test]
fn a_write_after_a_failed_flush_arms_another() {
    let mut world = World::new(&[]);
    world.store.failing_flushes.store(2, Ordering::SeqCst);
    world.set("a", json!(1)).unwrap();
    world.advance(FLUSH_DELAY);
    world.set("b", json!(2)).unwrap();
    world.advance(FLUSH_DELAY);
    assert_eq!(
        world.store.stored(),
        stored(&[("a", json!(1)), ("b", json!(2))])
    );
}

/// The bytes an entry counts: its key's UTF-8 plus its value's JSON as UTF-8.
fn entry_bytes(key: &str, value: &Value) -> u64 {
    (key.len() + value.to_string().len()) as u64
}

/// A store holding one entry of `bytes` counted bytes under `key`, made of a string value.
fn filler(key: &str, bytes: u64) -> Value {
    let quotes_and_key = 2 + key.len() as u64;
    json!("x".repeat((bytes - quotes_and_key) as usize))
}

#[test]
fn a_store_exactly_at_the_quota_is_accepted() {
    let mut world = World::new(&[("small", json!(1))]);
    let left = QUOTA_BYTES - entry_bytes("small", &json!(1));
    let value = filler("big", left);
    assert_eq!(entry_bytes("big", &value), left);
    assert_eq!(world.set("big", value), Ok(Value::Null));
}

#[test]
fn one_byte_over_the_quota_is_refused_and_changes_nothing() {
    let mut world = World::new(&[("small", json!(1))]);
    let left = QUOTA_BYTES - entry_bytes("small", &json!(1));
    assert_eq!(
        world.set("big", filler("big", left + 1)),
        Err(HostErrorName::StorageQuotaError)
    );
    assert_eq!(world.values(), json!({ "small": 1 }));
    world.advance(FLUSH_DELAY);
    assert_eq!(world.store.flushes(), 0, "a refused write arms nothing");
}

/// Advances to one millisecond before `delay` and checks nothing was flushed, then to `delay`.
fn flushes_after(world: &mut World, delay: Duration) {
    let before = world.store.flushes();
    world.advance(delay - Duration::from_millis(1));
    assert_eq!(world.store.flushes(), before, "not before {delay:?}");
    world.advance(Duration::from_millis(1));
    assert_eq!(world.store.flushes(), before + 1, "at {delay:?}");
}

#[test]
fn a_store_just_under_one_step_flushes_after_250_ms() {
    let mut world = World::new(&[]);
    world.set("k", filler("k", BACKOFF_STEP_BYTES - 1)).unwrap();
    flushes_after(&mut world, FLUSH_DELAY);
}

#[test]
fn each_full_step_of_store_adds_250_ms_to_the_flush_delay() {
    let mut world = World::new(&[]);
    world.set("k", filler("k", BACKOFF_STEP_BYTES)).unwrap();
    flushes_after(&mut world, FLUSH_DELAY * 2);
    world
        .set("k", filler("k", 3 * BACKOFF_STEP_BYTES + 1))
        .unwrap();
    flushes_after(&mut world, FLUSH_DELAY * 4);
}

#[test]
fn a_full_store_flushes_at_most_every_5_25_s() {
    let mut world = World::new(&[]);
    world.set("k", filler("k", QUOTA_BYTES)).unwrap();
    flushes_after(&mut world, Duration::from_millis(5250));
}

#[test]
fn the_delay_follows_the_store_as_loaded() {
    let mut world = World::new(&[("big", filler("big", BACKOFF_STEP_BYTES))]);
    world.delete("missing").unwrap();
    flushes_after(&mut world, FLUSH_DELAY * 2);
}

#[test]
fn the_quota_counts_utf8_bytes_of_key_and_json() {
    // "é" is 2 bytes; "\"€\"" is 5. Characters would count 1 + 3.
    let mut world = World::new(&[]);
    let left = QUOTA_BYTES - 7;
    world.set("pad", filler("pad", left)).unwrap();
    assert_eq!(world.set("é", json!("€")), Ok(Value::Null));
    assert_eq!(
        world.set("é", json!("€x")),
        Err(HostErrorName::StorageQuotaError)
    );
    assert_eq!(
        world.values()["é"],
        json!("€"),
        "the stored value is unchanged"
    );
}

#[test]
fn replacing_a_value_counts_only_the_new_one() {
    let mut world = World::new(&[]);
    world.set("k", filler("k", QUOTA_BYTES)).unwrap();
    assert_eq!(world.set("k", filler("k", QUOTA_BYTES)), Ok(Value::Null));
    assert_eq!(world.delete("k"), Ok(Value::Null));
    assert_eq!(
        world.set("other", filler("other", QUOTA_BYTES)),
        Ok(Value::Null)
    );
}

#[test]
fn keys_must_be_1_to_256_characters() {
    let mut world = World::new(&[]);
    for key in [String::new(), "k".repeat(257)] {
        assert_eq!(world.set(&key, json!(1)), Err(HostErrorName::TypeError));
        assert_eq!(world.delete(&key), Err(HostErrorName::TypeError));
    }
    assert_eq!(world.set(&"k".repeat(256), json!(1)), Ok(Value::Null));
    assert_eq!(world.set("k", json!(1)), Ok(Value::Null));
    assert_eq!(world.values().as_object().unwrap().len(), 2);
}

#[test]
fn key_length_is_counted_as_the_sdk_counts_it() {
    // JavaScript counts UTF-16 code units: an emoji is 2, an "é" 1.
    let mut world = World::new(&[]);
    assert_eq!(world.set(&"😀".repeat(128), json!(1)), Ok(Value::Null));
    assert_eq!(
        world.set(&"😀".repeat(129), json!(1)),
        Err(HostErrorName::TypeError)
    );
    assert_eq!(world.set(&"é".repeat(256), json!(1)), Ok(Value::Null));
}

#[test]
fn malformed_arguments_are_a_type_error() {
    let mut world = World::new(&[]);
    for args in [
        json!(null),
        json!("key"),
        json!({ "key": 1, "value": 1 }),
        json!({ "value": 1 }),
        json!({ "key": "k" }),
    ] {
        assert_eq!(
            world.outcome(HostApi::StorageSet, args.clone()),
            Err(HostErrorName::TypeError),
            "{args}"
        );
    }
    for args in [json!(null), json!(1), json!({ "key": "k" })] {
        assert_eq!(
            world.outcome(HostApi::StorageDelete, args.clone()),
            Err(HostErrorName::TypeError),
            "{args}"
        );
    }
    assert_eq!(world.values(), json!({}));
}

#[test]
fn a_set_value_may_be_any_json_including_null() {
    let mut world = World::new(&[]);
    world.set("n", json!(null)).unwrap();
    world.set("o", json!({ "deep": [true, 1.5, "s"] })).unwrap();
    assert_eq!(
        world.values(),
        json!({ "n": null, "o": { "deep": [true, 1.5, "s"] } })
    );
}

fn serve_as(
    world: &mut World,
    declared: &[Permission],
    storage: bool,
    api: HostApi,
) -> Option<HostReply> {
    let plugin = Plugin {
        id: PLUGIN,
        declared,
        storage: storage.then_some(&mut world.storage),
    };
    let call = HostCall {
        id: RequestId(1),
        api,
        args: json!({ "key": "k", "value": 1 }),
    };
    serve(
        call,
        plugin,
        &world.permissions,
        &mut Clipboard::default(),
        Duration::ZERO,
        &world.timers,
    )
    .map(only_reply)
}

fn error_name(reply: Option<HostReply>) -> HostErrorName {
    match reply.expect("served").outcome {
        HostOutcome::Error(error) => error.name,
        HostOutcome::Ok(value) => panic!("expected an error, got {value}"),
    }
}

#[test]
fn every_storage_call_is_permission_checked() {
    let mut world = World::new(&[]);
    for api in [HostApi::StorageSet, HostApi::StorageDelete] {
        assert_eq!(
            error_name(serve_as(&mut world, &[], false, api)),
            HostErrorName::PermissionNotDeclaredError
        );
        world.permissions.set_grants(PLUGIN, vec![]);
        assert_eq!(
            error_name(serve_as(&mut world, &[Permission::Storage], true, api)),
            HostErrorName::PermissionDeniedError
        );
        world
            .permissions
            .set_grants(PLUGIN, vec![Permission::Storage]);
    }
    assert_eq!(world.values(), json!({}), "a refused call changes nothing");
}

#[test]
fn a_permitted_call_without_a_loaded_store_is_refused() {
    let mut world = World::new(&[]);
    assert_eq!(
        error_name(serve_as(
            &mut world,
            &[Permission::Storage],
            false,
            HostApi::StorageSet
        )),
        HostErrorName::TypeError
    );
}

#[test]
fn other_apis_are_left_to_the_rest_of_the_core() {
    let mut world = World::new(&[]);
    for api in [
        HostApi::NotchSetActive,
        HostApi::NotchExpand,
        HostApi::Fetch,
    ] {
        assert_eq!(serve_as(&mut world, &[], true, api), None, "{api:?}");
    }
}

#[test]
fn a_direct_set_and_delete_are_the_same_service() {
    let mut world = World::new(&[]);
    let timers = &world.timers;
    world
        .storage
        .set(
            StorageEntry {
                key: "k".to_owned(),
                value: json!(1),
            },
            timers,
        )
        .unwrap();
    world.storage.delete("missing", timers).unwrap();
    assert_eq!(world.values(), json!({ "k": 1 }));
}

#[test]
fn each_write_counts_a_revision_and_a_refused_one_does_not() {
    let mut world = World::new(&[]);
    assert_eq!(world.storage.revision(), 0);
    world.set("a", json!(1)).unwrap();
    world.delete("a").unwrap();
    assert_eq!(world.storage.revision(), 2);
    let big = "x".repeat(usize::try_from(QUOTA_BYTES).unwrap());
    assert_eq!(
        world.set("big", json!(big)),
        Err(HostErrorName::StorageQuotaError)
    );
    assert_eq!(world.delete(""), Err(HostErrorName::TypeError));
    assert_eq!(world.storage.revision(), 2);
}
