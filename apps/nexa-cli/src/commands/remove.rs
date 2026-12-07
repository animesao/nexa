//! `nexa remove` - drop packages from a profile.

use anyhow::{Context as _, Result, bail};
use nexa_backend::PackageBackend as _;
use nexa_resolver::{InstalledState, Plan};
use nexa_transaction::{Engine, Options};

use crate::context::Context;
use crate::output::{self, Format};

/// Run the command.
///
/// The package versions come from the profile listing, not from the repository: removal must
/// work when the repository is unreachable and must never depend on what a channel currently
/// offers.
///
/// # Errors
/// When nothing matches (a removal that silently does nothing would let a script believe it
/// succeeded), plus backend and state failures.
pub async fn run(
    ctx: &Context,
    ids: &[String],
    profile_name: &str,
    dry_run: bool,
    format: Format,
) -> Result<()> {
    if ids.is_empty() {
        bail!("remove needs at least one package id");
    }
    let profile = ctx.user_profile(profile_name)?;
    let installed = match ctx.backend().list_installed(&profile).await {
        Ok(packages) => InstalledState::from_backend(&packages),
        Err(nexa_backend::BackendError::NotFound { .. }) => InstalledState::default(),
        Err(error) => return Err(error.into()),
    };

    let mut removals = Vec::new();
    let mut missing = Vec::new();
    for id in ids {
        match installed.packages.get(id.as_str()) {
            Some(version) => removals.push((id.clone(), version.clone())),
            None => missing.push(id.clone()),
        }
    }
    if !missing.is_empty() {
        bail!(
            "not installed in profile `{profile_name}`: {}",
            missing.join(", ")
        );
    }

    let plan = Plan::removals(ctx.config().channel, ctx.system(), removals);
    if format.is_json() {
        output::json(&plan)?;
    } else {
        print!("{}", plan.explain());
    }
    if dry_run {
        output::note("dry run: nothing was removed");
        return Ok(());
    }

    let registry = ctx.registry()?;
    let engine = Engine::new(ctx.backend(), ctx.state(), profile, registry);
    let execution = engine
        .apply(
            &plan,
            &Options::apply().keeping(ctx.config().keep_generations),
            &Progress,
        )
        .await
        .context("removal failed")?;
    if format.is_json() {
        return output::json(&execution);
    }
    match execution.generation_after {
        Some(generation) => output::line(format!(
            "generation {generation} active: {} removed",
            execution.tally().1
        )),
        None => output::line("no generation was created"),
    }
    Ok(())
}

/// Progress goes to stderr so stdout stays parseable.
struct Progress;

impl nexa_backend::model::ProgressSink for Progress {
    fn emit(&self, event: nexa_backend::model::ProgressEvent) {
        if let nexa_backend::model::ProgressEvent::Stage { message, .. } = event {
            eprintln!("> {message}");
        }
    }
}
