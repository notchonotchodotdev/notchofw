//! The plugin manifest, `notcho.json` schema v1 (spec §12.2). Parsing is the trust boundary: the
//! host validates every package itself, whatever validated it before.

use std::collections::BTreeMap;
use std::fmt;

use nodejs_semver::Range;
pub use nodejs_semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::permission::Permission;

/// The only schema version this build reads.
pub const SCHEMA_VERSION: u64 = 1;
const MAX_ID_CHARS: usize = 128;
const MAX_NAME_CHARS: usize = 40;
const RESERVED_ID_PREFIXES: [&str; 2] = ["dev.notchonotcho.", "com.apple."];
/// App Store Connect's limit on a bundle id.
const MAX_BUNDLE_ID_CHARS: usize = 155;
/// The oldest macOS notcho runs on (spec §15.7), and a standalone app's default minimum.
const MINIMUM_MACOS: u64 = 14;

/// The device names Windows reserves in every folder, lowercase. A name is the device whatever
/// its case or extension, so `con.example.app` can't be a folder there.
pub const WINDOWS_DEVICE_NAMES: [&str; 30] = [
    "con",
    "prn",
    "aux",
    "nul",
    "conin$",
    "conout$",
    "com1",
    "com2",
    "com3",
    "com4",
    "com5",
    "com6",
    "com7",
    "com8",
    "com9",
    "com\u{b9}",
    "com\u{b2}",
    "com\u{b3}",
    "lpt1",
    "lpt2",
    "lpt3",
    "lpt4",
    "lpt5",
    "lpt6",
    "lpt7",
    "lpt8",
    "lpt9",
    "lpt\u{b9}",
    "lpt\u{b2}",
    "lpt\u{b3}",
];

/// Why a manifest was refused, and the field to fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestError {
    pub field: String,
    pub message: String,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for ManifestError {}

fn error(field: &str, message: impl Into<String>) -> ManifestError {
    ManifestError {
        field: field.into(),
        message: message.into(),
    }
}

/// Sets the plugin's default priority (§9.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Alert,
    Media,
    Progress,
    Widget,
    Ambient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Presentation {
    Persistent,
    OnDemand,
}

/// What `notcho build` records about the bundle.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ts_rs::TS, schemars::JsonSchema)]
pub struct Build {
    pub sdk: String,
    pub abi: u32,
}

/// A standalone app's category: `LSApplicationCategoryType` without its `public.app-category.`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum AppCategory {
    Business,
    DeveloperTools,
    Education,
    Entertainment,
    Finance,
    Games,
    GraphicsDesign,
    HealthcareFitness,
    Lifestyle,
    Medical,
    Music,
    News,
    Photography,
    Productivity,
    Reference,
    SocialNetworking,
    Sports,
    Travel,
    Utilities,
    Video,
    Weather,
}

impl AppCategory {
    /// The `LSApplicationCategoryType` value, e.g. `public.app-category.developer-tools`.
    #[must_use]
    pub fn uti(self) -> String {
        let name = serde_json::to_value(self).unwrap_or_default();
        format!("public.app-category.{}", name.as_str().unwrap_or_default())
    }
}

/// The standalone app `notcho build --app` makes from the plugin (spec §12.2, M23); every field
/// defaults from the plugin's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields)]
pub struct App {
    /// The app's name, 1–40 characters. Default: the plugin's `name`.
    name: Option<String>,
    /// Reverse-DNS of letters, digits and `-`. Default: the plugin's `id`.
    bundle_id: Option<String>,
    /// A square PNG of at least 1024 px, under `assets/`. Default: notcho's placeholder icon.
    icon: Option<String>,
    /// Three whole numbers, as `CFBundleShortVersionString`. Default: the plugin's `version`
    /// without a pre-release or build.
    version: Option<String>,
    /// Default: `Copyright © <author>` when the plugin has an `author`.
    copyright: Option<String>,
    /// Default: `utilities`.
    category: Option<AppCategory>,
    /// The oldest macOS the app runs on, 14 or later. Default: `14.0`.
    minimum_system_version: Option<String>,
    /// Where the app looks for its updates (Sparkle 2, ADR 0030). Default: none, so it never updates itself.
    updates: Option<AppUpdates>,
}

/// A standalone app's Sparkle 2 update feed (spec §12.2, ADR 0030), which `notcho build --app`
/// writes into its Info.plist as `SUFeedURL` and `SUPublicEDKey`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdates {
    /// The appcast's https URL.
    pub feed_url: String,
    /// The EdDSA public key Sparkle's `generate_keys` prints: 32 bytes in base64.
    pub public_key: String,
}

/// The app section with its defaults applied; `notcho app-info` prints it as JSON for the CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub bundle_id: String,
    pub icon: Option<String>,
    pub version: String,
    pub copyright: Option<String>,
    pub category: AppCategory,
    pub minimum_system_version: String,
    pub updates: Option<AppUpdates>,
}

#[derive(Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[ts(rename = "Manifest", optional_fields)]
#[schemars(rename = "Manifest")]
pub(crate) struct Raw {
    #[serde(rename = "$schema")]
    _schema: Option<String>,
    #[serde(rename = "schemaVersion")]
    _schema_version: u64,
    id: String,
    name: String,
    version: String,
    description: Option<String>,
    author: Option<String>,
    category: Category,
    presentation: Presentation,
    engines: Engines,
    #[serde(default)]
    #[ts(optional = nullable)]
    permissions: Vec<Permission>,
    network: Option<Network>,
    build: Option<Build>,
    /// The language of the plugin's own strings and the catalog `t()` falls back to (BCP 47).
    default_locale: Option<String>,
    /// The name and description in other languages, by BCP 47 tag.
    #[serde(default)]
    #[ts(optional = nullable)]
    localized: BTreeMap<String, Localized>,
    /// Whether an update of the installed plugin keeps the notch open on its page (§9.5).
    /// Default: `true`.
    keep_page_on_update: Option<bool>,
    /// The `https://` URL of the plugin's signed update feed (§13.6). Default: none.
    updates: Option<String>,
    /// The marketplace whose license the plugin needs to run (§13.6). Default: none, free.
    license: Option<License>,
    /// The standalone app built from the plugin (M23).
    app: Option<App>,
}

/// A paid plugin's license section (§12.2, ADR 0033 §4).
#[derive(Deserialize, ts_rs::TS, schemars::JsonSchema)]
pub(crate) struct License {
    /// The marketplace's name, as the host knows its license keys: `market.notchonotcho.dev`.
    marketplace: String,
}

/// A manifest's name and description in one language.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[ts(optional_fields)]
pub struct Localized {
    name: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize, ts_rs::TS, schemars::JsonSchema)]
pub(crate) struct Engines {
    notcho: String,
}

#[derive(Deserialize, ts_rs::TS, schemars::JsonSchema)]
#[ts(optional_fields)]
pub(crate) struct Network {
    hosts: Option<Vec<String>>,
}

/// A validated manifest.
#[derive(Debug, Clone)]
pub struct Manifest {
    id: String,
    name: String,
    version: Version,
    description: Option<String>,
    author: Option<String>,
    category: Category,
    presentation: Presentation,
    engines: Range,
    engines_text: String,
    permissions: Vec<Permission>,
    network_hosts: Vec<String>,
    build: Option<Build>,
    default_locale: Option<String>,
    localized: BTreeMap<String, Localized>,
    keep_page_on_update: bool,
    updates: Option<String>,
    license: Option<String>,
    app: App,
}

/// Whether `tag` is shaped like a BCP 47 language tag: a 2–3 letter language, then subtags of
/// 1–8 letters or digits, separated by `-`.
#[must_use]
pub fn is_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let language = parts.next().unwrap_or_default();
    (2..=3).contains(&language.len())
        && language.chars().all(|c| c.is_ascii_alphabetic())
        && parts.all(|p| (1..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Whether the user's `language` reads `tag`: the same tag, or the same language (`fr-CA`, `fr`).
fn reads(language: &str, tag: &str) -> bool {
    let base = |t: &str| t.split('-').next().unwrap_or_default().to_ascii_lowercase();
    language.eq_ignore_ascii_case(tag) || base(language) == base(tag)
}

fn check_name(field: &str, name: &str) -> Result<(), ManifestError> {
    let chars = name.chars().count();
    if name.trim().is_empty() || chars > MAX_NAME_CHARS {
        return Err(error(field, "a name is 1 to 40 characters"));
    }
    if name.chars().any(char::is_control) {
        return Err(error(field, "a name holds no control characters"));
    }
    Ok(())
}

impl Manifest {
    /// The first of `languages`' localized `field` the manifest has, by exact tag before language.
    fn localized_field(
        &self,
        languages: &[String],
        field: fn(&Localized) -> Option<&String>,
    ) -> Option<&str> {
        languages.iter().find_map(|language| {
            let mut matching = self
                .localized
                .iter()
                .filter(|(tag, _)| reads(language, tag));
            let exact = self
                .localized
                .iter()
                .find(|(tag, _)| tag.eq_ignore_ascii_case(language));
            exact
                .into_iter()
                .chain(&mut matching)
                .find_map(|(_, l)| field(l))
                .map(String::as_str)
        })
    }

    /// The name in the first of the user's `languages` it is localized in, else its own.
    #[must_use]
    pub fn name_in(&self, languages: &[String]) -> &str {
        self.localized_field(languages, |l| l.name.as_ref())
            .unwrap_or(&self.name)
    }

    /// The description in the first of the user's `languages` it is localized in, else its own.
    #[must_use]
    pub fn description_in(&self, languages: &[String]) -> Option<&str> {
        self.localized_field(languages, |l| l.description.as_ref())
            .or(self.description.as_deref())
    }

    /// The language of the plugin's own strings and its fallback catalog.
    #[must_use]
    pub fn default_locale(&self) -> Option<&str> {
        self.default_locale.as_deref()
    }

    /// Parse and validate `notcho.json`. The warnings list what this version ignores.
    pub fn parse(json: &str) -> Result<(Self, Vec<String>), ManifestError> {
        let value: Value = serde_json::from_str(json)
            .map_err(|e| error("notcho.json", format!("not valid JSON: {e}")))?;
        if !value.is_object() {
            return Err(error("notcho.json", "the manifest must be a JSON object"));
        }
        match value.get("schemaVersion") {
            None => return Err(error("schemaVersion", "schemaVersion is required")),
            Some(v) if v.as_u64() == Some(SCHEMA_VERSION) => {}
            Some(v) => {
                return Err(error(
                    "schemaVersion",
                    format!(
                        "schemaVersion {v} is not supported; this version of notcho reads schema version {SCHEMA_VERSION}"
                    ),
                ));
            }
        }
        let engines_text = value
            .pointer("/engines/notcho")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut warnings = Vec::new();
        let raw: Raw = serde_path_to_error::deserialize(serde_ignored::Deserializer::new(
            value,
            &mut |path: serde_ignored::Path| {
                // serde_ignored writes an `Option` section as `network.?.proxy`, and one nested
                // in another as `app.?.updates.?.channel`.
                let field = path.to_string().replace(".?.", ".");
                warnings.push(format!("unknown field `{field}` ignored"))
            },
        ))
        .map_err(|e| {
            // "." is the manifest itself, e.g. a missing required field.
            let path = e.path().to_string();
            let field = if path == "." {
                "notcho.json".into()
            } else {
                path
            };
            let message = e.into_inner().to_string();
            error(
                &field,
                newer_value(&message, engines_text.as_deref()).unwrap_or(message),
            )
        })?;

        check_id(&raw.id)?;
        check_name("name", &raw.name)?;
        if let Some(tag) = raw
            .default_locale
            .as_deref()
            .filter(|t| !is_language_tag(t))
        {
            return Err(error(
                "defaultLocale",
                format!("`{tag}` is not a BCP 47 language tag such as en or pt-BR"),
            ));
        }
        for (tag, localized) in &raw.localized {
            if !is_language_tag(tag) {
                return Err(error(
                    "localized",
                    format!("`{tag}` is not a BCP 47 language tag such as en or pt-BR"),
                ));
            }
            if let Some(name) = &localized.name {
                check_name(&format!("localized.{tag}.name"), name)?;
            }
        }
        let app = raw.app.unwrap_or_default();
        check_app(&app)?;
        if let Some(feed) = raw.updates.as_deref().filter(|url| !is_https_url(url)) {
            return Err(error(
                "updates",
                format!("`{feed}` is not an https URL, such as https://example.com/feed.json"),
            ));
        }
        let license = raw.license.map(|license| license.marketplace);
        if license
            .as_deref()
            .is_some_and(|name| name.trim().is_empty())
        {
            return Err(error(
                "license.marketplace",
                "must name a marketplace, such as market.notchonotcho.dev",
            ));
        }
        let version = Version::parse(&raw.version)
            .ok()
            .filter(|v| v.to_string() == raw.version)
            .ok_or_else(|| {
                error(
                    "version",
                    format!("`{}` is not a semver version such as 1.0.0", raw.version),
                )
            })?;
        let engines = Some(&raw.engines.notcho)
            .filter(|range| is_npm_range(range))
            .and_then(|range| Range::parse(range).ok())
            .ok_or_else(|| {
                error(
                    "engines.notcho",
                    format!(
                        "`{}` is not a semver range such as ^1.0.0",
                        raw.engines.notcho
                    ),
                )
            })?;
        for (i, p) in raw.permissions.iter().enumerate() {
            if raw.permissions[..i].contains(p) {
                return Err(error(
                    "permissions",
                    format!("`{}` is listed twice", p.as_str()),
                ));
            }
        }
        if raw.category == Category::Alert && !raw.permissions.contains(&Permission::NotchAlert) {
            return Err(error(
                "category",
                "category `alert` needs the `notch.alert` permission",
            ));
        }
        let hosts = raw.network.and_then(|n| n.hosts);
        let network_hosts = if raw.permissions.contains(&Permission::Network) {
            let hosts = hosts.ok_or_else(|| {
                error(
                    "network.hosts",
                    "network.hosts is required with the `network` permission",
                )
            })?;
            if hosts.is_empty() {
                return Err(error("network.hosts", "list at least one host"));
            }
            for host in &hosts {
                check_host(host).map_err(|m| error("network.hosts", format!("`{host}`: {m}")))?;
            }
            hosts
        } else {
            if hosts.is_some_and(|h| !h.is_empty()) {
                warnings.push("network.hosts is ignored without the `network` permission".into());
            }
            Vec::new()
        };

        Ok((
            Self {
                id: raw.id,
                name: raw.name,
                version,
                description: raw.description,
                author: raw.author,
                category: raw.category,
                presentation: raw.presentation,
                engines,
                engines_text: raw.engines.notcho,
                permissions: raw.permissions,
                network_hosts,
                build: raw.build,
                default_locale: raw.default_locale,
                localized: raw.localized,
                keep_page_on_update: raw.keep_page_on_update.unwrap_or(true),
                updates: raw.updates,
                license,
                app,
            },
            warnings,
        ))
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn version(&self) -> &Version {
        &self.version
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub fn author(&self) -> Option<&str> {
        self.author.as_deref()
    }

    pub fn category(&self) -> Category {
        self.category
    }

    pub fn presentation(&self) -> Presentation {
        self.presentation
    }

    /// `engines.notcho` as written, e.g. `^1.0.0`.
    pub fn engines(&self) -> &str {
        &self.engines_text
    }

    pub fn permissions(&self) -> &[Permission] {
        &self.permissions
    }

    pub fn network_hosts(&self) -> &[String] {
        &self.network_hosts
    }

    pub fn build(&self) -> Option<&Build> {
        self.build.as_ref()
    }

    /// Whether an update of the installed plugin keeps the notch open on its page (§9.5).
    pub fn keeps_page_on_update(&self) -> bool {
        self.keep_page_on_update
    }

    /// The `https://` URL of the plugin's signed update feed (§13.6).
    pub fn updates(&self) -> Option<&str> {
        self.updates.as_deref()
    }

    /// The marketplace whose license the plugin needs to run (§13.6); `None` for a free plugin.
    pub fn license(&self) -> Option<&str> {
        self.license.as_deref()
    }

    /// Whether `engines.notcho` allows a notcho older than 1.0.0, the first that checks a paid
    /// plugin's license (ADR 0033 §4), so one would run it free.
    pub fn allows_hosts_before_licenses(&self) -> bool {
        let older = Range::parse("<1.0.0-0").expect("a valid range");
        self.engines.allows_any(&older)
    }

    /// Whether a host of version `host` may load the plugin (`engines.notcho`, npm semantics: a
    /// pre-release host matches only a range that names a pre-release of the same version).
    pub fn supports_host(&self, host: &str) -> bool {
        includes(&self.engines, host)
    }

    /// The standalone app, each field the app section's or else its default: the plugin's name,
    /// id and version (without a pre-release or build), `Copyright © <author>`, `utilities` and
    /// macOS 14.0.
    #[must_use]
    pub fn app(&self) -> AppInfo {
        let app = self.app.clone();
        let v = &self.version;
        AppInfo {
            name: app.name.unwrap_or_else(|| self.name.clone()),
            bundle_id: app.bundle_id.unwrap_or_else(|| self.id.clone()),
            icon: app.icon,
            version: app
                .version
                .unwrap_or_else(|| format!("{}.{}.{}", v.major(), v.minor(), v.patch())),
            copyright: app
                .copyright
                .or_else(|| self.author.as_ref().map(|a| format!("Copyright © {a}"))),
            category: app.category.unwrap_or(AppCategory::Utilities),
            minimum_system_version: app
                .minimum_system_version
                .unwrap_or_else(|| format!("{MINIMUM_MACOS}.0")),
            updates: app.updates,
        }
    }

    /// The manifest with `notcho build`'s section in place of whatever the author wrote.
    pub fn with_build(self, build: Build) -> Self {
        Self {
            build: Some(build),
            ..self
        }
    }
}

fn check_app(app: &App) -> Result<(), ManifestError> {
    if let Some(name) = &app.name {
        check_name("app.name", name)?;
    }
    if let Some(problem) = app.bundle_id.as_deref().and_then(bundle_id_problem) {
        return Err(error("app.bundleId", problem));
    }
    if app.icon.as_deref().is_some_and(|icon| !is_icon_path(icon)) {
        return Err(error(
            "app.icon",
            "the icon is a PNG under assets/, e.g. assets/icon.png",
        ));
    }
    if let Some(version) = app.version.as_deref().filter(|v| !is_numbers(v, 3..=3)) {
        return Err(error(
            "app.version",
            format!("`{version}` is not three whole numbers such as 1.0.0"),
        ));
    }
    if let Some(minimum) = &app.minimum_system_version {
        if !is_numbers(minimum, 1..=3) {
            return Err(error(
                "app.minimumSystemVersion",
                format!("`{minimum}` is not a macOS version such as 14.0"),
            ));
        }
        let major = minimum.split('.').next().unwrap_or_default();
        if major.parse::<u64>().is_ok_and(|m| m < MINIMUM_MACOS) {
            return Err(error(
                "app.minimumSystemVersion",
                format!(
                    "`{minimum}` is older than macOS {MINIMUM_MACOS}, the oldest notcho runs on"
                ),
            ));
        }
    }
    if let Some(updates) = &app.updates {
        if !is_https_url(&updates.feed_url) {
            return Err(error(
                "app.updates.feedUrl",
                format!(
                    "`{}` is not an https URL, such as https://example.com/appcast.xml",
                    updates.feed_url
                ),
            ));
        }
        if !is_public_key(&updates.public_key) {
            return Err(error(
                "app.updates.publicKey",
                format!(
                    "`{}` is not an EdDSA public key: the 44 characters Sparkle's generate_keys prints",
                    updates.public_key
                ),
            ));
        }
    }
    Ok(())
}

/// `https://`, a host, and no space or control character, as Sparkle fetches its feed.
fn is_https_url(url: &str) -> bool {
    url.strip_prefix("https://").is_some_and(|rest| {
        !rest.starts_with(['/', '?', '#', ':'])
            && !rest.is_empty()
            && !url.chars().any(|c| c.is_whitespace() || c.is_control())
    })
}

/// 32 bytes in standard base64, as Ed25519 public keys are.
fn is_public_key(key: &str) -> bool {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(key)
        .is_ok_and(|bytes| bytes.len() == 32)
}

/// Why `id` can't be a bundle id: Apple's characters (letters, digits, `-`), reverse-DNS, and
/// not a reserved prefix. The hosts check a standalone app's config with it too.
pub fn bundle_id_problem(id: &str) -> Option<&'static str> {
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return Some("use letters, digits, `-` and `.` only");
    }
    if id.len() > MAX_BUNDLE_ID_CHARS {
        return Some("a bundle id is at most 155 characters");
    }
    let segments: Vec<&str> = id.split('.').collect();
    if segments.contains(&"") {
        return Some("a bundle id has no empty segment (no leading, trailing or double dot)");
    }
    if segments.len() < 2 {
        return Some("a bundle id is reverse-DNS with at least 2 segments, e.g. com.example.focus");
    }
    // Bundle ids are case-insensitive.
    let lower = id.to_ascii_lowercase();
    if RESERVED_ID_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return Some("bundle ids starting with `dev.notchonotcho.` or `com.apple.` are reserved");
    }
    None
}

/// `assets/…/<name>.png`: no empty, `.` or `..` segment, and no `\`, `:` or control character.
fn is_icon_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("assets/") else {
        return false;
    };
    let file = rest.rsplit('/').next().unwrap_or_default();
    file.len() > ".png".len()
        && file.to_ascii_lowercase().ends_with(".png")
        && rest
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
        && !path
            .chars()
            .any(|c| c == '\\' || c == ':' || c.is_control())
}

/// `count` dot-separated whole numbers without leading zeros, e.g. `14.0`.
fn is_numbers(text: &str, count: std::ops::RangeInclusive<usize>) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    count.contains(&parts.len()) && parts.iter().all(|p| is_number(p))
}

fn includes(range: &Range, host: &str) -> bool {
    Version::parse(host).is_ok_and(|v| range.satisfies(&v))
}

/// Whether `range` is a range `engines.notcho` takes (npm syntax). An update feed's versions say
/// what they run on this way (§13.6).
#[must_use]
pub fn is_semver_range(range: &str) -> bool {
    is_npm_range(range) && Range::parse(range).is_ok()
}

/// Whether `range`, as [`is_semver_range`] reads it, includes notcho `host`: false for a range
/// that isn't one.
#[must_use]
pub fn engines_include(range: &str, host: &str) -> bool {
    is_npm_range(range) && Range::parse(range).is_ok_and(|range| includes(&range, host))
}

/// The `id` and `engines.notcho` of the manifest in `json` when both read as valid and the range
/// excludes `host`, whatever else the manifest holds: a newer plugin's value this version lacks is
/// then refused as the version mismatch it is (§12.3).
pub fn excluded_by_engines(json: &str, host: &str) -> Option<(String, String)> {
    let value: Value = serde_json::from_str(json).ok()?;
    let id = value
        .get("id")?
        .as_str()
        .filter(|id| check_id(id).is_ok())?;
    let engines = value
        .pointer("/engines/notcho")?
        .as_str()
        .filter(|range| is_npm_range(range))?;
    let range = Range::parse(engines).ok()?;
    (!includes(&range, host)).then(|| (id.to_owned(), engines.to_owned()))
}

/// serde's `unknown variant` message, worded as `notcho validate` words it: a category,
/// presentation or permission this version lacks may come from a newer notcho (§21).
fn newer_value(message: &str, engines: Option<&str>) -> Option<String> {
    // `expected one of `a`, `b`, `c``, or `expected `a` or `b`` for two.
    let (value, expected) = message
        .strip_prefix("unknown variant `")?
        .split_once("`, expected ")?;
    let expected = expected.strip_prefix("one of ").unwrap_or(expected);
    let range = engines.map_or(String::new(), |r| format!(" (engines.notcho is `{r}`)"));
    Some(format!(
        "`{value}` is not one of {}; it may need a newer notcho{range}",
        expected.replace("` or `", ", ").replace('`', "")
    ))
}

const RANGE_OPERATORS: [&str; 8] = ["<=", ">=", "~>", "<", ">", "=", "~", "^"];

/// Whether `range` is npm range syntax (§12.2). nodejs-semver alone also takes trailing words,
/// leading zeros and a dangling operator or hyphen, which `notcho validate` refuses.
fn is_npm_range(range: &str) -> bool {
    range.split("||").all(|set| {
        // npm allows a space between an operator and its version: `>= 1.0.0`.
        let mut glued = String::new();
        for c in set.chars() {
            if !(c.is_whitespace() && glued.ends_with(['<', '>', '=', '~', '^'])) {
                glued.push(c);
            }
        }
        match glued.split_whitespace().collect::<Vec<_>>()[..] {
            [low, "-", high] => is_partial(low) && is_partial(high),
            ref comparators => comparators.iter().all(|c| {
                let operator = RANGE_OPERATORS.iter().find(|op| c.starts_with(*op));
                is_partial(&c[operator.map_or(0, |op| op.len())..])
            }),
        }
    })
}

/// `1`, `1.x` or `1.2.3-beta.1+build`, optionally after a `v`. Only what nodejs-semver lets
/// through is checked here: a number with a leading zero, or no number at all.
fn is_partial(partial: &str) -> bool {
    let partial = partial.strip_prefix('v').unwrap_or(partial);
    let (core, qualifier) = partial
        .find(['-', '+'])
        .map_or((partial, ""), |i| partial.split_at(i));
    let pre = qualifier.split_once('+').map_or(qualifier, |(pre, _)| pre);
    core.split('.')
        .all(|part| matches!(part, "x" | "X" | "*") || is_number(part))
        && pre.strip_prefix('-').is_none_or(|pre| {
            pre.split('.')
                .all(|id| is_number(id) || id.chars().any(|c| !c.is_ascii_digit()))
        })
}

/// `0` or a number without a leading zero.
fn is_number(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| c.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'))
}

/// Whether `id` is a valid plugin id: also what makes it one safe folder name, on any OS.
pub fn check_id(id: &str) -> Result<(), ManifestError> {
    let fail = |message: &str| Err(error("id", message));
    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
    {
        return fail("use lowercase letters, digits, `-` and `.` only");
    }
    if id.len() > MAX_ID_CHARS {
        return fail("an id is at most 128 characters");
    }
    let segments: Vec<&str> = id.split('.').collect();
    if segments.iter().any(|s| s.is_empty()) {
        return fail("an id has no empty segment (no leading, trailing or double dot)");
    }
    if segments.len() < 3 {
        return fail("an id is reverse-DNS with at least 3 segments, e.g. com.example.focus");
    }
    if RESERVED_ID_PREFIXES.iter().any(|p| id.starts_with(p)) {
        return fail("ids starting with `dev.notchonotcho.` or `com.apple.` are reserved");
    }
    // The id names the plugin's folder.
    if WINDOWS_DEVICE_NAMES.contains(&segments[0]) {
        return fail("an id can't start with a Windows device name such as `con` or `com1`");
    }
    Ok(())
}

/// A `network.hosts` entry: a lowercase hostname, optionally starting with `*.`.
fn check_host(host: &str) -> Result<(), &'static str> {
    if host.is_empty() {
        return Err("a host must not be empty");
    }
    if host.contains("://") {
        return Err("no scheme: write the hostname only");
    }
    if host.contains('/') {
        return Err("no path: write the hostname only");
    }
    if host.starts_with('[') {
        return Err("IP addresses are not allowed");
    }
    if host.contains(':') {
        return Err("no port: write the hostname only");
    }
    if !host.is_ascii() {
        return Err("write internationalised names in punycode (xn--…)");
    }
    if host.chars().any(|c| c.is_ascii_uppercase()) {
        return Err("hostnames are lowercase");
    }
    let name = host.strip_prefix("*.").unwrap_or(host);
    if name.is_empty() || host == "*" {
        return Err("a hostname is needed after `*.`");
    }
    if name.contains('*') {
        return Err("a wildcard is only allowed as a single leading `*.`");
    }
    let labels: Vec<&str> = name.split('.').collect();
    let bad_label = |l: &&str| {
        l.is_empty()
            || l.len() > 63
            || l.starts_with('-')
            || l.ends_with('-')
            || !l
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    if labels.iter().any(bad_label) {
        return Err("each label is 1 to 63 letters, digits or inner `-`");
    }
    if labels
        .last()
        .is_some_and(|l| l.chars().all(|c| c.is_ascii_digit()))
    {
        return Err("IP addresses are not allowed");
    }
    if labels.len() < 2 {
        return Err("a hostname has at least two labels, e.g. example.com");
    }
    Ok(())
}
