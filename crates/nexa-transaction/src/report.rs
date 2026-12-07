//! What a finished transaction reports back.

use serde::{Deserialize, Serialize};

/// State of one plan item after execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ItemStatus {
    /// Still queued when the transaction stopped.
    Pending,
    /// Built and added to the profile.
    Installed,
    /// Built and replaced an older version in the profile.
    Upgraded,
    /// Left untouched: already at the planned version.
    Kept,
    /// Removed from the profile.
    Removed,
    /// Would have been changed, but this was a dry run.
    Planned,
    /// Attempted and failed; the profile was not changed by it.
    Failed,
}

impl ItemStatus {
    /// Lower-case name used in the database and in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Installed => "installed",
            Self::Upgraded => "upgraded",
            Self::Kept => "kept",
            Self::Removed => "removed",
            Self::Planned => "planned",
            Self::Failed => "failed",
        }
    }

    /// Whether the item changed the profile.
    #[must_use]
    pub fn is_change(self) -> bool {
        matches!(self, Self::Installed | Self::Upgraded | Self::Removed)
    }
}

/// One item's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemOutcome {
    /// Package id.
    pub package: String,
    /// Version the plan named, when it named one.
    pub version: Option<String>,
    /// Action as recorded in history (`install`, `upgrade`, `keep`, `remove`).
    pub action: &'static str,
    /// Final status.
    pub status: ItemStatus,
    /// Store path produced for this item, if any.
    pub store_path: Option<String>,
    /// Detail for failures.
    pub detail: Option<String>,
}

/// The outcome of a transaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Execution {
    /// Operation id in the state store.
    pub operation: i64,
    /// Generation active before the transaction, if the profile existed.
    pub generation_before: Option<u64>,
    /// Generation active afterwards; `None` when nothing was applied.
    pub generation_after: Option<u64>,
    /// Per-item outcomes.
    pub items: Vec<ItemOutcome>,
    /// Whether this was a dry run.
    pub dry_run: bool,
}

impl Execution {
    /// Items that changed the profile.
    pub fn changes(&self) -> impl Iterator<Item = &ItemOutcome> {
        self.items.iter().filter(|item| item.status.is_change())
    }

    /// Whether the profile was left exactly as it was.
    #[must_use]
    pub fn profile_untouched(&self) -> bool {
        self.changes().next().is_none()
    }

    /// Counts of installed/upgraded, removed and failed items.
    #[must_use]
    pub fn tally(&self) -> (usize, usize, usize) {
        let mut changed = 0;
        let mut removed = 0;
        let mut failed = 0;
        for item in &self.items {
            match item.status {
                ItemStatus::Installed | ItemStatus::Upgraded => changed += 1,
                ItemStatus::Removed => removed += 1,
                ItemStatus::Failed => failed += 1,
                ItemStatus::Pending | ItemStatus::Kept | ItemStatus::Planned => {}
            }
        }
        (changed, removed, failed)
    }
}
