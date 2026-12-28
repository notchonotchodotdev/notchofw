//! Installing a plugin (spec §12.3): read and check the package, check the manifest, the engines
//! range and the bridge ABI, ask the user for every declared permission, then copy the code and
//! store the grants. Nothing changes until the copy has succeeded, so a refused, cancelled or
//! failed install leaves what was installed before. An update (the id is installed) says what it
//! replaces and pre-selects the grants still asked for. A signed package's signature is verified
//! before its manifest is read, and the trust rules (ADR 0031: the pinned key, rotations,
//! revocations) are applied before the user is asked and again when they answer. One install per plugin id runs at a time;
//! another for the same id waits for it. Uninstalling is [`Uninstaller`]'s.

mod files;
mod uninstall;

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use notcho_protocol::event::RequestId;
use notcho_protocol::manifest::{Manifest, ManifestError, Version, excluded_by_engines};
use notcho_protocol::permission::{
    PendingRequests, Permission, PermissionDecision, Previous, Signer,
};
use serde::Deserialize;

pub use files::{Code, DirPluginFiles, Locales, MemoryPluginFiles, PluginFiles};
pub use uninstall::{UNLOAD_TIMEOUT, Uninstall, UninstallError, Uninstaller};

use crate::host::PermissionPrompter;
use crate::l10n::{self, Message};
use crate::package::{Package, PackageError, read_package_file_and_signature};
use crate::permissions::Permissions;
use crate::signature::{self, PublicKey, Verified};
use crate::trust::{self, Pin, Pins, Signed, TrustError};

pub use notcho_protocol::bridge::BRIDGE_ABI;
/// How long a permission prompt waits for the user before the install is cancelled.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// A finished install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub plugin: String,
    pub version: String,
    /// In the manifest's order.
    pub granted: Vec<Permission>,
    pub denied: Vec<Permission>,
    /// What the manifest has that this version ignores.
    pub warnings: Vec<String>,
}

/// Why an install was refused or failed. Each leaves the installed state as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallError {
    Package(PackageError),
    Manifest(ManifestError),
    /// `engines.notcho` doesn't include this host's version.
    Engines {
        plugin: String,
        engines: String,
        host: String,
    },
    /// Built for another bridge ABI, or (`None`) not built by `notcho build`.
    Abi {
        plugin: String,
        abi: Option<u32>,
    },
    Copy {
        plugin: String,
        reason: String,
    },
    /// The installed version, which an update must name, couldn't be read.
    Installed {
        plugin: String,
        reason: String,
    },
    /// No install waits for this answer: never asked, already answered, or cancelled.
    UnknownRequest(RequestId),
    /// The plugin is being uninstalled, so its files can't be replaced until that has finished.
    Uninstalling(String),
    /// The package's signature isn't trusted for this plugin (ADR 0031).
    Trust {
        plugin: String,
        error: TrustError,
    },
    /// A marketplace blocked this version of the plugin, for `reason`.
    Blocked {
        plugin: String,
        version: String,
        reason: String,
    },
}

impl InstallError {
    /// What went wrong, for the user (ADR 0021). A manifest's problem is the developer's text.
    #[must_use]
    pub fn message(&self) -> Message {
        let plugin = |message: Message, plugin: &str| message.arg("plugin", plugin);
        match self {
            Self::Package(e) => e.message(),
            Self::Manifest(e) => Message::new("text").arg("text", e.to_string()),
            Self::Engines {
                plugin: id,
                engines,
                host,
            } => plugin(Message::new("install-engines"), id)
                .arg("engines", engines.as_str())
                .arg("host", host.as_str()),
            Self::Abi {
                plugin: id,
                abi: Some(abi),
            } => plugin(Message::new("install-abi"), id)
                .arg("abi", u64::from(*abi))
                .arg("supported", u64::from(BRIDGE_ABI)),
            Self::Abi {
                plugin: id,
                abi: None,
            } => plugin(Message::new("install-no-build"), id),
            Self::Copy { plugin: id, reason } => {
                plugin(Message::new("install-copy"), id).arg("error", reason.as_str())
            }
            Self::Installed { plugin: id, reason } => {
                plugin(Message::new("install-version-unreadable"), id).arg("error", reason.as_str())
            }
            Self::UnknownRequest(id) => {
                Message::new("install-unknown-request").arg("request", id.0)
            }
            Self::Uninstalling(id) => plugin(Message::new("install-uninstalling"), id),
            Self::Trust { plugin: id, error } => {
                plugin(Message::new("install-trust"), id).arg("error", error.message())
            }
            Self::Blocked {
                plugin: id,
                version,
                reason,
            } => plugin(Message::new("install-blocked"), id)
                .arg("version", version.as_str())
                .arg("reason", reason.as_str()),
        }
    }
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for InstallError {}

/// A package that passed every check, ready to be asked for.
struct Checked {
    manifest: Manifest,
    warnings: Vec<String>,
    package: Package,
    /// What it replaces, as of when it is asked.
    previous: Option<Previous>,
    /// Its signature, verified; `None` when it is unsigned.
    verified: Option<Verified>,
    /// What the trust rules made of it, as of when it is asked.
    signed: Option<Signed>,
}

impl Checked {
    /// The trust rules against what `pins` says now.
    fn trust(&self, pins: &Pins) -> Result<Option<Signed>, InstallError> {
        let plugin = self.manifest.id();
        let version = self.manifest.version().to_string();
        if let Some(block) = pins.blocked(plugin, &version) {
            return Err(InstallError::Blocked {
                plugin: plugin.to_owned(),
                version,
                reason: block.reason.clone(),
            });
        }
        let pin = if self.previous.is_some() {
            pins.pin(plugin)
        } else {
            Pin::NotInstalled
        };
        trust::check(self.verified.as_ref(), &pin, &pins.revoked).map_err(|error| {
            InstallError::Trust {
                plugin: plugin.to_owned(),
                error,
            }
        })
    }
}

/// Parses `json` for a host of `host_version` (§11.7): a readable `engines.notcho` that excludes
/// it is refused first, so a newer plugin's value this version lacks reads as the mismatch it is.
/// Install, side-load and every load of installed code read their manifest with this.
pub fn parse_for_host(
    json: &str,
    host_version: &str,
) -> Result<(Manifest, Vec<String>), InstallError> {
    if let Some((plugin, engines)) = excluded_by_engines(json, host_version) {
        let host = host_version.to_owned();
        return Err(InstallError::Engines {
            plugin,
            engines,
            host,
        });
    }
    Manifest::parse(json).map_err(InstallError::Manifest)
}

/// Whether `manifest` was built for [`BRIDGE_ABI`] (§11.7). Install and every load of installed
/// code check this.
pub fn check_abi(manifest: &Manifest) -> Result<(), InstallError> {
    let abi = manifest.build().map(|build| build.abi);
    if abi != Some(BRIDGE_ABI) {
        let plugin = manifest.id().to_owned();
        return Err(InstallError::Abi { plugin, abi });
    }
    Ok(())
}

/// An install waiting for the user's answer.
struct Asked {
    install: Checked,
    deadline: Duration,
}

/// Runs installs; the actor feeds it packages, the host's answers and the time.
pub struct Installer {
    host_version: String,
    prompter: Arc<dyn PermissionPrompter>,
    files: Arc<dyn PluginFiles>,
    requests: PendingRequests,
    asked: BTreeMap<u64, Asked>,
    waiting: VecDeque<Checked>,
    /// The user's languages, which the prompt names a plugin in (its manifest's `localized`).
    languages: Vec<String>,
    /// The marketplaces whose countersignatures this host knows, by name (none until M25).
    marketplaces: Vec<(String, PublicKey)>,
}

impl Installer {
    /// `host_version` is this notcho's version, checked against each manifest's `engines.notcho`.
    pub fn new(
        host_version: impl Into<String>,
        prompter: Arc<dyn PermissionPrompter>,
        files: Arc<dyn PluginFiles>,
    ) -> Self {
        Self {
            host_version: host_version.into(),
            prompter,
            files,
            requests: PendingRequests::default(),
            asked: BTreeMap::new(),
            waiting: VecDeque::new(),
            languages: Vec::new(),
            marketplaces: Vec::new(),
        }
    }

    /// Names a package's countersignature by one of `marketplaces` in its prompt (ADR 0031).
    #[must_use]
    pub fn with_marketplaces(mut self, marketplaces: Vec<(String, PublicKey)>) -> Self {
        self.marketplaces = marketplaces;
        self
    }

    /// Numbers permission requests on `ids`, which the composition root keeps, so an installer
    /// rebuilt after a core crash never reuses the id of a prompt still open from before it.
    #[must_use]
    pub fn with_request_ids(mut self, ids: Arc<AtomicU64>) -> Self {
        self.requests = PendingRequests::numbered_by(ids);
        self
    }

    /// The marketplaces it knows, by name, which may revoke any key (ADR 0031).
    #[must_use]
    pub fn marketplaces(&self) -> &[(String, PublicKey)] {
        &self.marketplaces
    }

    /// This notcho's version, which every manifest's `engines.notcho` must include.
    pub fn host_version(&self) -> &str {
        &self.host_version
    }

    /// Checks the package in `file` and asks the user for its permissions, or, while another
    /// install of the same plugin waits for its answer, queues it behind that one. `permissions`
    /// holds the grants an update pre-selects, `pins` the installed plugins' keys and the revoked
    /// ones. A plugin `uninstalling` says is being uninstalled is refused, so its files are never
    /// replaced while they are being removed.
    pub fn install(
        &mut self,
        file: &mut dyn Read,
        permissions: &Permissions,
        pins: &Pins,
        uninstalling: &dyn Fn(&str) -> bool,
        now: Duration,
    ) -> Result<(), InstallError> {
        let install = self.check(file, permissions, pins)?;
        let plugin = install.manifest.id();
        if uninstalling(plugin) {
            return Err(InstallError::Uninstalling(plugin.to_owned()));
        }
        if self.is_asking(install.manifest.id()) {
            self.waiting.push_back(install);
        } else {
            self.ask(install, now);
        }
        Ok(())
    }

    /// Completes the install `decision` answers: checks the trust rules again against `pins` (an
    /// install that waited behind another of its plugin may find it pinned now), `record`s the
    /// plugin's grants and developer key, copies the code, then applies the grants. A failed
    /// `record` copies nothing; after a failed copy the caller puts back what it recorded (§12.3).
    pub fn decide<E: From<InstallError>>(
        &mut self,
        decision: PermissionDecision,
        permissions: &mut Permissions,
        pins: &Pins,
        now: Duration,
        record: impl FnOnce(&str, &[Permission], Option<String>) -> Result<(), E>,
    ) -> Result<Installed, E> {
        let request_id = decision.request_id;
        let answer = self
            .requests
            .answer(decision)
            .map_err(|_| InstallError::UnknownRequest(request_id))?;
        let install = self
            .asked
            .remove(&request_id.0)
            .expect("every open request was asked")
            .install;
        let signed = match install.trust(pins) {
            Ok(signed) => signed,
            Err(e) => {
                self.ask_next(&answer.plugin, now);
                return Err(e.into());
            }
        };
        let Checked {
            manifest,
            warnings,
            package,
            ..
        } = install;
        let developer = signed.map(|signed| signed.developer.to_string());
        let copied = record(&answer.plugin, &answer.granted, developer).and_then(|()| {
            self.files.replace(&answer.plugin, &package).map_err(|e| {
                let (plugin, reason) = (answer.plugin.clone(), e.to_string());
                InstallError::Copy { plugin, reason }.into()
            })
        });
        if copied.is_ok() {
            let now_installed = Previous {
                version: manifest.version().clone(),
                granted: answer.granted.clone(),
                licensed: manifest.license().is_some(),
            };
            self.waiting
                .iter_mut()
                .filter(|install| install.manifest.id() == answer.plugin)
                .for_each(|install| install.previous = Some(now_installed.clone()));
        }
        self.ask_next(&answer.plugin, now);
        copied?;
        permissions.set_grants(&answer.plugin, answer.granted.clone());
        Ok(Installed {
            plugin: answer.plugin,
            version: manifest.version().to_string(),
            granted: answer.granted,
            denied: answer.denied,
            warnings,
        })
    }

    /// Cancels every install whose prompt went unanswered for [`PROMPT_TIMEOUT`] by `now`, and
    /// returns their plugin ids.
    pub fn expire(&mut self, now: Duration) -> Vec<String> {
        let due: Vec<u64> = self
            .asked
            .iter()
            .filter(|(_, asked)| asked.deadline <= now)
            .map(|(id, _)| *id)
            .collect();
        due.into_iter()
            .map(|id| {
                self.prompter.dismiss(RequestId(id));
                self.close(RequestId(id), now).expect("due ids are asked")
            })
            .collect()
    }

    /// Cancels the install whose prompt the user declined, and returns its plugin id: nothing is
    /// installed, and the next install of the same plugin that waited is asked.
    pub fn decline(
        &mut self,
        request_id: RequestId,
        now: Duration,
    ) -> Result<String, InstallError> {
        self.close(request_id, now)
            .ok_or(InstallError::UnknownRequest(request_id))
    }

    /// Cancels every install of `plugin`, shown or waiting: it is being uninstalled.
    pub fn cancel(&mut self, plugin: &str) {
        self.waiting
            .retain(|install| install.manifest.id() != plugin);
        let shown = self
            .asked
            .iter()
            .find(|(_, asked)| asked.install.manifest.id() == plugin)
            .map(|(id, _)| *id);
        if let Some(id) = shown {
            self.asked.remove(&id);
            self.requests.cancel(RequestId(id));
            self.prompter.dismiss(RequestId(id));
        }
    }

    /// When the next unanswered prompt times out, for the actor to wake then.
    pub fn deadline(&self) -> Option<Duration> {
        self.asked.values().map(|asked| asked.deadline).min()
    }

    fn check(
        &self,
        file: &mut dyn Read,
        permissions: &Permissions,
        pins: &Pins,
    ) -> Result<Checked, InstallError> {
        let (package, signature) =
            read_package_file_and_signature(file).map_err(InstallError::Package)?;
        let verified = signature
            .map(|bytes| signature::verify(&package, &bytes, &self.marketplaces))
            .transpose()
            .map_err(|e| InstallError::Package(e.into()))?;
        let (manifest, warnings) = parse_for_host(&package.manifest, &self.host_version)?;
        check_abi(&manifest)?;
        let plugin = manifest.id().to_owned();
        let previous = self
            .installed(&plugin)
            .map_err(|reason| InstallError::Installed {
                plugin: plugin.clone(),
                reason,
            })?
            .map(|(version, licensed)| Previous {
                version,
                granted: permissions.granted(&plugin).to_vec(),
                licensed,
            });
        let mut checked = Checked {
            manifest,
            warnings,
            package,
            previous,
            verified,
            signed: None,
        };
        checked.signed = checked.trust(pins)?;
        Ok(checked)
    }

    /// The installed version, and whether it needs a license. Only these are read: the installed
    /// manifest passed an earlier build's checks, which this build's may not repeat.
    fn installed(&self, plugin: &str) -> Result<Option<(Version, bool)>, String> {
        #[derive(Deserialize)]
        struct Versioned {
            version: String,
            license: Option<serde::de::IgnoredAny>,
        }
        let Some(code) = self.files.code(plugin).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let versioned: Versioned =
            serde_json::from_str(&code.manifest).map_err(|e| e.to_string())?;
        let version = Version::parse(&versioned.version).map_err(|e| e.to_string())?;
        Ok(Some((version, versioned.license.is_some())))
    }

    /// Whether a prompt to install `plugin` is up (others wait behind it).
    /// The manifest of the install request `id` asks the user about, while it does.
    pub fn asking(&self, id: RequestId) -> Option<&Manifest> {
        self.asked.get(&id.0).map(|asked| &asked.install.manifest)
    }

    pub fn is_asking(&self, plugin: &str) -> bool {
        self.asked
            .values()
            .any(|asked| asked.install.manifest.id() == plugin)
    }

    /// The user's languages changed: later prompts name plugins in them.
    pub fn set_languages(&mut self, languages: Vec<String>) {
        self.languages = languages;
    }

    fn ask(&mut self, install: Checked, now: Duration) {
        let mut request = self
            .requests
            .ask(&install.manifest, install.previous.as_ref());
        request.name = install.manifest.name_in(&self.languages).to_owned();
        request.signer = install.signed.as_ref().map(|signed| Signer {
            fingerprint: signed.developer.fingerprint(),
            marketplace: signed.marketplace.clone(),
            newly_signed: signed.newly_signed,
        });
        self.asked.insert(
            request.id.0,
            Asked {
                install,
                deadline: now + PROMPT_TIMEOUT,
            },
        );
        self.prompter.prompt(request);
    }

    /// Closes the open request `id` unanswered and asks the next install of its plugin.
    fn close(&mut self, id: RequestId, now: Duration) -> Option<String> {
        let asked = self.asked.remove(&id.0)?;
        self.requests.cancel(id);
        let plugin = asked.install.manifest.id().to_owned();
        self.ask_next(&plugin, now);
        Some(plugin)
    }

    /// Asks for the first install of `plugin` that waited, if any.
    fn ask_next(&mut self, plugin: &str, now: Duration) {
        let next = self
            .waiting
            .iter()
            .position(|install| install.manifest.id() == plugin);
        if let Some(install) = next.and_then(|i| self.waiting.remove(i)) {
            self.ask(install, now);
        }
    }
}
