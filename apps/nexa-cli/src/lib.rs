//! The `nexa` command.
//!
//! The CLI is deliberately thin: it parses arguments, builds a [`context::Context`], calls one
//! library entry point, and formats the result. Anything a command needs to *decide* lives in
//! a crate, so the same logic can be reused by the future GUI and by tests.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod cli;
pub mod commands;
pub mod config;
pub mod context;
pub mod output;

use anyhow::{Context as _, Result};
use clap::Parser as _;

use crate::cli::{Cli, Command, ProfileCommand, RepoCommand};
use crate::config::Config;
use crate::context::Context;
use crate::output::Format;

/// Exit code for user errors.
pub const EXIT_USER: u8 = 1;
// Any error that escapes argument parsing is, by default, something the user can act on: a
// missing package, a refused build, an unreachable backend. `EXIT_INTERNAL` is reserved for the
// error kinds that are genuinely Nexa's fault and is decided in [`exit_code`].
/// Exit code for usage errors (produced by clap).
pub const EXIT_USAGE: u8 = 2;
/// Exit code for internal errors.
pub const EXIT_INTERNAL: u8 = 3;

/// Parse arguments and run.
///
/// # Errors
/// Whatever the selected command failed with. The caller maps the error to an exit code.
pub async fn run() -> Result<()> {
    let cli = Cli::parse();
    dispatch(cli).await
}

/// Run an already-parsed command line. Used by tests.
///
/// # Errors
/// Whatever the selected command failed with.
pub async fn dispatch(cli: Cli) -> Result<()> {
    init_logging(cli.global.verbose);
    let format = Format::from_flag(cli.global.json);

    let config_path = match &cli.global.config {
        Some(path) => path.clone(),
        None => context::Paths::resolve(&Config::default())?.config_file,
    };
    let config = Config::load(&config_path)?;
    let profile = cli
        .global
        .profile
        .clone()
        .unwrap_or_else(|| config.profile.clone());
    context::validate_profile_name(&profile)?;
    let ctx = Context::new(config).context("cannot initialise")?;

    match cli.command {
        Command::Search { query, channel } => {
            commands::search::run(&ctx, &query, channel.as_deref(), format)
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
        Command::Install { package, dry_run } => {
            commands::install::run(
                &ctx,
                Some(&package),
                &profile,
                commands::install::Mode::Install,
                dry_run,
                format,
            )
            .await
        }
        Command::Upgrade { package, dry_run } => {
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
        Command::Remove { packages, dry_run } => {
            commands::remove::run(&ctx, &packages, &profile, dry_run, format).await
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
        Command::Doctor => commands::doctor::run(&ctx, &profile, format)
            .await
            .map(|_report| ()),
        Command::Repo { action } => match action {
            RepoCommand::List => commands::repo::list(&ctx, format),
            RepoCommand::Add {
                id,
                url,
                kind,
                channels,
                keyids,
            } => commands::repo::add(&ctx, &id, &url, &kind, &channels, &keyids, format),
            RepoCommand::Remove { id } => commands::repo::remove(&ctx, &id, format),
        },
        Command::Deps { package } => commands::deps::run(&ctx, &package, format),
        Command::Profile { action } => match action {
            ProfileCommand::List => commands::profile::list(&ctx, format).await,
            ProfileCommand::Show { name } => {
                context::validate_profile_name(&name)?;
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
    EXIT_INTERNAL
}
