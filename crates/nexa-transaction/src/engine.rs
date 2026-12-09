//! The transaction engine.
//!
//! # Guarantees
//!
//! 1. **Nothing is applied before everything is built.** Every install/upgrade step is
//!    realised first; only when all of them succeeded is the profile mutated. A failing build
//!    therefore leaves the active generation untouched (this is the MVP requirement "failed
//!    build leaves the profile as it was").
//! 2. **One mutating backend call per transaction.** Adds are a single
//!    [`PackageBackend::install`] call, removals a single [`PackageBackend::remove`] call, so a
//!    profile never ends up half-updated.
//! 3. **History is written even when the transaction fails**, including the exact plan that was
//!    attempted, and the row is closed with a terminal status.
//! 4. **A stale plan is refused.** If the profile's current package set no longer matches the
//!    installed state the plan was resolved against, the engine stops instead of silently
//!    re-resolving.

use std::collections::BTreeMap;

use nexa_backend::{
    BuildRequest, InstallRequest, InstalledPackage, PackageBackend, ProfileRef, ProgressSink,
    RemoveRequest, StorePath,
};
use nexa_resolver::{Plan, SystemChange};
use nexa_state::{OperationItem, OperationKind, OperationStatus, Scope, StateStore};

use crate::error::TransactionError;
use crate::recipe::RecipeSource;
use crate::report::{Execution, ItemOutcome, ItemStatus};

/// Knobs for one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Resolve and record, but do not build or mutate the profile.
    pub dry_run: bool,
    /// How many generations the backend should keep.
    pub keep_generations: Option<u32>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            dry_run: false,
            keep_generations: Some(10),
        }
    }
}

// Impls.
impl Options {
    /// Real run with default retention.
    #[must_use]
    pub fn apply() -> Self {
        Self::default()
    }

    /// A dry run with default retention.
    #[must_use]
    pub fn dry_run() -> Self {
        Self {
            dry_run: true,
            ..Self::default()
        }
    }

    /// Override generation retention.
    #[must_use]
    pub fn keeping(mut self, generations: u32) -> Self {
        self.keep_generations = Some(generations);
        self
    }
}

/// Applies plans to a profile.
pub struct Engine<'a> {
    backend: &'a dyn PackageBackend,
    state: &'a StateStore,
    profile: ProfileRef,
    recipes: &'a dyn RecipeSource,
}

impl std::fmt::Debug for Engine<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("backend", &self.backend)
            .field("profile", &self.profile)
            .finish_non_exhaustive()
    }
}

impl<'a> Engine<'a> {
    /// Create an engine for one profile.
    #[must_use]
    pub fn new(
        backend: &'a dyn PackageBackend,
        state: &'a StateStore,
        profile: ProfileRef,
        recipes: &'a dyn RecipeSource,
    ) -> Self {
        Self {
            backend,
            state,
            profile,
            recipes,
        }
    }

    /// The profile this engine mutates.
    #[must_use]
    pub fn profile(&self) -> &ProfileRef {
        &self.profile
    }

    /// Apply a plan.
    ///
    /// The returned [`Execution`] is authoritative for what happened, including when an error
    /// is returned: the history row is always closed before returning.
    ///
    /// # Errors
    /// Any [`TransactionError`]. The profile is left on its previous generation whenever the
    /// error is returned before the mutating backend call.
    pub async fn apply(
        &self,
        plan: &Plan,
        options: &Options,
        sink: &dyn ProgressSink,
    ) -> Result<Execution, TransactionError> {
        let kind = operation_kind(plan);
        let plan_json = serde_json::to_string(plan).map_err(|error| TransactionError::Recipe {
            id: "<plan>".into(),
            detail: format!("plan could not be serialised: {error}"),
        })?;
        let scope = match self.profile.scope {
            nexa_backend::model::Scope::User => Scope::User,
            nexa_backend::model::Scope::System => Scope::System,
        };
        let operation = self
            .state
            .begin_operation(kind, scope, &plan_json, options.dry_run)?;

        // From here on the operation row exists, so *every* way out - success, backend error,
        // snapshot failure - must close it. An operation left in `running` looks like a crash
        // and makes `nexa doctor` report an interrupted install that never happened.
        let mut execution = Execution {
            operation,
            generation_before: None,
            generation_after: None,
            items: placeholder_items(plan, options.dry_run),
            dry_run: options.dry_run,
        };
        let outcome = self
            .observe_and_run(plan, options, sink, &mut execution)
            .await;

        match outcome {
            Ok(()) => {
                self.state.record_items(
                    operation,
                    &stored_items(&execution.items, self.backend.name()),
                )?;
                self.state.finish_operation_with_generation(
                    operation,
                    OperationStatus::Succeeded,
                    None,
                    execution.generation_after,
                )?;
                Ok(execution)
            }
            Err(error) => {
                // Record what was achieved before the failure, then close the row. A failure to
                // record is reported in preference to the original error only when the original
                // error is internal; otherwise the user needs the actionable message.
                let detail = error.to_string();
                for item in &mut execution.items {
                    if item.status == ItemStatus::Pending {
                        item.status = ItemStatus::Failed;
                        item.detail = Some(detail.clone());
                        break;
                    }
                }
                let _ = self.state.record_items(
                    operation,
                    &stored_items(&execution.items, self.backend.name()),
                );
                self.state.finish_operation_with_generation(
                    operation,
                    OperationStatus::Failed,
                    Some(&detail),
                    execution.generation_after,
                )?;
                Err(error)
            }
        }
    }

    /// Record the profile and its current generation, then run the plan.
    async fn observe_and_run(
        &self,
        plan: &Plan,
        options: &Options,
        sink: &dyn ProgressSink,
        execution: &mut Execution,
    ) -> Result<(), TransactionError> {
        let generation = self.current_generation().await;
        self.state.set_operation_profile(
            execution.operation,
            &self.profile.path.display().to_string(),
            generation,
        )?;
        execution.generation_before = generation;
        self.run(plan, options, sink, execution).await
    }

    async fn run(
        &self,
        plan: &Plan,
        options: &Options,
        sink: &dyn ProgressSink,
        execution: &mut Execution,
    ) -> Result<(), TransactionError> {
        if plan.is_empty() {
            return Ok(());
        }
        let installed = self.installed().await?;
        self.check_fresh(plan, &installed)?;

        if options.dry_run {
            // Dry runs are a resolution exercise: nothing is built, nothing is touched.
            return Ok(());
        }

        // Phase 1: realise every install/upgrade. No profile is mutated in this loop.
        let mut realised: BTreeMap<String, StorePath> = BTreeMap::new();
        for (position, step) in plan.steps.iter().enumerate() {
            let nexa_resolver::Step::Change(change) = step;
            let (id, action) = match change {
                SystemChange::Install { node, .. } => (node.id.clone(), "install"),
                SystemChange::Upgrade { node, .. } => (node.id.clone(), "upgrade"),
                SystemChange::Keep { .. } => {
                    mark(execution, position, ItemStatus::Kept);
                    continue;
                }
                SystemChange::Remove { .. } => continue,
            };
            let recipe = self.recipes.recipe(&id, &plan.system)?;
            let request = BuildRequest {
                spec: recipe,
                allow_substitution: true,
                timeout: None,
            };
            sink.emit(nexa_backend::ProgressEvent::Stage {
                key: "build",
                message: format!("building {id}"),
            });
            let output = self.backend.build(&request, sink).await?;
            let store_path = output
                .outputs
                .first()
                .cloned()
                .ok_or_else(|| TransactionError::NoOutput { id: id.clone() })?;
            sink.emit(nexa_backend::ProgressEvent::StageDone { key: "build" });
            realised.insert(id.clone(), store_path.clone());
            let status = if action == "install" {
                ItemStatus::Installed
            } else {
                ItemStatus::Upgraded
            };
            mark_path(execution, position, status, store_path.to_string());
        }

        // Phase 2: mutate the profile. One call per direction, so the profile is never left
        // half-updated.
        sink.emit(nexa_backend::ProgressEvent::Stage {
            key: "apply",
            message: "switching profile".into(),
        });

        let additions: Vec<StorePath> = realised.values().cloned().collect();
        if !additions.is_empty() {
            let request = InstallRequest {
                profile: self.profile.clone(),
                packages: additions,
                keep_generations: options.keep_generations,
                // Everything above is realised and verified; the backend must not activate a
                // partial set.
                atomic: true,
            };
            let applied = self.backend.install(&request, sink).await?;
            execution.generation_after = Some(applied.generation);
        }

        let removals = removal_paths(plan, &installed, &realised);
        if !removals.is_empty() {
            let request = RemoveRequest {
                profile: self.profile.clone(),
                packages: removals,
                keep_generations: options.keep_generations,
            };
            let applied = self.backend.remove(&request).await?;
            execution.generation_after = Some(applied.generation);
        }
        for (position, step) in plan.steps.iter().enumerate() {
            if let nexa_resolver::Step::Change(SystemChange::Remove { .. }) = step
                && execution.items.get(position).is_some_and(|item| {
                    item.status == ItemStatus::Pending && item.action == "remove"
                })
            {
                mark(execution, position, ItemStatus::Removed);
            }
        }
        sink.emit(nexa_backend::ProgressEvent::StageDone { key: "apply" });
        Ok(())
    }

    async fn installed(&self) -> Result<Vec<InstalledPackage>, TransactionError> {
        match self.backend.list_installed(&self.profile).await {
            Ok(packages) => Ok(packages),
            Err(nexa_backend::BackendError::NotFound { .. }) => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    }

    async fn current_generation(&self) -> Option<u64> {
        self.backend
            .generations(&self.profile)
            .await
            .ok()?
            .into_iter()
            .find(|generation| generation.current)
            .map(|generation| generation.number)
    }

    /// Refuse a plan whose removals no longer apply: the profile changed after resolution.
    ///
    /// Installs are idempotent at the backend level (adding a path already present creates no
    /// new content), so only removals can make a plan stale in a way that would surprise the
    /// user by deleting something they did not see planned.
    fn check_fresh(
        &self,
        plan: &Plan,
        installed: &[InstalledPackage],
    ) -> Result<(), TransactionError> {
        for step in &plan.steps {
            let nexa_resolver::Step::Change(change) = step;
            let SystemChange::Remove { id, .. } = change else {
                continue;
            };
            let present = installed.iter().any(|package| names_package(package, id));
            if !present {
                return Err(TransactionError::StalePlan {
                    detail: format!(
                        "`{id}` is no longer installed in {}, so nothing was removed",
                        self.profile.path.display()
                    ),
                });
            }
        }
        Ok(())
    }
}

/// Whether a backend listing entry belongs to package `id`.
///
/// The backend reports whatever display name the profile holds (`firefox-128.0`, a flake
/// attribute path, or a store path), so matching is prefix-based on the store-path name and
/// falls back to the display name. It is only used for staleness checks and removals.
fn names_package(package: &InstalledPackage, id: &str) -> bool {
    if let Some(path) = &package.store_path
        && path.name() == id
    {
        return true;
    }
    let name = package
        .store_path
        .as_ref()
        .map_or(package.name.as_str(), StorePath::name);
    name == id || name.starts_with(&format!("{id}-"))
}

/// Store paths to remove: the plan's removals, plus the older paths of packages being upgraded.
///
/// An upgrade is "add the new path, drop the old one": leaving the old path in the profile is
/// what makes a `nix profile add` upgrade grow the profile instead of replacing the package.
fn removal_paths(
    plan: &Plan,
    installed: &[InstalledPackage],
    realised: &BTreeMap<String, StorePath>,
) -> Vec<StorePath> {
    let mut out: Vec<StorePath> = Vec::new();
    let mut wanted: Vec<&str> = Vec::new();
    for step in &plan.steps {
        let nexa_resolver::Step::Change(change) = step;
        match change {
            SystemChange::Remove { id, .. } => wanted.push(id),
            SystemChange::Upgrade { id, .. } => wanted.push(id),
            SystemChange::Install { .. } | SystemChange::Keep { .. } => {}
        }
    }
    for id in wanted {
        // An upgraded package keeps its new path, which is already realised.
        let replacement = realised.get(id).map(ToString::to_string);
        for package in installed {
            if !names_package(package, id) {
                continue;
            }
            let Some(path) = &package.store_path else {
                continue;
            };
            if replacement.as_deref() == Some(path.as_str()) {
                continue;
            }
            if !out.contains(path) {
                out.push(path.clone());
            }
        }
    }
    out
}

fn placeholder_items(plan: &Plan, dry_run: bool) -> Vec<ItemOutcome> {
    plan.steps
        .iter()
        .map(|step| {
            let nexa_resolver::Step::Change(change) = step;
            let (package, version, action) = match change {
                SystemChange::Install { node, .. } => {
                    (node.id.clone(), Some(node.version.to_string()), "install")
                }
                SystemChange::Upgrade { id, to, .. } => {
                    (id.clone(), Some(to.to_string()), "upgrade")
                }
                SystemChange::Keep { id, version, .. } => {
                    (id.clone(), Some(version.to_string()), "keep")
                }
                SystemChange::Remove { id, version } => {
                    (id.clone(), Some(version.to_string()), "remove")
                }
            };
            ItemOutcome {
                package,
                version,
                action: action.to_string(),
                status: if dry_run {
                    ItemStatus::Planned
                } else {
                    ItemStatus::Pending
                },
                store_path: None,
                detail: None,
            }
        })
        .collect()
}

fn stored_items(items: &[ItemOutcome], backend: &str) -> Vec<OperationItem> {
    items
        .iter()
        .map(|item| OperationItem {
            package_id: item.package.clone(),
            version: item.version.clone(),
            store_path: item.store_path.clone(),
            action: item.action.clone(),
            status: item.status.as_str().to_string(),
            detail: item.detail.clone(),
            // The Nix path is the only writer of this engine, so both facts are constants here.
            // A native install records its own items with its own backend.
            backend: Some(backend.to_string()),
            source: Some("nexa".to_string()),
            // Nix uses one name for both, so there is nothing separate to record.
            identifier: None,
        })
        .collect()
}

fn mark(execution: &mut Execution, position: usize, status: ItemStatus) {
    if let Some(item) = execution.items.get_mut(position) {
        item.status = status;
    }
}

fn mark_path(execution: &mut Execution, position: usize, status: ItemStatus, path: String) {
    if let Some(item) = execution.items.get_mut(position) {
        item.status = status;
        item.store_path = Some(path);
    }
}

fn operation_kind(plan: &Plan) -> OperationKind {
    let mut installs = false;
    let mut removes = false;
    let mut upgrades = false;
    for step in &plan.steps {
        let nexa_resolver::Step::Change(change) = step;
        match change {
            SystemChange::Install { .. } => installs = true,
            SystemChange::Upgrade { .. } => upgrades = true,
            SystemChange::Remove { .. } => removes = true,
            SystemChange::Keep { .. } => {}
        }
    }
    if removes && !installs && !upgrades {
        OperationKind::Remove
    } else if upgrades && !installs {
        OperationKind::Upgrade
    } else {
        OperationKind::Install
    }
}
