//! Snap: optional, and never assumed.
//!
//! `snapd` absent is the normal case on most distributions. Every method here reports that as
//! "unavailable", never as a Nexa failure, so a machine without snaps keeps working.

use async_trait::async_trait;
use nexa_backend::model::ProgressSink;
use nexa_backend::{
    BackendError, Capabilities, Capability, Confirmation, HealthReport, SystemBackend,
    SystemOutcome, SystemPackage, SystemRequest,
};

use crate::run::Tool;

/// What snap can do. Deliberately smaller than Flatpak's: snap has no offline search, and its
/// verification story is confined to assertions Nexa does not manage.
#[must_use]
pub fn capabilities() -> Capabilities {
    Capabilities::from_iter_caps([
        Capability::PackageSearch,
        Capability::PackageInfo,
        Capability::PackageInstall,
        Capability::PackageRemove,
        Capability::PackageUpgrade,
        Capability::DryRun,
    ])
}

/// The Snap backend.
#[derive(Debug, Clone)]
pub struct SnapBackend {
    tool: Tool,
}

impl SnapBackend {
    /// Build with the default `snap` on `PATH`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tool: Tool::new("snap"),
        }
    }

    /// Build with a specific binary (tests).
    #[must_use]
    pub fn with_binary(binary: impl Into<String>) -> Self {
        Self {
            tool: Tool::new(binary),
        }
    }

    /// Search these directories for `snap` before `PATH` (tests, non-standard prefixes).
    #[must_use]
    pub fn with_search_paths(mut self, directories: Vec<std::path::PathBuf>) -> Self {
        self.tool = self.tool.with_search_paths(directories);
        self
    }

    /// Whether `snapd` is running, which is what makes snap usable at all.
    ///
    /// # Errors
    /// When the `snap` command cannot answer.
    pub async fn server_ready(&self) -> Result<bool, BackendError> {
        let output = self.tool.args(&["version"]).await?;
        Ok(output.contains("snapd"))
    }
}

impl Default for SnapBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl SystemBackend for SnapBackend {
    fn name(&self) -> &'static str {
        "snap"
    }

    fn capabilities(&self) -> Capabilities {
        capabilities()
    }

    async fn detect(&self) -> Result<(), BackendError> {
        self.tool.detect()?;
        if self.server_ready().await? {
            Ok(())
        } else {
            Err(BackendError::NotInstalled {
                binary: "snapd".to_string(),
                hint: "the `snap` command exists but snapd is not answering; snap is optional and \
                       Nexa does not need it"
                    .to_string(),
            })
        }
    }

    async fn health_check(&self) -> Result<HealthReport, BackendError> {
        let version = self.tool.version();
        let mut problems = Vec::new();
        let mut usable = true;
        if self.tool.detect().is_err() {
            usable = false;
            problems.push("`snap` is not installed; snap is an optional integration".to_string());
        } else if !self.server_ready().await.unwrap_or(false) {
            usable = false;
            problems.push("snapd is not running".to_string());
        }
        Ok(HealthReport {
            backend: self.name().to_string(),
            usable,
            version,
            locked: false,
            privileged: false,
            problems,
        })
    }

    async fn search(&self, query: &str) -> Result<Vec<SystemPackage>, BackendError> {
        let output = self.tool.args(&["find", query]).await?;
        Ok(parse_snap_find(&output))
    }

    async fn info(&self, name: &str) -> Result<SystemPackage, BackendError> {
        let output = self.tool.args(&["info", name]).await?;
        let mut package = SystemPackage::named(name);
        for line in output.lines() {
            if let Some((key, value)) = line.split_once(':') {
                match key.trim() {
                    "name" => package.name = value.trim().to_string(),
                    "summary" => package.summary = Some(value.trim().to_string()),
                    "installed" => {
                        package.installed = true;
                        // `installed: 128.0 (1234) 400MB classic`
                        package.version = value.split_whitespace().next().map(ToString::to_string);
                    }
                    "publisher" => package.origin = Some(value.trim().to_string()),
                    _ => {}
                }
            }
        }
        Ok(package)
    }

    async fn list_installed(&self) -> Result<Vec<SystemPackage>, BackendError> {
        let output = self.tool.args(&["list"]).await?;
        Ok(parse_snap_list(&output))
    }

    async fn install(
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
        let mut args: Vec<String> = vec!["install".into()];
        args.extend(request.packages.iter().cloned());
        sink.emit(nexa_backend::model::ProgressEvent::Stage {
            key: "snap",
            message: format!("installing {}", request.packages.join(" ")),
        });
        self.tool.run(&args).await?;
        sink.emit(nexa_backend::model::ProgressEvent::StageDone { key: "snap" });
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
        let mut args: Vec<String> = vec!["remove".into()];
        args.extend(request.packages.iter().cloned());
        sink.emit(nexa_backend::model::ProgressEvent::Stage {
            key: "snap",
            message: format!("removing {}", request.packages.join(" ")),
        });
        self.tool.run(&args).await?;
        sink.emit(nexa_backend::model::ProgressEvent::StageDone { key: "snap" });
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
        let mut args: Vec<String> = vec!["refresh".into()];
        args.extend(request.packages.iter().cloned());
        sink.emit(nexa_backend::model::ProgressEvent::Stage {
            key: "snap",
            message: "refreshing snaps".to_string(),
        });
        self.tool.run(&args).await?;
        sink.emit(nexa_backend::model::ProgressEvent::StageDone { key: "snap" });
        Ok(SystemOutcome {
            applied: true,
            ..SystemOutcome::empty()
        })
    }

    async fn verify(&self, _packages: &[String]) -> Result<Vec<String>, BackendError> {
        Err(BackendError::Unsupported {
            backend: "snap",
            operation: "file verification: snapd validates assertions at install time",
        })
    }

    async fn refresh_metadata(&self) -> Result<(), BackendError> {
        // `snap find` always asks the store; there is no separate metadata cache to refresh.
        Err(BackendError::Unsupported {
            backend: "snap",
            operation: "metadata refresh: snap has no local metadata cache",
        })
    }
}

/// `snap find` prints a header row and `name  version  publisher  summary` columns.
#[must_use]
pub fn parse_snap_find(text: &str) -> Vec<SystemPackage> {
    let mut packages = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("Name") {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let Some(name) = fields.first() else { continue };
        packages.push(SystemPackage {
            name: (*name).to_string(),
            version: fields.get(1).map(|v| (*v).to_string()),
            architecture: None,
            summary: fields.get(3).map(|s| (*s).to_string()),
            installed: false,
            origin: fields.get(2).map(|o| (*o).to_string()),
        });
    }
    packages
}

/// `snap list` prints `Name  Version  Rev  Tracking  Publisher  Notes`.
#[must_use]
pub fn parse_snap_list(text: &str) -> Vec<SystemPackage> {
    let mut packages = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("Name") || line.starts_with("No snaps") {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let Some(name) = fields.first() else { continue };
        packages.push(SystemPackage {
            name: (*name).to_string(),
            version: fields.get(1).map(|v| (*v).to_string()),
            architecture: None,
            summary: None,
            installed: true,
            origin: fields.get(4).map(|o| (*o).to_string()),
        });
    }
    packages
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;

    #[test]
    fn snap_find_output() {
        let text = "\
Name     Version   Publisher   Notes    Summary
firefox  128.0     mozilla✓    -        Mozilla Firefox web browser
code     1.92      vscode✓     classic  Code editing. Redefined.
";
        let packages = parse_snap_find(text);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "firefox");
        assert_eq!(packages[0].version.as_deref(), Some("128.0"));
    }

    #[test]
    fn snap_list_output() {
        let text = "\
Name    Version  Rev    Tracking       Publisher  Notes
core22  20240904 1433   latest/stable  canonical✓ base
";
        let packages = parse_snap_list(text);
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].name, "core22");
        assert!(packages[0].installed);
    }

    #[test]
    fn nothing_installed_is_an_empty_list_not_an_error() {
        assert!(parse_snap_list("No snaps are installed yet.\n").is_empty());
    }
}
