//! The hosting handoff in the app (spec §15.8, ADR 0030): the app elects through the folder every
//! notcho app shares, in the user's real home. As the host it runs the channel's server, writes
//! `host.json` and runs the guests' plugins in its core, admitting each as `admit` decides; as a
//! guest it holds its own plugins and hands its bundled plugin, its grants and its storage to the
//! host, keeping the storage the host writes back, or, as notcho.app, joins. The host tells the app
//! whether it hosts, the notices a guest shows as its own, and when the app is the one to update.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use notcho_core::handoff::{
    Admission, App, GuestStore, Guests, HandoffFolder, HostLock, SignedPackages, admit, granted,
    join,
};
use notcho_core::installer::BRIDGE_ABI;
use notcho_core::kv::{FileKvStore, KvStore};
use notcho_core::l10n::{self, Message};
use notcho_core::manager::{Guest as GuestPlugin, InstalledPlugin};
use notcho_core::package::read_package_file as read_package;
use notcho_core::signature::PublicKey;
use notcho_devserver::handoff::{Client, Guest, Host, Server, ToGuest, new_token};
use notcho_protocol::handoff::{
    DeviceProof, Grants, GuestApp, HostRecord, Join, LicensePage, Register, Runtime, StorageWrite,
};
use notcho_protocol::manifest::Manifest;
use notcho_protocol::wire::{self, HostNotice};

use crate::{Core, CoreError, HandoffEvents, Notice, Severity, read_package_file};

/// How long a host that yielded waits before electing again, so the guest it yielded to wins the
/// lock first.
const YIELD_GRACE: Duration = Duration::from_secs(1);

/// The app as the handoff names it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HandoffApp {
    /// What a host lists the app's plugin `from`.
    pub name: String,
    pub bundle_id: String,
    /// The user's real home folder (`getpwuid`): the App Sandbox gives the app its container as
    /// `HOME`. The shared folder is in it; `None` when the system can't say.
    pub home: Option<String>,
    /// A standalone app's bundled `.notchoplugin`, which it hands to the host while it is a guest;
    /// `None` for notcho.app.
    pub package: Option<String>,
    /// A development build (`notcho dev --standalone`): it takes no part in the handoff and hosts
    /// its own plugin, so its developer sees it whoever hosts the others.
    pub development: bool,
}

/// The running handoff; the app holds it until it quits. Stopping it, or dropping it, hands the
/// plugin back or stops hosting.
#[derive(uniffi::Object)]
pub struct Handoff(Arc<Shared>);

#[uniffi::export]
impl Handoff {
    /// Starts electing as `app`, with `core` running the plugins. An app whose handoff can't
    /// start hosts its own plugins alone, as a development build does, and is told why.
    #[uniffi::constructor]
    pub fn start(
        core: Arc<Core>,
        app: HandoffApp,
        events: Arc<dyn HandoffEvents>,
    ) -> Result<Arc<Self>, CoreError> {
        Self::elect_as(Arc::clone(&core), app, Arc::clone(&events)).inspect_err(|_| {
            _ = core.hold(false);
            events.hosting(true);
        })
    }

    /// Hands the plugin back, or stops hosting: the app quits.
    pub fn stop(&self) {
        self.0.stop();
    }
}

impl Handoff {
    fn elect_as(
        core: Arc<Core>,
        app: HandoffApp,
        events: Arc<dyn HandoffEvents>,
    ) -> Result<Arc<Self>, CoreError> {
        let invalid = |message: String| CoreError::InvalidConfig { message };
        let home = app
            .home
            .ok_or_else(|| invalid("no home folder".to_owned()))?;
        let runtime = Runtime::new(&core.2, BRIDGE_ABI).map_err(invalid)?;
        let plugin = app.package.as_deref().map(own_plugin).transpose()?;
        let development = app.development;
        let me = if plugin.is_some() {
            App::new(runtime, &app.bundle_id)
        } else {
            App::notcho(runtime, &app.bundle_id)
        };
        let shared = Arc::new(Shared {
            me,
            name: app.name,
            folder: HandoffFolder::in_home(Path::new(&home)),
            plugin,
            core,
            events,
            role: Mutex::new(Role::Stopped),
            server: Mutex::new(None),
            guests: Mutex::new(Guests::default()),
            registered: Mutex::new(false),
            prompted: Mutex::new(HashSet::new()),
            stopping: AtomicBool::new(false),
        });
        if development {
            // Never locks or writes `host.json`: no app hands its plugin to a build that
            // comes and goes with every `notcho dev` run.
            _ = shared.core.hold(false);
            shared.events.hosting(true);
            return Ok(Arc::new(Self(shared)));
        }
        shared.elect();
        let weak = Arc::downgrade(&shared);
        shared.core.6.watch(Box::new(move |plugins| {
            _ = weak.upgrade().map(|shared| shared.listed(plugins));
        }));
        // A core lists its plugins once it has run something: this runs nothing.
        _ = shared.core.command(|_, _| Vec::new());
        Ok(Arc::new(Self(shared)))
    }
}

impl Drop for Handoff {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// The id and bytes of the package at `path`.
fn own_plugin(path: &str) -> Result<(String, Vec<u8>), CoreError> {
    let bytes = read_package_file(path)?;
    let refused = |message: String| CoreError::InvalidCommand { message };
    let package = read_package(&mut bytes.as_slice()).map_err(|e| refused(e.to_string()))?;
    let (manifest, _) = Manifest::parse(&package.manifest).map_err(|e| refused(e.to_string()))?;
    Ok((manifest.id().to_owned(), bytes))
}

enum Role {
    /// Electing, or a guest of the host it found.
    Electing(Client),
    /// Hosting, holding the lock.
    Hosting(#[allow(dead_code, reason = "held for its lock")] HostLock),
    Stopped,
}

struct Shared {
    core: Arc<Core>,
    events: Arc<dyn HandoffEvents>,
    me: App,
    name: String,
    folder: HandoffFolder,
    /// A standalone app's own plugin: its id and package.
    plugin: Option<(String, Vec<u8>)>,
    role: Mutex<Role>,
    /// The channel's server, while hosting with one.
    server: Mutex<Option<Server>>,
    /// The guests' plugins, while hosting.
    guests: Mutex<Guests>,
    /// Whether the own plugin was registered with the current client.
    registered: Mutex<bool>,
    /// The update prompts shown since the app launched.
    prompted: Mutex<HashSet<String>>,
    /// Stopped for good: the app quits.
    stopping: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Puts what `start` makes in `slot`, holding the slot while `start` runs: a callback `start` sets
/// off on another thread that writes the slot then waits, and lands after it rather than under it.
/// (`*lock(slot) = start()` would run `start` first: an assignment evaluates its value first.)
fn start_in<T>(slot: &Mutex<T>, start: impl FnOnce() -> T) {
    let mut held = lock(slot);
    *held = start();
}

impl Shared {
    /// Elects (again): a guest until it wins the lock. notcho.app joins whoever hosts.
    fn elect(self: &Arc<Self>) {
        let side = Arc::new(GuestSide(Arc::clone(self)));
        *lock(&self.registered) = false;
        start_in(&self.role, || {
            let client = Client::start(self.folder.clone(), self.me.clone(), side);
            if self.plugin.is_none() {
                client.join(Join {
                    app: self.guest_app(),
                    runtime: self.me.runtime.version.to_string(),
                    abi: self.me.runtime.abi,
                });
            }
            Role::Electing(client)
        });
        self.listed(&self.core.6.latest());
    }

    fn guest_app(&self) -> GuestApp {
        GuestApp {
            name: self.name.clone(),
            bundle_id: self.me.bundle_id.clone(),
            icon: None,
        }
    }

    /// The core listed its plugins: a guest registers its own once installed, and sends its grants
    /// as the user changes them.
    fn listed(&self, plugins: &[InstalledPlugin]) {
        let Some((id, package)) = &self.plugin else {
            return;
        };
        let role = lock(&self.role);
        let (Role::Electing(client), Some(listed)) = (&*role, plugins.iter().find(|p| p.id == *id))
        else {
            return;
        };
        let mut registered = lock(&self.registered);
        // Grants and a license token sent again unchanged change nothing on the host.
        if *registered {
            let granted = listed.granted.clone();
            client.grants(Grants {
                plugin: id.clone(),
                granted,
                license: listed.token.clone(),
            });
        } else {
            client.register(id, self.register(package, listed));
        }
        *registered = true;
    }

    fn register(&self, package: &[u8], listed: &InstalledPlugin) -> Register {
        Register {
            package: Register::encode(package),
            grants: listed.granted.clone(),
            storage: self
                .store(&listed.id)
                .load()
                .unwrap_or_default()
                .into_iter()
                .collect(),
            app: self.guest_app(),
            runtime: self.me.runtime.version.to_string(),
            abi: self.me.runtime.abi,
            license: listed.token.clone(),
            // The client proves the device key for each host's nonce (NOT-543).
            device: None,
        }
    }

    /// The own plugin's store in the app's container, as the core keeps it.
    fn store(&self, plugin: &str) -> FileKvStore {
        let path: PathBuf = self
            .core
            .5
            .join("plugins")
            .join(plugin)
            .join("storage.json");
        FileKvStore::new(path)
    }

    /// Won the lock: listens, writes `host.json`, and lets the plugins run.
    fn host(self: &Arc<Self>, lock_held: HostLock) {
        let mut role = lock(&self.role);
        // Without its channel it still hosts its own plugins; guests find no host to join.
        *lock(&self.server) = self.listen(&lock_held).map_err(|e| self.tell(&e)).ok();
        *role = Role::Hosting(lock_held);
        drop(role);
        _ = self.core.hold(false);
        self.events.hosting(true);
    }

    fn listen(self: &Arc<Self>, held: &HostLock) -> std::io::Result<Server> {
        // The last host's record goes first: if anything below fails, guests wait for a record
        // rather than keep trying a host that is gone.
        self.folder.clear_record(held)?;
        let token = new_token()?;
        let server = Server::start(&token, Arc::new(HostSide(Arc::clone(self))))?;
        let record = HostRecord {
            port: server.port(),
            token,
            runtime: self.me.runtime.version.to_string(),
            abi: self.me.runtime.abi,
            bundle_id: self.me.bundle_id.clone(),
            pid: std::process::id(),
        };
        self.folder.write_record(held, &record)?;
        Ok(server)
    }

    fn send(&self, connection: u64, message: &ToGuest) {
        _ = lock(&self.server)
            .as_ref()
            .map(|server| server.send(connection, message));
    }

    /// A guest outranks this host (a standalone app; notcho.app never yields): it tells the guest,
    /// stops its guests' plugins, holds its own, releases the lock, and elects again once the
    /// guest has taken it.
    fn step_down(self: &Arc<Self>, connection: u64) {
        self.send(connection, &ToGuest::Yield);
        _ = self.core.command(move |driver, timers| {
            let mut calls = driver.drop_guests(timers);
            calls.extend(driver.hold(true, timers));
            calls
        });
        self.core.7.store(true, Ordering::SeqCst);
        *lock(&self.guests) = Guests::default();
        *lock(&self.server) = None;
        *lock(&self.role) = Role::Stopped;
        self.events.hosting(false);
        let shared = Arc::clone(self);
        thread::spawn(move || {
            thread::sleep(YIELD_GRACE);
            if !shared.stopping.load(Ordering::SeqCst) {
                shared.elect();
            }
        });
    }

    /// The shared folder failed: it hosts its own plugins alone, as an app whose handoff can't
    /// start does, and says why.
    fn alone(&self, error: &std::io::Error) {
        *lock(&self.role) = Role::Stopped;
        self.tell(error);
        _ = self.core.hold(false);
        self.events.hosting(true);
    }

    fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        *lock(&self.server) = None;
        *lock(&self.role) = Role::Stopped;
    }

    /// This app is the older one: it shows why and prompts its user to update, once per launch
    /// for each prompt (NOT-512). A guest registers again on every connection; the prompt names
    /// the other app and the versions at odds, so a new version prompts again.
    fn outdated(&self, message: &Message) {
        let message = l10n::render(message);
        if lock(&self.prompted).insert(message.clone()) {
            self.events.outdated(Notice {
                severity: Severity::Warning,
                plugin: None,
                message,
            });
        }
    }

    /// The client reaches no host (NOT-512): the app draws alone, its own plugins with it, and
    /// says why; reaching one again, it holds them and stops drawing, as a guest does.
    fn reachable(&self, reachable: bool) {
        if !reachable {
            let message = l10n::render(&Message::new("handoff-unreachable"));
            let severity = Severity::Warning;
            self.events.notice(Notice {
                severity,
                plugin: None,
                message,
            });
        }
        _ = self.core.hold(reachable);
        self.events.hosting(!reachable);
    }

    /// Tells the guest on `connection`, the app called `guest`, what `admit` or `join` decided:
    /// nothing more when its plugin runs here.
    fn answer(self: &Arc<Self>, connection: u64, guest: &str, decided: Admission) {
        let notice = |message: &Message| HostNotice {
            severity: wire::Severity::Warning,
            plugin: None,
            message: l10n::render(message),
        };
        let to_guest = match decided {
            Admission::Yield => return self.step_down(connection),
            Admission::Refuse(message) => ToGuest::Notice(notice(&message)),
            Admission::Outdated { host: true, reason } => {
                let update = Message::new("handoff-update-host")
                    .arg("host", self.name.clone())
                    .arg("app", guest.to_owned());
                self.outdated(&update.arg("reason", reason.clone()));
                let shown = Message::new("handoff-host-outdated")
                    .arg("app", guest.to_owned())
                    .arg("host", self.name.clone());
                ToGuest::Notice(notice(&shown.arg("reason", reason)))
            }
            Admission::Outdated { reason, .. } => ToGuest::Outdated(notice(&reason)),
            Admission::Host(_) => return,
        };
        self.send(connection, &to_guest);
    }

    fn tell(&self, error: &std::io::Error) {
        let message =
            l10n::render(&Message::new("handoff-channel").arg("error", error.to_string()));
        let severity = Severity::Error;
        self.events.notice(Notice {
            severity,
            plugin: None,
            message,
        });
    }
}

/// The guest's side: what its client hears.
struct GuestSide(Arc<Shared>);

impl Guest for GuestSide {
    fn hosting(&self, lock: HostLock) {
        self.0.host(lock);
    }

    fn alone(&self, error: std::io::Error) {
        self.0.alone(&error);
    }

    fn reachable(&self, reachable: bool) {
        self.0.reachable(reachable);
    }

    fn storage(&self, write: StorageWrite) {
        // Only the own plugin's: the id names a folder in the app's container.
        let own = self.0.plugin.iter().filter(|(id, _)| *id == write.plugin);
        let entries = write.entries.into_iter().collect();
        own.for_each(|(id, _)| _ = self.0.store(id).flush(&entries));
    }

    fn outdated(&self, notice: HostNotice) {
        let update = Message::new("handoff-update").arg("app", self.0.name.clone());
        self.0.outdated(&update.arg("reason", notice.message));
    }

    fn device_proof(&self, nonce: &str) -> Option<DeviceProof> {
        let (sender, proved) = std::sync::mpsc::sync_channel(1);
        let nonce = nonce.to_owned();
        let queued = self.0.core.command(move |driver, _| {
            _ = sender.send(driver.manager().device_proof(&nonce));
            Vec::new()
        });
        queued.ok().and_then(|()| proved.recv().ok()).flatten()
    }

    fn license(&self, page: LicensePage) {
        // Its core opens only an installed paid plugin's page: the app's own.
        _ = self.0.core.open_license(page.plugin, page.restore);
    }

    fn notice(&self, notice: HostNotice) {
        // The same three, in the same order.
        let severity =
            [Severity::Info, Severity::Warning, Severity::Error][notice.severity as usize];
        let (plugin, message) = (notice.plugin, notice.message);
        self.0.events.notice(Notice {
            severity,
            plugin,
            message,
        });
    }
}

/// The host's side: what its server hears from the guests.
struct HostSide(Arc<Shared>);

impl Host for HostSide {
    fn register(&self, connection: u64, register: Register, device: Option<PublicKey>) {
        let shared = Arc::clone(&self.0);
        let guest = register.app.name.clone();
        let (sender, decided) = std::sync::mpsc::sync_channel(1);
        let queued = self.0.core.command(move |driver, timers| {
            let (calls, decision) = shared.admit(driver, timers, connection, register, device);
            _ = sender.send(decision);
            calls
        });
        let decision = queued.ok().and_then(|()| decided.recv().ok());
        // None: the core stopped, as the app quits.
        _ = decision.map(|decision| self.0.answer(connection, &guest, decision));
    }

    fn join(&self, connection: u64, joined: Join) {
        let decision = match joined.runtime() {
            Ok(runtime) => join(&self.0.me, &App::notcho(runtime, &joined.app.bundle_id)),
            Err(_) => Admission::Refuse(Message::new("handoff-invalid")),
        };
        self.0.answer(connection, &joined.app.name, decision);
    }

    fn unregister(&self, connection: u64, plugin: String) {
        let shared = Arc::clone(&self.0);
        _ = self.0.core.command(move |driver, timers| {
            let owned = lock(&shared.guests).remove(connection, &plugin);
            if owned {
                driver.drop_guest(&plugin, timers).unwrap_or_default()
            } else {
                Vec::new()
            }
        });
    }

    fn grants(&self, connection: u64, grants: Grants) {
        let shared = Arc::clone(&self.0);
        _ = self.0.core.command(move |driver, timers| {
            let owned = lock(&shared.guests).connection(&grants.plugin) == Some(connection);
            let manifest = driver.manager().manifest(&grants.plugin).filter(|_| owned);
            let held = manifest.map(|manifest| granted(manifest, &grants.granted));
            held.map(|held| {
                let mut calls = (driver.grant(&grants.plugin, held, timers)).unwrap_or_default();
                let licensed = driver.set_license(&grants.plugin, grants.license, timers);
                calls.extend(licensed.unwrap_or_default());
                calls
            })
            .unwrap_or_default()
        });
    }

    fn disconnected(&self, connection: u64) {
        let shared = Arc::clone(&self.0);
        _ = self.0.core.command(move |driver, timers| {
            let gone = lock(&shared.guests).disconnected(connection);
            gone.iter()
                .flat_map(|plugin| driver.drop_guest(plugin, timers).unwrap_or_default())
                .collect()
        });
    }
}

impl Shared {
    /// The host's answer to `register` (spec §15.8): `admit`'s, then the guest's plugin runs.
    fn admit(
        self: &Arc<Self>,
        driver: &mut notcho_core::driver::Driver,
        timers: &dyn notcho_core::scheduler::Scheduler,
        connection: u64,
        register: Register,
        device: Option<PublicKey>,
    ) -> (Vec<notcho_core::host::HostCall>, Admission) {
        let (Ok(package), Ok(runtime)) = (register.package(), register.runtime()) else {
            let reason = Message::new("handoff-invalid");
            let refused = Message::new("handoff-refused").arg("app", register.app.name);
            return (Vec::new(), Admission::Refuse(refused.arg("reason", reason)));
        };
        let guest = App::new(runtime, &register.app.bundle_id);
        let trust = SignedPackages {
            revoked: driver.manager().registry().revoked(),
            marketplaces: driver.manager().marketplaces().to_vec(),
            blocks: driver.manager().registry().blocks().to_vec(),
        };
        let developer = driver.settings().developer_connection;
        let mut guests = lock(&self.guests);
        let manager = driver.manager();
        let here = |id: &str| manager.registry().get(id).is_some() || manager.is_side_loaded(id);
        let taken = |id: &str| {
            here(id)
                .then(|| self.name.clone())
                .or_else(|| guests.source(connection, id))
        };
        let manifest = match admit(&self.me, &guest, &package, &trust, developer, &taken) {
            Admission::Host(manifest) => manifest,
            other => return (Vec::new(), other),
        };
        let plugin = manifest.id().to_owned();
        guests.add(connection, &plugin, &register.app.name);
        drop(guests);
        let entries = register.storage.into_iter().collect();
        // Weak: the core keeps the store, and the handoff keeps the core.
        let shared = Arc::downgrade(self);
        let (writer, to) = (plugin.clone(), connection);
        let sink = move |entries: &notcho_core::kv::Entries| {
            let entries = entries.clone().into_iter().collect();
            let write = StorageWrite {
                plugin: writer.clone(),
                entries,
            };
            _ = shared
                .upgrade()
                .map(|shared| shared.send(to, &ToGuest::Storage(write)));
        };
        let store = Arc::new(GuestStore::new(entries, Box::new(sink)));
        let (shared, plugin) = (Arc::downgrade(self), plugin.clone());
        // Buy… and Restore Purchase… for it: the guest opens the page with its own device key.
        let open_license = move |restore| {
            let page = LicensePage {
                plugin: plugin.clone(),
                restore,
            };
            _ = (shared.upgrade()).map(|shared| shared.send(to, &ToGuest::License(page)));
        };
        let guest = GuestPlugin {
            package,
            granted: register.grants,
            store,
            app: register.app.name,
            license: register.license,
            device,
            open_license: Arc::new(open_license),
        };
        let calls = driver.host_guest(guest, timers);
        (calls.unwrap_or_default(), Admission::Host(manifest))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, TryLockError};

    use super::start_in;

    #[test]
    fn what_starts_in_a_slot_finds_it_held_so_its_callback_cannot_be_overwritten() {
        let slot = Mutex::new(0);
        start_in(&slot, || {
            // A client that wins at once calls back into the slot from its own thread: it
            // waits, and its role lands after this one rather than under it.
            assert!(matches!(slot.try_lock(), Err(TryLockError::WouldBlock)));
            1
        });
        assert_eq!(*slot.lock().unwrap(), 1);
    }
}
