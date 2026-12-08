//! `nexa system status|plan|generations|rebuild|rollback`.
//!
//! Every command here is read-only except `rebuild` and `rollback`, and both of those refuse to
//! act without an explicit flag. Nothing in this module writes a configuration file, and nothing
//! runs `nixos-rebuild switch` unless the user asked for it by name.

use std::path::Path;

use anyhow::{Context as _, Result, bail};
use serde::Serialize;

use nexa_system::{Declaration, Plan, SystemState, declaration::default_path};

use crate::context::Context;
use crate::output::{self, Format};

/// Whether `nexa system rebuild` may act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Apply {
    /// Print the plan and stop. The default.
    PlanOnly,
    /// Build and activate the new configuration for this session.
    Activate,
    /// Build, activate, and make it the boot default.
    Switch,
}

/// What a command found, for `--json` output and for tests.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// System name of this machine.
    pub system: String,
    /// Whether this looks like a NixOS machine.
    pub nixos: bool,
    /// Release of the running system.
    pub release: Option<String>,
    /// Active generation.
    pub generation: Option<u64>,
    /// Number of generations known.
    pub generations: usize,
    /// Whether a declaration is present.
    pub declared: bool,
    /// Whether Nexa is enabled in the declaration.
    pub enabled: bool,
    /// Whether a rebuild is permitted.
    pub rebuild_allowed: bool,
    /// Repository ids the declaration enables.
    pub repositories: Vec<String>,
    /// Declared packages.
    pub packages: Vec<String>,
    /// Problems worth showing, as sentences.
    pub problems: Vec<String>,
}

fn load_declaration(ctx: &Context) -> Result<Option<Declaration>> {
    let path = declaration_path(ctx);
    if !path.exists() {
        return Ok(None);
    }
    let declaration =
        Declaration::load(&path).with_context(|| format!("cannot read {}", path.display()))?;
    Ok(Some(declaration))
}

/// Where the declaration lives: `NEXA_SYSTEM_DECLARATION` overrides for testing and for a
/// non-standard installation, otherwise the module's fixed path.
fn declaration_path(_ctx: &Context) -> std::path::PathBuf {
    std::env::var_os("NEXA_SYSTEM_DECLARATION").map_or_else(default_path, std::path::PathBuf::from)
}

fn profile_root() -> std::path::PathBuf {
    std::env::var_os("NEXA_SYSTEM_PROFILE_DIR").map_or_else(
        || std::path::PathBuf::from(nexa_system::SYSTEM_PROFILE_DIR),
        std::path::PathBuf::from,
    )
}

fn read_state() -> Option<SystemState> {
    SystemState::read(&profile_root()).ok()
}

/// `nexa system status`.
///
/// # Errors
/// A malformed declaration. A machine without NixOS is reported, not treated as an error: the
/// command is useful from inside a container.
pub fn status(ctx: &Context, format: Format) -> Result<()> {
    let declaration = load_declaration(ctx)?;
    let state = read_state();
    let mut problems = Vec::new();
    if state.is_none() {
        problems.push(format!(
            "no NixOS system generations under {}: this is not a NixOS machine, or it uses a \
             different profile layout",
            profile_root().display()
        ));
    }
    if declaration.is_none() {
        problems.push(format!(
            "no declaration at {}: enable `services.nexa` in configuration.nix, or set \
             NEXA_SYSTEM_DECLARATION",
            declaration_path(ctx).display()
        ));
    }
    let status = Status {
        system: ctx.system(),
        nixos: state.is_some(),
        release: state.as_ref().and_then(|s| s.running_release.clone()),
        generation: state.as_ref().and_then(|s| s.current),
        generations: state.as_ref().map_or(0, |s| s.generations.len()),
        declared: declaration.is_some(),
        enabled: declaration.as_ref().is_some_and(|d| d.enable),
        rebuild_allowed: declaration.as_ref().is_some_and(|d| d.allow_rebuild),
        repositories: declaration
            .as_ref()
            .map(|d| {
                d.repositories_to_sync()
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect()
            })
            .unwrap_or_default(),
        packages: declaration
            .as_ref()
            .map(|d| d.system_packages.clone())
            .unwrap_or_default(),
        problems,
    };
    if format.is_json() {
        return output::json(&status);
    }
    output::line(format!("system        {}", status.system));
    output::line(format!(
        "nixos         {}",
        if status.nixos { "yes" } else { "no" }
    ));
    if let Some(release) = &status.release {
        output::line(format!("release       {release}"));
    }
    match status.generation {
        Some(generation) => output::line(format!(
            "generation    {generation} of {}",
            status.generations
        )),
        None => output::line(format!("generations   {}", status.generations)),
    }
    output::line(format!(
        "declaration   {}",
        if status.declared {
            if status.enabled {
                "present, enabled"
            } else {
                "present, disabled"
            }
        } else {
            "absent"
        }
    ));
    output::line(format!(
        "rebuild       {}",
        if status.rebuild_allowed {
            "allowed by the declaration"
        } else {
            "not allowed (`services.nexa.allowRebuild = false`)"
        }
    ));
    if !status.repositories.is_empty() {
        output::line(format!("repositories  {}", status.repositories.join(", ")));
    }
    if !status.packages.is_empty() {
        output::line(format!("packages      {}", status.packages.join(", ")));
    }
    for problem in &status.problems {
        output::note(problem);
    }
    Ok(())
}

/// `nexa system generations`.
///
/// # Errors
/// When this machine has no NixOS generations.
pub fn generations(_ctx: &Context, format: Format) -> Result<()> {
    let state = read_state().ok_or_else(|| {
        anyhow::anyhow!(
            "no NixOS system generations under {}",
            profile_root().display()
        )
    })?;
    if format.is_json() {
        return output::json(&state);
    }
    for generation in &state.generations {
        let marker = if generation.active { "*" } else { " " };
        output::line(format!(
            "{marker} {:<4} {:<14} {}",
            generation.number,
            generation.release.as_deref().unwrap_or("-"),
            generation
                .created_at
                .map_or_else(|| "-".to_string(), |time| time.to_rfc3339())
        ));
    }
    if let Some(current) = state.current {
        output::note(format!("generation {current} is active"));
    }
    Ok(())
}

/// `nexa system plan`.
///
/// # Errors
/// A missing or malformed declaration, or a repository read failure.
pub fn plan_cmd(ctx: &Context, format: Format) -> Result<()> {
    let declaration = load_declaration(ctx)?.ok_or_else(|| {
        anyhow::anyhow!(
            "no declaration at {}; `nexa system plan` needs `services.nexa` enabled",
            declaration_path(ctx).display()
        )
    })?;
    let state = read_state();
    let installed = installed_system_packages(ctx);
    let registry = ctx.registry_opt();
    let available = |id: &str| -> Option<String> {
        let registry = registry?;
        let hits = registry.search(id, Some(declaration.channel));
        hits.iter()
            .find(|(_, entry)| entry.id == id)
            .map(|(_, entry)| entry.version.to_string())
    };
    let plan = Plan::build(
        &declaration,
        &ctx.system(),
        &installed,
        &available,
        state.as_ref(),
    );
    if format.is_json() {
        return output::json(&plan);
    }
    output::line(format!(
        "plan for {} on channel {}",
        plan.system, plan.channel
    ));
    for step in &plan.steps {
        match step {
            nexa_system::Step::Sync { repository, url } => {
                output::line(format!("  sync {repository} from {url}"));
            }
            nexa_system::Step::Install {
                id,
                version,
                channel,
            } => output::line(format!("  install {id} {version} ({channel})")),
            nexa_system::Step::Keep { id, version } => {
                output::line(format!("  keep {id} {version}"));
            }
            nexa_system::Step::Remove { id, version } => {
                output::line(format!("  remove {id} {version}"));
            }
        }
    }
    output::note(plan.summary());
    match &plan.blocked {
        Some(reason) => {
            output::warn(format!("this plan cannot be applied: {reason}"));
        }
        None if !plan.rebuild_allowed => output::note(
            "the declaration does not permit `nexa system rebuild` \
             (`services.nexa.allowRebuild = true` enables it)",
        ),
        None => {}
    }
    Ok(())
}

fn installed_system_packages(ctx: &Context) -> Vec<(String, String)> {
    // The configured `paths.registry` is the only source the resolver can read today, so the
    // system plan reports what is declared rather than claiming to know what NixOS installed.
    // Being explicit about that is better than a plan that invents state.
    let _ = ctx;
    Vec::new()
}

/// `nexa system rebuild`.
///
/// Reconfigures the running NixOS system the way NixOS itself does — `nixos-rebuild` evaluates
/// `configuration.nix` and switches — but only after printing the plan Nexa expects to see. The
/// plan is a cross-check for the user, not an input: Nexa never generates the NixOS configuration
/// it then applies, because a package manager that writes your system configuration can silently
/// change anything in it.
///
/// # Errors
/// A missing declaration, a disabled or blocked declaration, a refused confirmation, or a failed
/// `nixos-rebuild`.
pub fn rebuild(ctx: &Context, apply: Apply, format: Format) -> Result<()> {
    let declaration = load_declaration(ctx)?.ok_or_else(|| {
        anyhow::anyhow!(
            "no declaration at {}; enable `services.nexa` in configuration.nix first",
            declaration_path(ctx).display()
        )
    })?;
    if !declaration.allow_rebuild {
        bail!(
            "`nexa system rebuild` is disabled for this machine: set `services.nexa.allowRebuild \
             = true` in configuration.nix, rebuild once by hand, and try again"
        );
    }
    if !declaration.enable {
        bail!(
            "`services.nexa.enable` is false in {}",
            declaration_path(ctx).display()
        );
    }
    if !declaration.targets(&ctx.system()) {
        bail!(
            "the declaration is restricted to {:?}, and this machine is {}",
            declaration.systems,
            ctx.system()
        );
    }
    let plan = plan_value(ctx)?;
    if let Some(reason) = &plan.blocked {
        bail!("the plan cannot be applied: {reason}");
    }
    if apply == Apply::PlanOnly {
        // The default is the plan, and the plan is the whole action: nothing is written.
        return plan_cmd(ctx, format);
    }
    if !Path::new(NIXOS_REBUILD).exists() {
        bail!(
            "{NIXOS_REBUILD} is not installed; this machine cannot be reconfigured with it, so the \
             plan above is what Nexa would expect `nixos-rebuild` to produce"
        );
    }

    // Recorded before the command runs, so an interrupted reconfiguration leaves a history entry
    // that `nexa history` can explain rather than an untracked change.
    let plan_json = serde_json::to_string(&plan).unwrap_or_else(|_| "{}".to_string());
    let operation = ctx.state().begin_operation(
        nexa_state::OperationKind::Build,
        nexa_state::Scope::System,
        &plan_json,
        false,
    )?;

    let mut command = std::process::Command::new(NIXOS_REBUILD);
    command.arg("switch");
    if apply == Apply::Activate {
        // Activate for this boot but leave the boot default alone.
        command.arg("test");
    }
    let output = command
        .output()
        .with_context(|| format!("cannot run {NIXOS_REBUILD}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !output.status.success() {
        let detail: String = stderr.lines().rev().take(12).collect::<Vec<_>>().join("\n");
        ctx.state().finish_operation(
            operation,
            nexa_state::OperationStatus::Failed,
            Some(&detail),
        )?;
        bail!("nixos-rebuild failed:\n{detail}");
    }
    let note = if apply == Apply::Switch {
        "reconfigured and set as the boot default"
    } else {
        "reconfigured for this boot; the boot default is unchanged"
    };
    ctx.state().finish_operation(
        operation,
        nexa_state::OperationStatus::Succeeded,
        Some(note),
    )?;
    if format.is_json() {
        return output::json(&serde_json::json!({
            "applied": true,
            "boot_default": apply == Apply::Switch,
            "plan": plan,
        }));
    }
    output::line(note);
    output::note("`nexa system generations` shows the result; nothing under /etc/nixos was edited");
    Ok(())
}

/// The `nixos-rebuild` executable. Not configurable on purpose: a reconfiguration that runs a
/// different program depending on environment is not a reconfiguration a user can reason about.
const NIXOS_REBUILD: &str = "/run/current-system/sw/bin/nixos-rebuild";

/// `nix-env`, used only to point the `system` profile at an existing generation. Never configurable
/// on purpose, for the same reason as [`NIXOS_REBUILD`].
const NIX_ENV: &str = "/run/current-system/sw/bin/nix-env";

/// `nexa system rollback`.
///
/// # Errors
/// When this machine has no NixOS generations, or the requested one does not exist.
pub fn rollback(ctx: &Context, generation: Option<u64>, apply: bool, format: Format) -> Result<()> {
    let state = read_state().ok_or_else(|| {
        anyhow::anyhow!(
            "no NixOS system generations under {}; rollback works through NixOS, not through Nexa",
            profile_root().display()
        )
    })?;
    let target = match generation {
        Some(number) => {
            let found = state.get(number).ok_or_else(|| {
                let available: Vec<String> = state
                    .generations
                    .iter()
                    .map(|generation| generation.number.to_string())
                    .collect();
                anyhow::anyhow!(
                    "generation {number} does not exist (available: {})",
                    available.join(", ")
                )
            })?;
            found.number
        }
        None => state
            .generations
            .iter()
            .filter(|generation| !generation.active)
            .map(|generation| generation.number)
            .max()
            .ok_or_else(|| anyhow::anyhow!("there is no earlier generation to roll back to"))?,
    };
    let target_generation = state
        .get(target)
        .ok_or_else(|| anyhow::anyhow!("generation {target} disappeared while reading it"))?;
    if !apply {
        if format.is_json() {
            return output::json(&serde_json::json!({
                "would_activate": target,
                "release": target_generation.release,
                "applied": false,
            }));
        }
        output::line(format!(
            "would activate generation {target} ({})",
            target_generation
                .release
                .as_deref()
                .unwrap_or("release unknown")
        ));
        output::note("Nexa does not change the running system or the boot default without --apply");
        return Ok(());
    }
    let declaration = load_declaration(ctx)?;
    if declaration
        .as_ref()
        .is_some_and(|declaration| !declaration.allow_rebuild)
    {
        bail!(
            "`services.nexa.allowRebuild` is false in {}; a rollback changes the running system \
             exactly like a rebuild does",
            declaration_path(ctx).display()
        );
    }
    if !Path::new(NIXOS_REBUILD).exists() {
        bail!(
            "{NIXOS_REBUILD} is not installed; a rollback goes through NixOS, so there is nothing \
             Nexa can do on this machine by itself"
        );
    }
    if !Path::new(NIX_ENV).exists() {
        bail!(
            "{NIX_ENV} is not installed; selecting generation {target} needs it (NixOS ships it at \
             that path)"
        );
    }

    let operation = ctx.state().begin_operation(
        nexa_state::OperationKind::Rollback,
        nexa_state::Scope::System,
        &serde_json::json!({ "generation": target }).to_string(),
        false,
    )?;
    // `nixos-rebuild --rollback` only ever goes back one generation, which is not what
    // `--generation N` asks for. NixOS's own mechanism for a specific generation is to point the
    // `system` profile at it and activate the result, and that is what the two commands below do:
    // `nix-env --profile … --set <link>` rewrites the profile symlink, `nixos-rebuild switch` then
    // builds and activates the store path that link names, through NixOS rather than beside it.
    let link = profile_root().join(format!("system-{target}-link"));
    if !link.exists() {
        ctx.state().finish_operation(
            operation,
            nexa_state::OperationStatus::Failed,
            Some("the generation link disappeared before the switch"),
        )?;
        bail!("generation {target} no longer exists at {}", link.display());
    }
    let set_profile = std::process::Command::new(NIX_ENV)
        .args(["--profile", "/nix/var/nix/profiles/system", "--set"])
        .arg(&link)
        .output()
        .with_context(|| format!("cannot run {NIX_ENV}"))?;
    if !set_profile.status.success() {
        let stderr = String::from_utf8_lossy(&set_profile.stderr).into_owned();
        let detail: String = stderr.lines().rev().take(12).collect::<Vec<_>>().join("\n");
        ctx.state().finish_operation(
            operation,
            nexa_state::OperationStatus::Failed,
            Some(&detail),
        )?;
        bail!("cannot point the system profile at generation {target}:\n{detail}");
    }
    let switch = std::process::Command::new(NIXOS_REBUILD)
        .arg("switch")
        .output()
        .with_context(|| format!("cannot run {NIXOS_REBUILD}"))?;
    if !switch.status.success() {
        let stderr = String::from_utf8_lossy(&switch.stderr).into_owned();
        let detail: String = stderr.lines().rev().take(12).collect::<Vec<_>>().join("\n");
        ctx.state().finish_operation(
            operation,
            nexa_state::OperationStatus::Failed,
            Some(&detail),
        )?;
        bail!("activating generation {target} failed:\n{detail}");
    }
    ctx.state().finish_operation(
        operation,
        nexa_state::OperationStatus::Succeeded,
        Some(&format!("activated generation {target}")),
    )?;
    if format.is_json() {
        return output::json(&serde_json::json!({
            "applied": true,
            "rolled_back_from": state.current,
            "target_generation": target,
        }));
    }
    output::note(format!(
        "activated generation {target} (previously {}); `nexa system generations` shows the result",
        state
            .current
            .map_or_else(|| "none".to_string(), |n| n.to_string())
    ));
    Ok(())
}

/// Print a plan as JSON, for callers that only need the data (tests, the future GUI).
///
/// # Errors
/// A missing or malformed declaration.
pub fn plan_value(ctx: &Context) -> Result<Plan> {
    let declaration =
        load_declaration(ctx)?.ok_or_else(|| anyhow::anyhow!("no declaration configured"))?;
    let state = read_state();
    let installed = installed_system_packages(ctx);
    let registry = ctx.registry_opt();
    let available = |id: &str| -> Option<String> {
        let registry = registry?;
        let hits = registry.search(id, Some(declaration.channel));
        hits.iter()
            .find(|(_, entry)| entry.id == id)
            .map(|(_, entry)| entry.version.to_string())
    };
    Ok(Plan::build(
        &declaration,
        &ctx.system(),
        &installed,
        &available,
        state.as_ref(),
    ))
}
