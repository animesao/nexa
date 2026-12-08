//! Repository indexes, local registry and verified remote metadata.
//!
//! ```
//! # use nexa_repository::{ChannelIndex, RepositoryIndex};
//! let index = RepositoryIndex::parse(include_str!("../tests/fixtures/repository.json")).unwrap();
//! assert_eq!(index.id, "nexa-official");
//! ```

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod cache;
pub mod error;
pub mod index;
pub mod registry;
pub mod source;
pub mod trust;

#[doc(hidden)]
pub mod testing;

pub use cache::MetadataCache;
pub use error::RepositoryError;
pub use index::matches_query;
pub use index::{ChannelIndex, FORMAT_VERSION, PackageEntry, RepositoryIndex, RepositoryKind};
pub use registry::LocalRegistry;
pub use source::{RemoteRepository, RepositorySource, VerifiedMetadata};
pub use trust::{
    FirstUse, TrustRefusal, accept_first_root, root_fingerprint, root_key_fingerprints,
};
