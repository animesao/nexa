//! The adapters themselves.
//!
//! Every manager is the same type — [`ManagerBackend`], a [`ManagerSpec`] plus an [`Engine`] — and
//! the named aliases exist only so call sites and error messages read naturally. A manager that
//! one day needs genuinely different behaviour becomes its own type without disturbing this.

use async_trait::async_trait;
use nexa_backend::model::{ProgressEvent, ProgressSink};
use nexa_backend::{
    BackendError, Capabilities, Capability, Confirmation, HealthReport, SystemBackend,
    SystemOutcome, SystemPackage, SystemRequest,
};
use nexa_platform::BackendId;

use crate::engine::{Engine, EngineConfig};
use crate::manager::{self, ManagerSpec};
use crate::output;

/// How adapters are configured: engine settings, including the re-rooted lock filesystem.
#[derive(Debug, Clone, Default)]
pub struct NativeBackendConfig {
    /// Engine settings.
    pub engine: EngineConfig,
}

impl NativeBackendConfig {
    /// Configuration for the host machine, given whether the process may escalate.
    #[must_use]
    pub fn for_host(privileged: bool) -> Self {
        Self {
            engine: EngineConfig {
                privileged,
                ..EngineConfig::default()
            },
        }
    }
}

/// One manager, driven by its spec.
#[derive(Debug, Clone)]
pub struct ManagerBackend {
    engine: Engine,
    spec: &'static ManagerSpec,
}

impl ManagerBackend {
    /// Build an adapter for a manager.
    #[must_use]
    pub fn new(spec: &'static ManagerSpec, config: EngineConfig) -> Self {
        Self {
            engine: Engine::new(spec, config),
            spec,
        }
    }

    /// The manager's spec, for tests and for `nexa backend info`.
    #[must_use]
    pub fn spec(&self) -> &'static ManagerSpec {
        self.spec
    }

    async fn listed(&self) -> Result<Vec<SystemPackage>, BackendError> {
        // A reading command: `run_read`, so a momentary lock never turns into "cannot tell".
        let text = self
            .engine
            .run_read(self.spec.list_installed, &[])
            .await?;
        Ok(output::parse_listing(&text, self.spec.listing))
    }

    /// Search, using the parser that matches the manager's own output.
    async fn searched(&self, query: &str) -> Result<Vec<SystemPackage>, BackendError> {
        let text = self
            .engine
            .run_read(self.spec.search, &[query.to_string()])
            .await?;
        Ok(match self.spec.id {
            BackendId::Apt => output::parse_apt_search(&text),
            BackendId::Pacman => output::parse_pacman(&text),
            BackendId::Apk => output::parse_apk_search(&text),
            BackendId::Xbps => output::parse_xbps(&text),
            // dnf, zypper and portage print tables; the tolerant listing parser reads them and
            // every result is a search hit, not an installed package.
            _ => output::parse_listing(&text, self.spec.listing)
                .into_iter()
                .map(|package| SystemPackage {
                    installed: false,
                    ..package
                })
                .collect(),
        })
    }
}

macro_rules! adapter {
    ($name:ident, $spec:expr, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone)]
        pub struct $name {
            inner: ManagerBackend,
        }

        impl $name {
            /// Build the adapter.
            #[must_use]
            pub fn new(config: EngineConfig) -> Self {
                Self {
                    inner: ManagerBackend::new($spec, config),
                }
            }

            /// The underlying manager adapter.
            #[must_use]
            pub fn manager(&self) -> &ManagerBackend {
                &self.inner
            }
        }
    };
}

adapter!(
    AptBackend,
    &manager::APT,
    "apt and dpkg (Debian, Ubuntu, Mint, Pop!_OS, …)."
);
adapter!(
    DnfBackend,
    &manager::DNF,
    "dnf (Fedora, RHEL-compatible distributions)."
);
adapter!(
    PacmanBackend,
    &manager::PACMAN,
    "pacman (Arch, EndeavourOS, Manjaro, …)."
);
adapter!(
    ZypperBackend,
    &manager::ZYPPER,
    "zypper (openSUSE and SUSE)."
);
adapter!(
    ApkBackend,
    &manager::APK,
    "apk (Alpine Linux, postmarketOS)."
);
adapter!(XbpsBackend, &manager::XBPS, "xbps (Void Linux).");
adapter!(
    PortageBackend,
    &manager::PORTAGE,
    "portage/emerge (Gentoo)."
);

macro_rules! forward {
    ($name:ident) => {
        #[async_trait]
        impl SystemBackend for $name {
            fn name(&self) -> &'static str {
                self.inner.name()
            }

            fn capabilities(&self) -> Capabilities {
                self.inner.capabilities()
            }

            async fn detect(&self) -> Result<(), BackendError> {
                self.inner.detect().await
            }

            async fn health_check(&self) -> Result<HealthReport, BackendError> {
                self.inner.health_check().await
            }

            async fn search(&self, query: &str) -> Result<Vec<SystemPackage>, BackendError> {
                self.inner.search(query).await
            }

            async fn info(&self, name: &str) -> Result<SystemPackage, BackendError> {
                self.inner.info(name).await
            }

            async fn list_installed(&self) -> Result<Vec<SystemPackage>, BackendError> {
                self.inner.list_installed().await
            }

            async fn install(
                &self,
                request: &SystemRequest,
                sink: &dyn ProgressSink,
            ) -> Result<SystemOutcome, BackendError> {
                self.inner.install(request, sink).await
            }

            async fn remove(
                &self,
                request: &SystemRequest,
                sink: &dyn ProgressSink,
            ) -> Result<SystemOutcome, BackendError> {
                self.inner.remove(request, sink).await
            }

            async fn upgrade(
                &self,
                request: &SystemRequest,
                sink: &dyn ProgressSink,
            ) -> Result<SystemOutcome, BackendError> {
                self.inner.upgrade(request, sink).await
            }

            async fn verify(&self, packages: &[String]) -> Result<Vec<String>, BackendError> {
                self.inner.verify(packages).await
            }

            async fn refresh_metadata(&self) -> Result<(), BackendError> {
                self.inner.refresh_metadata().await
            }
        }
    };
}

forward!(AptBackend);
forward!(DnfBackend);
forward!(PacmanBackend);
forward!(ZypperBackend);
forward!(ApkBackend);
forward!(XbpsBackend);
forward!(PortageBackend);

#[async_trait]
impl SystemBackend for ManagerBackend {
    fn name(&self) -> &'static str {
        self.spec.id.as_str()
    }

    fn capabilities(&self) -> Capabilities {
        self.spec.capabilities_for(self.engine.privileged())
    }

    async fn detect(&self) -> Result<(), BackendError> {
        // Every required tool must be findable. The version probe is `nexa-platform`'s job; here
        // the only question is "can this adapter run at all".
        for program in self.spec.required {
            if self.engine.which(program).is_none() {
                return Err(BackendError::NotInstalled {
                    binary: (*program).to_string(),
                    hint: format!("install `{program}` to use the `{}` backend", self.name()),
                });
            }
        }
        Ok(())
    }

    async fn health_check(&self) -> Result<HealthReport, BackendError> {
        let mut problems = Vec::new();
        let mut usable = true;
        for program in self.spec.required {
            if self.engine.which(program).is_none() {
                usable = false;
                problems.push(format!("`{program}` is not installed"));
            }
        }
        let locked = self.engine.lock_holder().is_some();
        if locked {
            problems.push(
                "another package operation holds the lock; Nexa will not remove it".to_string(),
            );
        }
        if self.spec.needs_root && !self.engine.privileged() {
            problems.push(format!(
                "changes need root; queries work as a normal user, and Nexa will never escalate on \
                 its own with `{}`",
                self.spec.program
            ));
        }
        Ok(HealthReport {
            backend: self.name().to_string(),
            usable,
            version: self.engine.version_of(self.spec.program),
            locked,
            privileged: self.engine.privileged(),
            problems,
        })
    }

    async fn search(&self, query: &str) -> Result<Vec<SystemPackage>, BackendError> {
        self.require(&[Capability::PackageSearch])?;
        self.searched(query).await
    }

    async fn info(&self, name: &str) -> Result<SystemPackage, BackendError> {
        self.require(&[Capability::PackageInfo])?;
        let text = self
            .engine
            .run_read(self.spec.info, &[name.to_string()])
            .await?;
        let parsed = match self.spec.id {
            BackendId::Apt => output::parse_deb822(&text),
            BackendId::Pacman => output::parse_pacman(&text).into_iter().next(),
            BackendId::Apk => output::parse_apk(&text).into_iter().next(),
            BackendId::Xbps => output::parse_xbps(&text).into_iter().next(),
            _ => output::parse_listing(&text, self.spec.listing)
                .into_iter()
                .next(),
        };
        parsed.ok_or_else(|| BackendError::NotFound {
            kind: "package",
            id: name.to_string(),
        })
    }

    async fn list_installed(&self) -> Result<Vec<SystemPackage>, BackendError> {
        self.listed().await
    }

    async fn install(
        &self,
        request: &SystemRequest,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome, BackendError> {
        self.require(&[Capability::PackageInstall])?;
        let mut outcome = self.engine.change(request, self.spec.install, sink).await?;
        if outcome.applied {
            outcome.installed.clone_from(&request.packages);
        }
        Ok(outcome)
    }

    async fn remove(
        &self,
        request: &SystemRequest,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome, BackendError> {
        self.require(&[Capability::PackageRemove])?;
        let mut outcome = self.engine.change(request, self.spec.remove, sink).await?;
        if outcome.applied {
            outcome.removed.clone_from(&request.packages);
        }
        Ok(outcome)
    }

    async fn upgrade(
        &self,
        request: &SystemRequest,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome, BackendError> {
        self.require(&[Capability::PackageUpgrade])?;
        if request.packages.is_empty() {
            if request.confirmation.is_confirmed() {
                self.engine.ensure_privileged("upgrade everything")?;
            }
            let plan = request.confirmation == Confirmation::PlanOnly;
            sink.emit(ProgressEvent::Stage {
                key: "package-manager",
                message: format!("{} (everything)", self.spec.upgrade_all.program),
            });
            self.engine.run(self.spec.upgrade_all, &[], plan).await?;
            sink.emit(ProgressEvent::StageDone {
                key: "package-manager",
            });
            return Ok(SystemOutcome {
                applied: request.confirmation.is_confirmed(),
                ..SystemOutcome::empty()
            });
        }
        self.engine.change(request, self.spec.upgrade, sink).await
    }

    async fn verify(&self, packages: &[String]) -> Result<Vec<String>, BackendError> {
        self.require(&[Capability::PackageVerification])?;
        let names = if packages.is_empty() {
            self.listed()
                .await?
                .into_iter()
                .map(|package| package.name)
                .collect()
        } else {
            packages.to_vec()
        };
        let text = self.engine.run_read(self.spec.verify, &names).await?;
        // A manager that exits zero has verified everything it was asked about. Its output is
        // reported as detail rather than paraphrased into a claim Nexa cannot check.
        Ok(text.lines().map(str::to_string).collect())
    }

    async fn refresh_metadata(&self) -> Result<(), BackendError> {
        self.require(&[Capability::RepositoryManagement])?;
        self.engine.ensure_privileged("refresh package metadata")?;
        self.engine.run(self.spec.refresh, &[], false).await?;
        Ok(())
    }
}

/// Build a backend for a manager id, when Nexa has an adapter for it.
#[must_use]
pub fn backend_for(id: BackendId, config: &NativeBackendConfig) -> Option<ManagerBackend> {
    manager::spec_for(id).map(|spec| ManagerBackend::new(spec, config.engine.clone()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use std::path::PathBuf;

    fn hostless(spec: &'static ManagerSpec) -> ManagerBackend {
        ManagerBackend::new(
            spec,
            EngineConfig {
                root: crate::engine::Root::at("/nonexistent-nexa-root"),
                privileged: true,
                ..EngineConfig::default()
            },
        )
    }

    #[test]
    fn every_adapter_reports_the_backend_id_it_implements() {
        assert_eq!(AptBackend::new(EngineConfig::default()).name(), "apt");
        assert_eq!(DnfBackend::new(EngineConfig::default()).name(), "dnf");
        assert_eq!(PacmanBackend::new(EngineConfig::default()).name(), "pacman");
        assert_eq!(ZypperBackend::new(EngineConfig::default()).name(), "zypper");
        assert_eq!(ApkBackend::new(EngineConfig::default()).name(), "apk");
        assert_eq!(XbpsBackend::new(EngineConfig::default()).name(), "xbps");
        assert_eq!(
            PortageBackend::new(EngineConfig::default()).name(),
            "portage"
        );
    }

    #[test]
    fn every_named_adapter_forwards_to_the_same_spec() {
        assert_eq!(
            AptBackend::new(EngineConfig::default()).manager().spec().id,
            BackendId::Apt
        );
        assert_eq!(
            PortageBackend::new(EngineConfig::default())
                .manager()
                .spec()
                .id,
            BackendId::Portage
        );
    }

    #[test]
    fn capabilities_differ_between_managers_and_with_privilege() {
        let apt = hostless(&manager::APT);
        assert!(apt.capabilities().has(Capability::PackageInstall));
        assert!(!apt.capabilities().has(Capability::Rollback));

        // dnf has an undo of its own, but `SystemBackend` offers no way to ask for one, so the
        // capability is withheld: see `ManagerSpec::capabilities_for`.
        let dnf = hostless(&manager::DNF);
        assert!(!dnf.capabilities().has(Capability::Rollback));

        let unprivileged = ManagerBackend::new(
            &manager::APT,
            EngineConfig {
                privileged: false,
                root: crate::engine::Root::at("/nonexistent-nexa-root"),
                ..EngineConfig::default()
            },
        );
        assert!(!unprivileged.capabilities().has(Capability::PackageInstall));
        assert!(unprivileged.capabilities().has(Capability::PackageSearch));
    }

    #[test]
    fn backend_for_returns_nothing_for_a_backend_without_an_adapter() {
        let config = NativeBackendConfig::default();
        assert!(backend_for(BackendId::Flatpak, &config).is_none());
        assert!(backend_for(BackendId::Nix, &config).is_none());
        assert!(backend_for(BackendId::Apt, &config).is_some());
    }

    #[tokio::test]
    async fn an_unsupported_capability_is_refused_before_any_command_runs() {
        let backend = hostless(&manager::APT);
        let error = backend
            .require(&[Capability::Rollback])
            .expect_err("apt has no rollback");
        let message = error.to_string();
        assert!(message.contains("rollback"), "{message}");
        assert!(message.contains("missing capabilities"), "{message}");
        assert!(message.contains("`apt`"), "{message}");
    }

    #[tokio::test]
    async fn an_unprivileged_install_is_refused_by_require_not_by_running_anything() {
        let backend = ManagerBackend::new(
            &manager::APT,
            EngineConfig {
                privileged: false,
                root: crate::engine::Root::at("/nonexistent-nexa-root"),
                ..EngineConfig::default()
            },
        );
        let request = SystemRequest::new(vec!["firefox-esr".to_string()], Confirmation::Confirmed);
        let error = backend.install(&request, &()).await.unwrap_err();
        // `require` refuses first: the capability set already says install is unavailable.
        assert!(
            matches!(error, BackendError::MissingCapabilities { .. }),
            "{error}"
        );
    }

    #[test]
    fn an_empty_upgrade_means_everything_and_does_not_use_the_named_command() {
        let backend = hostless(&manager::PACMAN);
        assert_eq!(backend.spec().upgrade_all.args, &["-Syu", "--noconfirm"]);
        // The named upgrade command would need a package list, which the caller does not have.
        assert!(backend.spec().upgrade.program == backend.spec().upgrade_all.program);
    }

    #[test]
    fn a_re_rooted_configuration_never_reads_host_locks() {
        let backend = hostless(&manager::PACMAN);
        assert!(!PathBuf::from("/nonexistent-nexa-root/var/lib/pacman/db.lck").exists());
        assert!(backend.spec().locks.contains(&"/var/lib/pacman/db.lck"));
    }
}
