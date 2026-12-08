//! Trust policy.
//!
//! Policy answers three questions before any metadata is trusted:
//! 1. Is this repository's root key set allowed to publish at all?
//! 2. Is this channel allowed to deliver packages to this machine?
//! 3. How old may metadata be before Nexa refuses to operate?

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use nexa_manifest::{License, LicenseFamily};

use crate::error::SecurityError;

/// Which channels may install which tiers of repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustPolicy {
    /// Channel prefixes the machine accepts (`stable` only by default).
    pub allowed_channels: BTreeSet<String>,
    /// Whether community (third-party) packages may be installed at all.
    pub allow_community: bool,
    /// Whether `unfree` packages may be installed.
    pub allow_unfree: bool,
    /// Maximum tolerated metadata age in seconds, beyond the signed expiry.
    pub max_metadata_age_secs: u64,
    /// Per-repository overrides.
    pub repositories: BTreeMap<String, RepositoryTrust>,
}

/// Additional constraints for one repository id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryTrust {
    /// Must the repository be signed by a key chain rooted in the built-in trust store?
    pub require_official_root: bool,
    /// Channels this repository may serve.
    pub channels: BTreeSet<String>,
}

impl Default for TrustPolicy {
    fn default() -> Self {
        Self {
            allowed_channels: std::iter::once("stable".to_string()).collect(),
            allow_community: false,
            allow_unfree: false,
            max_metadata_age_secs: 7 * 24 * 3600,
            repositories: BTreeMap::new(),
        }
    }
}

impl TrustPolicy {
    /// A policy that additionally accepts testing and edge channels.
    #[must_use]
    pub fn with_unstable_channels(mut self) -> Self {
        for channel in ["testing", "edge"] {
            self.allowed_channels.insert(channel.to_string());
        }
        self
    }

    /// A policy that accepts community packages from the given channels.
    #[must_use]
    pub fn with_community(mut self, channels: &[&str]) -> Self {
        self.allow_community = true;
        for channel in channels {
            self.allowed_channels.insert((*channel).to_string());
        }
        self
    }

    /// Check that a channel may be used.
    ///
    /// # Errors
    /// [`SecurityError::Policy`] when the channel is not allowed.
    pub fn check_channel(&self, channel: &str) -> Result<(), SecurityError> {
        if self.allowed_channels.contains(channel) {
            Ok(())
        } else {
            Err(SecurityError::Policy(format!(
                "channel `{channel}` is not trusted; allowed: {}",
                self.allowed_channels
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )))
        }
    }

    /// Check the age of verified metadata.
    ///
    /// # Errors
    /// [`SecurityError::Expired`] when metadata is older than the policy allows.
    pub fn check_age(
        &self,
        role: &str,
        fetched_at: chrono::DateTime<chrono::Utc>,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), SecurityError> {
        let age = now.signed_duration_since(fetched_at);
        let max =
            chrono::Duration::from_std(std::time::Duration::from_secs(self.max_metadata_age_secs))
                .unwrap_or(chrono::Duration::weeks(52));
        if age > max {
            return Err(SecurityError::Expired {
                role: format!("{role} (cached copy too old)"),
                expires: fetched_at + max,
            });
        }
        Ok(())
    }

    /// Check whether a package may be installed under this policy.
    ///
    /// `unfree` comes from the manifest's `[build]` section and `license` from `[package]`.
    /// A package is refused when it is marked unfree, or its licence is restricted (for
    /// example `Proprietary` or `LicenseRef-Nexa-Unfree`), and the policy does not allow
    /// unfree software. Refusing here - rather than filtering it out later - is what makes
    /// the refusal visible to the user instead of looking like a missing package.
    ///
    /// # Errors
    /// [`SecurityError::Policy`] when the package is not permitted.
    pub fn check_package(
        &self,
        id: &str,
        license: &License,
        unfree: bool,
    ) -> Result<(), SecurityError> {
        if self.allow_unfree {
            return Ok(());
        }
        if unfree {
            return Err(SecurityError::Policy(format!(
                "package `{id}` is marked unfree; set `allow_unfree = true` in the policy to permit it"
            )));
        }
        if license.family() == LicenseFamily::Restricted {
            return Err(SecurityError::Policy(format!(
                "package `{id}` has restricted licence `{license}`; set `allow_unfree = true` in the policy to permit it"
            )));
        }
        Ok(())
    }

    /// Check whether a community repository is trusted for a channel.
    ///
    /// # Errors
    /// [`SecurityError::Policy`] when community packages or the channel are disallowed.
    pub fn check_community(&self, channel: &str) -> Result<(), SecurityError> {
        if !self.allow_community {
            return Err(SecurityError::Policy(
                "community repositories are disabled; enable them explicitly or use an official repository"
                    .into(),
            ));
        }
        self.check_channel(channel)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use chrono::Utc;

    #[test]
    fn refuses_unfree_and_restricted_packages_by_default() {
        let policy = TrustPolicy::default();
        let mit = License::parse("MIT").unwrap();
        let gpl = License::parse("GPL-3.0-only").unwrap();
        let proprietary = License::parse("Proprietary").unwrap();

        assert!(policy.check_package("firefox", &mit, false).is_ok());
        assert!(policy.check_package("editor", &gpl, false).is_ok());
        assert!(
            policy
                .check_package("dropbox", &proprietary, false)
                .is_err()
        );
        assert!(policy.check_package("steam", &mit, true).is_err());

        let permissive = TrustPolicy {
            allow_unfree: true,
            ..TrustPolicy::default()
        };
        assert!(
            permissive
                .check_package("dropbox", &proprietary, false)
                .is_ok()
        );
        assert!(permissive.check_package("steam", &mit, true).is_ok());
    }

    #[test]
    fn default_policy_only_allows_stable() {
        let policy = TrustPolicy::default();
        assert!(policy.check_channel("stable").is_ok());
        assert!(policy.check_channel("edge").is_err());
    }

    #[test]
    fn community_is_disabled_by_default() {
        let policy = TrustPolicy::default();
        assert!(policy.check_community("stable").is_err());
        assert!(
            policy
                .with_community(&["stable"])
                .check_community("stable")
                .is_ok()
        );
    }

    #[test]
    fn stale_metadata_is_refused() {
        let policy = TrustPolicy {
            max_metadata_age_secs: 60,
            ..TrustPolicy::default()
        };
        let now = Utc::now();
        assert!(policy.check_age("targets", now, now).is_ok());
        assert!(
            policy
                .check_age("targets", now - chrono::Duration::hours(2), now)
                .is_err()
        );
    }
}
