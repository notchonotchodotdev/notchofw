//! The host ports as the Swift host implements them (spec §6, ADR 0006). Frames cross as their
//! protocol JSON (§14.2), which the simulator's host reads too; what the wire doesn't carry
//! crosses as UniFFI records. Every method is called on the core's thread, returns nothing and
//! must not block. Only declarations: UniFFI generates the Swift side's glue at each trait, which
//! only the Swift tests reach (`coverage-allowlist.md`).

#[uniffi::export(with_foreign)]
pub trait Presenter: Send + Sync {
    /// A `StateFrame` as protocol JSON.
    fn apply_state(&self, frame: String);
    /// A `RenderFrame` as protocol JSON.
    fn render(&self, frame: String);
    /// The decoded pixels of `plugin`'s `Image` with `src` (spec §10.5): `width` × `height`, 8-bit
    /// RGBA row by row. A newer image for the same `src` replaces it.
    fn image(&self, plugin: String, src: String, width: u32, height: u32, rgba: Vec<u8>);
    /// The core forgot `plugin`'s images (it stopped, crashed or reloaded): drop their pixels.
    /// Its next start sends them again.
    fn forget_images(&self, plugin: String);
}

#[uniffi::export(with_foreign)]
pub trait Clipboard: Send + Sync {
    /// Answered with a `clipboardText` host event carrying the same `request_id`.
    fn read_text(&self, request_id: u64);
    fn write_text(&self, text: String);
}

#[uniffi::export(with_foreign)]
pub trait UrlOpener: Send + Sync {
    /// An `https:` or `mailto:` URL the core has checked.
    /// Not `open`: UniFFI writes a Swift keyword into the C header escaped, which C rejects.
    fn open_url(&self, url: String);
}

#[uniffi::export(with_foreign)]
pub trait PermissionPrompter: Send + Sync {
    /// Answered with a `permissionDecision` host event carrying `request.id`.
    fn prompt(&self, request: PermissionPrompt);
    /// The core cancelled the prompt; one the user already answered ignores it.
    fn dismiss(&self, request_id: u64);
}

#[uniffi::export(with_foreign)]
pub trait Notifier: Send + Sync {
    fn notify(&self, notice: Notice);
}

/// Hears the user's settings, so the host can apply those it owns: the hotkey and hiding the notch
/// from screen sharing (spec §15.6).
#[uniffi::export(with_foreign)]
pub trait SettingsObserver: Send + Sync {
    /// Every setting under its key, as JSON the settings file stores: when the core is built (for
    /// its first input, and again after a crash), and after each change.
    fn settings_changed(&self, settings: String);
}

/// Hears the installed plugins, for the menu bar's toggles and Settings → Plugins, and the in-app
/// store, for Settings → Store (spec §15.6).
#[uniffi::export(with_foreign)]
pub trait PluginsObserver: Send + Sync {
    /// Every installed plugin, highest priority first, as a JSON array of `{ id, name, version,
    /// enabled, requested, granted, error }` (permissions by their manifest names; `error` is
    /// why it was disabled, or `null`): when the core is built, and after each input or command
    /// that changed any of it.
    fn plugins_changed(&self, plugins: String);

    /// The in-app store as JSON, `{ state, error, marketplace, query, category, categories,
    /// listings: [{ id, name, summary, category, domain, rating, version, permissions, installed,
    /// action }] }` (`notcho_core::store::StoreView`, spec §13.6): when the core is built, and
    /// after each input or command that changed it.
    fn store_changed(&self, store: String);
}

/// Where the core's and plugins' logs go: the host writes them to the system log.
#[uniffi::export(with_foreign)]
pub trait LogPort: Send + Sync {
    fn log(&self, level: LogLevel, plugin: Option<String>, message: String);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// An install result, error or warning the host shows the user.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Notice {
    pub severity: Severity,
    /// The plugin it is about, if any.
    pub plugin: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// The installed plugin an update replaces.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Replaces {
    pub version: String,
    /// The new version is lower, so the user must confirm it explicitly.
    pub downgrade: bool,
    /// The new version needs a license and the installed one doesn't (NOT-547).
    pub paid: bool,
}

/// What the permission prompt shows (spec §12.3); permissions by their manifest names.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PermissionPrompt {
    pub id: u64,
    pub plugin: String,
    pub name: String,
    pub author: Option<String>,
    pub version: String,
    pub permissions: Vec<String>,
    pub replaces: Option<Replaces>,
    /// Shown already granted: on an update, the previous grants still asked for.
    pub preselected: Vec<String>,
    /// Who signed the package (ADR 0031); `None` when it is unsigned.
    pub signer: Option<Signer>,
}

/// A package's verified signature, as the prompt shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Signer {
    /// The developer key's fingerprint: `3f2a 91c0 7be4 05d1`.
    pub fingerprint: String,
    /// The marketplace that countersigned it.
    pub marketplace: Option<String>,
    /// An update of a plugin installed unsigned: now it is signed.
    pub newly_signed: bool,
}

/// Hears the developer connection's sessions (spec §13.4), for Settings → Developer. Called on
/// the session's thread.
#[uniffi::export(with_foreign)]
pub trait DeveloperEvents: Send + Sync {
    /// A session's first `dev.load` of `plugin` (its id): ask the user, then
    /// `DeveloperListener::answer`. `name` is the one its manifest gives.
    fn asked(&self, session: String, plugin: String, name: String);
    /// The session closed, by either side.
    fn ended(&self, session: String);
}

/// What the handoff tells the app, on its own threads.
#[uniffi::export(with_foreign)]
pub trait HandoffEvents: Send + Sync {
    /// The app hosts now (it draws the notch and runs plugins), or no longer does.
    fn hosting(&self, hosting: bool);
    /// The host refused the app's plugin: the app shows it as its own.
    fn notice(&self, notice: Notice);
    /// The app is older than the other notcho app sharing the notch, so a plugin isn't shown until
    /// it updates: it shows this and prompts its user to update (a standalone app's updater; the
    /// notice alone for notcho.app).
    fn outdated(&self, notice: Notice);
}
