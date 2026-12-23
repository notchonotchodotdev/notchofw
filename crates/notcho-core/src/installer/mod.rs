//! Installing a plugin (spec §12.3): read and check the package, check the manifest, the engines
//! range and the bridge ABI, ask the user for every declared permission, then copy the code and
//! store the grants. Nothing changes until the copy has succeeded, so a refused, cancelled or
//! failed install leaves what was installed before. One install per plugin id runs at a time;
//! another for the same id waits for it. Uninstalling is [`Uninstaller`]'s.

mod files;
mod uninstall;

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use notcho_protocol::event::RequestId;
use notcho_protocol::manifest::{Manifest, ManifestError};
use notcho_protocol::permission::{PendingRequests, Permission, PermissionDecision};

pub use files::{DirPluginFiles, MemoryPluginFiles, PluginFiles};
pub use uninstall::{UNLOAD_TIMEOUT, Uninstall, UninstallError, Uninstaller};

use crate::host::PermissionPrompter;
use crate::package::{Package, PackageError, read_package_file};
use crate::permissions::Permissions;

/// The bridge ABI this build of the core speaks (spec §11.7).
pub const BRIDGE_ABI: u32 = 1;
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
    /// No install waits for this answer: never asked, already answered, or cancelled.
    UnknownRequest(RequestId),
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Package(e) => e.fmt(f),
            Self::Manifest(e) => e.fmt(f),
            Self::Engines { plugin, host } => write!(
                f,
                "{plugin} doesn't support this version of Notcho ({host})"
            ),
            Self::Abi {
                plugin,
                abi: Some(abi),
            } => write!(
                f,
                "{plugin} was built for bridge ABI {abi}; this Notcho supports ABI {BRIDGE_ABI}"
            ),
            Self::Abi { plugin, abi: None } => write!(
                f,
                "{plugin} has no build section: package it with `notcho build`"
            ),
            Self::Copy { plugin, reason } => write!(
                f,
                "{plugin} couldn't be copied ({reason}); nothing was changed"
            ),
            Self::UnknownRequest(id) => {
                write!(f, "no install is waiting for permission request {}", id.0)
            }
        }
    }
}

impl std::error::Error for InstallError {}

/// A package that passed every check, ready to be asked for.
struct Checked {
    manifest: Manifest,
    warnings: Vec<String>,
    package: Package,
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
    /// `host_version` is this Notcho's version, checked against each manifest's `engines.notcho`.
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

    /// Checks the package in `file` and asks the user for its permissions, or, while another
    /// install of the same plugin waits for its answer, queues it behind that one.
    pub fn install(&mut self, file: &mut dyn Read, now: Duration) -> Result<(), InstallError> {
        let install = self.check(file)?;
        if self.is_asking(install.manifest.id()) {
            self.waiting.push_back(install);
        } else {
            self.ask(install, now);
        }
        Ok(())
    }

    /// Completes the install `decision` answers: copies the code, then stores the grants.
    pub fn decide(
        &mut self,
        decision: PermissionDecision,
        permissions: &mut Permissions,
        now: Duration,
    ) -> Result<Installed, InstallError> {
        let request_id = decision.request_id;
        let answer = self
            .requests
            .answer(decision)
            .map_err(|_| InstallError::UnknownRequest(request_id))?;
        let Checked {
            manifest,
            warnings,
            package,
        } = self
            .asked
            .remove(&request_id.0)
            .expect("every open request was asked")
            .install;
        let copied = self.files.replace(&answer.plugin, &package);
        self.ask_next(&answer.plugin, now);
        copied.map_err(|e| InstallError::Copy {
            plugin: answer.plugin.clone(),
            reason: e.to_string(),
        })?;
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
                // Closes the request; the empty answer is discarded.
                _ = self.requests.answer(PermissionDecision {
                    request_id: RequestId(id),
                    granted: Vec::new(),
                });
                let plugin = self
                    .asked
                    .remove(&id)
                    .map(|a| a.install.manifest.id().to_owned());
                let plugin = plugin.expect("due ids are asked");
                self.ask_next(&plugin, now);
                plugin
            })
            .collect()
    }

    /// When the next unanswered prompt times out, for the actor to wake then.
    pub fn deadline(&self) -> Option<Duration> {
        self.asked.values().map(|asked| asked.deadline).min()
    }

    fn check(&self, file: &mut dyn Read) -> Result<Checked, InstallError> {
        let package = read_package_file(file).map_err(InstallError::Package)?;
        let (manifest, warnings) =
            Manifest::parse(&package.manifest).map_err(InstallError::Manifest)?;
        let plugin = manifest.id().to_owned();
        if !manifest.supports_host(&self.host_version) {
            return Err(InstallError::Engines {
                plugin,
                host: self.host_version.clone(),
            });
        }
        let abi = manifest.build().map(|build| build.abi);
        if abi != Some(BRIDGE_ABI) {
            return Err(InstallError::Abi { plugin, abi });
        }
        Ok(Checked {
            manifest,
            warnings,
            package,
        })
    }

    fn is_asking(&self, plugin: &str) -> bool {
        self.asked
            .values()
            .any(|asked| asked.install.manifest.id() == plugin)
    }

    fn ask(&mut self, install: Checked, now: Duration) {
        let manifest = &install.manifest;
        let request = self
            .requests
            .ask(manifest.id(), manifest.permissions().to_vec());
        self.asked.insert(
            request.id.0,
            Asked {
                install,
                deadline: now + PROMPT_TIMEOUT,
            },
        );
        self.prompter.prompt(request);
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
