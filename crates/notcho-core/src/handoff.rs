//! The hosting handoff's decisions (ADR 0030, spec §15.8): who hosts the user's notch among the
//! notcho apps running, whether the host runs a guest's plugin, the guests it runs, and a guest
//! plugin's storage, kept in memory and written back to its app. [`HandoffFolder`] is the shared
//! folder's `host.lock` and `host.json`; the loopback channel is the adapters'; the package's
//! signature is checked through [`PackageTrust`].

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Write as _};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use notcho_protocol::handoff::{HostRecord, Runtime};
use notcho_protocol::manifest::Manifest;
use notcho_protocol::permission::Permission;

use crate::catalog::Block;
use crate::installer::{InstallError, check_abi, parse_for_host};
use crate::kv::{Entries, KvError, KvStore};
use crate::l10n::Message;
use crate::package::{read_package_file, read_package_file_and_signature};
use crate::signature::PublicKey;
use crate::trust::{Pin, check_package};

/// A notcho app taking part in the handoff: its runtime, its bundle id, and whether it is notcho.app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub runtime: Runtime,
    pub bundle_id: String,
    notcho: bool,
}

impl App {
    /// A standalone app, which hands its one plugin over.
    #[must_use]
    pub fn new(runtime: Runtime, bundle_id: &str) -> Self {
        let bundle_id = bundle_id.to_owned();
        let notcho = false;
        Self {
            runtime,
            bundle_id,
            notcho,
        }
    }

    /// notcho.app: it manages the user's plugins and has none of its own to hand over, so it joins
    /// (`handoff.join`) rather than registers. Known only by saying so: any process of the user's
    /// that knows the token can join as notcho.app, so the role is trusted no more than the token
    /// (ADR 0030); package signatures are what gate the plugins it hosts.
    #[must_use]
    pub fn notcho(runtime: Runtime, bundle_id: &str) -> Self {
        let notcho = true;
        Self {
            notcho,
            ..Self::new(runtime, bundle_id)
        }
    }
}

/// Whether two apps can share the notch: runtimes of the same major version (§21).
#[must_use]
pub fn can_share(a: &App, b: &App) -> bool {
    a.runtime.version.major() == b.runtime.version.major()
}

/// Whether `newcomer` should host in place of `host` (ADR 0030, "Who hosts"): only within a major
/// version, notcho.app before any standalone app, else the newer runtime; on a tie the app that
/// started first, the host, keeps hosting. Whether the host can run the newcomer's plugin plays no
/// part: the older app updates instead (2026-12-26).
#[must_use]
pub fn outranks(newcomer: &App, host: &App) -> bool {
    if !can_share(newcomer, host) || host.notcho {
        return false;
    }
    newcomer.notcho || newcomer.runtime.version > host.runtime.version
}

/// What an app does after trying for `host.lock`.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// It holds the lock: it hosts, and writes `host.json`.
    Host,
    /// It registers its plugin with the host `host.json` names.
    Register(HostRecord),
    /// No host to register with yet (it is still starting, or its record is bad): try again.
    Wait,
    /// The host runs a newer major version: the app is the one to update, for this reason, and its
    /// plugins aren't shown until then.
    Outdated(Message),
}

/// The election (ADR 0030): the app that holds the lock hosts; another registers with the host
/// `host_json` names, even one of an older major version, which learns from it to update, unless
/// the host's major version is newer.
#[must_use]
pub fn elect(me: &App, locked: bool, host_json: Option<&str>) -> Step {
    if locked {
        return Step::Host;
    }
    let Some(record) = host_json.and_then(|json| HostRecord::parse(json).ok()) else {
        return Step::Wait;
    };
    let runtime = record
        .runtime()
        .expect("HostRecord::parse checks the runtime");
    if runtime.version.major() > me.runtime.version.major() {
        return Step::Outdated(major(&me.runtime, &runtime));
    }
    Step::Register(record)
}

/// Why runtimes `of` and `with` don't share the notch.
fn major(of: &Runtime, with: &Runtime) -> Message {
    Message::new("handoff-major")
        .arg("guest", of.version.to_string())
        .arg("host", with.version.to_string())
}

/// A new channel token, `bytes` from the OS's random source, in lowercase hex.
#[must_use]
pub fn token(bytes: [u8; 32]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// Who signed a package (§13.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signature {
    /// By the developer key with this fingerprint.
    Signed {
        developer: String,
    },
    Unsigned,
}

/// The `PackageTrust` port: checks a package's developer signature (§13.6). [`SignedPackages`] is
/// the hosts' one; [`UnsignedPackages`] is a fake.
pub trait PackageTrust: Send + Sync {
    /// Who signed `package`; an error says why its signature doesn't verify.
    fn verify(&self, package: &[u8]) -> Result<Signature, String>;

    /// Why a marketplace blocked `version` of `plugin` (ADR 0031's 2026-12-27 amendment), if one
    /// did; none by default.
    fn blocked(&self, _plugin: &str, _version: &str) -> Option<String> {
        None
    }
}

/// The real check (ADR 0031): `notcho.sig` verified by [`check_package`] as a first install, so a
/// bad signature, or one by a `revoked` key, is an error even in Developer Mode, and a package
/// without one is unsigned, which [`admit`] takes only in Developer Mode. A countersignature by
/// one of `marketplaces` verifies too. A version one of `blocks` names is blocked.
#[derive(Debug, Default, Clone)]
pub struct SignedPackages {
    pub revoked: Vec<PublicKey>,
    pub marketplaces: Vec<(String, PublicKey)>,
    pub blocks: Vec<Block>,
}

impl PackageTrust for SignedPackages {
    fn verify(&self, package: &[u8]) -> Result<Signature, String> {
        let (read, signature) =
            read_package_file_and_signature(&mut &*package).map_err(|e| e.to_string())?;
        let signed = check_package(
            &read,
            signature.as_deref(),
            &Pin::NotInstalled,
            &self.revoked,
            &self.marketplaces,
        )
        .map_err(|e| e.to_string())?;
        Ok(
            signed.map_or(Signature::Unsigned, |signed| Signature::Signed {
                developer: signed.developer.fingerprint(),
            }),
        )
    }

    fn blocked(&self, plugin: &str, version: &str) -> Option<String> {
        let block = self.blocks.iter().find(|b| b.covers(plugin, version))?;
        Some(block.reason.clone())
    }
}

/// Every package unsigned: a fake, for tests of what follows the signature.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnsignedPackages;

impl PackageTrust for UnsignedPackages {
    fn verify(&self, _: &[u8]) -> Result<Signature, String> {
        Ok(Signature::Unsigned)
    }
}

/// The host's answer to a guest's `handoff.register`.
#[derive(Debug, Clone)]
pub enum Admission {
    /// It runs the plugin, whose manifest this is.
    Host(Box<Manifest>),
    /// The guest outranks it: it steps down (`handoff.yield`) for the guest to host.
    Yield,
    /// Told to the guest (`handoff.notice`), which shows its plugin nowhere.
    Refuse(Message),
    /// A version mismatch, for `reason`: the guest's plugin isn't shown until the older app updates,
    /// the host (`host`) or the guest (`handoff.outdated`). Neither yields (2026-12-26).
    Outdated { host: bool, reason: Message },
}

impl Admission {
    fn outdated(host: &App, guest: &App, reason: Message) -> Self {
        let host = host.runtime.version < guest.runtime.version;
        Self::Outdated { host, reason }
    }
}

/// Checks a guest's plugin as an install (§12.3) for `host`, this build: its major version, its
/// signature (an unsigned one only in `developer_mode`), its package and manifest, `engines.notcho`,
/// `build.abi` and whether a marketplace blocked its version, which refuses it even from a guest
/// that outranks the host. A guest that outranks the host makes it yield; a plugin it can't run for a
/// version mismatch makes the older app update; one that isn't valid is refused with why, as is a
/// plugin id `taken` names a source of (the app or `notcho` it runs from).
pub fn admit(
    host: &App,
    guest: &App,
    package: &[u8],
    trust: &dyn PackageTrust,
    developer_mode: bool,
    taken: &dyn Fn(&str) -> Option<String>,
) -> Admission {
    let app = guest.bundle_id.as_str();
    if !can_share(guest, host) {
        return Admission::outdated(host, guest, major(&guest.runtime, &host.runtime));
    }
    let refuse = |reason: Message| {
        Admission::Refuse(
            Message::new("handoff-refused")
                .arg("app", app)
                .arg("reason", reason),
        )
    };
    match trust.verify(package) {
        Err(error) => return refuse(Message::new("handoff-signature").arg("error", error)),
        Ok(Signature::Unsigned) if !developer_mode => {
            return Admission::Refuse(Message::new("handoff-unsigned").arg("app", app));
        }
        Ok(_) => {}
    }
    let read = match read_package_file(&mut &*package) {
        Ok(read) => read,
        Err(e) => return refuse(e.message()),
    };
    let checked = parse_for_host(&read.manifest, &host.runtime.version.to_string())
        .and_then(|(manifest, _)| check_abi(&manifest).map(|()| manifest));
    // Before the guest may outrank the host: a blocked plugin runs nowhere.
    if let Ok(manifest) = &checked {
        let version = manifest.version().to_string();
        if let Some(reason) = trust.blocked(manifest.id(), &version) {
            let blocked = Message::new("handoff-blocked").arg("version", version);
            return refuse(blocked.arg("reason", reason));
        }
    }
    if outranks(guest, host) {
        return Admission::Yield;
    }
    let manifest = match checked {
        Ok(manifest) => manifest,
        Err(e @ (InstallError::Engines { .. } | InstallError::Abi { .. })) => {
            return Admission::outdated(host, guest, e.message());
        }
        Err(e) => return refuse(e.message()),
    };
    if let Some(source) = taken(manifest.id()) {
        let plugin = manifest.id().to_owned();
        let message = Message::new("handoff-taken").arg("plugin", plugin);
        return Admission::Refuse(message.arg("source", source).arg("app", app));
    }
    Admission::Host(Box::new(manifest))
}

/// The host's answer to notcho.app's `handoff.join` (`joiner`): a standalone host yields; across
/// major versions the older app updates; another notcho.app keeps hosting and says so.
#[must_use]
pub fn join(host: &App, joiner: &App) -> Admission {
    if !can_share(joiner, host) {
        return Admission::outdated(host, joiner, major(&joiner.runtime, &host.runtime));
    }
    if outranks(joiner, host) {
        return Admission::Yield;
    }
    Admission::Refuse(Message::new("handoff-notcho-hosts"))
}

/// The guest apps' plugins a host runs, by plugin id: the connection that registered each and
/// its app's name.
#[derive(Debug, Default)]
pub struct Guests {
    plugins: BTreeMap<String, (u64, String)>,
}

impl Guests {
    /// `connection` registered `plugin` from the app called `app`.
    pub fn add(&mut self, connection: u64, plugin: &str, app: &str) {
        self.plugins
            .insert(plugin.to_owned(), (connection, app.to_owned()));
    }

    /// The app another connection runs `plugin` from, which refuses `connection`'s copy.
    #[must_use]
    pub fn source(&self, connection: u64, plugin: &str) -> Option<String> {
        let (owner, app) = self.plugins.get(plugin)?;
        (*owner != connection).then(|| app.clone())
    }

    /// The connection `plugin` came from.
    #[must_use]
    pub fn connection(&self, plugin: &str) -> Option<u64> {
        self.plugins.get(plugin).map(|(connection, _)| *connection)
    }

    /// `connection` unregistered `plugin`: whether it was that connection's.
    pub fn remove(&mut self, connection: u64, plugin: &str) -> bool {
        let owned = self.connection(plugin) == Some(connection);
        if owned {
            self.plugins.remove(plugin);
        }
        owned
    }

    /// `connection` closed: the plugins it registered, which go.
    pub fn disconnected(&mut self, connection: u64) -> Vec<String> {
        let gone: Vec<String> = self
            .plugins
            .iter()
            .filter(|(_, (owner, _))| *owner == connection)
            .map(|(plugin, _)| plugin.clone())
            .collect();
        for plugin in &gone {
            self.plugins.remove(plugin);
        }
        gone
    }

    /// Every guest plugin, by id.
    #[must_use]
    pub fn plugins(&self) -> Vec<String> {
        self.plugins.keys().cloned().collect()
    }
}

/// A guest plugin's storage on the host (ADR 0030, "Storage"): the entries its app sent, kept in
/// memory; each committed write is handed to `sink`, which sends it back (`handoff.storage`) for
/// the guest to write to its own container.
pub struct GuestStore {
    entries: Mutex<Entries>,
    sink: Box<dyn Fn(&Entries) + Send + Sync>,
}

impl GuestStore {
    #[must_use]
    pub fn new(entries: Entries, sink: Box<dyn Fn(&Entries) + Send + Sync>) -> Self {
        Self {
            entries: Mutex::new(entries),
            sink,
        }
    }
}

impl KvStore for GuestStore {
    fn load(&self) -> Result<Entries, KvError> {
        Ok(self
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }

    fn flush(&self, entries: &Entries) -> Result<(), KvError> {
        entries.clone_into(&mut self.entries.lock().unwrap_or_else(PoisonError::into_inner));
        (self.sink)(entries);
        Ok(())
    }
}

/// What the host grants a guest's plugin of the grants its app `sent`: only what its manifest
/// declares, in the manifest's order.
#[must_use]
pub fn granted(manifest: &Manifest, sent: &[Permission]) -> Vec<Permission> {
    let declared = manifest.permissions().iter().copied();
    declared
        .filter(|permission| sent.contains(permission))
        .collect()
}

/// The folder every notcho app shares for the handoff (ADR 0030): `host.lock`, which the host holds
/// with an exclusive `flock` the kernel drops when it exits or crashes, and `host.json`.
#[derive(Debug, Clone)]
pub struct HandoffFolder {
    dir: PathBuf,
}

/// `host.lock`, held while this app hosts; dropping it lets the others elect a host.
#[derive(Debug)]
pub struct HostLock(#[allow(dead_code, reason = "held for its lock")] File);

impl HandoffFolder {
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The folder in the user's real home `home` (on macOS the host reads it with `getpwuid`: the
    /// App Sandbox gives an app its container as `HOME`), where this OS keeps it.
    #[must_use]
    pub fn in_home(home: &std::path::Path) -> Self {
        Self::new(home.join(Self::in_home_on(std::env::consts::OS)))
    }

    /// Where the folder is under the home folder on `os` (`std::env::consts::OS`): the per-user
    /// app data every notcho app of the user's finds the same way.
    #[must_use]
    pub fn in_home_on(os: &str) -> &'static str {
        match os {
            "macos" => "Library/Application Support/dev.notchonotcho.handoff",
            "windows" => "AppData/Local/dev.notchonotcho.handoff",
            _ => ".local/state/dev.notchonotcho.handoff",
        }
    }

    /// Where `host.lock` and `host.json` live.
    #[must_use]
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// Tries for `host.lock` without waiting, making the folder when it is missing: `None` while
    /// another app holds it.
    pub fn try_lock(&self) -> io::Result<Option<HostLock>> {
        fs::create_dir_all(&self.dir)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("host.lock"))?;
        match file.try_lock() {
            Err(TryLockError::WouldBlock) => Ok(None),
            locked => locked
                .map(|()| Some(HostLock(file)))
                .map_err(io::Error::from),
        }
    }

    /// Replaces `host.json` whole with `record`, readable by the user alone; only the lock's
    /// holder writes it.
    pub fn write_record(&self, _: &HostLock, record: &HostRecord) -> io::Result<()> {
        let json = serde_json::to_vec(record).expect("a record serialises");
        let temp = self.dir.join("host.json.tmp");
        let mut options = OpenOptions::new();
        options.create(true).truncate(true).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temp)?;
        file.write_all(&json)?;
        file.sync_all()?;
        fs::rename(temp, self.dir.join("host.json"))
    }

    /// Removes `host.json`, as a new host does before it writes its own: a host that then fails
    /// to write it leaves guests waiting for a record rather than trying the last host's.
    pub fn clear_record(&self, _: &HostLock) -> io::Result<()> {
        match fs::remove_file(self.dir.join("host.json")) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            removed => removed,
        }
    }

    /// `host.json`'s text; `None` before a host wrote one.
    pub fn read_record(&self) -> io::Result<Option<String>> {
        match fs::read_to_string(self.dir.join("host.json")) {
            Ok(json) => Ok(Some(json)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}
