//! Root rotation, planned before it is performed.
//!
//! A rotation is the single most dangerous operation in a repository's life. Done wrong, it
//! either bricks the repository (a threshold that can no longer be met) or hands it to whoever
//! holds the new key (if the old key does not also sign). This module therefore *plans* the
//! rotation and reports exactly what will happen, and the caller decides whether to proceed.
//!
//! Two supported plans:
//!
//! - **Same keys, new metadata** — re-sign root with a later expiry and a higher version. This is
//!   the routine operation, needed because root expiry is not "no expiry".
//! - **Key replacement** — swap one or more role keys. The new root must be signed by both the
//!   old and the new root keys; [`crate::assemble`] enforces the verifier's rule, and this module
//!   refuses a plan that would leave a role with fewer keys than its threshold.

use std::collections::BTreeMap;

use nexa_security::tuf::{Role, RootPayload};

use crate::error::SigningError;

/// What a rotation will change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RotationPlan {
    /// Root version before the rotation.
    pub from_version: u64,
    /// Root version after.
    pub to_version: u64,
    /// Expiry before.
    pub from_expiry: chrono::DateTime<chrono::Utc>,
    /// Expiry after.
    pub to_expiry: chrono::DateTime<chrono::Utc>,
    /// Roles whose keys change.
    pub changed_roles: Vec<Role>,
    /// The compromise this rotation revokes, if any.
    pub revokes: Vec<String>,
}

impl RotationPlan {
    /// Whether the plan only refreshes expiry.
    #[must_use]
    pub fn is_refresh_only(&self) -> bool {
        self.changed_roles.is_empty() && self.revokes.is_empty()
    }

    /// A one-line description for `--dry-run` output.
    #[must_use]
    pub fn describe(&self) -> String {
        if self.is_refresh_only() {
            return format!(
                "refresh root metadata: version {} → {}, expiry {} → {} (no key changes)",
                self.from_version, self.to_version, self.from_expiry, self.to_expiry
            );
        }
        format!(
            "rotate root: version {} → {}; keys replaced for {}; revokes {}",
            self.from_version,
            self.to_version,
            self.changed_roles
                .iter()
                .map(|role| role.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            if self.revokes.is_empty() {
                "nothing".to_string()
            } else {
                self.revokes.join(", ")
            }
        )
    }
}

/// Compute the plan for replacing `replacements` in `current`.
///
/// # Errors
/// [`SigningError::Invalid`] when a role would be left unable to meet its threshold, or when the
/// new root version does not advance.
pub fn plan_rotation(
    current: &RootPayload,
    replacements: &BTreeMap<Role, Vec<String>>,
    new_expiry: chrono::DateTime<chrono::Utc>,
) -> Result<RotationPlan, SigningError> {
    if new_expiry <= chrono::Utc::now() {
        return Err(SigningError::Invalid(
            "the new root would already be expired".into(),
        ));
    }
    let mut changed_roles = Vec::new();
    let mut revokes = Vec::new();
    for (role, new_keys) in replacements {
        let definition = current.roles.get(role).ok_or_else(|| {
            SigningError::Invalid(format!("root does not define the `{}` role", role.as_str()))
        })?;
        let threshold = usize::try_from(definition.threshold).unwrap_or(usize::MAX);
        if new_keys.len() < threshold {
            return Err(SigningError::Invalid(format!(
                "role `{}` would have {} key(s) but requires {threshold}; a rotation cannot \
                 lower a role below its threshold",
                role.as_str(),
                new_keys.len()
            )));
        }
        // A replacement that drops every old key still has to be signed by the old root keys,
        // which the signer enforces; recording the dropped ids makes the intent auditable.
        for old in &definition.keyids {
            if !new_keys.contains(old) {
                revokes.push(old.clone());
            }
        }
        changed_roles.push(*role);
    }
    if changed_roles.is_empty() {
        // A refresh still bumps the version: a client rejects a root whose version went
        // backwards, and an equal version is a no-op that would not extend the expiry.
        changed_roles = Vec::new();
    }
    Ok(RotationPlan {
        from_version: current.version,
        to_version: current.version + 1,
        from_expiry: current.expires,
        to_expiry: new_expiry,
        changed_roles,
        revokes,
    })
}
