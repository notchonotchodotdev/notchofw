//! Installing a plugin (spec §12.3): read and check the package, check the manifest, the engines
//! range and the bridge ABI, ask the user for every declared permission, then copy the code and
//! store the grants. Nothing changes until the copy has succeeded, so a refused, cancelled or
//! failed install leaves what was installed before. An update (the id is installed) says what it
//! replaces and pre-selects the grants still asked for. One install per plugin id runs at a time;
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
use notcho_protocol::permission::{PendingRequests, Permission, PermissionDecision, Previous};
use serde::Deserialize;

pub use files::{Code, DirPluginFiles, MemoryPluginFiles, PluginFiles};
pub use uninstall::{UNLOAD_TIMEOUT, Uninstall, UninstallError, Uninstaller};

use crate::host::PermissionPrompter;
use crate::package::{Package, PackageError, read_package_file};
use crate::permissions::Permissions;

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
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Package(e) => e.fmt(f),
            Self::Manifest(e) => e.fmt(f),
            Self::Engines {
                plugin,
                engines,
                host,
            } => write!(f, "{plugin} needs notcho {engines}; this is notcho {host}"),
            Self::Abi {
                plugin,
                abi: Some(abi),
            } => write!(
                f,
                "{plugin} was built for bridge ABI {abi}; this notcho supports ABI {BRIDGE_ABI}"
            ),
            Self::Abi { plugin, abi: None } => write!(
                f,
                "{plugin} has no build section: package it with `notcho build`"
            ),
            Self::Copy { plugin, reason } => write!(
                f,
                "{plugin} couldn't be copied ({reason}); nothing was changed"
            ),
            Self::Installed { plugin, reason } => write!(
                f,
                "{plugin} is installed, but its version couldn't be read ({reason}); uninstall it first"
            ),
            Self::UnknownRequest(id) => {
                write!(f, "no install is waiting for permission request {}", id.0)
            }
            Self::Uninstalling(plugin) => write!(
                f,
                "{plugin} is being uninstalled; install it again once that has finished"
            ),
        }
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
        }
    }

    /// Numbers permission requests on `ids`, which the composition root keeps, so an installer
    /// rebuilt after a core crash never reuses the id of a prompt still open from before it.
    #[must_use]
    pub fn with_request_ids(mut self, ids: Arc<AtomicU64>) -> Self {
        self.requests = PendingRequests::numbered_by(ids);
        self
    }

    /// This notcho's version, which every manifest's `engines.notcho` must include.
    pub fn host_version(&self) -> &str {
        &self.host_version
    }

    /// Checks the package in `file` and asks the user for its permissions, or, while another
    /// install of the same plugin waits for its answer, queues it behind that one. `permissions`
    /// holds the grants an update pre-selects. A plugin `uninstalling` says is being uninstalled
    /// is refused, so its files are never replaced while they are being removed.
    pub fn install(
        &mut self,
        file: &mut dyn Read,
        permissions: &Permissions,
        uninstalling: &dyn Fn(&str) -> bool,
        now: Duration,
    ) -> Result<(), InstallError> {
        let install = self.check(file, permissions, uninstalling)?;
        if self.is_asking(install.manifest.id()) {
            self.waiting.push_back(install);
        } else {
            self.ask(install, now);
        }
        Ok(())
    }

    /// Checks the package in `file` as [`Self::install`] does, then answers for the user instead of
    /// asking: every permission it asks for, or for an update those granted that it still asks for.
    /// For the plugins the app bundles (spec §15.6); [`Self::decide`] completes it.
    pub fn approve(
        &mut self,
        file: &mut dyn Read,
        permissions: &Permissions,
        uninstalling: &dyn Fn(&str) -> bool,
        now: Duration,
    ) -> Result<PermissionDecision, InstallError> {
        let install = self.check(file, permissions, uninstalling)?;
        let request = self
            .requests
            .ask(&install.manifest, install.previous.as_ref());
        let granted = if request.replaces.is_some() {
            request.preselected
        } else {
            request.permissions
        };
        let deadline = now + PROMPT_TIMEOUT;
        self.asked.insert(request.id.0, Asked { install, deadline });
        Ok(PermissionDecision {
            request_id: request.id,
            granted,
        })
    }

    /// Completes the install `decision` answers: `record`s the plugin's grants, copies the code,
    /// then applies the grants. A failed `record` copies nothing; after a failed copy the caller
    /// puts back what it recorded (spec §12.3).
    pub fn decide<E: From<InstallError>>(
        &mut self,
        decision: PermissionDecision,
        permissions: &mut Permissions,
        now: Duration,
        record: impl FnOnce(&str, &[Permission]) -> Result<(), E>,
    ) -> Result<Installed, E> {
        let request_id = decision.request_id;
        let answer = self
            .requests
            .answer(decision)
            .map_err(|_| InstallError::UnknownRequest(request_id))?;
        let Checked {
            manifest,
            warnings,
            package,
            ..
        } = self
            .asked
            .remove(&request_id.0)
            .expect("every open request was asked")
            .install;
        let copied = record(&answer.plugin, &answer.granted).and_then(|()| {
            self.files.replace(&answer.plugin, &package).map_err(|e| {
                let (plugin, reason) = (answer.plugin.clone(), e.to_string());
                InstallError::Copy { plugin, reason }.into()
            })
        });
        if copied.is_ok() {
            let now_installed = Previous {
                version: manifest.version().clone(),
                granted: answer.granted.clone(),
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

    /// Reads and checks the package in `file`; a plugin `uninstalling` says is being uninstalled
    /// is refused.
    fn check(
        &self,
        file: &mut dyn Read,
        permissions: &Permissions,
        uninstalling: &dyn Fn(&str) -> bool,
    ) -> Result<Checked, InstallError> {
        let package = read_package_file(file).map_err(InstallError::Package)?;
        let (manifest, warnings) = parse_for_host(&package.manifest, &self.host_version)?;
        check_abi(&manifest)?;
        let plugin = manifest.id().to_owned();
        if uninstalling(&plugin) {
            return Err(InstallError::Uninstalling(plugin));
        }
        let previous = self
            .installed_version(&plugin)
            .map_err(|reason| InstallError::Installed {
                plugin: plugin.clone(),
                reason,
            })?
            .map(|version| Previous {
                version,
                granted: permissions.granted(&plugin).to_vec(),
            });
        Ok(Checked {
            manifest,
            warnings,
            package,
            previous,
        })
    }

    /// Only the version is read: the installed manifest passed an earlier build's checks, which
    /// this build's may not repeat.
    fn installed_version(&self, plugin: &str) -> Result<Option<Version>, String> {
        #[derive(Deserialize)]
        struct Versioned {
            version: String,
        }
        let Some(code) = self.files.code(plugin).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let versioned: Versioned =
            serde_json::from_str(&code.manifest).map_err(|e| e.to_string())?;
        let version = Version::parse(&versioned.version).map_err(|e| e.to_string())?;
        Ok(Some(version))
    }

    fn is_asking(&self, plugin: &str) -> bool {
        self.asked
            .values()
            .any(|asked| asked.install.manifest.id() == plugin)
    }

    fn ask(&mut self, install: Checked, now: Duration) {
        let request = self
            .requests
            .ask(&install.manifest, install.previous.as_ref());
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
