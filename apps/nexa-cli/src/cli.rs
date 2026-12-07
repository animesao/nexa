//! Argument definitions.
//!
//! Every command here exists because its library support exists. There are no placeholder
//! commands: an unimplemented feature is absent rather than broken.

use clap::{Args, Parser, Subcommand};

/// The Nexa package manager.
#[derive(Debug, Parser)]
#[command(
    name = "nexa",
    version,
    about = "An independent package manager for Linux, powered by Nix",
    long_about = "Nexa installs software described by a declarative package format into user \
                  profiles, with generations, history and rollback. It reuses the Nix store and \
                  binary caches, and never modifies your system configuration.",
    // `info` has a `--version` of its own, meaning "this package version", so the automatic
    // propagated flag is replaced by the single global one declared on `Cli`.
    disable_version_flag = true
)]
pub struct Cli {
    /// Use a specific configuration file instead of the XDG default.
    #[command(flatten)]
    pub global: Global,

    /// Print the Nexa version.
    #[arg(long, global = true, action = clap::ArgAction::Version)]
    pub version: bool,

    /// The subcommand to run.
    #[command(subcommand)]
    pub command: Command,
}

/// Options accepted by every subcommand.
#[derive(Debug, Args)]
pub struct Global {
    /// Configuration file to read.
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<std::path::PathBuf>,

    /// Print machine-readable JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,

    /// Operate on this profile instead of the configured one.
    #[arg(long, global = true, value_name = "NAME")]
    pub profile: Option<String>,

    /// Increase log verbosity (repeatable).
    #[arg(long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
}

/// Subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Search the package source.
    Search {
        /// Words to match against ids and summaries.
        query: String,
        /// Restrict to one channel.
        #[arg(long)]
        channel: Option<String>,
    },

    /// Show a package's manifest.
    Info {
        /// Package id.
        package: String,
        /// Specific version, overriding the channel's latest.
        #[arg(long, value_name = "SEMVER")]
        version: Option<String>,
        /// Restrict to one channel.
        #[arg(long)]
        channel: Option<String>,
    },

    /// Install a package into the profile.
    Install {
        /// Package id.
        package: String,
        /// Show the plan without building or installing.
        #[arg(long)]
        dry_run: bool,
    },

    /// Remove packages from the profile.
    Remove {
        /// Package ids.
        #[arg(required = true)]
        packages: Vec<String>,
        /// Show the plan without removing anything.
        #[arg(long)]
        dry_run: bool,
    },

    /// Upgrade a package, or everything installed.
    Upgrade {
        /// Package id; omit to upgrade everything in the profile.
        package: Option<String>,
        /// Show the plan without building or installing.
        #[arg(long)]
        dry_run: bool,
    },

    /// List installed packages.
    List,

    /// Show recorded operations.
    History {
        /// How many operations to show.
        #[arg(long, default_value_t = 20)]
        limit: u32,
        /// Show one operation in detail, including its plan and items.
        #[arg(long, value_name = "ID")]
        show: Option<i64>,
    },

    /// Switch the profile to an earlier generation.
    Rollback {
        /// Generation to activate; omit for the previous one.
        #[arg(long, value_name = "N")]
        generation: Option<u64>,
    },

    /// Verify that installed store paths are intact.
    Verify,

    /// Garbage-collect store paths nothing references.
    Clean {
        /// Report what would be kept, delete nothing.
        #[arg(long)]
        dry_run: bool,
    },

    /// Diagnose the machine, the state store and the profile.
    Doctor,

    /// Manage registered repositories.
    Repo {
        /// What to do.
        #[command(subcommand)]
        action: RepoCommand,
    },

    /// Show the runtime dependency tree of a package.
    Deps {
        /// Package id.
        package: String,
    },

    /// Inspect profiles.
    Profile {
        /// What to do.
        #[command(subcommand)]
        action: ProfileCommand,
    },
}

/// `nexa repo ...`.
#[derive(Debug, Subcommand)]
pub enum RepoCommand {
    /// List registered repositories.
    List,
    /// Register a repository.
    Add {
        /// Repository id.
        id: String,
        /// Base URL (https, or file for a local mirror).
        url: String,
        /// official, community or local.
        #[arg(long, default_value = "community")]
        kind: String,
        /// Channels this repository serves.
        #[arg(long = "channel")]
        channels: Vec<String>,
        /// Trusted root key ids.
        #[arg(long = "key")]
        keyids: Vec<String>,
    },
    /// Remove a repository.
    Remove {
        /// Repository id.
        id: String,
    },
}

/// `nexa profile ...`.
#[derive(Debug, Subcommand)]
pub enum ProfileCommand {
    /// List profiles.
    List,
    /// Show one profile, including drift against the state store.
    Show {
        /// Profile name.
        name: String,
    },
}
