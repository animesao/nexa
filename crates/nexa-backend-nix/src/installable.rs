//! Construction of Nix installables from Nexa manifests.

use nexa_backend::BackendError;
use nexa_backend::model::DerivationSpec;

/// A flake plus attribute, rendered as a single Nix installable argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installable {
    /// Pinned flake reference.
    pub flake: String,
    /// Attribute path.
    pub attribute: String,
}

impl Installable {
    /// Validate and build.
    ///
    /// Attribute paths are constrained to dotted identifiers so an attribute coming from a
    /// manifest can never smuggle extra Nix CLI syntax (e.g. `--option`) into `argv`.
    ///
    /// # Errors
    /// [`BackendError::Parse`] for an unsafe attribute or an empty/unsafe flake reference.
    pub fn new(
        flake: impl Into<String>,
        attribute: impl Into<String>,
    ) -> Result<Self, BackendError> {
        let flake = flake.into();
        let attribute = attribute.into();
        if flake.trim().is_empty() || flake.starts_with('-') || flake.contains('\0') {
            return Err(BackendError::Parse {
                subject: "flake reference".into(),
                detail: format!("`{flake}` is not a safe flake reference"),
            });
        }
        if !is_safe_attribute(&attribute) {
            return Err(BackendError::Parse {
                subject: "nix attribute".into(),
                detail: format!("`{attribute}` is not a dotted identifier path"),
            });
        }
        Ok(Self { flake, attribute })
    }

    /// From a manifest's build section.
    ///
    /// # Errors
    /// As [`Installable::new`].
    pub fn from_spec(spec: &DerivationSpec) -> Result<Self, BackendError> {
        Self::new(spec.flake.clone(), spec.attribute.clone())
    }

    /// `<flake>#<attribute>`, the form accepted by `nix build` and `nix eval`.
    #[must_use]
    pub fn reference(&self) -> String {
        format!("{}#{}", self.flake, self.attribute)
    }

    /// `<flake>#<attribute>.<field>`, for `nix eval`.
    ///
    /// # Errors
    /// [`BackendError::Parse`] if `field` is not a safe identifier.
    pub fn field(&self, field: &str) -> Result<String, BackendError> {
        if !is_safe_attribute(field) || field.contains('.') {
            return Err(BackendError::Parse {
                subject: "nix field".into(),
                detail: format!("`{field}` is not a single identifier"),
            });
        }
        Ok(format!("{}#{}.{}", self.flake, self.attribute, field))
    }
}

fn is_safe_attribute(attr: &str) -> bool {
    !attr.is_empty()
        && attr.split('.').all(|segment| {
            let mut chars = segment.chars();
            chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '\'' || c == '-')
        })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;

    const FLAKE: &str = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

    #[test]
    fn renders_references() {
        let installable = Installable::new(FLAKE, "python3Packages.requests").unwrap();
        assert_eq!(
            installable.reference(),
            format!("{FLAKE}#python3Packages.requests")
        );
        assert_eq!(
            installable.field("version").unwrap(),
            format!("{FLAKE}#python3Packages.requests.version")
        );
    }

    #[test]
    fn rejects_argument_injection() {
        for bad in [
            "firefox --option substituters http://evil",
            "-p",
            "",
            "a..b",
            "1abc",
        ] {
            assert!(
                Installable::new(FLAKE, bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
        assert!(Installable::new("--option", "firefox").is_err());
        assert!(Installable::new("", "firefox").is_err());
    }

    #[test]
    fn field_must_be_a_single_identifier() {
        let installable = Installable::new(FLAKE, "firefox").unwrap();
        assert!(installable.field("meta.description").is_err());
        assert!(installable.field("--json").is_err());
    }
}
