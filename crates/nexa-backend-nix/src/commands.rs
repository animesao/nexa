//! The `PackageBackend` implementation for Nix.

use std::path::PathBuf;

use async_trait::async_trait;
use tracing::{debug, instrument};

use nexa_backend::behaviour::PackageBackend;
use nexa_backend::error::{BackendError, Result};
use nexa_backend::model::{
    AppliedChange, AttributeCandidate, AttributeQuery, BackendIdentity, BuildOutput, BuildRequest,
    Generation, InstallRequest, InstalledPackage, PackageInfo, ProfileRef, ProgressEvent,
    ProgressSink, RealisationReport, RemoveRequest, RollbackRequest, Scope, StorePath,
    StoreVerification,
};
use nexa_backend::process::ProcessRunner;

use crate::installable::Installable;
use crate::parse;
use crate::version::NixVersion;
use crate::{MIN_NIX_VERSION, NixConfig};

/// Adapter over the documented Nix command-line interfaces.
#[derive(Debug, Clone)]
pub struct NixBackend {
    pub(crate) config: NixConfig,
}

impl NixBackend {
    /// Create an adapter.
    #[must_use]
    pub fn new(config: NixConfig) -> Self {
        Self { config }
    }

    /// The configuration in use.
    #[must_use]
    pub fn config(&self) -> &NixConfig {
        &self.config
    }

    /// Base command with the experimental features Nexa relies on made explicit.
    pub(crate) fn base_command(&self) -> ProcessRunner {
        let mut runner = ProcessRunner::command(&self.config.binary)
            .arg("--extra-experimental-features")
            .arg(self.config.experimental_features.join(" "));
        if let Some(store) = &self.config.store_dir {
            runner = runner.arg("--store").arg(store.clone());
        }
        for substituter in &self.config.extra_substituters {
            runner = runner
                .arg("--option")
                .arg("extra-substituters")
                .arg(substituter.clone());
        }
        runner.timeout(self.config.command_timeout)
    }

    /// Run a command that must succeed.
    async fn run(&self, runner: ProcessRunner) -> Result<nexa_backend::CommandOutcome> {
        let command_line = runner.display();
        let outcome = runner.run().await?;
        debug!(command = %command_line, elapsed_ms = outcome.duration.as_millis(), "nix command finished");
        Ok(outcome)
    }

    fn profile_arg(profile: &ProfileRef) -> String {
        profile.path.display().to_string()
    }

    /// Require a non-privileged profile path for user scope: Nexa never writes a system
    /// profile through a user command.
    fn check_scope(profile: &ProfileRef) -> Result<()> {
        if profile.scope == Scope::System
            && !profile.path.starts_with("/nix/var/nix/profiles/system")
            && !profile.path.starts_with("/etc/nexa")
        {
            return Err(BackendError::Inconsistent(format!(
                "system-scope profile `{}` is outside the managed system locations",
                profile.path.display()
            )));
        }
        Ok(())
    }
}

/// Whether a failed profile command failed because the profile does not exist.
///
/// `nix profile` reports this on stderr with exit code 1 and no machine-readable marker, so the
/// documented message is matched. Anything else stays a hard failure: swallowing every
/// non-zero exit would turn a broken store into "nothing is installed".
fn looks_absent(stderr: &str) -> bool {
    let stderr = stderr.to_ascii_lowercase();
    stderr.contains("does not exist") || stderr.contains("no such file")
}

#[async_trait]
impl PackageBackend for NixBackend {
    fn name(&self) -> &'static str {
        "nix"
    }

    #[instrument(skip(self))]
    async fn identify(&self) -> Result<BackendIdentity> {
        let outcome = self
            .base_command()
            .arg("--version")
            .timeout(std::time::Duration::from_secs(10))
            .run_allow_failure()
            .await?;
        if outcome.status != 0 {
            return Err(BackendError::CommandFailed {
                program: outcome.program,
                args: outcome.args,
                code: outcome.status,
                stderr: outcome.stderr,
            });
        }
        let version = NixVersion::parse(&outcome.stdout)?;
        version.ensure_supported()?;

        // Reachability is a separate, cheap store query.
        let probe = self
            .base_command()
            .args(["store", "ping"])
            .timeout(std::time::Duration::from_secs(10))
            .run_allow_failure()
            .await;
        let reachable = probe.as_ref().is_ok_and(|outcome| outcome.status == 0);

        Ok(BackendIdentity {
            name: "nix",
            version: version.version.to_string(),
            reachable,
            store_dir: Some(PathBuf::from(
                self.config.store_dir.as_deref().unwrap_or("/nix/store"),
            )),
        })
    }

    async fn package_info(&self, query: &AttributeQuery) -> Result<PackageInfo> {
        let installable = Installable::new(query.flake.clone(), query.attribute.clone())?;
        self.eval_package(&installable, &query.system).await
    }

    async fn find_attributes(&self, query: &AttributeQuery) -> Result<Vec<AttributeCandidate>> {
        match self.package_info(query).await {
            Ok(info) => Ok(vec![AttributeCandidate {
                flake: query.flake.clone(),
                attribute: info.attribute,
                version: info.version,
                pinned_inputs: std::collections::BTreeSet::new(),
            }]),
            Err(BackendError::NotFound { .. }) => Ok(Vec::new()),
            Err(err) => Err(err),
        }
    }

    #[instrument(skip(self, sink), fields(attribute = %request.spec.attribute))]
    async fn build(&self, request: &BuildRequest, sink: &dyn ProgressSink) -> Result<BuildOutput> {
        let installable =
            Installable::new(request.spec.flake.clone(), request.spec.attribute.clone())?;
        sink.emit(ProgressEvent::Stage {
            key: "build",
            message: format!("realising {}", installable.reference()),
        });

        let mut runner = self
            .base_command()
            .arg("build")
            .arg("--json")
            .arg("--no-link");
        if !request.allow_substitution {
            runner = runner.arg("--option").arg("substitute").arg("false");
        }
        runner = runner.arg(installable.reference());
        if let Some(timeout) = request.timeout {
            runner = runner.timeout(timeout);
        }

        let outcome = self.run(runner).await?;
        let outputs = parse::build_outputs(&outcome.stdout)?;
        let substituted = !outcome.stderr.contains("building '")
            && !outcome.stderr.contains("these derivations will be built");
        sink.emit(ProgressEvent::StageDone { key: "build" });

        Ok(BuildOutput {
            outputs,
            substituted,
            attestation: None,
        })
    }

    async fn realise(&self, path: &StorePath) -> Result<RealisationReport> {
        let outcome = self
            .run(
                self.base_command()
                    .args(["path-info", "--json", path.as_str()]),
            )
            .await?;
        let sizes = parse::path_info_sizes(&outcome.stdout)?;
        Ok(RealisationReport {
            store_path: path.clone(),
            size_bytes: sizes.get(path.as_str()).copied(),
            substituted: true,
        })
    }

    #[instrument(skip(self, sink), fields(profile = %request.profile.path.display()))]
    async fn install(
        &self,
        request: &InstallRequest,
        sink: &dyn ProgressSink,
    ) -> Result<AppliedChange> {
        Self::check_scope(&request.profile)?;
        let before = self
            .list_installed(&request.profile)
            .await
            .unwrap_or_default();
        let before_paths: std::collections::BTreeSet<String> = before
            .iter()
            .filter_map(|p| p.store_path.as_ref().map(ToString::to_string))
            .collect();

        sink.emit(ProgressEvent::Stage {
            key: "apply",
            message: "adding to profile".into(),
        });
        let mut runner = self
            .base_command()
            .arg("profile")
            .arg("add")
            .arg("--profile")
            .arg(Self::profile_arg(&request.profile));
        for path in &request.packages {
            runner = runner.arg(path.as_str());
        }
        if let Some(keep) = request.keep_generations {
            runner = runner.arg("--keep-generations").arg(keep.to_string());
        }
        self.run(runner).await?;

        let after = self.list_installed(&request.profile).await?;
        let after_paths: std::collections::BTreeSet<String> = after
            .iter()
            .filter_map(|p| p.store_path.as_ref().map(ToString::to_string))
            .collect();
        let added = after_paths.difference(&before_paths).count();
        let generation = self
            .generations(&request.profile)
            .await?
            .first()
            .map_or(1, |g| g.number);
        sink.emit(ProgressEvent::StageDone { key: "apply" });
        Ok(AppliedChange {
            generation,
            added,
            removed: 0,
            unchanged: after_paths.intersection(&before_paths).count(),
        })
    }

    async fn remove(&self, request: &RemoveRequest) -> Result<AppliedChange> {
        Self::check_scope(&request.profile)?;
        let installed = self.list_installed(&request.profile).await?;
        let drop: std::collections::BTreeSet<String> =
            request.packages.iter().map(ToString::to_string).collect();

        let mut removed_any = false;
        for package in &installed {
            let Some(path) = &package.store_path else {
                continue;
            };
            if !drop.contains(&path.to_string()) {
                continue;
            }
            let mut runner = self
                .base_command()
                .arg("profile")
                .arg("remove")
                .arg("--profile")
                .arg(Self::profile_arg(&request.profile))
                .arg(path.as_str());
            if let Some(keep) = request.keep_generations {
                runner = runner.arg("--keep-generations").arg(keep.to_string());
            }
            self.run(runner).await?;
            removed_any = true;
        }
        if !removed_any {
            return Err(BackendError::NotFound {
                kind: "package in profile",
                id: request
                    .packages
                    .first()
                    .map_or_else(String::new, ToString::to_string),
            });
        }
        let generation = self
            .generations(&request.profile)
            .await?
            .first()
            .map_or(1, |g| g.number);
        Ok(AppliedChange {
            generation,
            added: 0,
            removed: request.packages.len(),
            unchanged: 0,
        })
    }

    async fn list_installed(&self, profile: &ProfileRef) -> Result<Vec<InstalledPackage>> {
        // `nix profile list` exits non-zero for a profile that does not exist yet, which is the
        // normal state before the first install: that is "no packages", not a failure.
        let outcome = self
            .base_command()
            .arg("profile")
            .arg("list")
            .arg("--json")
            .arg("--profile")
            .arg(Self::profile_arg(profile))
            .run_allow_failure()
            .await?;
        if outcome.status != 0 {
            if looks_absent(&outcome.stderr) {
                debug!(profile = %profile.path.display(), "profile does not exist yet");
                return Err(BackendError::NotFound {
                    kind: "profile",
                    id: Self::profile_arg(profile),
                });
            }
            return Err(BackendError::CommandFailed {
                program: outcome.program,
                args: outcome.args,
                code: outcome.status,
                stderr: outcome.stderr,
            });
        }
        parse::profile_list(&outcome.stdout)
    }

    async fn generations(&self, profile: &ProfileRef) -> Result<Vec<Generation>> {
        let outcome = self
            .base_command()
            .arg("profile")
            .arg("history")
            .arg("--json")
            .arg("--profile")
            .arg(Self::profile_arg(profile))
            .run_allow_failure()
            .await?;
        if outcome.status != 0 {
            if looks_absent(&outcome.stderr) {
                return Err(BackendError::NotFound {
                    kind: "profile",
                    id: Self::profile_arg(profile),
                });
            }
            return Err(BackendError::CommandFailed {
                program: outcome.program,
                args: outcome.args,
                code: outcome.status,
                stderr: outcome.stderr,
            });
        }
        parse::profile_history(&outcome.stdout)
    }

    async fn rollback(&self, request: &RollbackRequest) -> Result<u64> {
        Self::check_scope(&request.profile)?;
        let mut runner = self
            .base_command()
            .arg("profile")
            .arg("rollback")
            .arg("--profile")
            .arg(Self::profile_arg(&request.profile));
        if let Some(generation) = request.to_generation {
            runner = runner.arg("--to").arg(generation.to_string());
        }
        self.run(runner).await?;
        Ok(self
            .generations(&request.profile)
            .await?
            .first()
            .map_or(1, |g| g.number))
    }

    async fn verify(&self, paths: &[StorePath]) -> Result<StoreVerification> {
        if paths.is_empty() {
            return Ok(StoreVerification {
                ok: Vec::new(),
                corrupt: Vec::new(),
                missing: Vec::new(),
            });
        }
        let mut runner = self
            .base_command()
            .arg("store")
            .arg("verify")
            .arg("--recursive");
        for path in paths {
            runner = runner.arg(path.as_str());
        }
        let outcome = runner.run_allow_failure().await?;
        let damaged: std::collections::BTreeSet<String> =
            parse::store_verify_damage(&outcome.stderr)
                .into_iter()
                .collect();

        let mut verification = StoreVerification {
            ok: Vec::new(),
            corrupt: Vec::new(),
            missing: Vec::new(),
        };
        for path in paths {
            if damaged.contains(path.as_str()) {
                if std::path::Path::new(path.as_str()).exists() {
                    verification.corrupt.push(path.clone());
                } else {
                    verification.missing.push(path.clone());
                }
            } else if outcome.status == 0 {
                verification.ok.push(path.clone());
            } else {
                // Non-zero exit without a recognisable line: treat conservatively.
                verification.corrupt.push(path.clone());
            }
        }
        Ok(verification)
    }

    async fn collect_garbage(&self) -> Result<u64> {
        let before = self.store_size().await.unwrap_or(0);
        self.run(self.base_command().arg("store").arg("gc")).await?;
        let after = self.store_size().await.unwrap_or(0);
        Ok(before.saturating_sub(after))
    }
}

impl NixBackend {
    /// Total size of the store as reported by `du`-free Nix commands.
    async fn store_size(&self) -> Result<u64> {
        let outcome = self
            .base_command()
            .args(["store", "info", "--json"])
            .timeout(std::time::Duration::from_secs(30))
            .run_allow_failure()
            .await?;
        if outcome.status != 0 {
            return Ok(0);
        }
        Ok(outcome
            .stdout
            .parse::<serde_json::Value>()
            .ok()
            .and_then(|value| value.get("size").and_then(serde_json::Value::as_u64))
            .unwrap_or(0))
    }

    /// Fetch `nix flake metadata --json` locked inputs for a flake.
    ///
    /// # Errors
    /// Propagates command and parse failures.
    pub async fn locked_inputs(
        &self,
        flake: &str,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        let outcome = self
            .base_command()
            .arg("flake")
            .arg("metadata")
            .arg("--json")
            .arg(flake)
            .timeout(self.config.eval_timeout * 4)
            .run()
            .await?;
        parse::flake_locked_inputs(&outcome.stdout)
    }

    /// Verify store paths with extra environment variables.
    ///
    /// Test-only seams live on the adapter rather than in the trait, so the production
    /// interface stays minimal.
    ///
    /// # Errors
    /// Propagates command failures; damage is reported in the result.
    pub async fn verify_with_env(
        &self,
        paths: &[StorePath],
        env: &[(&str, &str)],
    ) -> Result<StoreVerification> {
        if paths.is_empty() {
            return Ok(StoreVerification {
                ok: Vec::new(),
                corrupt: Vec::new(),
                missing: Vec::new(),
            });
        }
        let mut runner = self
            .base_command()
            .arg("store")
            .arg("verify")
            .arg("--recursive");
        for (key, value) in env {
            runner = runner.env(*key, *value);
        }
        for path in paths {
            runner = runner.arg(path.as_str());
        }
        let outcome = runner.run_allow_failure().await?;
        let damaged: std::collections::BTreeSet<String> =
            parse::store_verify_damage(&outcome.stderr)
                .into_iter()
                .collect();
        let mut verification = StoreVerification {
            ok: Vec::new(),
            corrupt: Vec::new(),
            missing: Vec::new(),
        };
        for path in paths {
            if damaged.contains(path.as_str()) {
                if std::path::Path::new(path.as_str()).exists() {
                    verification.corrupt.push(path.clone());
                } else {
                    verification.missing.push(path.clone());
                }
            } else if outcome.status == 0 {
                verification.ok.push(path.clone());
            } else {
                verification.corrupt.push(path.clone());
            }
        }
        Ok(verification)
    }

    /// The pinned Nix version range Nexa is tested against.
    #[must_use]
    pub fn supported_version_range() -> &'static str {
        MIN_NIX_VERSION
    }
}
