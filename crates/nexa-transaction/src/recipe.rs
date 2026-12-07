//! Where a package's build recipe comes from.
//!
//! The resolver decides *what* to install; the transaction engine needs to know *how* each
//! package is built. That knowledge lives in the package manifest, and manifests live in a
//! repository. Both are behind this small trait so the engine can be tested against an
//! in-memory recipe source instead of a real repository tree.

use nexa_backend::DerivationSpec;
use nexa_manifest::Channel;

use crate::error::TransactionError;

/// Supplies the build recipe for a package id on a given system.
pub trait RecipeSource: Send + Sync {
    /// The derivation described by the package's manifest.
    ///
    /// `system` is the plan's target system, in the form the manifest's `[compatibility]`
    /// section uses (for example `x86_64-linux`).
    ///
    /// # Errors
    /// [`TransactionError::Recipe`] when the package has no usable manifest for that system.
    fn recipe(&self, id: &str, system: &str) -> Result<DerivationSpec, TransactionError>;
}

impl RecipeSource for nexa_repository::LocalRegistry {
    fn recipe(&self, id: &str, system: &str) -> Result<DerivationSpec, TransactionError> {
        // Channels are consulted in trust order, so a package published to `stable` wins over
        // the same package on `edge`. Resolution already picked a version; the build itself is
        // pinned by the manifest's flake revision, so a fallback here cannot silently change
        // what gets installed without changing the manifest that produced it.
        let mut chosen: Option<DerivationSpec> = None;
        for channel in Channel::ALL {
            let Ok((_, entry)) = self.resolve(id, *channel, system, false) else {
                continue;
            };
            let manifest = self.manifest(entry)?;
            chosen = Some(DerivationSpec {
                flake: manifest.build.flake.raw.clone(),
                attribute: manifest.build.attribute.clone(),
                locked_inputs: manifest.build.locked_inputs.clone(),
                drv_path: None,
            });
            break;
        }
        chosen.ok_or_else(|| TransactionError::Recipe {
            id: id.to_string(),
            detail: format!("no manifest for `{id}` supports `{system}`"),
        })
    }
}
