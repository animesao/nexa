//! `nexa doctor` - is this machine able to install software, and is what is installed healthy?

use anyhow::Result;
use nexa_backend_nix::MIN_NIX_VERSION;
use nexa_backend_nix::NixVersion;
use nexa_profiles::ProfileManager;
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// Severity of one check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Everything is fine.
    Ok,
    /// Works, but something deserves attention.
    Warn,
    /// Broken; installations will fail or produce a wrong result.
    Error,
}

/// One check's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    /// Short machine name.
    pub name: String,
    /// Severity.
    pub level: Level,
    /// Human explanation, including the fix when there is one.
    pub detail: String,
}

/// The whole report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// Individual checks, in a fixed order.
    pub checks: Vec<Check>,
}

impl Report {
    /// Whether any check is an error.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.checks.iter().any(|check| check.level == Level::Error)
    }
}

/// Run the command.
///
/// # Errors
/// Only when the report itself cannot be produced (the state store is unreadable). Individual
/// failures are reported as checks, because a doctor that aborts on the first problem is useless.
pub async fn run(ctx: &Context, profile_name: &str, format: Format) -> Result<Report> {
    let mut checks = Vec::new();

    // 1. Backend identity and version.
    let backend_ok = match ctx.backend().identify().await {
        Ok(identity) => {
            let supported = NixVersion::parse(&identity.version)
                .map(|version| version.is_supported())
                .unwrap_or(false);
            checks.push(Check {
                name: "backend".into(),
                level: Level::Ok,
                detail: format!("{} {} reachable", identity.name, identity.version),
            });
            checks.push(Check {
                name: "backend-version".into(),
                level: if supported { Level::Ok } else { Level::Error },
                detail: if supported {
                    format!("{} >= {MIN_NIX_VERSION}", identity.version)
                } else {
                    format!(
                        "{} is older than the supported minimum {MIN_NIX_VERSION}; upgrade Nix",
                        identity.version
                    )
                },
            });
            checks.push(Check {
                name: "store".into(),
                level: Level::Ok,
                detail: identity.store_dir.map_or_else(
                    || "store directory not reported".to_string(),
                    |dir| dir.display().to_string(),
                ),
            });
            supported
        }
        Err(error) => {
            checks.push(Check {
                name: "backend".into(),
                level: Level::Error,
                detail: format!(
                    "{error}; install Nix {} or newer and set `backend.nix_binary`",
                    MIN_NIX_VERSION
                ),
            });
            false
        }
    };

    // 2. Package source.
    match ctx.registry_opt() {
        Some(registry) => checks.push(Check {
            name: "registry".into(),
            level: Level::Ok,
            detail: format!(
                "{} at {} (channels: {})",
                registry.descriptor().id,
                registry.root().display(),
                registry
                    .channels()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }),
        None => checks.push(Check {
            name: "registry".into(),
            level: Level::Warn,
            detail: format!(
                "no package source configured; set `paths.registry` in {}",
                ctx.paths().config_file.display()
            ),
        }),
    }

    // 3. State store integrity.
    match ctx.state().integrity_check() {
        Ok(()) => checks.push(Check {
            name: "state".into(),
            level: Level::Ok,
            detail: format!(
                "{} (schema {})",
                ctx.paths().database().display(),
                ctx.state().schema_version()?
            ),
        }),
        Err(error) => checks.push(Check {
            name: "state".into(),
            level: Level::Error,
            detail: format!("{error}; delete the database to rebuild it from the backend"),
        }),
    }

    // 4. Operations interrupted by a crash.
    match ctx.state().unfinished_operations() {
        Ok(unfinished) if unfinished.is_empty() => {}
        Ok(unfinished) => checks.push(Check {
            name: "interrupted".into(),
            level: Level::Warn,
            detail: format!(
                "operation(s) {:?} were interrupted; the backend is authoritative, run `nexa verify`",
                unfinished
            ),
        }),
        Err(error) => checks.push(Check {
            name: "interrupted".into(),
            level: Level::Warn,
            detail: error.to_string(),
        }),
    }

    // 5. Profile existence and drift.
    let profile = ctx.user_profile(profile_name)?;
    let manager = ProfileManager::new(ctx.backend(), ctx.state(), ctx.paths().layout());
    // The backend may be unusable, in which case that has already been reported above; a
    // profile check that repeats the same failure adds noise without adding information.
    let profile_status = match manager.status(&profile).await {
        Ok(status) => Ok(status),
        Err(error) if !backend_ok => {
            checks.push(Check {
                name: "profile".into(),
                level: Level::Warn,
                detail: format!("not checked: the backend is unavailable ({error})"),
            });
            Err(error)
        }
        Err(error) => Err(error),
    };
    match profile_status {
        Ok(status) if !status.exists => checks.push(Check {
            name: "profile".into(),
            level: Level::Ok,
            detail: format!(
                "profile `{profile_name}` does not exist yet; the first install will create it"
            ),
        }),
        Ok(status) => {
            let drift = manager.reconcile(&profile).await?;
            checks.push(Check {
                name: "profile".into(),
                level: Level::Ok,
                detail: format!(
                    "`{profile_name}`: {} package(s), generation {}",
                    status.packages.len(),
                    status
                        .current_generation
                        .map_or_else(|| "-".to_string(), |g| g.to_string())
                ),
            });
            if !drift.is_clean() {
                checks.push(Check {
                    name: "drift".into(),
                    level: Level::Warn,
                    detail: drift
                        .drift
                        .iter()
                        .map(nexa_profiles::Drift::describe)
                        .collect::<Vec<_>>()
                        .join("; "),
                });
            }
        }
        Err(error) => checks.push(Check {
            name: "profile".into(),
            level: Level::Error,
            detail: error.to_string(),
        }),
    }

    // 6. Policy.
    let policy = ctx.config().trust_policy();
    checks.push(Check {
        name: "policy".into(),
        level: Level::Ok,
        detail: format!(
            "channels: {}; community: {}; unfree: {}",
            policy
                .allowed_channels
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            if policy.allow_community {
                "allowed"
            } else {
                "refused"
            },
            if policy.allow_unfree {
                "allowed"
            } else {
                "refused"
            }
        ),
    });

    let report = Report { checks };
    if format.is_json() {
        output::json(&report)?;
        return Ok(report);
    }
    for check in &report.checks {
        let marker = match check.level {
            Level::Ok => "ok  ",
            Level::Warn => "warn",
            Level::Error => "FAIL",
        };
        output::line(format!("{marker}  {:<16} {}", check.name, check.detail));
    }
    if report.has_errors() {
        output::warn("doctor found problems; fix the FAIL lines above");
    }
    Ok(report)
}
