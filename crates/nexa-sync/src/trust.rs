//! The trust state a successful sync leaves behind, and how it survives a restart.
//!
//! Two things must outlive the process: the root metadata that was accepted as the root of trust,
//! and the highest metadata version seen in each role. The first is what makes the *next* update
//! authenticatable; the second is what makes a rollback detectable. Neither is authority — the
//! signed documents are — but losing them means re-establishing trust from scratch, which is a
//! security-relevant event and must not happen silently.

use chrono::{DateTime, Utc};

use nexa_repository::TrustRefusal;
use nexa_security::tuf::{RootPayload, TrustedVersions};
use nexa_state::RepositoryTrust;

use crate::error::SyncError;

/// Trust state, decoded from the state store.
#[derive(Debug, Clone, Default)]
pub struct TrustState {
    /// The accepted root payload, if a previous sync established trust.
    pub root: Option<RootPayload>,
    /// Highest versions previously verified.
    pub versions: TrustedVersions,
    /// Pinned root key fingerprints from the registration.
    pub pinned_fingerprints: Vec<String>,
    /// When the local copy was last refreshed.
    pub fetched_at: Option<DateTime<Utc>>,
    /// Whether the first root may be accepted without a pin.
    pub trust_on_first_use: bool,
}

impl TrustState {
    /// Decode the record the state store holds for a repository.
    ///
    /// A record whose stored root cannot be parsed is an error rather than a silent reset: the
    /// alternative would let a corrupted (or tampered-with) state file downgrade the client into
    /// first-use, which is exactly the state an attacker wants.
    ///
    /// # Errors
    /// [`SyncError::Record`] when the stored root or versions do not decode.
    pub fn decode(
        record: &RepositoryTrust,
        pinned_fingerprints: &[String],
    ) -> Result<Self, SyncError> {
        let root = match &record.trusted_root {
            Some(bytes) => Some(serde_json::from_slice::<RootPayload>(bytes).map_err(|e| {
                SyncError::Record {
                    path: std::path::PathBuf::from("<state:trusted_root>"),
                    detail: format!("the stored root metadata does not parse: {e}"),
                }
            })?),
            None => None,
        };
        let versions = match &record.versions {
            Some(text) => serde_json::from_str::<TrustedVersions>(text).map_err(|e| {
                SyncError::Record {
                    path: std::path::PathBuf::from("<state:versions>"),
                    detail: format!("the stored metadata versions do not parse: {e}"),
                }
            })?,
            None => TrustedVersions::default(),
        };
        let mut fingerprints = pinned_fingerprints.to_vec();
        for known in &record.root_fingerprints {
            if !fingerprints.iter().any(|f| f.eq_ignore_ascii_case(known)) {
                fingerprints.push(known.clone());
            }
        }
        Ok(Self {
            root,
            versions,
            pinned_fingerprints: fingerprints,
            fetched_at: record.metadata_fetched_at,
            trust_on_first_use: record.trust_on_first_use,
        })
    }

    /// Encode the state for storage.
    ///
    /// # Errors
    /// [`SyncError::Record`] when serialisation fails, which for these types cannot happen; the
    /// error is propagated rather than unwrapped.
    pub fn encode(&self) -> Result<RepositoryTrust, SyncError> {
        let trusted_root = match &self.root {
            Some(root) => Some(serde_json::to_vec(root).map_err(|e| SyncError::Record {
                path: std::path::PathBuf::from("<state:trusted_root>"),
                detail: e.to_string(),
            })?),
            None => None,
        };
        let versions = serde_json::to_string(&self.versions).map_err(|e| SyncError::Record {
            path: std::path::PathBuf::from("<state:versions>"),
            detail: e.to_string(),
        })?;
        Ok(RepositoryTrust {
            trusted_root,
            versions: Some(versions),
            metadata_fetched_at: self.fetched_at,
            root_fingerprints: self.pinned_fingerprints.clone(),
            trust_on_first_use: self.trust_on_first_use,
        })
    }

    /// Whether a root of trust is already established.
    #[must_use]
    pub fn is_established(&self) -> bool {
        self.root.is_some()
    }
}

/// The refusal to show when a first root arrives and nothing authorises it.
///
/// Kept as a free function so both the sync path and `nexa repo add` describe the situation the
/// same way.
///
/// # Errors
/// Propagates [`TrustRefusal`].
pub fn ensure_first_root(
    id: &str,
    refusal: TrustRefusal,
) -> Result<(), SyncError> {
    Err(SyncError::Untrusted {
        id: id.to_string(),
        source: refusal,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn round_trips_through_the_state_record() {
        let state = TrustState {
            versions: TrustedVersions {
                root: Some(2),
                timestamp: Some(5),
                snapshot: Some(4),
                targets: Some(3),
                last_update: Some(Utc::now()),
            },
            pinned_fingerprints: vec!["abc".into()],
            fetched_at: Some(Utc::now()),
            trust_on_first_use: true,
            ..TrustState::default()
        };
        let record = state.encode().unwrap();
        let decoded = TrustState::decode(&record, &[]).unwrap();
        assert_eq!(decoded.versions.targets, Some(3));
        assert_eq!(decoded.pinned_fingerprints, vec!["abc".to_string()]);
        assert!(decoded.trust_on_first_use);
        assert!(decoded.fetched_at.is_some());
    }

    #[test]
    fn a_corrupt_stored_root_is_an_error_not_a_reset() {
        let record = RepositoryTrust {
            trusted_root: Some(b"not json".to_vec()),
            versions: None,
            metadata_fetched_at: None,
            root_fingerprints: Vec::new(),
            trust_on_first_use: true,
        };
        assert!(matches!(
            TrustState::decode(&record, &[]),
            Err(SyncError::Record { .. })
        ));
    }

    #[test]
    fn a_corrupt_version_record_is_an_error() {
        let record = RepositoryTrust {
            trusted_root: None,
            versions: Some("{".into()),
            metadata_fetched_at: None,
            root_fingerprints: Vec::new(),
            trust_on_first_use: false,
        };
        assert!(TrustState::decode(&record, &[]).is_err());
    }

    #[test]
    fn registration_fingerprints_are_merged_with_recorded_ones() {
        let record = RepositoryTrust {
            trusted_root: None,
            versions: None,
            metadata_fetched_at: None,
            root_fingerprints: vec!["from-previous-sync".into()],
            trust_on_first_use: false,
        };
        let state = TrustState::decode(&record, &["from-config".into()]).unwrap();
        assert_eq!(
            state.pinned_fingerprints,
            vec!["from-config".to_string(), "from-previous-sync".to_string()]
        );
    }

    #[test]
    fn a_pin_is_not_duplicated() {
        let record = RepositoryTrust {
            trusted_root: None,
            versions: None,
            metadata_fetched_at: None,
            root_fingerprints: vec!["SAME".into()],
            trust_on_first_use: false,
        };
        let state = TrustState::decode(&record, &["same".into()]).unwrap();
        assert_eq!(state.pinned_fingerprints.len(), 1);
    }
}
