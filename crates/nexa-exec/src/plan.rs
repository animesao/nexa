//! What is about to happen, as a value.
//!
//! The plan is built from a [`Route`] and is the thing a user sees before anything is run. It is
//! deliberately *not* a `nexa_resolver::Plan`: that type describes store paths and generations,
//! and an `apt install` has neither. Trying to express one as the other would put a lie in the
//! ledger — "install firefox-esr /nix/store/…" for a package that lives in `/usr/lib/firefox-esr`.
//!
//! Every field has a "why" behind it. A user reading the plan should be able to answer, without
//! running anything else: which variant, why that one, what the manager will be told, what Nexa
//! checked first, what it will check afterwards, and what could still refuse.

use nexa_backend::Capability;
use nexa_router::{Operation, RejectionRow, Route, Source};
use serde::Serialize;

/// One package Nexa will ask a backend to change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlannedChange {
    /// Nexa package id, which is what the user typed.
    pub package: String,
    /// Version the manifest declares.
    pub version: String,
    /// The identifier in the backend's own vocabulary.
    pub identifier: String,
    /// Backend that will be asked.
    pub backend: String,
    /// Variant of the package this is.
    pub variant: String,
    /// What kind of source it came from.
    pub kind: String,
    /// What to do.
    pub action: PlanAction,
    /// Where it comes from, in the route's own words.
    pub source: String,
    /// The exact operation, phrased for a human, with no shell anywhere in it.
    pub command: String,
}

/// Which change is planned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlanAction {
    /// Put it on the machine.
    Install,
    /// Take it off.
    Remove,
    /// Replace it with a newer version.
    Upgrade,
}

impl PlanAction {
    /// The `operation_items.action` value.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Remove => "remove",
            Self::Upgrade => "upgrade",
        }
    }
}

/// Why the plan cannot be carried out.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// A variant that is not a package name: Nix and AppImage do not go through this path.
    ///
    /// A `nexa`/`nix` route is executed by `nexa-transaction`'s engine (store paths,
    /// generations), and an `appimage` route by the store. Saying so here keeps `nexa install` from
    /// silently doing nothing for a route it cannot perform.
    #[error(
        "`{package}` was routed to variant `{variant}` ({kind} via {backend}), which is performed by \
         a different part of Nexa; this path handles packages a manager installs by name"
    )]
    WrongKind {
        /// Package id.
        package: String,
        /// Variant name.
        variant: String,
        /// Source kind.
        kind: String,
        /// Backend.
        backend: String,
    },

    /// The backend is missing a capability the plan needs.
    #[error("backend `{backend}` cannot {operation} on this machine ({detail})")]
    MissingCapability {
        /// Backend.
        backend: String,
        /// What was attempted.
        operation: String,
        /// Why not.
        detail: String,
    },

    /// The route has no identifier to ask the backend for.
    #[error("`{package}` has no package name for backend `{backend}`")]
    NoIdentifier {
        /// Package id.
        package: String,
        /// Backend.
        backend: String,
    },
}

/// Everything `nexa install`, `nexa remove` and `nexa upgrade` are about to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    /// The packages, in the order they will be asked for.
    pub changes: Vec<PlannedChange>,
    /// Backends involved, deduplicated and sorted: the plan is refused when there is more than
    /// one, because a single transaction cannot be split across managers.
    pub backends: Vec<String>,
    /// Capabilities the operation required, for the plan header.
    pub required: Vec<Capability>,
    /// Whether the change needs root.
    pub needs_privilege: bool,
    /// Whether this is a dry run: nothing will be asked of any backend.
    pub dry_run: bool,
    /// Why the route chose what it did, one line per rejected alternative.
    pub rejected: Vec<RejectionRow>,
    /// Everything the router wanted to say (a broken sibling variant, an unusual source).
    pub warnings: Vec<String>,
    /// What Nexa will check after the change, phrased as the promise it is.
    pub verification: String,
}

impl Plan {
    /// Whether there is nothing to do.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// A multi-line plan, printed before anything happens.
    #[must_use]
    pub fn explain(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        if self.changes.is_empty() {
            out.push_str("nothing to do\n");
            return out.to_string();
        }
        let _ = writeln!(
            out,
            "{} change(s) across {} backend(s){}",
            self.changes.len(),
            self.backends.len(),
            if self.dry_run { " (dry run)" } else { "" }
        );
        for change in &self.changes {
            let _ = writeln!(
                out,
                "  {:<7} {:<20} {:<12} via {} ({})",
                change.action.as_str(),
                change.package,
                change.version,
                change.backend,
                change.identifier
            );
            let _ = writeln!(out, "          {}", change.source);
        }
        if self.needs_privilege {
            out.push_str("  this change needs root; Nexa never escalates on its own\n");
        }
        let _ = writeln!(out, "  then: {}", self.verification);
        for warning in &self.warnings {
            let _ = writeln!(out, "  note: {warning}");
        }
        if !self.rejected.is_empty() {
            out.push_str("  not chosen:\n");
            for row in &self.rejected {
                let _ = writeln!(out, "    {}: {}", row.variant, row.reason);
            }
        }
        out
    }

    /// Refuse a plan that would have to happen in more than one transaction.
    ///
    /// # Errors
    /// [`PlanError::MissingCapability`] is not used here; this is about scope, and the message
    /// names the backends so the user can retry per manager.
    pub fn single_backend(&self) -> Result<&str, String> {
        match self.backends.as_slice() {
            [only] => Ok(only),
            [] => Err("nothing to do".to_string()),
            many => Err(format!(
                "this would change the machine through {} backends at once ({}). Nexa will not \
                 pretend one transaction can span them; run one command per backend",
                many.len(),
                many.join(", ")
            )),
        }
    }
}

/// Build the plan for one route.
///
/// # Errors
/// [`PlanError::WrongKind`] when the route is not a package name, and
/// [`PlanError::NoIdentifier`] when it has none.
pub fn plan_for(route: &Route, dry_run: bool) -> Result<Plan, PlanError> {
    let action = match route.operation {
        Operation::Install => PlanAction::Install,
        Operation::Remove => PlanAction::Remove,
        Operation::Upgrade => PlanAction::Upgrade,
        Operation::Inspect => {
            return Err(PlanError::WrongKind {
                package: route.package.clone(),
                variant: route.variant.clone(),
                kind: route.kind.clone(),
                backend: route.backend.clone(),
            });
        }
    };
    // Only a native variant is a package a manager installs by name. A Flatpak or Snap is driven
    // by its own adapter with an application id, and is still a name in a backend's vocabulary —
    // so those are allowed; `nexa`/`nix` (store paths) and `appimage` (a file) are not.
    if matches!(
        route.source,
        Source::Nexa { .. } | Source::Nix { .. } | Source::Appimage { .. }
    ) {
        return Err(PlanError::WrongKind {
            package: route.package.clone(),
            variant: route.variant.clone(),
            kind: route.kind.clone(),
            backend: route.backend.clone(),
        });
    }
    if route.identifier.trim().is_empty() {
        return Err(PlanError::NoIdentifier {
            package: route.package.clone(),
            backend: route.backend.clone(),
        });
    }

    let change = PlannedChange {
        package: route.package.clone(),
        version: route.version.clone(),
        identifier: route.identifier.clone(),
        backend: route.backend.clone(),
        variant: route.variant.clone(),
        kind: route.kind.clone(),
        action,
        source: route.source.describe(),
        command: describe_command(action, &route.backend, &route.identifier),
    };
    let mut backends = vec![route.backend.clone()];
    backends.sort();
    backends.dedup();

    Ok(Plan {
        changes: vec![change],
        backends,
        required: route.capabilities.clone(),
        needs_privilege: route.needs_privilege,
        dry_run,
        rejected: route.rejected.clone(),
        warnings: route.warnings.messages.clone(),
        verification: verification_for(action, &route.backend, &route.identifier),
    })
}

/// The command Nexa will construct, for the plan.
///
/// This is a *description*, not the argv: the exact argv belongs to the adapter's spec table, and
/// duplicating it here would let the two drift. What it must guarantee is that the package name is
/// one argument and that there is no shell.
fn describe_command(action: PlanAction, backend: &str, identifier: &str) -> String {
    let verb = match action {
        PlanAction::Install => "install",
        PlanAction::Remove => "remove",
        PlanAction::Upgrade => "upgrade",
    };
    format!("{backend} {verb} {identifier}  (one argv element per name; no shell)")
}

fn verification_for(action: PlanAction, backend: &str, identifier: &str) -> String {
    match action {
        PlanAction::Install | PlanAction::Upgrade => format!(
            "re-ask {backend} what it has, and count the change as done only if {identifier} \
             appears"
        ),
        PlanAction::Remove => format!(
            "re-ask {backend} what it has, and count the change as done only if {identifier} is \
             gone"
        ),
    }
}

#[cfg(test)]
mod tests;
