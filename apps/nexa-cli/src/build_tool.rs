//! The `nexa-build` command line: the package author's loop.
//!
//! It is a second binary in this package, not a second implementation: `validate`, `build` and
//! `inspect` call the same functions as `nexa publish`, and `test` uses the transaction engine
//! with a throwaway profile. It never touches signing keys and never writes to a repository.

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};

use crate::commands::publish::ManifestSource;
use crate::config::{Config, PathsConfig};
use crate::context::Context;
use crate::output::Format;

/// The `nexa-build` command.
#[derive(Debug, Parser)]
#[command(
    name = "nexa-build",
    version,
    about = "Build and check a Nexa package from its checkout",
    long_about = "The author's loop: create a manifest, validate it, build it, inspect the build, \
                  and test install/remove in a throwaway profile. It never holds signing keys and \
                  never writes to a repository."
)]
pub struct BuildCli {
    /// Options accepted by every subcommand.
    #[command(flatten)]
    pub global: BuildGlobal,
    /// The subcommand to run.
    #[command(subcommand)]
    pub command: BuildCommand,
}

/// Options accepted by every `nexa-build` subcommand.
#[derive(Debug, Args)]
pub struct BuildGlobal {
    /// Emit machine-readable JSON.
    #[arg(long, global = true)]
    pub json: bool,
    /// Increase log verbosity.
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
}

/// Subcommands.
#[derive(Debug, Subcommand)]
pub enum BuildCommand {
    /// Create `package.toml` and a pinned `flake.nix` in a new directory.
    Init {
        /// Package id; also the default directory name.
        name: String,
        /// Directory to create; defaults to the package id.
        #[arg(long, value_name = "DIR")]
        directory: Option<PathBuf>,
    },
    /// Check a manifest against the format and every publication requirement.
    Validate {
        /// `package.toml` to check.
        #[arg(default_value = "package.toml")]
        manifest: PathBuf,
    },
    /// Build the package with the configured backend and record what was built.
    Build {
        /// `package.toml` to build.
        #[arg(default_value = "package.toml")]
        manifest: PathBuf,
        /// Build without using binary caches (`--option substitute false`).
        #[arg(long)]
        no_substitute: bool,
    },
    /// Show a manifest and the recorded build, including outputs and sizes.
    Inspect {
        /// `package.toml` to show.
        #[arg(default_value = "package.toml")]
        manifest: PathBuf,
    },
    /// Build, install into a throwaway profile, then remove it. Nothing from the package runs.
    Test {
        /// `package.toml` to test.
        #[arg(default_value = "package.toml")]
        manifest: PathBuf,
    },
}

/// Run an already-parsed `nexa-build` command line.
///
/// # Errors
/// Whatever the selected command failed with.
pub async fn dispatch(cli: BuildCli) -> Result<()> {
    // Verbosity is accepted for symmetry with `nexa`; tracing's default subscriber emits nothing
    // below warn without extra configuration, and this tool does not configure one.
    let _ = cli.global.verbose;
    let format = Format::from_flag(cli.global.json);
    match cli.command {
        BuildCommand::Init { name, directory } => {
            crate::commands::build::init(&name, directory.as_deref(), format)
        }
        BuildCommand::Validate { manifest } => crate::commands::publish::validate_cmd(
            &ManifestSource {
                manifest: &manifest,
                record: None,
            },
            format,
        ),
        BuildCommand::Inspect { manifest } => crate::commands::publish::inspect(
            &ManifestSource {
                manifest: &manifest,
                record: None,
            },
            None,
            format,
        ),
        BuildCommand::Build {
            manifest,
            no_substitute,
        } => {
            let ctx = build_context()?;
            crate::commands::publish::build(
                &ctx,
                &ManifestSource {
                    manifest: &manifest,
                    record: None,
                },
                no_substitute,
                format,
            )
            .await
        }
        BuildCommand::Test { manifest } => {
            let ctx = build_context()?;
            crate::commands::build::test_cmd(&ctx, &manifest, format).await
        }
    }
}

/// The same environment `nexa` uses, so `nexa-build build` and `nexa publish build` agree about
/// the backend, the timeout and the state directory.
fn build_context() -> Result<Context> {
    let config = Config::discover(None)?;
    let config_path = PathsConfig::default_config_file()?;
    Context::new(config, &config_path)
}
