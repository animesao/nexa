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
    about = "An independent package manager for Linux, across distributions",
    long_about = "Nexa installs software described by a declarative package format into user \
                  profiles, with generations, history and rollback. It reuses the Nix store and \
                  binary caches where Nix is available, and drives the distribution's own package \
                  manager through capability-declaring adapters where it is not. It never \
                  modifies your system configuration on its own.",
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

    /// Rank the candidates several sources offer for a query, and explain the choice.
    ///
    /// This asks every enabled source and reports what each one offered, which lost, and why. It
    /// **installs nothing**: RFC-012 puts planning and execution in a later stage, and no flag on
    /// this command reaches them.
    ///
    /// `nexa search` is unchanged and still reads only the configured registry; this is the
    /// cross-source question, which is why it has its own name.
    Resolve {
        /// What to look for.
        query: String,
        /// Sort candidates from this source first. May be repeated.
        #[arg(long = "prefer", value_name = "SOURCE")]
        prefer: Vec<String>,
        /// Ask only these sources, by id (`nixpkgs`, `aur`, `github`). May be repeated.
        ///
        /// Without it every enabled source is asked, including ones that reach the network.
        #[arg(long = "source", value_name = "SOURCE")]
        only: Vec<String>,
        /// Offer candidates whose compatibility could not be confirmed, with the doubt recorded.
        #[arg(long)]
        allow_unknown_compatibility: bool,
        /// Offer candidates from untrusted sources, marking each as needing consent.
        #[arg(long)]
        allow_untrusted: bool,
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
    ///
    /// A package whose manifest offers a `native`, `flatpak` or `snap` variant is installed by
    /// that manager, after the plan is shown; anything else goes through the Nix path.
    Install {
        /// Package id.
        package: String,
        /// Show the plan without building or installing.
        #[arg(long)]
        dry_run: bool,
        /// Use only this backend. A package that cannot be installed that way is refused, never
        /// silently installed some other way.
        #[arg(long, value_name = "BACKEND")]
        backend: Option<String>,
        /// Use only this variant, by name.
        #[arg(long, value_name = "VARIANT")]
        variant: Option<String>,
    },

    /// Remove packages from the profile.
    Remove {
        /// Package ids.
        #[arg(required = true)]
        packages: Vec<String>,
        /// Show the plan without removing anything.
        #[arg(long)]
        dry_run: bool,
        /// Use only this backend.
        #[arg(long, value_name = "BACKEND")]
        backend: Option<String>,
        /// Use only this variant, by name.
        #[arg(long, value_name = "VARIANT")]
        variant: Option<String>,
        /// Remove a package Nexa did not install. Without it, a package owned by the user's own
        /// manager is left alone and the reason is printed.
        #[arg(long)]
        take_over: bool,
    },

    /// Upgrade a package, or everything installed.
    Upgrade {
        /// Package id; omit to upgrade everything in the profile.
        package: Option<String>,
        /// Show the plan without building or installing.
        #[arg(long)]
        dry_run: bool,
        /// Use only this backend.
        #[arg(long, value_name = "BACKEND")]
        backend: Option<String>,
        /// Use only this variant, by name.
        #[arg(long, value_name = "VARIANT")]
        variant: Option<String>,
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

    /// Refresh package metadata: Nexa's repositories and each manager's, and nothing else.
    ///
    /// Not an upgrade. `nexa upgrade` changes installed packages; this only asks the sources what
    /// they now offer, and reports each source separately.
    Update {
        /// Refresh only this backend's metadata.
        #[arg(long, value_name = "BACKEND")]
        backend: Option<String>,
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

    /// Validate, build, sign and publish a package into a repository.
    Publish {
        /// What to do.
        #[command(subcommand)]
        action: PublishCommand,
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

    /// Report the distribution, architecture, libc, init system and privileges of this machine.
    Platform {
        /// What to show; the default is the full report.
        #[command(subcommand)]
        action: Option<PlatformCommand>,
    },

    /// Inspect the package backends available on this machine.
    Backend {
        /// What to do.
        #[command(subcommand)]
        action: Option<BackendCommand>,
    },

    /// Inspect the sources Nexa can install from, and what each can do.
    ///
    /// A source is where software comes from: the distribution's own packages, Nixpkgs, the AUR, a
    /// Nexa catalogue, a GitHub repository. They are not all package managers, which is why this is
    /// a separate list from `nexa backend`.
    Source {
        /// What to do.
        #[command(subcommand)]
        action: Option<SourceCommand>,
    },
}

/// `nexa source ...`.
#[derive(Debug, Subcommand)]
pub enum SourceCommand {
    /// Every source this build knows, whether it is usable here, and what it can do.
    List,
    /// Details of one source: its capabilities, and the ones it does not have.
    Info {
        /// Source id (`nixpkgs`, `aur`, `github`).
        id: String,
    },
    /// Search every source that claims it, reporting each source separately.
    Search {
        /// Words to match.
        query: String,
    },
}

/// `nexa platform ...`.
#[derive(Debug, Subcommand)]
pub enum PlatformCommand {
    /// The full platform report (the same as `nexa platform`).
    Detect,
    /// Package backends found, and whether each is usable.
    Backends,
    /// Capabilities of each usable backend.
    Capabilities,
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

/// `nexa publish ...`.
///
/// The `publish` group is spelled `nexa publish <verb>`: the verb is required because "publish"
/// names both the group and one of its steps, and a bare `nexa publish package.toml` would make it
/// ambiguous which one was meant.
///
/// Every command names a manifest. The repository and the keys are given by flags (or their
/// environment defaults), because a publisher is an operator with an explicit configuration, not
/// a user following their personal `config.toml`.
#[derive(Debug, Subcommand)]
pub enum PublishCommand {
    /// Check a manifest against the format and every publication requirement.
    Validate {
        /// `package.toml` to check.
        manifest: std::path::PathBuf,
    },
    /// Show what a manifest describes, and whether it could be published right now.
    Inspect {
        /// `package.toml` to show.
        manifest: std::path::PathBuf,
        /// Repository tree to compare against.
        #[arg(long, value_name = "DIR")]
        repository: Option<std::path::PathBuf>,
    },
    /// Build the package with the configured backend and record what was built.
    Build {
        /// `package.toml` to build.
        manifest: std::path::PathBuf,
        /// Where to write the build record.
        #[arg(long, value_name = "PATH")]
        record: Option<std::path::PathBuf>,
        /// Build without using binary caches (`--option substitute false`).
        #[arg(long)]
        no_substitute: bool,
    },
    /// Assemble the publication: the files that would be written, and their digests.
    Package {
        /// `package.toml` to package.
        manifest: std::path::PathBuf,
        /// Where the build record lives.
        #[arg(long, value_name = "PATH")]
        record: Option<std::path::PathBuf>,
        /// Directory to write the assembled files into.
        #[arg(long, value_name = "DIR")]
        output: std::path::PathBuf,
    },
    /// Sign a repository's metadata with the keys provided.
    Sign {
        /// Repository tree whose `metadata/` should be signed.
        #[arg(long, value_name = "DIR")]
        repository: std::path::PathBuf,
        /// Directory holding `root.key`, `targets.key`, `snapshot.key` and `timestamp.key`.
        #[arg(long, value_name = "DIR")]
        keys: std::path::PathBuf,
    },
    /// Publish a built package into a repository.
    #[command(name = "publish")]
    Publish {
        /// `package.toml` to publish.
        manifest: std::path::PathBuf,
        /// Repository tree to write into.
        #[arg(long, value_name = "DIR")]
        repository: std::path::PathBuf,
        /// Channel to publish to; defaults to the channel the manifest asks for.
        #[arg(long, value_name = "CHANNEL")]
        channel: Option<String>,
        /// Directory holding the signing keys.
        #[arg(long, value_name = "DIR")]
        keys: std::path::PathBuf,
        /// Where the build record lives.
        #[arg(long, value_name = "PATH")]
        record: Option<std::path::PathBuf>,
        /// Show what would happen, and change nothing.
        #[arg(long)]
        dry_run: bool,
        /// Identifies the publisher in `publication.json`.
        #[arg(long, value_name = "WHO", default_value = "nexa")]
        published_by: String,
    },
    /// Report the publication state of a package version.
    Status {
        /// `package.toml` to look up.
        manifest: std::path::PathBuf,
        /// Repository tree to read.
        #[arg(long, value_name = "DIR")]
        repository: std::path::PathBuf,
        /// Where the build record lives.
        #[arg(long, value_name = "PATH")]
        record: Option<std::path::PathBuf>,
    },
    /// Create an empty repository tree, ready for its first publication.
    Init {
        /// Directory to create the repository in.
        #[arg(value_name = "DIR")]
        repository: std::path::PathBuf,
        /// Repository id.
        #[arg(long, value_name = "ID")]
        id: String,
        /// Human name.
        #[arg(long, value_name = "NAME")]
        name: String,
        /// official, community or local.
        #[arg(long, default_value = "local")]
        kind: String,
        /// Base URL clients will fetch it from.
        #[arg(long, value_name = "URL")]
        base_url: String,
        /// Channels to serve (repeatable).
        #[arg(long = "channel", value_name = "CHANNEL")]
        channels: Vec<String>,
        /// Generate a key set in this directory, for a *test* repository. Real root keys belong
        /// offline and are never generated by a command.
        #[arg(long, value_name = "DIR")]
        generate_test_keys: Option<std::path::PathBuf>,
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

/// `nexa backend ...`.
#[derive(Debug, Subcommand)]
pub enum BackendCommand {
    /// Every backend Nexa knows, whether or not it is usable here.
    List,
    /// Details of one backend: tools, versions and capabilities.
    Info {
        /// Backend name (`apt`, `dnf`, `pacman`, `zypper`, `apk`, `xbps`, `portage`, `nix`,
        /// `flatpak`, `snap`, `appimage`).
        name: String,
    },
    /// Ask each usable backend's own health check.
    Doctor {
        /// One backend, or every usable one.
        backend: Option<String>,
    },
    /// Discard the record of an interrupted operation, once its outcome has been checked.
    ///
    /// Nexa writes a note before it asks a package manager to change anything and removes it when
    /// the manager exits. A note that is still there means the process died mid-change; delete it
    /// with this command after `nexa verify` has told you what actually happened.
    Forget {
        /// The identifier `nexa doctor` printed.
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
