//! The `nexa` command.
//!
//! The CLI is deliberately thin: it parses arguments, builds a [`context::Context`], calls one
//! library entry point, and formats the result. Anything a command needs to *decide* lives in
//! a crate, so the same logic can be reused by the future GUI and by tests.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod backends;
pub mod build_tool;
pub mod cli;
pub mod commands;
pub mod config;
pub mod context;
pub mod native;
pub mod output;
pub mod sources;

use anyhow::{Context as _, Result};

use crate::cli::{
    BackendCommand, Cli, Command, PlatformCommand, ProfileCommand, PublishCommand, RepoCommand,
    SourceCommand, SystemCommand,
};
use crate::config::{Config, PathsConfig};
use crate::context::Context;
use crate::output::Format;

/// Exit code for user errors.
///
/// This is also the default for any error raised after argument parsing: a missing package, a
/// refused build, an unreachable backend and a failed health check are all things the user can
/// act on. [`EXIT_INTERNAL`] is reserved for the error kinds that are Nexa's own fault.
pub const EXIT_USER: u8 = 1;
/// Exit code for usage errors (produced by clap).
pub const EXIT_USAGE: u8 = 2;
/// Exit code for internal errors.
pub const EXIT_INTERNAL: u8 = 3;

/// What detection concluded about this machine, once per command.
///
/// Every native path asks the same question — is this backend usable here, and may this process
/// change the system — and asking it once keeps `install` and `remove` from disagreeing.
pub(crate) fn platform_report() -> nexa_platform::PlatformReport {
    nexa_platform::Detector::live().detect()
}

/// Run an already-parsed command line. Used by tests.
///
/// # Errors
/// Whatever the selected command failed with.
pub async fn dispatch(cli: Cli) -> Result<()> {
    init_logging(cli.global.verbose);
    let format = Format::from_flag(cli.global.json);

    // Resolve the path once: `--config` must be honoured by every message that names a file.
    //
    // The distinction between "the user named a file" and "this is where the default file would
    // be" is kept here rather than collapsed: only the first may be an error when missing. Nexa
    // has to run on a machine that has never been configured, and `nexa platform` is the command
    // most likely to be run first.
    let explicit_config = cli.global.config.clone();
    let config_path = match &explicit_config {
        Some(path) => path.clone(),
        None => PathsConfig::default_config_file()?,
    };
    let config = Config::discover(explicit_config.as_deref())?;
    let profile = cli
        .global
        .profile
        .clone()
        .unwrap_or_else(|| config.profile.clone());
    context::validate_profile_name(&profile)?;
    let ctx = Context::new(config, &config_path).context("cannot initialise")?;

    // Every command starts from a consistent view of history: an operation a killed process
    // left open is closed with an explanation before anything new is recorded.
    let recovered = ctx
        .recover_interrupted()
        .context("cannot recover history")?;
    // Closing a `running` row is not the same as knowing what happened. For a native operation the
    // backend can still be asked, so it is; the answer replaces the guess (see `reconcile_recovered`).
    // `render` never changes the system, and this runs before every command, so it stays cheap: an
    // empty list — the normal case — asks nothing.
    if !recovered.is_empty() {
        // A failure here must not stop the command the user asked for: the row stays `recovered`
        // with its explanation, which is where it was before reconciliation existed.
        if let Err(error) = native::reconcile_recovered(&ctx, &platform_report(), &recovered).await
        {
            output::warn(format!(
                "could not reconcile interrupted operations: {error}"
            ));
        }
    }
    for id in recovered {
        output::warn(format!(
            "operation {id} was interrupted; marked as recovered - run `nexa verify` if it was \
             an install or a removal"
        ));
    }

    match cli.command {
        Command::Search { query, channel } => {
            commands::search::run(&ctx, &query, channel.as_deref(), format)
        }
        Command::Resolve {
            query,
            prefer,
            only,
            allow_unknown_compatibility,
            allow_untrusted,
        } => {
            commands::resolve::run(
                ctx.config(),
                &query,
                &commands::resolve::Options {
                    prefer,
                    only,
                    allow_unknown: allow_unknown_compatibility,
                    allow_untrusted,
                },
                format,
            )
            .await
        }
        Command::Info {
            package,
            version,
            channel,
        } => commands::info::run(
            &ctx,
            &package,
            version.as_deref(),
            channel.as_deref(),
            format,
        ),
        Command::Install {
            package,
            dry_run,
            backend,
            variant,
        } => {
            let choice = native::Choice { backend, variant };
            // A package that offers a managed variant is performed by that manager. One that only
            // has a build recipe keeps going to `nexa-transaction`, exactly as before: the native
            // path is a short circuit, not a replacement, and the two never both run.
            let managed = native::has_managed_variant(&native::manifest(&ctx, &package)?);
            if managed {
                let report = platform_report();
                native::install(&ctx, &report, &package, &choice, dry_run, format).await
            } else if choice.is_free() {
                commands::install::run(
                    &ctx,
                    Some(&package),
                    &profile,
                    commands::install::Mode::Install,
                    dry_run,
                    format,
                )
                .await
            } else {
                // Asking for `--backend apt` on a Nix-only package must not quietly build it with
                // Nix: the flags were a refusal of everything else.
                anyhow::bail!(
                    "`{package}` has no `native`, `flatpak` or `snap` variant, so `--backend` and \
                     `--variant` name nothing it can be installed with"
                )
            }
        }
        Command::Upgrade {
            package,
            dry_run,
            backend,
            variant,
        } => {
            let choice = native::Choice { backend, variant };
            if package.is_none() && !choice.is_free() {
                // `nexa upgrade --backend apt` with nothing to upgrade names no package, so the
                // flag would silently apply to the whole profile through a backend it does not
                // name. Refusing keeps "which backend" a question with an answer.
                anyhow::bail!(
                    "`nexa upgrade --backend/--variant` needs a package id; without one the \
                     profile is upgraded as a whole"
                );
            }
            match package.as_deref() {
                Some(id) if !choice.is_free() => {
                    let report = platform_report();
                    native::upgrade(&ctx, &report, id, &choice, dry_run, format).await
                }
                Some(id)
                    if native::manifest(&ctx, id)
                        .map(|manifest| native::has_managed_variant(&manifest))
                        .unwrap_or(false) =>
                {
                    let report = platform_report();
                    native::upgrade(&ctx, &report, id, &choice, dry_run, format).await
                }
                _ => {
                    commands::install::run(
                        &ctx,
                        package.as_deref(),
                        &profile,
                        commands::install::Mode::Upgrade,
                        dry_run,
                        format,
                    )
                    .await
                }
            }
        }
        Command::Remove {
            packages,
            dry_run,
            backend,
            variant,
            take_over,
        } => {
            let choice = native::Choice { backend, variant };
            // One id at a time on the native path: each package is routed, classified and
            // confirmed on its own, so a failure on the third cannot lose the first two results.
            // A package with no managed variant belongs to the profile and is removed by the
            // profile engine, which is why the work is split rather than merged.
            let report = platform_report();
            let mut managed: Vec<&String> = Vec::new();
            let mut profile_owned: Vec<&String> = Vec::new();
            for id in &packages {
                let routable = native::manifest(&ctx, id)
                    .map(|manifest| native::has_managed_variant(&manifest))
                    .unwrap_or(false);
                if routable || !choice.is_free() {
                    managed.push(id);
                } else {
                    profile_owned.push(id);
                }
            }
            for id in &managed {
                native::remove(&ctx, &report, id, &choice, take_over, dry_run, format).await?;
            }
            if profile_owned.is_empty() {
                Ok(())
            } else if managed.is_empty() {
                commands::remove::run(&ctx, &packages, &profile, dry_run, format).await
            } else {
                let rest: Vec<String> = profile_owned.iter().map(|id| (*id).clone()).collect();
                anyhow::bail!(
                    "{} package(s) belong to the profile and were not removed: {}; run \
                     `nexa remove` for them on their own",
                    rest.len(),
                    rest.join(", ")
                )
            }
        }
        Command::List => commands::list::run(&ctx, &profile, format).await,
        Command::History { limit, show } => commands::history::run(&ctx, limit, show, format),
        Command::Rollback { generation } => {
            commands::rollback::run(&ctx, &profile, generation, format).await
        }
        Command::Verify => commands::verify::run(&ctx, &profile, format)
            .await
            .map(|_report| ()),
        Command::Clean { dry_run } => commands::clean::run(&ctx, &profile, dry_run, format).await,
        Command::Doctor => {
            // The report is the output; a failing check is signalled through the exit code, so
            // `nexa doctor` can gate a script without parsing its text.
            let report = commands::doctor::run(&ctx, &profile, format).await?;
            // `ensure!` from `anyhow` returns through `?`; the message is what the user reads.
            anyhow::ensure!(!report.has_errors(), "doctor found problems");
            Ok(())
        }
        Command::Repo { action } => match action {
            RepoCommand::List => commands::repo::list(&ctx, format),
            RepoCommand::Add {
                id,
                url,
                kind,
                channels,
                keyids,
                root_fingerprints,
                trust_on_first_use,
            } => commands::repo::add(
                &ctx,
                &commands::repo::Registration {
                    id: &id,
                    url: &url,
                    kind: &kind,
                    channels: &channels,
                    keyids: &keyids,
                    root_fingerprints: &root_fingerprints,
                    trust_on_first_use,
                },
                format,
            ),
            RepoCommand::Remove { id } => commands::repo::remove(&ctx, &id, format),
        },
        Command::Update { backend } => {
            // A backend name that Nexa does not know is a refusal, not an empty refresh: the user
            // asked for one source and got none.
            let scope = match backend.as_deref() {
                None => commands::update::Scope::default(),
                Some(name) => {
                    let Some(id) = nexa_platform::BackendId::parse(name) else {
                        anyhow::bail!("`{name}` is not a backend Nexa knows");
                    };
                    commands::update::Scope {
                        backend: Some(id.as_str()),
                    }
                }
            };
            commands::update::run(&ctx, scope, format).await
        }
        Command::Sync {
            repositories,
            all,
            refresh,
            offline,
            allow_expired,
        } => {
            commands::sync::run(
                &ctx,
                &commands::sync::Selection {
                    only: &repositories,
                    all,
                    refresh,
                    offline,
                    allow_expired,
                },
                format,
            )
            .await
        }
        Command::Publish { action } => match action {
            PublishCommand::Validate { manifest } => commands::publish::validate_cmd(
                &commands::publish::ManifestSource {
                    manifest: &manifest,
                    record: None,
                },
                format,
            ),
            PublishCommand::Inspect {
                manifest,
                repository,
            } => commands::publish::inspect(
                &commands::publish::ManifestSource {
                    manifest: &manifest,
                    record: None,
                },
                repository.as_deref(),
                format,
            ),
            PublishCommand::Build {
                manifest,
                record,
                no_substitute,
            } => {
                commands::publish::build(
                    &ctx,
                    &commands::publish::ManifestSource {
                        manifest: &manifest,
                        record: record.as_deref(),
                    },
                    no_substitute,
                    format,
                )
                .await
            }
            PublishCommand::Package {
                manifest,
                record,
                output,
            } => commands::publish::package(
                &commands::publish::ManifestSource {
                    manifest: &manifest,
                    record: record.as_deref(),
                },
                &output,
                format,
            ),
            PublishCommand::Sign { repository, keys } => {
                commands::publish::sign(&repository, &keys, format)
            }
            PublishCommand::Publish {
                manifest,
                repository,
                channel,
                keys,
                record,
                dry_run,
                published_by,
            } => {
                let channel = match channel {
                    Some(name) => Some(nexa_manifest::Channel::parse(&name).ok_or_else(|| {
                        anyhow::anyhow!("unknown channel `{name}`; use stable, testing or edge")
                    })?),
                    None => None,
                };
                commands::publish::publish(
                    &ctx,
                    &commands::publish::ManifestSource {
                        manifest: &manifest,
                        record: record.as_deref(),
                    },
                    &repository,
                    &commands::publish::PublishOptions {
                        channel,
                        key_dir: &keys,
                        dry_run,
                        published_by: &published_by,
                    },
                    format,
                )
            }
            PublishCommand::Status {
                manifest,
                repository,
                record,
            } => commands::publish::status(
                &commands::publish::ManifestSource {
                    manifest: &manifest,
                    record: record.as_deref(),
                },
                &repository,
                format,
            ),
            PublishCommand::Init {
                repository,
                id,
                name,
                kind,
                base_url,
                channels,
                generate_test_keys,
            } => commands::publish::init(
                &repository,
                &commands::publish::RepositorySpec {
                    id: &id,
                    name: &name,
                    kind: &kind,
                    base_url: &base_url,
                },
                &channels,
                generate_test_keys.as_deref(),
                format,
            ),
        },
        Command::System { action } => match action {
            SystemCommand::Status => commands::system::status(&ctx, format),
            SystemCommand::Plan => commands::system::plan_cmd(&ctx, format),
            SystemCommand::Generations => commands::system::generations(&ctx, format),
            SystemCommand::Rebuild { apply, switch } => commands::system::rebuild(
                &ctx,
                if switch {
                    commands::system::Apply::Switch
                } else if apply {
                    commands::system::Apply::Activate
                } else {
                    commands::system::Apply::PlanOnly
                },
                format,
            ),
            SystemCommand::Rollback { generation, apply } => {
                commands::system::rollback(&ctx, generation, apply, format)
            }
        },
        Command::Platform { action } => match action {
            None | Some(PlatformCommand::Detect) => commands::platform::detect(format),
            Some(PlatformCommand::Backends) => commands::platform::backends(format),
            Some(PlatformCommand::Capabilities) => commands::platform::capabilities(format),
        },
        Command::Backend { action } => match action {
            None | Some(BackendCommand::List) => commands::backend::list(format),
            Some(BackendCommand::Info { name }) => commands::backend::info(&name, format),
            Some(BackendCommand::Doctor { backend }) => {
                commands::backend::doctor(backend.as_deref(), format).await
            }
            Some(BackendCommand::Forget { id }) => commands::backend::forget(&ctx, &id, format),
        },
        Command::Source { action } => match action {
            None | Some(SourceCommand::List) => commands::source::list(ctx.config(), format),
            Some(SourceCommand::Info { id }) => commands::source::info(ctx.config(), &id, format),
            Some(SourceCommand::Search { query }) => {
                commands::source::search(ctx.config(), &query, format).await
            }
        },
        Command::Deps { package } => commands::deps::run(&ctx, &package, format),
        Command::Profile { action } => match action {
            ProfileCommand::List => commands::profile::list(&ctx, format).await,
            ProfileCommand::Show { name } => {
                context::validate_profile_name(&name)
                    .with_context(|| "`profile show` needs a valid profile name")?;
                commands::profile::show(&ctx, &name, format).await
            }
        },
    }
}

fn init_logging(verbosity: u8) {
    let level = match verbosity {
        0 => "warn",
        1 => "info",
        2 => "debug",
        _ => "trace",
    };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(format!("nexa={level}")));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

/// Map an error to the process exit code.
#[must_use]
pub fn exit_code(error: &anyhow::Error) -> u8 {
    for cause in error.chain() {
        if let Some(transaction) = cause.downcast_ref::<nexa_transaction::TransactionError>()
            && transaction.is_user_error()
        {
            return EXIT_USER;
        }
        if let Some(resolver) = cause.downcast_ref::<nexa_resolver::ResolverError>()
            && resolver.is_user_error()
        {
            return EXIT_USER;
        }
        if cause.downcast_ref::<nexa_backend::BackendError>().is_some() {
            return EXIT_USER;
        }
        if cause
            .downcast_ref::<nexa_manifest::ManifestError>()
            .is_some()
        {
            return EXIT_USER;
        }
    }
    // Everything else is raised by command code and describes a situation the user can change
    // (bad configuration, missing source, failed health check), so it is a user error.
    EXIT_USER
}
