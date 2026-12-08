//! Flatpak: user-scoped applications from explicitly configured remotes.
//!
//! Nexa never enables Flathub or any other remote on its own. A flatpak that names no remote in
//! its variant is installed *only* if the user already has one configured, and the error says so.
//! That is the difference between "an app store" and "a package manager that respects the machine".

use async_trait::async_trait;
use nexa_backend::model::ProgressSink;
use nexa_backend::{
    BackendError, Capabilities, Capability, Confirmation, HealthReport, SystemBackend,
    SystemOutcome, SystemPackage, SystemRequest,
};

use crate::run::Tool;

/// Flatpak's capabilities.
///
/// An unprivileged Flatpak manages the *user* installation, which is the one Nexa uses anyway, so
/// privilege does not change the set. The system installation would need `--system`, and the
/// adapter never passes it without being asked.
#[must_use]
pub fn capabilities() -> Capabilities {
    Capabilities::from_iter_caps([
        Capability::PackageSearch,
        Capability::PackageInfo,
        Capability::PackageInstall,
        Capability::PackageRemove,
        Capability::PackageUpgrade,
        Capability::OfflineOperations,
        Capability::DryRun,
    ])
}

/// The Flatpak backend.
#[derive(Debug, Clone)]
pub struct FlatpakBackend {
    tool: Tool,
    /// Remote to use when an install does not name one. `None` means "whatever the user configured".
    default_remote: Option<String>,
}

impl FlatpakBackend {
    /// Build with the default `flatpak` on `PATH`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tool: Tool::new("flatpak"),
            default_remote: None,
        }
    }

    /// Build with a specific binary (tests).
    #[must_use]
    pub fn with_binary(binary: impl Into<String>) -> Self {
        Self {
            tool: Tool::new(binary),
            default_remote: None,
        }
    }

    /// Search these directories for `flatpak` before `PATH` (tests, non-standard prefixes).
    #[must_use]
    pub fn with_search_paths(mut self, directories: Vec<std::path::PathBuf>) -> Self {
        self.tool = self.tool.with_search_paths(directories);
        self
    }

    /// Require a specific remote for installs.
    #[must_use]
    pub fn with_remote(mut self, remote: impl Into<String>) -> Self {
        self.default_remote = Some(remote.into());
        self
    }

    /// The remotes the user has configured.
    ///
    /// # Errors
    /// Whatever running `flatpak remotes` failed with.
    pub async fn remotes(&self) -> Result<Vec<String>, BackendError> {
        let output = self.tool.args(&["remotes", "--columns=name"]).await?;
        Ok(output
            .lines()
            .skip(1)
            .filter_map(|line| line.split_whitespace().next())
            .map(ToString::to_string)
            .collect())
    }
}

impl Default for FlatpakBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl SystemBackend for FlatpakBackend {
    fn name(&self) -> &'static str {
        "flatpak"
    }

    fn capabilities(&self) -> Capabilities {
        capabilities()
    }

    async fn detect(&self) -> Result<(), BackendError> {
        self.tool.detect()
    }

    async fn health_check(&self) -> Result<HealthReport, BackendError> {
        let version = self.tool.version();
        match self.tool.detect() {
            Ok(()) => Ok(HealthReport {
                backend: self.name().to_string(),
                usable: true,
                version,
                locked: false,
                privileged: false,
                problems: Vec::new(),
            }),
            Err(error) => Ok(HealthReport {
                backend: self.name().to_string(),
                usable: false,
                version,
                locked: false,
                privileged: false,
                problems: vec![error.to_string()],
            }),
        }
    }

    async fn search(&self, query: &str) -> Result<Vec<SystemPackage>, BackendError> {
        let output = self
            .tool
            .args(&["search", "--columns=application,version,description", query])
            .await?;
        let mut packages = Vec::new();
        for line in output.lines().skip(1) {
            let fields: Vec<&str> = line.split('\t').collect();
            let Some(name) = fields.first().filter(|name| !name.is_empty()) else {
                continue;
            };
            packages.push(SystemPackage {
                name: (*name).to_string(),
                version: fields
                    .get(1)
                    .map(|v| (*v).to_string())
                    .filter(|v| !v.is_empty()),
                architecture: None,
                summary: fields
                    .get(2)
                    .map(|s| (*s).to_string())
                    .filter(|s| !s.is_empty()),
                installed: false,
                origin: None,
            });
        }
        Ok(packages)
    }

    async fn info(&self, name: &str) -> Result<SystemPackage, BackendError> {
        let output = self.tool.args(&["info", "--show-ref", name]).await?;
        // `flatpak info --show-ref` prints `<app-id> <branch> <commit> <origin>`.
        let fields: Vec<&str> = output.split_whitespace().collect();
        let Some(id) = fields.first() else {
            return Err(BackendError::NotFound {
                kind: "flatpak application",
                id: name.to_string(),
            });
        };
        Ok(SystemPackage {
            name: (*id).to_string(),
            version: fields.get(1).map(|v| (*v).to_string()),
            architecture: None,
            summary: None,
            installed: true,
            origin: fields.get(3).map(|o| (*o).to_string()),
        })
    }

    async fn list_installed(&self) -> Result<Vec<SystemPackage>, BackendError> {
        let output = self
            .tool
            .args(&["list", "--columns=application,version,origin", "--app"])
            .await?;
        let mut packages = Vec::new();
        for line in output.lines().skip(1) {
            let fields: Vec<&str> = line.split('\t').collect();
            let Some(name) = fields.first().filter(|name| !name.is_empty()) else {
                continue;
            };
            packages.push(SystemPackage {
                name: (*name).to_string(),
                version: fields.get(1).map(|v| (*v).to_string()),
                architecture: None,
                summary: None,
                installed: true,
                origin: fields.get(2).map(|o| (*o).to_string()),
            });
        }
        Ok(packages)
    }

    async fn install(
        &self,
        request: &SystemRequest,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome, BackendError> {
        if !request.confirmation.is_confirmed() {
            // `flatpak install --noninteractive` has no simulation mode that Nexa trusts, so a
            // plan is answered without running anything at all.
            return Ok(SystemOutcome {
                unchanged: request.packages.clone(),
                ..SystemOutcome::empty()
            });
        }
        let remote = match &self.default_remote {
            Some(remote) => remote.clone(),
            None => {
                let remotes = self.remotes().await?;
                match remotes.first() {
                    Some(remote) => remote.clone(),
                    None => {
                        return Err(BackendError::Unsupported {
                            backend: "flatpak",
                            operation: "no remote is configured; Nexa will not add Flathub for \
                                        you. Run `flatpak remote-add --if-not-exists flathub \
                                        https://flathub.org/repo/flathub.flatpakrepo` first",
                        });
                    }
                }
            }
        };
        sink.emit(nexa_backend::model::ProgressEvent::Stage {
            key: "flatpak",
            message: format!("installing {} from {remote}", request.packages.join(" ")),
        });
        let mut args: Vec<String> = vec!["install".into(), "--noninteractive".into(), remote];
        args.extend(request.packages.iter().cloned());
        self.tool.run(&args).await?;
        sink.emit(nexa_backend::model::ProgressEvent::StageDone { key: "flatpak" });
        Ok(SystemOutcome {
            installed: request.packages.clone(),
            applied: true,
            ..SystemOutcome::empty()
        })
    }

    async fn remove(
        &self,
        request: &SystemRequest,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome, BackendError> {
        if !request.confirmation.is_confirmed() {
            return Ok(SystemOutcome {
                unchanged: request.packages.clone(),
                ..SystemOutcome::empty()
            });
        }
        let mut args: Vec<String> = vec!["uninstall".into(), "--noninteractive".into()];
        args.extend(request.packages.iter().cloned());
        sink.emit(nexa_backend::model::ProgressEvent::Stage {
            key: "flatpak",
            message: format!("removing {}", request.packages.join(" ")),
        });
        self.tool.run(&args).await?;
        sink.emit(nexa_backend::model::ProgressEvent::StageDone { key: "flatpak" });
        Ok(SystemOutcome {
            removed: request.packages.clone(),
            applied: true,
            ..SystemOutcome::empty()
        })
    }

    async fn upgrade(
        &self,
        request: &SystemRequest,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome, BackendError> {
        if request.confirmation != Confirmation::Confirmed {
            return Ok(SystemOutcome::empty());
        }
        let mut args: Vec<String> = vec!["update".into(), "--noninteractive".into()];
        args.extend(request.packages.iter().cloned());
        sink.emit(nexa_backend::model::ProgressEvent::Stage {
            key: "flatpak",
            message: "updating flatpak applications".to_string(),
        });
        self.tool.run(&args).await?;
        sink.emit(nexa_backend::model::ProgressEvent::StageDone { key: "flatpak" });
        Ok(SystemOutcome {
            applied: true,
            ..SystemOutcome::empty()
        })
    }

    async fn verify(&self, _packages: &[String]) -> Result<Vec<String>, BackendError> {
        Err(BackendError::Unsupported {
            backend: "flatpak",
            operation: "file verification: flatpak checks signatures on install, not afterwards",
        })
    }

    async fn refresh_metadata(&self) -> Result<(), BackendError> {
        self.tool.args(&["update", "--appstream"]).await?;
        Ok(())
    }
}
