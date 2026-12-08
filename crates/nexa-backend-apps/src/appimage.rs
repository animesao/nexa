//! AppImage: files Nexa owns, in the user's home, with a desktop entry.
//!
//! An AppImage is deliberately *not* treated as a system package. Nexa downloads it, checks its
//! digest (and refuses one without a declared digest), stores it under the XDG data directory,
//! records it in a small index, and creates or removes a `.desktop` file. Nothing here needs root,
//! and nothing here touches `/usr`.
//!
//! The integrity model is the manifest's: a variant declares `hash`, and Nexa verifies the bytes
//! it wrote against it. Signature checking is *not* claimed: AppImage signatures are optional and
//! embedded, and Nexa reports the artifact as "digest-verified" rather than "signed".

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use nexa_backend::BackendError;

/// One registered AppImage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    /// Nexa package id that provides it.
    pub package: String,
    /// Artifact URL it was fetched from.
    pub url: String,
    /// SRI digest that was verified.
    pub hash: String,
    /// Where the file lives.
    pub path: PathBuf,
    /// The desktop entry written for it.
    pub desktop_file: PathBuf,
    /// When it was registered (RFC 3339).
    pub registered: String,
    /// Whether a signature was seen and *not* verified by Nexa.
    pub signature_present: bool,
}

/// Where AppImages and their metadata live.
#[derive(Debug, Clone)]
pub struct Layout {
    /// `$XDG_DATA_HOME/nexa/appimages`
    pub data_dir: PathBuf,
    /// `$XDG_DATA_HOME/applications` (the desktop-entry directory)
    pub applications: PathBuf,
}

impl Layout {
    /// Resolve from XDG, falling back to `~/.local/share`.
    ///
    /// # Errors
    /// When neither `XDG_DATA_HOME` nor `HOME` is set: Nexa never writes to a relative path.
    pub fn resolve() -> Result<Self, BackendError> {
        let base = match std::env::var_os("XDG_DATA_HOME") {
            Some(dir) => PathBuf::from(dir),
            None => std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".local/share"))
                .ok_or_else(|| {
                    BackendError::Inconsistent(
                        "cannot determine a data directory: set HOME or XDG_DATA_HOME".into(),
                    )
                })?,
        };
        Ok(Self::at(base))
    }

    /// A layout rooted at an explicit data directory (tests).
    #[must_use]
    pub fn at(data_home: impl Into<PathBuf>) -> Self {
        let data_home = data_home.into();
        Self {
            data_dir: data_home.join("nexa/appimages"),
            applications: data_home.join("applications"),
        }
    }

    /// The index of registrations.
    #[must_use]
    pub fn index(&self) -> PathBuf {
        self.data_dir.join("index.json")
    }
}

/// The AppImage store.
#[derive(Debug, Clone)]
pub struct Store {
    layout: Layout,
}

impl Store {
    /// Build over a layout.
    #[must_use]
    pub fn new(layout: Layout) -> Self {
        Self { layout }
    }

    /// The layout in use.
    #[must_use]
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Every registration.
    ///
    /// # Errors
    /// An unreadable index, or one that is not valid JSON. An absent index is an empty list: that
    /// is the state of a fresh machine, not an error.
    pub fn list(&self) -> Result<Vec<Registration>, BackendError> {
        let path = self.layout.index();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Ok(Vec::new());
        };
        serde_json::from_str(&text).map_err(|error| BackendError::Parse {
            subject: "AppImage index".to_string(),
            detail: format!("{}: {error}", path.display()),
        })
    }

    /// Register a file that has already been written and verified.
    ///
    /// # Errors
    /// When the file does not exist, its digest does not match `hash`, or the index cannot be
    /// written.
    pub fn register(
        &self,
        package: &str,
        url: &str,
        hash: &str,
        file: &Path,
    ) -> Result<Registration, BackendError> {
        let actual = digest_of(file)?;
        if !hash_matches(hash, &actual) {
            return Err(BackendError::Inconsistent(format!(
                "AppImage for `{package}` has digest {actual}, but the manifest declared {hash}"
            )));
        }
        std::fs::create_dir_all(&self.layout.data_dir)
            .map_err(|error| BackendError::io(&self.layout.data_dir, error))?;
        let desktop_file = self.layout.applications.join(format!("{package}.desktop"));
        std::fs::create_dir_all(&self.layout.applications)
            .map_err(|error| BackendError::io(&self.layout.applications, error))?;
        let entry = desktop_entry(package, &file.to_string_lossy(), None);
        std::fs::write(&desktop_file, entry)
            .map_err(|error| BackendError::io(&desktop_file, error))?;
        let registration = Registration {
            package: package.to_string(),
            url: url.to_string(),
            hash: hash.to_string(),
            path: file.to_path_buf(),
            desktop_file,
            registered: chrono::Utc::now().to_rfc3339(),
            signature_present: false,
        };
        let mut all = self.list()?;
        all.retain(|item| item.package != package);
        all.push(registration.clone());
        self.write_index(&all)?;
        Ok(registration)
    }

    /// Remove a registration and its desktop entry.
    ///
    /// # Errors
    /// When the index cannot be read or written.
    pub fn unregister(&self, package: &str) -> Result<bool, BackendError> {
        let mut all = self.list()?;
        let before = all.len();
        all.retain(|item| item.package != package);
        if all.len() == before {
            return Ok(false);
        }
        // The desktop entry is removed; the AppImage file is left where the user can find it, and
        // the removal is reported, because deleting a user's file without a trace is worse.
        let desktop = self.layout.applications.join(format!("{package}.desktop"));
        let _ = std::fs::remove_file(&desktop);
        self.write_index(&all)?;
        Ok(true)
    }

    fn write_index(&self, all: &[Registration]) -> Result<(), BackendError> {
        std::fs::create_dir_all(&self.layout.data_dir)
            .map_err(|error| BackendError::io(&self.layout.data_dir, error))?;
        let path = self.layout.index();
        let text = serde_json::to_string_pretty(&all).map_err(|error| {
            BackendError::Inconsistent(format!("cannot serialise the AppImage index: {error}"))
        })?;
        // Written through a temporary file in the same directory, so an interrupted write cannot
        // leave a truncated index that loses every registration.
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text).map_err(|error| BackendError::io(&temporary, error))?;
        std::fs::rename(&temporary, &path).map_err(|error| BackendError::io(&path, error))
    }
}

/// The digest of a file, as `sha256-<base64>` (SRI) is compared after decoding.
///
/// # Errors
/// An unreadable file.
pub fn digest_of(path: &Path) -> Result<String, BackendError> {
    let bytes = std::fs::read(path).map_err(|error| BackendError::io(path, error))?;
    let digest = Sha256::digest(&bytes);
    Ok(format!("sha256-{}", base64(&digest)))
}

/// Whether a declared hash matches the computed digest.
///
/// Accepts SRI (`sha256-…`) and `sha256:<hex>`, and rejects anything else rather than guessing:
/// an unrecognised digest format must never be treated as a match.
#[must_use]
pub fn hash_matches(declared: &str, actual: &str) -> bool {
    if declared == actual {
        return true;
    }
    if let Some(hex) = declared.strip_prefix("sha256:") {
        let actual_hex = actual.strip_prefix("sha256-").and_then(|rest| {
            std::str::from_utf8(&decode_base64(rest).ok()?)
                .ok()
                .map(str::to_string)
        });
        return actual_hex
            .as_deref()
            .is_some_and(|computed| computed.eq_ignore_ascii_case(hex));
    }
    false
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk.first().copied().unwrap_or(0),
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let value = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(char::from(
            *ALPHABET
                .get(((value >> 18) & 0x3F) as usize)
                .unwrap_or(&b'A'),
        ));
        out.push(char::from(
            *ALPHABET
                .get(((value >> 12) & 0x3F) as usize)
                .unwrap_or(&b'A'),
        ));
        if chunk.len() > 1 {
            out.push(char::from(
                *ALPHABET
                    .get(((value >> 6) & 0x3F) as usize)
                    .unwrap_or(&b'A'),
            ));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(
                *ALPHABET.get((value & 0x3F) as usize).unwrap_or(&b'A'),
            ));
        } else {
            out.push('=');
        }
    }
    out
}

fn decode_base64(text: &str) -> Result<Vec<u8>, ()> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        if byte == b'=' {
            break;
        }
        let value = ALPHABET
            .iter()
            .position(|candidate| *candidate == byte)
            .ok_or(())? as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

/// A `.desktop` file for an AppImage.
#[must_use]
pub fn desktop_entry(package: &str, exec: &str, name: Option<&str>) -> String {
    let name = name.unwrap_or(package);
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec=\"{exec}\" %U\nTerminal=false\n\
         Categories=Utility;\nX-Nexa-Managed=true\n"
    )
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

    #[test]
    fn base64_round_trips_the_known_vectors() {
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), expected, "{input}");
            assert_eq!(decode_base64(expected).unwrap(), input.as_bytes());
        }
    }

    #[test]
    fn the_sha256_of_the_empty_file_is_the_documented_value() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("empty");
        std::fs::write(&file, "").unwrap();
        assert_eq!(
            digest_of(&file).unwrap(),
            "sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="
        );
    }

    #[test]
    fn a_declared_hash_matches_only_when_it_really_does() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("artifact");
        std::fs::write(&file, b"hello nexaa").unwrap();
        let digest = digest_of(&file).unwrap();
        assert!(hash_matches(&digest, &digest));
        assert!(!hash_matches(
            "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            &digest
        ));
        // An unrecognised format is never a match.
        assert!(!hash_matches("md5:abc", &digest));
        assert!(!hash_matches("", &digest));
    }

    #[test]
    fn registering_writes_an_index_and_a_desktop_entry() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Layout::at(dir.path()));
        let file = dir.path().join("app.AppImage");
        std::fs::write(&file, b"binary").unwrap();
        let digest = digest_of(&file).unwrap();
        let registration = store
            .register("my-app", "https://example.org/my.AppImage", &digest, &file)
            .unwrap();
        assert!(registration.desktop_file.exists());
        let entry = std::fs::read_to_string(&registration.desktop_file).unwrap();
        assert!(entry.contains("X-Nexa-Managed=true"), "{entry}");
        assert_eq!(store.list().unwrap().len(), 1);
    }

    #[test]
    fn registering_with_a_wrong_digest_refuses_and_leaves_no_index() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Layout::at(dir.path()));
        let file = dir.path().join("app.AppImage");
        std::fs::write(&file, b"binary").unwrap();
        let error = store
            .register(
                "my-app",
                "https://example.org/my.AppImage",
                "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                &file,
            )
            .unwrap_err();
        assert!(error.to_string().contains("but the manifest declared"));
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn registering_twice_replaces_rather_than_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Layout::at(dir.path()));
        let file = dir.path().join("app.AppImage");
        std::fs::write(&file, b"binary").unwrap();
        let digest = digest_of(&file).unwrap();
        store
            .register("my-app", "https://x/y", &digest, &file)
            .unwrap();
        store
            .register("my-app", "https://x/y", &digest, &file)
            .unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
    }

    #[test]
    fn unregistering_removes_the_entry_and_the_desktop_file_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Layout::at(dir.path()));
        let file = dir.path().join("app.AppImage");
        std::fs::write(&file, b"binary").unwrap();
        let digest = digest_of(&file).unwrap();
        let registration = store
            .register("my-app", "https://x/y", &digest, &file)
            .unwrap();
        assert!(store.unregister("my-app").unwrap());
        assert!(store.list().unwrap().is_empty());
        assert!(!registration.desktop_file.exists());
        // The artifact is the user's file; it stays.
        assert!(file.exists());
        // And unregistering something absent is not an error, just `false`.
        assert!(!store.unregister("my-app").unwrap());
    }

    #[test]
    fn a_corrupt_index_is_reported_rather_than_silently_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Layout::at(dir.path()));
        std::fs::create_dir_all(dir.path().join("nexa/appimages")).unwrap();
        std::fs::write(store.layout().index(), "{not json").unwrap();
        let error = store.list().unwrap_err();
        assert!(error.to_string().contains("AppImage index"));
    }

    #[test]
    fn a_desktop_entry_quotes_the_executable_path() {
        let entry = desktop_entry(
            "app",
            "/home/u/.local/share/nexa/appimages/app.AppImage",
            None,
        );
        assert!(entry.contains("Exec=\"/home/u/.local/share/nexa/appimages/app.AppImage\" %U"));
    }
}
