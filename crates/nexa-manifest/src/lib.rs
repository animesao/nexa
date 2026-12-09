//! Nexa Package Manifest: parsing, validation and versioning of `package.toml`.
//!
//! The manifest is Nexa's contract with package authors. It is parsed into strongly typed
//! structures, validated against a set of invariants (identity, pinning, compatibility,
//! licences) and then either rejected with actionable diagnostics or returned.
//!
//! ```
//! # use nexa_manifest::Manifest;
//! let toml = r#"
//! schema = 1
//! [package]
//! id = "hello"
//! name = "Hello"
//! version = "1.0.0"
//! description = "A tiny program."
//! license = "MIT"
//! [compatibility]
//! systems = ["x86_64-linux"]
//! [repository]
//! channel = "stable"
//! [build]
//! flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
//! attribute = "hello"
//! [metadata]
//! maintainer = "Nexa Test"
//! "#;
//! let manifest = Manifest::from_toml_str(toml).expect("valid manifest");
//! assert_eq!(manifest.package.id.as_str(), "hello");
//! ```

#![deny(missing_docs)]
#![forbid(unsafe_code)]

mod diagnostic;
mod error;
mod flake_ref;
mod id;
mod license;
mod manifest;
mod schema;
mod validate;
mod variants;

pub use diagnostic::{Diagnostic, DiagnosticCode, Severity};
pub use error::ManifestError;
// `FlakeRefError` is returned by `FlakeRef::parse`, so it has to be nameable by a caller: a public
// function whose error type cannot be written down is not usable API. It was `pub` inside a private
// module, which meant `nexa_manifest::FlakeRefError` did not exist and the doc link to it did not
// resolve. Caught by `cargo doc -D warnings`, which is now part of CI.
pub use flake_ref::{FULL_REVISION_LEN, FlakeRef, FlakeRefError};
pub use id::{PackageId, PackageIdError};
pub use license::{License, LicenseFamily};
pub use manifest::{
    Build, Category, Channel, Compatibility, Dependency, DependencyKind, Manifest, ManifestV2,
    Metadata, Package, RepositorySection, Source, SourceKind, SourceKindV2, Variant,
    VariantConstraints, VariantSource,
};
pub use schema::{SUPPORTED_SCHEMA, SchemaVersion};
pub use validate::{ValidationOutcome, validate};
pub use variants::{NATIVE_BACKENDS, to_schema_1, validate_variants};

/// Canonical file name of a Nexa package manifest.
pub const MANIFEST_FILE_NAME: &str = "package.toml";
