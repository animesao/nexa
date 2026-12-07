//! Archive safety inspection.
//!
//! Nexa does not extract arbitrary archives into privileged locations. Before anything is
//! unpacked, the entry list is inspected and rejected if it contains:
//!
//! - absolute paths or any `..` component (path traversal),
//! - symlinks or hardlinks whose target escapes the extraction root,
//! - device nodes, FIFOs or sockets,
//! - setuid/setgid entries,
//! - more entries, or a larger expanded size, than policy allows.
//!
//! The inspection is separate from extraction so the same rules apply to tar, NAR and any
//! future format: a format handler produces [`Entry`] values, [`inspect`] judges them.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::SecurityError;

/// Hard limits applied to every inspected archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveLimits {
    /// Maximum number of entries.
    pub max_entries: u64,
    /// Maximum total expanded size in bytes.
    pub max_total_bytes: u64,
    /// Maximum size of a single entry in bytes.
    pub max_entry_bytes: u64,
    /// Maximum symlink chain depth Nexa will follow.
    pub max_symlink_hops: u8,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_entries: 200_000,
            max_total_bytes: 16 * 1024 * 1024 * 1024,
            max_entry_bytes: 8 * 1024 * 1024 * 1024,
            max_symlink_hops: 8,
        }
    }
}

/// The kind of a filesystem entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryKind {
    /// Regular file.
    File,
    /// Directory.
    Directory,
    /// Symbolic link with its target.
    Symlink(String),
    /// Hard link with its target.
    Hardlink(String),
    /// Character or block device.
    Device,
    /// Named pipe.
    Fifo,
    /// Unix socket.
    Socket,
}

/// One archive entry, as declared by the archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Path as written in the archive (may be `./`-prefixed and slash-separated).
    pub path: String,
    /// Declared size in bytes (0 for non-files).
    pub size: u64,
    /// Entry kind and, for links, the declared target.
    pub kind: EntryKind,
    /// Whether the setuid bit is set.
    pub setuid: bool,
    /// Whether the setgid bit is set.
    pub setgid: bool,
}

impl Entry {
    /// A regular file entry.
    #[must_use]
    pub fn file(path: impl Into<String>, size: u64) -> Self {
        Self {
            path: path.into(),
            size,
            kind: EntryKind::File,
            setuid: false,
            setgid: false,
        }
    }

    /// A directory entry.
    #[must_use]
    pub fn dir(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            size: 0,
            kind: EntryKind::Directory,
            setuid: false,
            setgid: false,
        }
    }

    /// A symlink entry.
    #[must_use]
    pub fn symlink(path: impl Into<String>, target: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            size: 0,
            kind: EntryKind::Symlink(target.into()),
            setuid: false,
            setgid: false,
        }
    }
}

/// Result of a successful inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    /// Entries that passed, with normalised relative paths.
    pub entries: Vec<Entry>,
    /// Total declared size.
    pub total_bytes: u64,
}

/// Normalise an archive path to a relative, traversal-free path.
///
/// Returns the normalised string form (slash separated) or an error naming the defect.
///
/// # Errors
/// [`SecurityError::UnsafeArchiveEntry`] for absolute paths, `..` components, empty names,
/// NUL bytes or Windows drive prefixes.
pub fn normalise_entry_path(raw: &str) -> Result<String, SecurityError> {
    let reject = |reason: &str| {
        Err(SecurityError::UnsafeArchiveEntry {
            path: raw.to_string(),
            reason: reason.into(),
        })
    };
    if raw.is_empty() {
        return reject("empty path");
    }
    if raw.contains('\0') {
        return reject("path contains a NUL byte");
    }
    if raw.contains('\\') {
        return reject("backslash separators are not allowed");
    }
    if raw.starts_with('/') {
        return reject("absolute path");
    }
    if raw.as_bytes().get(1) == Some(&b':') {
        return reject("drive-letter prefix");
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => continue,
            ".." => return reject("parent-directory component"),
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        return reject("path has no file component");
    }
    Ok(parts.join("/"))
}

/// Check that a link target cannot escape the extraction root.
///
/// A relative target is resolved against the link's parent directory; the resulting path must
/// stay inside the root. Absolute targets are only allowed when they point inside
/// `allowed_absolute_prefix` (used for store paths that legitimately link to other store
/// paths in the same store).
fn check_link_target(
    link_path: &str,
    target: &str,
    allowed_absolute_prefix: Option<&str>,
    max_hops: u8,
) -> Result<(), SecurityError> {
    let reject = |reason: &str| {
        Err(SecurityError::UnsafeArchiveEntry {
            path: link_path.to_string(),
            reason: reason.to_string(),
        })
    };
    if target.is_empty() || target.contains('\0') {
        return reject("link target is empty or contains NUL");
    }
    if target.starts_with('/') {
        let allowed = allowed_absolute_prefix
            .is_some_and(|prefix| target.starts_with(prefix) && !target.contains("/../"));
        return if allowed {
            Ok(())
        } else {
            reject("absolute symlink target outside the allowed prefix")
        };
    }
    let mut depth: i32 = link_path.split('/').count().saturating_sub(1) as i32;
    let mut hops = 0_u8;
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return reject("relative link target escapes the extraction root");
                }
            }
            _ => {
                hops = hops.saturating_add(1);
                if hops > max_hops {
                    return reject("link target is too deep");
                }
            }
        }
    }
    Ok(())
}

/// Inspect a list of entries against [`ArchiveLimits`].
///
/// # Errors
/// The first [`SecurityError::UnsafeArchiveEntry`] or [`SecurityError::LimitExceeded`].
pub fn inspect(
    entries: impl IntoIterator<Item = Entry>,
    limits: ArchiveLimits,
    allowed_absolute_prefix: Option<&str>,
) -> Result<Inspection, SecurityError> {
    let mut out = Vec::new();
    let mut total: u64 = 0;
    let mut seen: HashSet<String> = HashSet::new();

    for mut entry in entries {
        if out.len() as u64 >= limits.max_entries {
            return Err(SecurityError::LimitExceeded {
                what: "archive entry count",
                actual: out.len() as u64 + 1,
                limit: limits.max_entries,
            });
        }
        let normalised = normalise_entry_path(&entry.path)?;

        match &entry.kind {
            EntryKind::Device | EntryKind::Fifo | EntryKind::Socket => {
                return Err(SecurityError::UnsafeArchiveEntry {
                    path: normalised,
                    reason: "special files (device, fifo, socket) are not permitted".into(),
                });
            }
            EntryKind::Hardlink(target) => {
                let target = normalise_entry_path(target)?;
                if !seen.contains(&target) {
                    return Err(SecurityError::UnsafeArchiveEntry {
                        path: normalised,
                        reason: format!("hardlink target `{target}` is not an earlier entry"),
                    });
                }
            }
            EntryKind::Symlink(target) => {
                check_link_target(
                    &normalised,
                    target,
                    allowed_absolute_prefix,
                    limits.max_symlink_hops,
                )?;
            }
            EntryKind::File | EntryKind::Directory => {}
        }

        if entry.setuid || entry.setgid {
            return Err(SecurityError::UnsafeArchiveEntry {
                path: normalised,
                reason: "setuid/setgid bits are stripped by policy and rejected here".into(),
            });
        }
        if entry.size > limits.max_entry_bytes {
            return Err(SecurityError::LimitExceeded {
                what: "single archive entry size",
                actual: entry.size,
                limit: limits.max_entry_bytes,
            });
        }
        total = total.saturating_add(entry.size);
        if total > limits.max_total_bytes {
            return Err(SecurityError::LimitExceeded {
                what: "total archive size",
                actual: total,
                limit: limits.max_total_bytes,
            });
        }
        if !seen.insert(normalised.clone()) {
            return Err(SecurityError::UnsafeArchiveEntry {
                path: normalised,
                reason: "duplicate entry path".into(),
            });
        }

        entry.path = normalised;
        out.push(entry);
    }

    Ok(Inspection {
        entries: out,
        total_bytes: total,
    })
}

/// Join a validated relative entry path onto an extraction root, refusing to escape it.
///
/// This is the last line of defence before a write: even if a caller bypasses [`inspect`],
/// the joined path is proven to be inside `root`.
///
/// # Errors
/// [`SecurityError::UnsafeArchiveEntry`] if the result would not be under `root`.
pub fn join_within(root: &Path, relative: &str) -> Result<PathBuf, SecurityError> {
    let rel = normalise_entry_path(relative)?;
    let mut result = root.to_path_buf();
    for component in Path::new(&rel).components() {
        match component {
            Component::Normal(part) => result.push(part),
            _ => {
                return Err(SecurityError::UnsafeArchiveEntry {
                    path: rel,
                    reason: "unexpected path component".into(),
                });
            }
        }
    }
    if !result.starts_with(root) {
        return Err(SecurityError::UnsafeArchiveEntry {
            path: rel,
            reason: "resolved path escapes the extraction root".into(),
        });
    }
    Ok(result)
}

/// Inspect a tar archive on disk, streaming entries rather than loading them.
///
/// # Errors
/// [`SecurityError::MalformedArchive`] for unreadable archives, plus every rule from
/// [`inspect`].
pub fn inspect_tar(
    path: &Path,
    limits: ArchiveLimits,
    allowed_absolute_prefix: Option<&str>,
) -> Result<Inspection, SecurityError> {
    let file = std::fs::File::open(path)
        .map_err(|e| SecurityError::Metadata(format!("{}: {e}", path.display())))?;
    inspect_tar_reader(file, limits, allowed_absolute_prefix)
}

/// Inspect a tar archive from a reader.
///
/// # Errors
/// As [`inspect_tar`].
pub fn inspect_tar_reader(
    reader: impl std::io::Read,
    limits: ArchiveLimits,
    allowed_absolute_prefix: Option<&str>,
) -> Result<Inspection, SecurityError> {
    let mut archive = tar::Archive::new(reader);
    archive.set_overwrite(false);
    let raw_entries = archive
        .entries()
        .map_err(|e| SecurityError::MalformedArchive(e.to_string()))?;
    let mut entries = Vec::new();
    for raw in raw_entries {
        let raw = raw.map_err(|e| SecurityError::MalformedArchive(e.to_string()))?;
        if entries.len() as u64 >= limits.max_entries {
            return Err(SecurityError::LimitExceeded {
                what: "archive entry count",
                actual: limits.max_entries + 1,
                limit: limits.max_entries,
            });
        }
        entries.push(convert_tar_entry(&raw)?);
    }
    inspect(entries, limits, allowed_absolute_prefix)
}

fn convert_tar_entry<R: std::io::Read>(entry: &tar::Entry<R>) -> Result<Entry, SecurityError> {
    let header = entry.header();
    let path = entry
        .path()
        .map_err(|e| SecurityError::MalformedArchive(e.to_string()))?
        .to_string_lossy()
        .into_owned();
    let mode = header.mode().unwrap_or(0);
    let size = header.size().unwrap_or(0);
    let kind = match header.entry_type() {
        tar::EntryType::Regular | tar::EntryType::Continuous => EntryKind::File,
        tar::EntryType::Directory => EntryKind::Directory,
        tar::EntryType::Symlink => EntryKind::Symlink(
            header
                .link_name()
                .map_err(|e| SecurityError::MalformedArchive(e.to_string()))?
                .map_or_else(String::new, |p| p.to_string_lossy().into_owned()),
        ),
        tar::EntryType::Link => EntryKind::Hardlink(
            header
                .link_name()
                .map_err(|e| SecurityError::MalformedArchive(e.to_string()))?
                .map_or_else(String::new, |p| p.to_string_lossy().into_owned()),
        ),
        tar::EntryType::Char | tar::EntryType::Block => EntryKind::Device,
        tar::EntryType::Fifo => EntryKind::Fifo,
        other => {
            return Err(SecurityError::UnsafeArchiveEntry {
                path,
                reason: format!("unsupported tar entry type {other:?}"),
            });
        }
    };
    Ok(Entry {
        path,
        size,
        kind,
        setuid: mode & 0o4000 != 0,
        setgid: mode & 0o2000 != 0,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn normalises_ordinary_paths() {
        assert_eq!(normalise_entry_path("./bin/tool").unwrap(), "bin/tool");
        assert_eq!(normalise_entry_path("bin//tool").unwrap(), "bin/tool");
        assert_eq!(normalise_entry_path("bin/./tool").unwrap(), "bin/tool");
    }

    #[test]
    fn rejects_traversal_and_absolute_paths() {
        for bad in [
            "../etc/passwd",
            "bin/../../etc/shadow",
            "/etc/passwd",
            "C:/windows/system32",
            "bin\\tool",
            "",
            ".",
            "bin/\0tool",
        ] {
            assert!(
                normalise_entry_path(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn rejects_escaping_symlinks() {
        let entries = vec![Entry::symlink(
            "usr/lib/libfoo.so",
            "../../../../etc/shadow",
        )];
        let err = inspect(entries, ArchiveLimits::default(), None).unwrap_err();
        assert!(matches!(err, SecurityError::UnsafeArchiveEntry { .. }));
    }

    #[test]
    fn accepts_contained_relative_symlink() {
        let entries = vec![
            Entry::dir("usr/lib"),
            Entry::symlink("usr/lib/libfoo.so", "libfoo.so.1"),
            Entry::file("usr/lib/libfoo.so.1", 10),
        ];
        assert!(inspect(entries, ArchiveLimits::default(), None).is_ok());
    }

    #[test]
    fn allows_absolute_symlink_only_inside_allowed_prefix() {
        let inside = vec![Entry::symlink("bin/tool", "/nix/store/abc-tool/bin/tool")];
        assert!(inspect(inside, ArchiveLimits::default(), Some("/nix/store/")).is_ok());

        let outside = vec![Entry::symlink("bin/tool", "/etc/shadow")];
        assert!(inspect(outside, ArchiveLimits::default(), Some("/nix/store/")).is_err());
    }

    #[test]
    fn rejects_special_files_and_setuid() {
        let dev = vec![Entry {
            path: "dev/null".into(),
            size: 0,
            kind: EntryKind::Device,
            setuid: false,
            setgid: false,
        }];
        assert!(inspect(dev, ArchiveLimits::default(), None).is_err());

        let suid = vec![Entry {
            path: "bin/su".into(),
            size: 1,
            kind: EntryKind::File,
            setuid: true,
            setgid: false,
        }];
        assert!(inspect(suid, ArchiveLimits::default(), None).is_err());
    }

    #[test]
    fn rejects_duplicates_and_orphan_hardlinks() {
        let dup = vec![Entry::file("a", 1), Entry::file("a", 2)];
        assert!(inspect(dup, ArchiveLimits::default(), None).is_err());

        let orphan = vec![Entry {
            path: "b".into(),
            size: 0,
            kind: EntryKind::Hardlink("missing".into()),
            setuid: false,
            setgid: false,
        }];
        assert!(inspect(orphan, ArchiveLimits::default(), None).is_err());

        let ok = vec![
            Entry::file("a", 1),
            Entry {
                path: "b".into(),
                size: 0,
                kind: EntryKind::Hardlink("a".into()),
                setuid: false,
                setgid: false,
            },
        ];
        assert!(inspect(ok, ArchiveLimits::default(), None).is_ok());
    }

    #[test]
    fn enforces_limits() {
        let limits = ArchiveLimits {
            max_entries: 2,
            max_total_bytes: 10,
            ..ArchiveLimits::default()
        };
        let too_many = (0..3).map(|i| Entry::file(format!("f{i}"), 1));
        assert!(matches!(
            inspect(too_many, limits, None),
            Err(SecurityError::LimitExceeded { .. })
        ));

        let files = vec![Entry::file("a", 6), Entry::file("b", 6)];
        assert!(matches!(
            inspect(files, limits, None),
            Err(SecurityError::LimitExceeded { .. })
        ));
    }

    #[test]
    fn join_within_cannot_escape() {
        let root = Path::new("/tmp/nexa-extract");
        assert_eq!(
            join_within(root, "bin/tool").unwrap(),
            root.join("bin/tool")
        );
        assert!(join_within(root, "../escape").is_err());
        assert!(join_within(root, "/etc/passwd").is_err());
    }

    #[test]
    fn inspects_real_tar_archives() {
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("good.tar");

        let mut builder = tar::Builder::new(std::fs::File::create(&archive_path).unwrap());
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "bin/tool", &b"abc"[..])
            .unwrap();
        builder.finish().unwrap();

        let inspection = inspect_tar(&archive_path, ArchiveLimits::default(), None).unwrap();
        assert_eq!(inspection.entries.len(), 1);
        assert_eq!(inspection.total_bytes, 3);
    }

    #[test]
    fn rejects_tar_with_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("evil.tar");
        let mut builder = tar::Builder::new(std::fs::File::create(&archive_path).unwrap());
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o644);
        header.set_cksum();
        // `append_data` with an explicit traversal path; tar itself allows it.
        let appended = builder.append_data(&mut header, "../outside", &b"bad"[..]);
        if appended.is_ok() {
            builder.finish().unwrap();
            let result = inspect_tar(&archive_path, ArchiveLimits::default(), None);
            assert!(result.is_err(), "traversal archive must be rejected");
        }
    }
}
