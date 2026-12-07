//! `nexa install` / `nexa upgrade` - resolve, review, apply.

use anyhow::{Context as _, Result};
use nexa_backend::PackageBackend as _;
use nexa_resolver::{InstalledState, Plan, Request, Resolver};
use nexa_transaction::{Engine, Options};

use crate::context::Context;
use crate::output::{self, Format};

/// What to do with the resolved plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Install exactly what was asked for.
    Install,
    /// Re-resolve and apply, upgrading everything already installed.
    Upgrade,
}

/// Run the command.
///
/// # Errors
/// Resolution errors (unknown package, conflict, cycle, not reproducible), a missing registry,
/// backend failures, and state failures. A build failure returns an error *after* recording the
/// failed operation, with the profile untouched.
pub async fn run(
    ctx: &Context,
    package: Option<&str>,
    profile_name: &str,
    mode: Mode,
    dry_run: bool,
    format: Format,
) -> Result<()> {
    let registry = ctx.registry()?;
    let profile = ctx.user_profile(profile_name)?;
    let installed = match ctx.backend().list_installed(&profile).await {
        Ok(packages) => InstalledState::from_backend(&packages),
        Err(nexa_backend::BackendError::NotFound { .. }) => InstalledState::default(),
        Err(error) => return Err(error.into()),
    };

    let requests: Vec<Request> = match mode {
        Mode::Install => {
            let id = package.ok_or_else(|| anyhow::anyhow!("install needs a package id"))?;
            vec![Request::new(id)]
        }
        Mode::Upgrade => match package {
            Some(id) => vec![Request::new(id)],
            // `nexa upgrade` with no argument re-resolves everything already installed.
            None => {
                if installed.packages.is_empty() {
                    output::note(format!("profile `{profile_name}` has nothing to upgrade"));
                    return Ok(());
                }
                installed
                    .packages
                    .keys()
                    .map(|id| Request::new(id.clone()))
                    .collect()
            }
        },
    };

    let resolver = Resolver::new(
        registry,
        ctx.config().channel,
        ctx.system(),
        ctx.config().allow_channel_fallback,
    );
    let plan = resolver
        .plan(&requests, &installed)
        .context("resolution failed")?;

    // Policy is checked before anything is built, so a refused package costs nothing.
    check_policy(ctx, &plan)?;

    if format.is_json() {
        let steps: Vec<String> = plan
            .steps
            .iter()
            .map(|step| {
                let nexa_resolver::Step::Change(change) = step;
                match change {
                    nexa_resolver::SystemChange::Install { node, .. } => {
                        format!("install {} {}", node.id, node.version)
                    }
                    nexa_resolver::SystemChange::Upgrade { id, from, to, .. } => {
                        format!("upgrade {id} {from} -> {to}")
                    }
                    nexa_resolver::SystemChange::Keep { id, version, .. } => {
                        format!("keep {id} {version}")
                    }
                    nexa_resolver::SystemChange::Remove { id, version } => {
                        format!("remove {id} {version}")
                    }
                }
            })
            .collect();
        output::json(&serde_json::json!({
            "channel": plan.channel.to_string(),
            "system": plan.system,
            "dry_run": dry_run,
            "changes_profile": plan.changes_profile(),
            "steps": steps,
        }))?;
    } else {
        print!("{}", plan.explain());
    }

    if !plan.changes_profile() {
        output::note("nothing to do");
        return Ok(());
    }
    if dry_run {
        output::note("dry run: nothing was built or installed");
        return Ok(());
    }

    let options = if dry_run {
        Options::dry_run()
    } else {
        Options::apply().keeping(ctx.config().keep_generations)
    };
    let engine = Engine::new(ctx.backend(), ctx.state(), profile, registry);
    let execution = engine
        .apply(&plan, &options, &Progress)
        .await
        .context("install failed; the profile was not changed")?;

    if format.is_json() {
        return output::json(&execution);
    }
    let (changed, removed, failed) = execution.tally();
    match execution.generation_after {
        Some(generation) => output::line(format!(
            "generation {generation} active: {changed} installed, {removed} removed, {failed} failed"
        )),
        None => output::line("no generation was created"),
    }
    Ok(())
}

/// Refuse a plan that contains packages the trust policy forbids.
fn check_policy(ctx: &Context, plan: &Plan) -> Result<()> {
    let registry = ctx.registry()?;
    let policy = ctx.config().trust_policy();
    for step in &plan.steps {
        let nexa_resolver::Step::Change(change) = step;
        let node = match change {
            nexa_resolver::SystemChange::Install { node, .. }
            | nexa_resolver::SystemChange::Upgrade { node, .. } => node,
            nexa_resolver::SystemChange::Keep { .. }
            | nexa_resolver::SystemChange::Remove { .. } => {
                continue;
            }
        };
        let entry = nexa_repository::PackageEntry {
            id: node.id.clone(),
            version: node.version.clone(),
            systems: Vec::new(),
            manifest_sha256: String::new(),
            manifest_path: node.manifest_path.clone(),
            artefact_path: None,
            artefact_sha256: None,
            artefact_size: None,
            summary: None,
            extra: std::collections::BTreeMap::new(),
            published_at: None,
        };
        // The manifest is already verified by the resolver; read it again for the licence and
        // the unfree flag, which only matter at install time.
        let manifest = registry
            .manifest(&entry)
            .with_context(|| format!("cannot re-read manifest for `{}`", node.id))?;
        policy
            .check_package(
                node.id.as_str(),
                &manifest.package.license,
                manifest.build.unfree,
            )
            .map_err(|error| anyhow::anyhow!("{error}"))?;
    }
    Ok(())
}

/// Forwards backend progress to stderr, so stdout stays machine-readable.
struct Progress;

impl nexa_backend::model::ProgressSink for Progress {
    fn emit(&self, event: nexa_backend::model::ProgressEvent) {
        match event {
            nexa_backend::model::ProgressEvent::Stage { message, .. } => {
                eprintln!("> {message}");
            }
            nexa_backend::model::ProgressEvent::StageDone { .. } => {}
            nexa_backend::model::ProgressEvent::Progress { done, total, .. } => {
                if let Some(total) = total {
                    eprintln!("  {}/{}", done.unwrap_or(0), total);
                }
            }
            nexa_backend::model::ProgressEvent::Diagnostic(line) => {
                tracing::debug!(%line, "backend");
            }
        }
    }
}
