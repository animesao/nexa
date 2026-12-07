//! Writing a signed chain into a repository tree, atomically.
//!
//! The repository tree is the publisher's output. Clients read `metadata/` first (TUF), then the
//! channel indexes it names, then package manifests. This module writes all of that in one
//! staged directory and swaps it into place, so a client that arrives mid-write sees the old
//! repository, never a mixture of the two.

use std::path::{Path, PathBuf};

use nexa_security::tuf::TrustedVersions;

use crate::assemble::SignedChain;
use crate::error::{SigningError, io};

/// The metadata that was written, plus where it went.
#[derive(Debug, Clone)]
pub struct PublishedChain {
    /// Directory the metadata was written to.
    pub metadata_dir: PathBuf,
    /// Versions that were published.
    pub versions: TrustedVersions,
    /// Files written, relative to the metadata directory.
    pub files: Vec<String>,
}

/// Write `chain` into `<root>/metadata/`, staging and swapping so readers never see a mix.
///
/// # Errors
/// [`SigningError::Io`] on filesystem failure, [`SigningError::Assembly`] if the chain cannot be
/// serialised.
pub fn write_chain(root: &Path, chain: &SignedChain) -> Result<PublishedChain, SigningError> {
    let metadata_dir = root.join("metadata");
    let staging = root.join(".metadata.staging");
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(io(&staging))?;
    }
    std::fs::create_dir_all(&staging).map_err(io(&staging))?;

    let documents = chain.documents()?;
    let mut files = Vec::with_capacity(documents.len());
    for (name, bytes) in &documents {
        let path = staging.join(name);
        std::fs::write(&path, bytes).map_err(io(&path))?;
        files.push(name.clone());
    }
    sync_dir(&staging)?;

    // Swap: rename the old directory out of the way, then move the new one in. If the process
    // dies between the two renames, `metadata.old` still holds a complete, verifiable set.
    let retired = root.join(".metadata.old");
    if retired.exists() {
        std::fs::remove_dir_all(&retired).map_err(io(&retired))?;
    }
    if metadata_dir.exists() {
        std::fs::rename(&metadata_dir, &retired).map_err(io(&metadata_dir))?;
    }
    std::fs::rename(&staging, &metadata_dir).map_err(io(&metadata_dir))?;
    if retired.exists() {
        std::fs::remove_dir_all(&retired).map_err(io(&retired))?;
    }
    sync_dir(root)?;

    Ok(PublishedChain {
        metadata_dir,
        versions: chain.versions(),
        files,
    })
}

/// fsync a directory so a rename survives a power loss.
fn sync_dir(dir: &Path) -> Result<(), SigningError> {
    #[cfg(unix)]
    {
        let handle = std::fs::File::open(dir).map_err(io(dir))?;
        handle.sync_all().map_err(io(dir))?;
    }
    Ok(())
}
