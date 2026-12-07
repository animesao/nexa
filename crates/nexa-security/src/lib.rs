//! Trust layer for Nexa: hashes, signatures, TUF metadata and archive safety.
//!
//! Design rules enforced here:
//! - No cryptographic primitive is implemented in this crate. Ed25519 comes from
//!   `ed25519-dalek`, SHA-256 from `sha2`, randomness from the operating system via
//!   `getrandom`.
//! - Verification failures are typed and never silently downgraded to warnings.
//! - Metadata freshness is checked on every use, because "signed" is not "current".
//!
//! ```
//! use nexa_security::hash::Digest;
//! let d = Digest::sha256(b"nexa");
//! assert!(d.verify_bytes(b"nexa").is_ok());
//! assert!(d.verify_bytes(b"other").is_err());
//! ```

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod archive;
pub mod error;
pub mod hash;
pub mod policy;
pub mod signing;
pub mod tuf;

pub use error::SecurityError;
