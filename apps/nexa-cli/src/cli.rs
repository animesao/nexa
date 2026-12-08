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
    // The version flag is not propagated: `info` uses `--version` for "this package version",
    // and `nexa --version` still prints the Nexa version.
    propagate_version = false
)]
pub struct Cli {
    /// Use a specific configuration file instead of the XDG default.
    #[command(flatten)]
    pub global: Global,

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

    /// Fetch and verify repository metadata.
    Sync {
        /// Repositories to sync; omit with --all to sync every enabled one.
        repositories: Vec<String>,
        /// Sync every enabled repository.
        #[arg(long, conflicts_with = "repositories")]
        all: bool,
        /// Re-fetch even when the local copy is fresh.
        #[arg(long)]
        refresh: bool,
        /// Report what the local copy holds without using the network.
        #[arg(long)]
        offline: bool,
        /// Read an expired local copy instead of refusing it.
        #[arg(long)]
        allow_expired: bool,
    },

    /// Inspect and reconfigure the NixOS system this machine runs.
    System {
        /// What to do.
        #[command(subcommand)]
        action: SystemCommand,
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
        /// Root key fingerprint to pin (printed by the repository's operators, or by
        /// `nexa repo list --json` after a trusted sync). Repeat for a multi-key root.
        #[arg(long = "root-key", value_name = "FINGERPRINT")]
        root_fingerprints: Vec<String>,
        /// Accept this repository's first root without a pinned fingerprint.
        #[arg(long)]
        trust_on_first_use: bool,
    },
    /// Remove a repository.
    Remove {
        /// Repository id.
        id: String,
    },
}

/// `nexa system ...`.
#[derive(Debug, Subcommand)]
pub enum SystemCommand {
    /// Report whether this is a NixOS machine, which generation is active and what is declared.
    Status,
    /// Show the plan a rebuild would follow, without changing anything.
    Plan,
    /// List the real NixOS generations, newest first.
    Generations,
    /// Reconfigure the system from `configuration.nix`, after showing the plan.
    Rebuild {
        /// Build and activate for this boot only. The boot default is unchanged.
        #[arg(long, conflicts_with = "switch")]
        apply: bool,
        /// Build, activate, and make it the boot default.
        #[arg(long)]
        switch: bool,
    },
    /// Switch the system back to an earlier NixOS generation.
    Rollback {
        /// Generation to activate; omit for the previous one.
        #[arg(long, value_name = "N")]
        generation: Option<u64>,
        /// Actually switch; without it, only describe what would happen.
        #[arg(long)]
        apply: bool,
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
