//! Plans: the explicit, reviewable output of resolution.

use std::fmt::Write as _;

use nexa_manifest::Channel;
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::graph::ResolvedNode;

/// Why a package is in the plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallReason {
    /// The user named it.
    Requested,
    /// Another package depends on it.
    Dependency {
        /// Dependant.
        parent: String,
    },
}

impl InstallReason {
    /// Human text.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Requested => "requested".into(),
            Self::Dependency { parent } => format!("required by {parent}"),
        }
    }
}

/// A change to a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SystemChange {
    /// New package.
    Install {
        /// Node to install.
        node: ResolvedNode,
        /// Why.
        reason: InstallReason,
    },
    /// Package already present at the same version.
    Keep {
        /// Package id.
        id: String,
        /// Version.
        version: Version,
        /// Why it is kept.
        reason: InstallReason,
    },
    /// Package already present at another version.
    Upgrade {
        /// Package id.
        id: String,
        /// Version installed now.
        from: Version,
        /// Version that would be installed.
        to: Version,
        /// Node to install.
        node: ResolvedNode,
    },
    /// Package would be removed.
    Remove {
        /// Package id.
        id: String,
        /// Version installed now.
        version: Version,
    },
}

/// One step of a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    /// A change.
    Change(SystemChange),
}

impl Step {
    /// The package id this step concerns.
    #[must_use]
    pub fn package(&self) -> &str {
        let Self::Change(change) = self;
        match change {
            SystemChange::Install { node, .. } | SystemChange::Upgrade { node, .. } => &node.id,
            SystemChange::Keep { id, .. } | SystemChange::Remove { id, .. } => id,
        }
    }
}

/// A complete plan.
///
/// Plans are serialisable because they are recorded verbatim in the operation history: a user
/// asking "what did the upgrade on Tuesday actually do?" gets the plan that ran, not a
/// re-resolution against today's repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// Channel the plan resolves against.
    pub channel: Channel,
    /// Target system.
    pub system: String,
    /// Steps in application order.
    pub steps: Vec<Step>,
}

impl Default for Plan {
    fn default() -> Self {
        Self::new(Channel::Stable, "x86_64-linux")
    }
}

impl Plan {
    /// An empty plan for a channel and system.
    #[must_use]
    pub fn new(channel: Channel, system: impl Into<String>) -> Self {
        Self {
            channel,
            system: system.into(),
            steps: Vec::new(),
        }
    }

    /// Whether nothing would change.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Steps that actually mutate the profile.
    pub fn mutations(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|step| {
            let Step::Change(change) = step;
            !matches!(change, SystemChange::Keep { .. })
        })
    }

    /// Whether the plan would change the profile.
    #[must_use]
    pub fn changes_profile(&self) -> bool {
        self.mutations().next().is_some()
    }

    /// Number of packages to install, upgrade and remove.
    #[must_use]
    pub fn summary(&self) -> (usize, usize, usize) {
        let mut installs = 0;
        let mut upgrades = 0;
        let mut removals = 0;
        for step in &self.steps {
            let Step::Change(change) = step;
            match change {
                SystemChange::Install { .. } => installs += 1,
                SystemChange::Upgrade { .. } => upgrades += 1,
                SystemChange::Remove { .. } => removals += 1,
                SystemChange::Keep { .. } => {}
            }
        }
        (installs, upgrades, removals)
    }

    /// A plan that only removes packages.
    ///
    /// Used by `nexa remove`, which does not need resolution: the packages are named by the
    /// user and their versions come from the profile listing.
    #[must_use]
    pub fn removals(
        channel: Channel,
        system: impl Into<String>,
        packages: impl IntoIterator<Item = (String, Version)>,
    ) -> Self {
        let mut plan = Self::new(channel, system);
        for (id, version) in packages {
            plan.steps
                .push(Step::Change(SystemChange::Remove { id, version }));
        }
        plan
    }

    /// Human-readable plan, used by `--dry-run` and the confirmation prompt.
    #[must_use]
    pub fn explain(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "channel {} · system {}", self.channel, self.system);
        if self.steps.is_empty() {
            let _ = writeln!(out, "nothing to do");
            return out;
        }
        for step in &self.steps {
            let Step::Change(change) = step;
            match change {
                SystemChange::Install { node, reason } => {
                    let _ = writeln!(
                        out,
                        "  install  {} {} ({})",
                        node.id,
                        node.version,
                        reason.describe()
                    );
                }
                SystemChange::Upgrade { id, from, to, .. } => {
                    let _ = writeln!(out, "  upgrade  {id} {from} -> {to}");
                }
                SystemChange::Keep {
                    id,
                    version,
                    reason,
                } => {
                    let _ = writeln!(out, "  keep     {id} {version} ({})", reason.describe());
                }
                SystemChange::Remove { id, version } => {
                    let _ = writeln!(out, "  remove   {id} {version}");
                }
            }
        }
        let (installs, upgrades, removals) = self.summary();
        let _ = writeln!(
            out,
            "{installs} to install, {upgrades} to upgrade, {removals} to remove"
        );
        out
    }
}
