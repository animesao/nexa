//! The registry of sources this build can reach, built from configuration and the machine.
//!
//! One function, [`build`], decides which adapters exist. That is deliberate: `nexa source list`,
//! `nexa search` across sources and any future cross-source resolution all get their sources from
//! the same place, so a source cannot be listed and then be missing from a search.
//!
//! Nothing here claims a source the build cannot use. An adapter that needs `nix` is registered
//! whether or not Nix is installed - because [`nexa_source::Adapter::available`] answers that, and
//! the answer is more useful than the absence of a row - but an adapter whose *configuration* names
//! something Nexa has never heard of is not invented.

use std::sync::Arc;

use nexa_network::{FetchPolicy, HttpFetcher};
use nexa_source::Registry;
use nexa_source_aur::AurConfig;
use nexa_source_github::{GithubConfig, Machine, NexaToken};
use nexa_source_nix::NixSourceConfig;

use crate::config::Config;

/// Which sources to build.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    /// Include Nixpkgs.
    pub nixpkgs: bool,
    /// Include the AUR.
    pub aur: bool,
    /// Include GitHub Releases.
    pub github: bool,
}

impl Selection {
    /// Every source this build can construct.
    #[must_use]
    pub fn all() -> Self {
        Self {
            nixpkgs: true,
            aur: true,
            github: true,
        }
    }
}

/// Build the registry.
///
/// A catalogue from `repository.json` is not included here: reading one needs a network round trip
/// and a validated index, and building a registry must not block on the network. `nexa repo list`
/// reports configured repositories, and they are added to a registry by the command that needs them.
///
/// # Errors
/// When the HTTP client cannot be built, which is a TLS initialisation failure.
pub fn build(config: &Config, selection: &Selection) -> anyhow::Result<Registry> {
    let mut registry = Registry::new();
    let fetcher: Arc<dyn nexa_network::Fetcher> = Arc::new(
        HttpFetcher::new(FetchPolicy {
            user_agent: format!("nexa/{}", env!("CARGO_PKG_VERSION")),
            ..FetchPolicy::default()
        })
        .map_err(|error| anyhow::anyhow!("could not build the HTTP client: {error}"))?,
    );
    let runner: Arc<dyn nexa_source::Runner> = Arc::new(nexa_source::LiveRunner);
    // `Channel` has a canonical lowercase name; using it keeps `nexa source list` and a candidate's
    // channel from disagreeing about spelling.
    let channel_name = config.channel.as_str().to_string();

    if selection.nixpkgs {
        nexa_source_nix::register(
            &mut registry,
            runner,
            NixSourceConfig {
                channel: channel_name.clone(),
                // The same program the backend is configured to run. Before this, the adapter
                // spawned a bare `nix` whatever `[backend] nix_binary` said, so a machine with a
                // pinned path reported nixpkgs as unavailable while `nexa install` worked.
                binary: config.backend.nix_binary.clone(),
                ..NixSourceConfig::default()
            },
        );
    }
    if selection.aur {
        nexa_source_aur::register(
            &mut registry,
            fetcher.clone(),
            AurConfig {
                channel: channel_name.clone(),
                ..AurConfig::default()
            },
        );
    }
    if selection.github {
        // The managers present on this machine decide which system packages a release may offer
        // (a `.deb` only where apt exists), so they come from the platform report rather than from
        // the configured backend name.
        let managers = nexa_platform::Detector::live()
            .detect()
            .platform
            .managers
            .iter()
            .filter(|manager| manager.available())
            .map(|manager| manager.backend.as_str().to_string())
            .collect();
        nexa_source_github::register(
            &mut registry,
            fetcher,
            GithubConfig {
                token: NexaToken::from_env(),
                channel: channel_name,
                ..GithubConfig::default()
            },
            Machine::current(managers),
        );
    }
    Ok(registry)
}

/// A selection that includes only `nixpkgs`, for a test that must not touch the network.
#[must_use]
pub fn offline_selection() -> Selection {
    Selection {
        nixpkgs: true,
        aur: false,
        github: false,
    }
}

/// The selection a user gets when they name no source.
///
/// Every source this build can construct, unconditionally. There is deliberately no
/// distribution check here, and there is none anywhere else either: `AurSource::available` returns
/// `Ok(())` for every machine, so the AUR is registered, listed as available, and asked on a Debian
/// box as readily as on Arch. Its candidates are then filtered by compatibility and trust like any
/// other, and an install from it needs `--allow-untrusted`.
///
/// An earlier version of this comment claimed the Arch check lived in `AurSource::available`. It
/// does not. Recorded here rather than quietly corrected, because "the AUR is available everywhere"
/// is a real behaviour a reviewer should see stated.
#[must_use]
pub fn default_selection() -> Selection {
    Selection::all()
}
