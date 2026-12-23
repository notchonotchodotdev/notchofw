//! The plugin manifest, `notcho.json` schema v1 (spec §12.2). Parsing is the trust boundary: the
//! host validates every package itself, whatever validated it before.

use std::fmt;

use nodejs_semver::Range;
pub use nodejs_semver::Version;
use serde::Deserialize;
use serde_json::Value;

pub use crate::permission::Permission;

/// The only schema version this build reads.
pub const SCHEMA_VERSION: u64 = 1;
const MAX_ID_CHARS: usize = 128;
const MAX_NAME_CHARS: usize = 40;
const RESERVED_ID_PREFIXES: [&str; 2] = ["dev.notchonotcho.", "com.apple."];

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
}

impl Manifest {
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
                        "schemaVersion {v} is not supported; this version of Notcho reads schema version {SCHEMA_VERSION}"
                    ),
                ));
            }
        }
        let mut warnings = Vec::new();
        let raw: Raw = serde_path_to_error::deserialize(serde_ignored::Deserializer::new(
            value,
            &mut |path: serde_ignored::Path| {
                // serde_ignored writes an `Option` section as `network.?.proxy`; the manifest
                // nests at most one, right after the section name.
                let field = path.to_string().replacen(".?.", ".", 1);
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
            error(&field, e.into_inner().to_string())
        })?;

        check_id(&raw.id)?;
        let name_chars = raw.name.trim().chars().count();
        if name_chars == 0 || raw.name.chars().count() > MAX_NAME_CHARS {
            return Err(error("name", "a name is 1 to 40 characters"));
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
        let engines = Range::parse(&raw.engines.notcho).map_err(|_| {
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

    /// Whether a host of version `host` may load the plugin (`engines.notcho`, npm semantics: a
    /// pre-release host matches only a range that names a pre-release of the same version).
    pub fn supports_host(&self, host: &str) -> bool {
        Version::parse(host).is_ok_and(|v| self.engines.satisfies(&v))
    }

    /// The manifest with `notcho build`'s section in place of whatever the author wrote.
    pub fn with_build(self, build: Build) -> Self {
        Self {
            build: Some(build),
            ..self
        }
    }
}

fn check_id(id: &str) -> Result<(), ManifestError> {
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
