//! The producing half of Nexa's trust model: keys, metadata assembly, signing, rotation.
//!
//! The verification half lives in [`nexa_security`], and the split is deliberate: a client that
//! only installs packages never links the code that can mint a repository. This crate is linked
//! by `nexa-publish` and by tests, nothing else.
//!
//! What it owns:
//!
//! - key generation, storage and the permission rules that go with it ([`keys`]);
//! - assembling a targets → snapshot → timestamp chain and signing it in the only order that
//!   verifies ([`assemble`]);
//! - safe root rotation ([`rotate`]);
//! - writing a repository tree from a signed chain ([`repo`]).
//!
//! What it does *not* own: verification (that is [`nexa_security::tuf`]), the package build
//! pipeline (`nexa-publish-core`), or any decision about what to install.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod assemble;
pub mod error;
pub mod keys;
pub mod repo;
pub mod rotate;

pub use assemble::{ChainVersions, ExpiryPolicy, SignedChain, sign_chain, sign_root};
pub use error::SigningError;
pub use keys::{KeyFile, KeyPair, KeySet, PublicIdentity, keyid_for_hex};
pub use repo::{PublishedChain, write_chain};
pub use rotate::{RotationPlan, plan_rotation};

/// A short, stable description of a repository's trust root, for `doctor` and `sync` output.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TrustSummary {
    /// Repository id.
    pub repository: String,
    /// Root metadata version.
    pub root_version: u64,
    /// Root expiry, RFC 3339.
    pub root_expires: String,
    /// Key ids trusted for the root role.
    pub root_keyids: Vec<String>,
    /// Whether the root expires soon enough to need attention.
    pub renewal_due: bool,
}

/// Summarise a root payload for reporting.
#[must_use]
pub fn trust_summary(
    repository: &str,
    root: &nexa_security::tuf::RootPayload,
    now: chrono::DateTime<chrono::Utc>,
) -> TrustSummary {
    let renew_after = root.expires - chrono::Duration::days(30);
    TrustSummary {
        repository: repository.to_string(),
        root_version: root.version,
        root_expires: root.expires.to_rfc3339(),
        root_keyids: root
            .roles
            .get(&nexa_security::tuf::Role::Root)
            .map(|role| role.keyids.clone())
            .unwrap_or_default(),
        renewal_due: now >= renew_after,
    }
}
