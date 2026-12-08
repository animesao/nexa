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
    /// The platform summary, so the rest of the report can be read in context.
    pub platform: PlatformSummary,
    /// Every backend and what this machine can use it for.
    pub backends: Vec<BackendSummary>,
}

/// The machine, reduced to the facts a diagnosis needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlatformSummary {
    /// `PRETTY_NAME`, or "unknown".
    pub distribution: String,
    /// `os-release` id.
    pub distribution_id: Option<String>,
    /// `VERSION_ID`.
    pub distribution_version: Option<String>,
    /// `arch-os`.
    pub system: String,
    /// `glibc`, `musl`, `other`, `unknown`.
    pub libc: String,
    /// Init system name.
    pub init: String,
    /// Whether the process is root.
    pub root: bool,
    /// `sudo` or `doas`, when one is on `PATH`.
    pub elevator: Option<String>,
    /// What kind of environment this is.
    pub container: String,
}

/// One backend as `doctor` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackendSummary {
    /// Backend name.
    pub backend: &'static str,
    /// Whether it can be used here.
    pub available: bool,
    /// Version, when known.
    pub version: Option<String>,
    /// Why not, when it cannot.
    pub reason: Option<String>,
}

impl Report {
    /// Whether any check is an error.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.checks.iter().any(|check| check.level == Level::Error)
    }
}

/// Where the package-manager journal lives: beside the state Nexa already keeps.
///
/// Not a new directory: a journal entry is a record of an operation, and operations live in the
/// state directory. Putting it under `$XDG_STATE_HOME` is what makes it survive a reboot, which is
/// the whole point of a recovery note.
#[must_use]
pub fn nexa_journal_dir(ctx: &Context) -> std::path::PathBuf {
    ctx.paths().state_dir.join("journal")
}

/// Run the command.
///
/// # Errors
/// Only when the report itself cannot be produced (the state store is unreadable). Individual
/// failures are reported as checks, because a doctor that aborts on the first problem is useless.
pub async fn run(ctx: &Context, profile_name: &str, format: Format) -> Result<Report> {
    let mut checks = Vec::new();

    // 0. The machine itself. This runs first because every later check is only interpretable with
    //    it: "apt is missing" means something different on Debian and on Alpine.
    let platform = nexa_platform::Detector::live().detect();
    let summary = PlatformSummary {
        distribution: platform.platform.distribution.summary(),
        distribution_id: platform.platform.distribution.id.clone(),
        distribution_version: platform.platform.distribution.version_id.clone(),
        system: platform.platform.system(),
        libc: platform.platform.libc.family.to_string(),
        init: platform.platform.init.to_string(),
        root: platform.platform.privilege.is_root,
        elevator: platform
            .platform
            .privilege
            .elevator
            .map(|elevator| elevator.program().to_string()),
        container: format!("{:?}", platform.platform.container),
    };
    checks.push(Check {
        name: "platform".into(),
        level: Level::Ok,
        detail: format!(
            "{} ({}) on {} with {}, init {}",
            summary.distribution,
            summary.distribution_id.as_deref().unwrap_or("no id"),
            summary.system,
            summary.libc,
            summary.init
        ),
    });
    checks.push(Check {
        name: "nixos".into(),
        // Not an error either way: NixOS makes the system-generation commands available, and its
        // absence is the normal case everywhere else.
        level: Level::Ok,
        detail: if platform.platform.is_nixos() {
            "this is NixOS; `nexa system` manages NixOS generations".to_string()
        } else {
            "this is not NixOS; `nexa system` reports that instead of pretending".to_string()
        },
    });
    for notice in &platform.notices {
        checks.push(Check {
            name: "platform-note".into(),
            level: Level::Warn,
            detail: notice.clone(),
        });
    }

    // 0b. Backends. Every one is listed, so "not available" is a fact the user can see rather than
    //     an absence they have to infer.
    let backends: Vec<BackendSummary> = platform
        .platform
        .managers
        .iter()
        .map(|manager| BackendSummary {
            backend: manager.backend.as_str(),
            available: manager.available(),
            version: manager.version().map(ToString::to_string),
            reason: manager.unavailable.clone(),
        })
        .collect();
    let usable: Vec<&str> = backends
        .iter()
        .filter(|backend| backend.available)
        .map(|backend| backend.backend)
        .collect();
    checks.push(Check {
        name: "backends".into(),
        level: if usable.is_empty() {
            Level::Warn
        } else {
            Level::Ok
        },
        detail: if usable.is_empty() {
            "no package backend is usable on this machine".to_string()
        } else {
            format!("{} usable: {}", usable.len(), usable.join(", "))
        },
    });
    if !summary.root && summary.elevator.is_none() {
        checks.push(Check {
            name: "privilege".into(),
            level: Level::Warn,
            detail: "not root and neither sudo nor doas was found, so system changes cannot be \
                     performed at all"
                .to_string(),
        });
    }

    // 0c. The package-manager journal. An entry left behind means a change was started and the
    //     process died before the manager reported back. That is a fact about this machine, and a
    //     diagnosis that omitted it would be describing a machine that is tidier than reality.
    //     Whether the change actually happened is a question for `nexa verify`; the journal never
    //     claims an outcome it did not observe.
    let journal = nexa_backend_native::Journal::at(nexa_journal_dir(ctx));
    let (pending, problems) = journal.pending();
    for problem in problems {
        checks.push(Check {
            name: "journal".into(),
            level: Level::Warn,
            detail: problem,
        });
    }
    if pending.is_empty() && journal.dir().exists() {
        checks.push(Check {
            name: "journal".into(),
            level: Level::Ok,
            detail: "no interrupted package-manager operation is recorded".to_string(),
        });
    }
    for entry in &pending {
        checks.push(Check {
            name: "journal".into(),
            level: Level::Warn,
            detail: format!(
                "{}; run `nexa verify`, then `nexa backend forget {}` once you have checked",
                entry.describe(),
                entry.id
            ),
        });
    }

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
        Ok(status) => Some(status),
        Err(error) if !backend_ok => {
            checks.push(Check {
                name: "profile".into(),
                level: Level::Warn,
                detail: format!("not checked: the backend is unavailable ({error})"),
            });
            None
        }
        Err(error) => return Err(error.into()),
    };
    match profile_status {
        None => {}
        Some(status) if !status.exists => checks.push(Check {
            name: "profile".into(),
            level: Level::Ok,
            detail: format!(
                "profile `{profile_name}` does not exist yet; the first install will create it"
            ),
        }),
        Some(status) => {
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

    let report = Report {
        checks,
        platform: summary,
        backends,
    };
    if format.is_json() {
        output::json(&report)?;
        if report.has_errors() {
            output::warn("doctor found problems; fix the entries marked `error`");
        }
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
