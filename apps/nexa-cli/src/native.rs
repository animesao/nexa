//! The path a package takes when a distribution manager, Flatpak or Snap is the backend.
//!
//! `nexa install` has two ways to put something on a machine. A `nexa`/`nix` variant is a store
//! path built by `nexa-transaction`, with generations and a profile; a `native`, `flatpak` or
//! `snap` variant is a *name* handed to a manager. This module owns the second, and it is one
//! pipeline in this order, each step refusing before the next begins:
//!
//! ```text
//! manifest ─▶ Router ─▶ plan_for ─▶ print ─▶ privilege ─▶ execute ─▶ ledger
//! ```
//!
//! Three properties come out of that order:
//!
//! - **The route is a value before anything runs.** `--json` and the human plan are two renderings
//!   of the same [`nexa_exec::Plan`], so neither can describe a change the other does not.
//! - **A refusal is structural.** No usable variant, no capability, no privilege: each is an
//!   error carrying its reasons. A `nexa`/`nix` route is refused here *by name* because
//!   `nexa-transaction` performs it — never quietly handed to the Nix path as a fallback.
//! - **The ledger records the backend's answer, not Nexa's intention.** The row is written by
//!   [`record_outcome`], whose status comes from re-asking the manager.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result, bail};
use nexa_backend::{ProgressEvent, ProgressSink, SystemBackend, SystemPackage};
use nexa_exec::{Outcome, Plan, Reported, plan_for, record_failure, record_outcome};
use nexa_manifest::{ManifestV2, SourceKindV2};
use nexa_platform::{BackendId, PlatformReport};
use nexa_router::{Operation, Override, Request, Route, Router, Strictness};
use nexa_state::{OperationKind, OperationStatus, Ownership};

use crate::backends;
use crate::context::Context;
use crate::output::{self, Format};

/// How the user's flags bind the route.
#[derive(Debug, Clone, Default)]
pub struct Choice {
    /// `--backend`.
    pub backend: Option<String>,
    /// `--variant`.
    pub variant: Option<String>,
}

impl Choice {
    /// Whether neither flag was given.
    #[must_use]
    pub fn is_free(&self) -> bool {
        self.backend.is_none() && self.variant.is_none()
    }

    fn strictness(&self) -> Strictness {
        if self.is_free() {
            Strictness::Free
        } else {
            Strictness::Restricted(Override {
                backend: self.backend.clone(),
                variant: self.variant.clone(),
            })
        }
    }
}

/// What `nexa install` is about to do, before it does it.
#[derive(Debug, Clone)]
pub struct Intent {
    /// The route the selector chose, with every rejection it considered.
    pub route: Route,
    /// The plan built from it: the value that is printed and then executed.
    pub plan: Plan,
}

/// The verification-checked, variants-aware manifest for `id`.
///
/// The schema-2 view is what the router needs: a schema-1 document gains its implicit `nexa`
/// variant there, and a document whose only variants are `native`/`flatpak`/`snap` — which schema 1
/// cannot express at all — is readable instead of invisible.
///
/// # Errors
/// A package missing from the enabled repositories, a digest mismatch, or a manifest no parser
/// accepts.
pub fn manifest(ctx: &Context, id: &str) -> Result<ManifestV2> {
    let registry = ctx.registry()?;
    let system = ctx.system();
    let (_, entry) = registry
        .resolve(
            id,
            ctx.config().channel,
            &system,
            ctx.config().allow_channel_fallback,
        )
        .with_context(|| format!("no package `{id}` for {system}"))?;
    // One read, one digest check: `manifest_v2` verifies the bytes against the index and applies
    // both validator passes, so routing cannot see a document the trust check did not.
    Ok(registry.manifest_v2(entry)?)
}

/// Route `manifest` for `operation`.
///
/// The presence map is empty on purpose. `nexa install` has not asked any manager whether it
/// carries this package, and an empty map means exactly that to the selector: nobody was asked.
/// Filling it with "not found" would turn an unasked question into a rejection and make
/// installing anything not already installed impossible.
///
/// # Errors
/// Every [`nexa_router::RouteError`]: no variants, no known backend, no usable candidate, and the
/// pin a `--backend`/`--variant` pair names being unavailable.
pub fn route(
    report: &PlatformReport,
    manifest: &ManifestV2,
    id: &str,
    operation: Operation,
    choice: &Choice,
) -> Result<Route> {
    let router = Router::new(report, BTreeMap::new());
    let request = Request {
        package: id,
        manifest,
        operation,
        strictness: choice.strictness(),
    };
    Ok(router.route(&request)?)
}

/// Route a package and build the plan for it.
///
/// # Errors
/// Everything [`manifest`] and [`route`] return, plus [`plan_for`]'s refusals.
pub fn prepare(
    ctx: &Context,
    report: &PlatformReport,
    id: &str,
    operation: Operation,
    choice: &Choice,
    dry_run: bool,
) -> Result<Intent> {
    let manifest = manifest(ctx, id)?;
    let route = route(report, &manifest, id, operation, choice)?;
    let plan = plan_for(&route, dry_run)?;
    Ok(Intent { route, plan })
}

/// Where `id` would be installed, in one line, or why no answer can be given.
///
/// `info` answers "what is this package"; this answers the next question, "what would `nexa
/// install` do with it", without doing any of it. It is the same `route` the install path uses, so
/// the answer cannot drift from the behaviour. A refusal comes back as the refusal's own sentence
/// rather than an error: a package that cannot be routed is a fact worth showing in `info`.
#[must_use]
pub fn describe_route(ctx: &Context, report: &PlatformReport, id: &str) -> String {
    let choice = Choice::default();
    let manifest = match manifest(ctx, id) {
        Ok(manifest) => manifest,
        Err(error) => return format!("cannot tell: {error}"),
    };
    if !has_managed_variant(&manifest) {
        return "nix: the profile, because the package offers no managed variant".to_string();
    }
    match route(report, &manifest, id, Operation::Install, &choice) {
        Ok(route) => format!(
            "{} ({}, {}) via {}",
            route.backend, route.variant, route.identifier, route.kind
        ),
        Err(error) => format!("would be refused: {error}"),
    }
}

/// Whether any variant of this package names something a manager installs.
///
/// This is what makes the native path a *short circuit* rather than a replacement: a schema-1
/// package with only a `[build]` recipe is a Nix package, and it keeps going to
/// `nexa-transaction` untouched. A package that offers a `native`, `flatpak` or `snap` variant is
/// routed here, where the plan says which manager will do the work and why.
#[must_use]
pub fn has_managed_variant(manifest: &ManifestV2) -> bool {
    manifest.all_variants().iter().any(|variant| {
        matches!(
            variant.source.kind,
            SourceKindV2::Native | SourceKindV2::Flatpak | SourceKindV2::Snap
        )
    })
}

/// Refuse a change this process may not perform, before the manager is asked.
///
/// Nexa never escalates on its own: `sudo nexa install` is the user's decision. Saying so before
/// anything is spawned costs nothing and produces the sentence the user can act on.
///
/// # Errors
/// When the plan needs privilege the process does not have.
pub fn check_privilege(plan: &Plan, report: &PlatformReport) -> Result<()> {
    if !plan.needs_privilege {
        return Ok(());
    }
    let privilege = report.platform.privilege;
    if privilege.is_root || privilege.unprivileged_package_management {
        return Ok(());
    }
    let hint = match privilege.elevator {
        Some(elevator) => format!("run it again with `{}`", elevator.program()),
        None => "run it again as root; no `sudo` or `doas` was found".to_string(),
    };
    let (package, backend) = plan.changes.first().map_or_else(
        || ("this change".to_string(), "the backend".to_string()),
        |change| (format!("`{}`", change.package), change.backend.clone()),
    );
    bail!("{package} via {backend} changes the system and this process is not privileged; {hint}")
}

/// The adapter for a plan's single backend.
///
/// # Errors
/// A plan with no backend, one spanning several, or one naming a backend this path does not drive
/// (`nix` and `appimage` are performed elsewhere and have no `SystemBackend`).
pub fn backend_for_plan(
    plan: &Plan,
    report: &PlatformReport,
    journal: Option<&std::path::Path>,
) -> Result<Box<dyn SystemBackend>> {
    let only = plan
        .single_backend()
        .map_err(|detail| anyhow::anyhow!("{detail}"))?;
    let backend = BackendId::parse(only)
        .ok_or_else(|| anyhow::anyhow!("`{only}` is not a backend Nexa knows"))?;
    let privilege = report.platform.privilege;
    backends::adapter_with_journal(
        backend,
        privilege.is_root || privilege.unprivileged_package_management,
        journal,
    )
    .ok_or_else(|| anyhow::anyhow!("`{only}` is not driven by this execution path"))
}

/// Execute a plan and record what the backend confirmed.
///
/// # Errors
/// [`nexa_exec::PlanError`] when the plan cannot run as written, and state failures when the
/// ledger cannot be written — an error, not a warning: an attempt nobody can read later is the
/// failure this ledger exists to prevent.
pub async fn execute_and_record(
    ctx: &Context,
    plan: &Plan,
    adapter: &dyn SystemBackend,
) -> Result<Outcome> {
    // `execute` wants the lister as its own trait object. The blanket `SystemLister` impl covers
    // `dyn SystemBackend`, but turning `&dyn SystemBackend` into `&dyn SystemLister` is a trait
    // upcast Rust does not do implicitly, so this sandwich does it explicitly and cheaply.
    let lister = Lister(adapter);
    let outcome = nexa_exec::execute(plan, adapter, &lister, &Progress).await?;
    let recorded = record_outcome(ctx.state(), plan, &outcome)?;
    if !outcome.status().is_success() {
        output::note(format!(
            "operation {} recorded as `{}`; `nexa history --show {}` has the detail",
            recorded.operation, recorded.status, recorded.operation
        ));
    }
    Ok(outcome)
}

/// `(package, backend, identifier)` from a recorded plan, for recovering an operation.
///
/// The plan is the only place both spellings meet after the fact: the ledger's item holds the Nexa
/// id, the backend's listing holds its own identifier, and the plan recorded both. It is read
/// leniently — a plan that does not parse simply yields no identifiers, and recovery falls back to
/// the Nexa id, which is right for every backend that uses one name for both.
fn recoverable_identifiers(plan_json: &str) -> Vec<(String, String, String)> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(plan_json) else {
        return Vec::new();
    };
    let Some(changes) = value.get("changes").and_then(|c| c.as_array()) else {
        return Vec::new();
    };
    changes
        .iter()
        .filter_map(|change| {
            Some((
                change.get("package")?.as_str()?.to_string(),
                change.get("backend")?.as_str()?.to_string(),
                change.get("identifier")?.as_str()?.to_string(),
            ))
        })
        .collect()
}

/// What an interrupted native operation actually did, asked of the backend.
///
/// `recover_interrupted` closes a `running` row for every command, and closing it as plain
/// `recovered` is a guess: the manager may have finished the install before the crash, or never
/// have started it. For a *native* operation the backend can answer, so it is asked — once per
/// `(backend, identifier)` — and the row is closed with the answer:
///
/// * the package is listed after an install → `succeeded` (with a note saying it was confirmed
///   after the fact, not observed at the time);
/// * it is absent after an install → `failed`, and nothing is written to the ledger, because the
///   ledger is a record of what Nexa did and a failed install did nothing;
/// * a removal whose package is gone → `succeeded`; one whose package is back (or never left) →
///   `failed`.
///
/// An unreadable listing leaves the row `recovered` with the listing's error in the note: "cannot
/// tell" is a real answer and must not be dressed as either outcome.
///
/// Nix operations are left to `nexa verify`, which compares the profile with the store.
///
/// # Errors
/// Only state failures. A backend that cannot be asked is recorded in the note, not returned.
pub async fn reconcile_recovered(
    ctx: &Context,
    report: &PlatformReport,
    ids: &[i64],
) -> Result<()> {
    let privilege = report.platform.privilege;
    for id in ids {
        let Ok(operation) = ctx.state().operation(*id) else {
            // It was just read a moment ago; if it is gone now, there is nothing to reconcile.
            continue;
        };
        let kind = operation.entry.kind;
        // The ledger holds the Nexa id the user typed; the backend answers in its own vocabulary
        // (`org.gnome.Calculator`). Both are in the recorded plan — the identifier is the second
        // field of [package, identifier, backend, ...] — so the comparison is made there.
        let identifiers = recoverable_identifiers(&operation.plan_json);
        let native: Vec<_> = operation
            .items
            .iter()
            .filter_map(|item| {
                let backend = item.backend.clone()?;
                let identifier = identifiers
                    .iter()
                    .find_map(|(package, recorded, identifier)| {
                        (package == &item.package_id && recorded == &backend)
                            .then(|| identifier.clone())
                    });
                let identifier = identifier.unwrap_or_else(|| item.package_id.clone());
                Some((backend, item.package_id.clone(), identifier))
            })
            .collect();
        if native.is_empty() || !matches!(kind, OperationKind::Install | OperationKind::Remove) {
            continue;
        }
        // One listing per backend, asked once: several items usually share a manager.
        let mut listed: BTreeMap<String, Option<Vec<String>>> = BTreeMap::new();
        for (backend, _, _) in &native {
            if listed.contains_key(backend) {
                continue;
            }
            let answer = match BackendId::parse(backend) {
                Some(id) => match backends::adapter_with_journal(
                    id,
                    privilege.is_root || privilege.unprivileged_package_management,
                    None,
                ) {
                    Some(adapter) => adapter
                        .list_installed()
                        .await
                        .map(|packages| packages.into_iter().map(|p| p.name).collect())
                        .ok(),
                    None => None,
                },
                None => None,
            };
            listed.insert(backend.clone(), answer);
        }
        let mut agrees = Vec::new();
        let mut disagrees = Vec::new();
        let mut unasked = Vec::new();
        for (backend, package, identifier) in &native {
            let Some(Some(names)) = listed.get(backend) else {
                unasked.push(format!("{backend}/{package}"));
                continue;
            };
            // Exact matching, through the same rule `execute` uses to confirm: a substring test
            // would call `org.gnome.Calculator` present because `org.gnome.Calc` is, which is the
            // kind of near-miss this whole crate refuses.
            let present = names.iter().any(|name| {
                nexa_exec::matches_identifier(&SystemPackage::named(name.clone()), identifier)
            });
            let expected = kind == OperationKind::Install;
            // A successful install leaves the package present; a successful removal leaves it gone.
            if present == expected {
                agrees.push(format!("{backend}/{package}"));
            } else {
                disagrees.push(format!("{backend}/{package}"));
            }
        }

        let (status, note) = match (kind, agrees.is_empty(), disagrees.is_empty()) {
            _ if !unasked.is_empty() && agrees.is_empty() && disagrees.is_empty() => (
                OperationStatus::Recovered,
                format!(
                    "interrupted; could not ask {} what actually happened, so the outcome is \
                     unknown - run `nexa verify`",
                    unasked.join(", ")
                ),
            ),
            (_, _, true) if matches!(kind, OperationKind::Install) => (
                OperationStatus::Succeeded,
                format!(
                    "interrupted, then confirmed afterwards: {} {} present",
                    agrees.join(", "),
                    if agrees.len() == 1 { "is" } else { "are" }
                ),
            ),
            (_, _, true) => (
                OperationStatus::Succeeded,
                format!(
                    "interrupted, then confirmed afterwards: {} gone",
                    agrees.join(", ")
                ),
            ),
            (_, true, _) => (
                OperationStatus::Failed,
                format!(
                    "interrupted; the backend shows no change for {} - nothing was recorded",
                    disagrees.join(", ")
                ),
            ),
            (_, _, _) => (
                OperationStatus::Ambiguous,
                format!(
                    "interrupted, and the backend agrees for {} but not for {} - run `nexa verify`",
                    agrees.join(", "),
                    disagrees.join(", ")
                ),
            ),
        };
        ctx.state().finish_operation(*id, status, Some(&note))?;
    }
    Ok(())
}

/// Install one package through the manager that owns it.
///
/// The whole pipeline for one command: route, plan, show, check privilege, execute, record. The
/// plan is printed *before* the privilege check so a `--dry-run` on an unprivileged machine still
/// shows what would happen, and it is printed as a refusal only when the plan itself is refused.
///
/// # Errors
/// Routing, planning, privilege and ledger failures, plus the backend's own.
pub async fn install(
    ctx: &Context,
    report: &PlatformReport,
    id: &str,
    choice: &Choice,
    dry_run: bool,
    format: Format,
) -> Result<()> {
    apply(ctx, report, id, Operation::Install, choice, dry_run, format).await
}

/// Upgrade one package through the manager that owns it.
///
/// Separate from [`install`] only in the operation, which is what decides the capability the
/// router demands (`PackageUpgrade`) and the action recorded in the ledger.
///
/// # Errors
/// As [`install`].
pub async fn upgrade(
    ctx: &Context,
    report: &PlatformReport,
    id: &str,
    choice: &Choice,
    dry_run: bool,
    format: Format,
) -> Result<()> {
    apply(ctx, report, id, Operation::Upgrade, choice, dry_run, format).await
}

/// The install/upgrade pipeline, which differs only in what the user is doing.
async fn apply(
    ctx: &Context,
    report: &PlatformReport,
    id: &str,
    operation: Operation,
    choice: &Choice,
    dry_run: bool,
    format: Format,
) -> Result<()> {
    let intent = prepare(ctx, report, id, operation, choice, dry_run)?;
    if let Err(error) = check_privilege(&intent.plan, report) {
        // The plan is printed first in every format, so a refusal is never a bare error with no
        // plan behind it; it is then recorded as refused, because a user who reads `nexa history`
        // afterwards must see the attempt and the reason rather than a gap.
        print_plan(&intent.plan, format)?;
        record_refusal(ctx, &intent.plan, &format!("{error:#}"))?;
        return Err(error);
    }
    let adapter = backend_for_plan(&intent.plan, report, Some(&journal_dir(ctx)))?;
    let outcome = execute_and_record(ctx, &intent.plan, adapter.as_ref()).await?;
    // One document in JSON: the plan, then the outcome beside it. Two pretty-printed objects on
    // one stream parse as nothing.
    print_plan_and_outcome(&intent.plan, &outcome, format)?;
    // A dry run stops where it says it does: `Planned` is what it reports, and it is not a failure
    // to have planned instead of done.
    if outcome.status().is_success() || intent.plan.dry_run {
        return Ok(());
    }
    // The exit code has to say what the ledger says. A package the manager claims it installed
    // and that is not in its listing afterwards is not a success, and returning zero here would
    // let a script believe it.
    bail!(
        "the backend did not confirm the {}: {}\n{}",
        operation.as_str(),
        outcome.summary(),
        // The per-step facts, because "not confirmed" alone tells a user nothing they can act on:
        // what was there before, what the manager said, and what is there now are the three things
        // that decide it.
        outcome
            .steps
            .iter()
            .map(|step| {
                let reported = match &step.reported {
                    Reported::Changed { packages } => format!("changed {}", packages.join(", ")),
                    Reported::Unchanged => "no change".to_string(),
                    Reported::NotRun => "not run".to_string(),
                    Reported::Failed { why } => format!("failed: {why}"),
                };
                format!(
                    "  {}: {}, the manager reported {reported}; {}",
                    step.identifier,
                    step.observed.as_str(),
                    label(step.status)
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    )
}

/// Remove one package through the manager that owns it, honouring `--take-over`.
///
/// # Errors
/// Routing, planning, ownership, privilege and ledger failures, plus the backend's own.
pub async fn remove(
    ctx: &Context,
    report: &PlatformReport,
    id: &str,
    choice: &Choice,
    take_over: bool,
    dry_run: bool,
    format: Format,
) -> Result<()> {
    let intent = prepare(ctx, report, id, Operation::Remove, choice, dry_run)?;
    let backend_name = intent
        .plan
        .single_backend()
        .map_err(|detail| anyhow::anyhow!("{detail}"))?
        .to_string();
    let adapter = backend_for_plan(&intent.plan, report, Some(&journal_dir(ctx)))?;
    let listed: Vec<String> = adapter
        .list_installed()
        .await
        .map_err(|error| anyhow::anyhow!("{error}"))?
        .into_iter()
        .map(|package| package.name)
        .collect();
    let identifier = intent
        .plan
        .changes
        .first()
        .map_or_else(|| id.to_string(), |change| change.identifier.clone());
    // No Nexa id here on purpose: ownership is a question about the manager's identifier, and
    // accepting both spellings is what let the wrong one be passed.
    let verdict = ownership(ctx, &backend_name, &identifier, &listed)?;
    if !verdict.may_remove_without_asking() && !take_over {
        let why = verdict.refusal().unwrap_or_else(|| {
            format!(
                "Nexa cannot tell who installed `{identifier}`; pass `--take-over` to remove it"
            )
        });
        // The plan comes first in every format, so a refusal is never a bare error with no plan
        // behind it — the same rule the privilege check follows.
        print_plan(&intent.plan, format)?;
        // Recorded even though nothing ran: the user asked for a removal and history must say it
        // was refused and why.
        record_refusal(ctx, &intent.plan, &why)?;
        bail!("{why}");
    }
    if let Err(error) = check_privilege(&intent.plan, report) {
        print_plan(&intent.plan, format)?;
        record_refusal(ctx, &intent.plan, &format!("{error:#}"))?;
        return Err(error);
    }
    // No plan printed here: `print_plan_and_outcome` prints plan and outcome as one document. An
    // extra plan above made `nexa remove --json` two JSON objects on one stream, which parses as
    // nothing — the live apt job found it.
    let outcome = execute_and_record(ctx, &intent.plan, adapter.as_ref()).await?;
    print_plan_and_outcome(&intent.plan, &outcome, format)?;
    if outcome.status().is_success() || intent.plan.dry_run {
        Ok(())
    } else {
        bail!(
            "the backend did not confirm the removal: {}",
            outcome.summary()
        )
    }
}

/// Where the native adapters journal a change they started.
///
/// The same directory `nexa doctor` reads: a journalled attempt and a recorded operation are two
/// views of one event, and putting them in two places would let a stale entry hide.
#[must_use]
pub fn journal_dir(ctx: &Context) -> std::path::PathBuf {
    ctx.paths().state_dir.join("journal")
}

/// Record a plan that never reached a backend.
///
/// # Errors
/// State failures.
pub fn record_refusal(ctx: &Context, plan: &Plan, why: &str) -> Result<()> {
    record_failure(ctx.state(), plan, why)?;
    Ok(())
}

/// A backend, seen as the one thing `execute` needs to ask it: what it has installed.
#[derive(Debug)]
struct Lister<'a>(&'a dyn SystemBackend);

#[async_trait::async_trait]
impl nexa_exec::SystemLister for Lister<'_> {
    async fn list_installed(&self) -> Result<Vec<SystemPackage>, nexa_backend::BackendError> {
        self.0.list_installed().await
    }
}

/// Progress from the manager, on stderr so stdout stays machine-readable.
#[derive(Debug)]
pub struct Progress;

impl ProgressSink for Progress {
    fn emit(&self, event: ProgressEvent) {
        match event {
            ProgressEvent::Stage { message, .. } => output::note(message),
            ProgressEvent::Diagnostic(line) => tracing::debug!(%line, "backend"),
            ProgressEvent::StageDone { .. } | ProgressEvent::Progress { .. } => {}
        }
    }
}

/// Print a plan in the requested format, including what was rejected and why.
///
/// # Errors
/// Serialisation failures.
pub fn print_plan(plan: &Plan, format: Format) -> Result<()> {
    if format.is_json() {
        // `--json` is one document per command, not one per stage. An install used to print a plan
        // *and* an outcome as two pretty-printed objects on one stream: readable top to bottom,
        // unparseable for everything else. A refused plan still has to be complete, so this path
        // is kept for callers that have no outcome to add.
        return output::json(&serde_json::json!({ "plan": plan }));
    }
    output::line(plan.explain().trim_end());
    Ok(())
}

/// Print a plan and the outcome it led to.
///
/// In JSON this is a single object with a `plan` key and an `outcome` key; in text it is the plan
/// followed by the step table, which is what a human wants. The document carries
/// `status` at the top level so a script does not have to read the outcome's own fields to know
/// whether the command succeeded.
///
/// # Errors
/// Serialisation failures.
pub fn print_plan_and_outcome(plan: &Plan, outcome: &Outcome, format: Format) -> Result<()> {
    if format.is_json() {
        return output::json(&serde_json::json!({
            // The same word `label` prints and the ledger records, so a script and a human read
            // the same vocabulary.
            "status": label(outcome.status()),
            "plan": plan,
            "outcome": outcome,
        }));
    }
    output::line(plan.explain().trim_end());
    print_outcome(outcome, format)
}

/// One phrase for a step's conclusion.
#[must_use]
pub fn label(status: nexa_exec::OutcomeStatus) -> &'static str {
    match status {
        nexa_exec::OutcomeStatus::Confirmed => "confirmed",
        nexa_exec::OutcomeStatus::NotConfirmed => "not confirmed",
        nexa_exec::OutcomeStatus::Ambiguous => "ambiguous",
        nexa_exec::OutcomeStatus::Failed => "failed",
        nexa_exec::OutcomeStatus::Planned => "planned",
    }
}

/// Print an outcome, in the requested format.
///
/// # Errors
/// Serialisation failures.
pub fn print_outcome(outcome: &Outcome, format: Format) -> Result<()> {
    if format.is_json() {
        return output::json(outcome);
    }
    for step in &outcome.steps {
        output::line(format!(
            "{:<8} {:<24} via {:<8} {}",
            step.action.as_str(),
            step.identifier,
            step.backend,
            label(step.status)
        ));
        for message in &step.messages {
            output::line(format!("    {message}"));
        }
    }
    output::line(outcome.summary());
    Ok(())
}

/// The ownership verdict for one package, from the ledger and the backend's listing.
///
/// Both sides of the comparison are in the manager's vocabulary: the ledger stores the identifier
/// it was installed under (migration 7) and the listing holds the manager's own names. Passing the
/// Nexa id here instead made a package Nexa had just installed look like somebody else's — the
/// live apt job found that too, as a refusal to remove.
///
/// # Errors
/// State failures.
pub fn ownership(
    ctx: &Context,
    backend: &str,
    identifier: &str,
    listing: &[String],
) -> Result<Ownership> {
    let records = ctx.state().install_records_for(backend, identifier)?;
    let removals = ctx.state().removals()?;
    let listed = listing.iter().any(|entry| {
        nexa_exec::matches_identifier(&SystemPackage::named(entry.clone()), identifier)
    });
    Ok(nexa_state::classify_one(
        backend, identifier, listed, &records, &removals,
    ))
}
