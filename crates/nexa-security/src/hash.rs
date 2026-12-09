//! Content digests.
//!
//! Nexa speaks two digest formats because it interoperates with Nix:
//! - SRI (`sha256-<base64>`), used by `package.toml` and Nix;
//! - hex (`sha256:<hex>`), used by repository indexes for readability.
//!
//! Both normalise to [`Digest`], which always holds a SHA-256 value.

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::error::SecurityError;

/// A SHA-256 digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Digest([u8; 32]);

/// Default cap for hashing a single file (8 GiB) to bound memory/CPU misuse.
pub const DEFAULT_MAX_HASH_BYTES: u64 = 8 * 1024 * 1024 * 1024;

impl Digest {
    /// Hash an in-memory buffer.
    #[must_use]
    pub fn sha256(bytes: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        Self(hasher.finalize().into())
    }

    /// Hash a file, refusing anything larger than `max_bytes`.
    ///
    /// # Errors
    /// - [`SecurityError::Metadata`] when the file cannot be stat'ed or opened (both are reported
    ///   as metadata failures, because the caller's fix is the same: a path that is not readable),
    /// - [`SecurityError::LimitExceeded`] when the file is too large.
    pub fn of_file(path: impl AsRef<Path>, max_bytes: u64) -> Result<Self, SecurityError> {
        let path = path.as_ref();
        let meta = std::fs::metadata(path)
            .map_err(|e| SecurityError::Metadata(format!("{}: {e}", path.display())))?;
        if meta.len() > max_bytes {
            return Err(SecurityError::LimitExceeded {
                what: "file size for hashing",
                actual: meta.len(),
                limit: max_bytes,
            });
        }
        let file = std::fs::File::open(path)
            .map_err(|e| SecurityError::Metadata(format!("{}: {e}", path.display())))?;
        Self::of_reader(file, max_bytes, path)
    }

    /// Hash everything a reader yields, stopping if `max_bytes` is exceeded.
    ///
    /// # Errors
    /// Propagates I/O errors and enforces the cap on truncated/streamed inputs.
    pub fn of_reader(
        mut reader: impl Read,
        max_bytes: u64,
        subject: impl AsRef<Path>,
    ) -> Result<Self, SecurityError> {
        let mut hasher = Sha256::new();
        let mut buf = vec![0_u8; 64 * 1024];
        let mut total: u64 = 0;
        loop {
            let read = reader.read(&mut buf).map_err(|e| {
                SecurityError::Metadata(format!("{}: {e}", subject.as_ref().display()))
            })?;
            if read == 0 {
                break;
            }
            total += read as u64;
            if total > max_bytes {
                return Err(SecurityError::LimitExceeded {
                    what: "stream size for hashing",
                    actual: total,
                    limit: max_bytes,
                });
            }
            hasher.update(buf.get(..read).unwrap_or_default());
        }
        Ok(Self(hasher.finalize().into()))
    }

    /// Verify a buffer against this digest (constant-time comparison).
    ///
    /// # Errors
    /// Returns [`SecurityError::DigestMismatch`] when the content differs.
    pub fn verify_bytes(&self, bytes: &[u8]) -> Result<(), SecurityError> {
        self.verify(&Self::sha256(bytes))
    }

    /// Verify another digest.
    ///
    /// # Errors
    /// Returns [`SecurityError::DigestMismatch`] when the digests differ.
    pub fn verify(&self, actual: &Self) -> Result<(), SecurityError> {
        if constant_time_eq(&self.0, &actual.0) {
            Ok(())
        } else {
            Err(SecurityError::DigestMismatch {
                subject: "content".into(),
                expected: self.to_string(),
                actual: actual.to_string(),
            })
        }
    }

    /// Verify a file.
    ///
    /// # Errors
    /// Combines the errors of [`Digest::of_file`] and [`Digest::verify`].
    pub fn verify_file(&self, path: impl AsRef<Path>, max_bytes: u64) -> Result<(), SecurityError> {
        let path = path.as_ref();
        let actual = Self::of_file(path, max_bytes)?;
        if constant_time_eq(&self.0, &actual.0) {
            Ok(())
        } else {
            Err(SecurityError::DigestMismatch {
                subject: path.display().to_string(),
                expected: self.to_string(),
                actual: actual.to_string(),
            })
        }
    }

    /// Hex representation without prefix.
    #[must_use]
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    /// SRI representation (`sha256-<base64>`).
    #[must_use]
    pub fn to_sri(&self) -> String {
        format!("sha256-{}", base64_encode(&self.0))
    }

    /// Parse hex (`sha256:<hex>`), SRI (`sha256-<base64>`) or bare 64-char hex.
    ///
    /// # Errors
    /// Returns [`SecurityError::DigestSyntax`] or [`SecurityError::UnsupportedAlgorithm`].
    pub fn parse(raw: &str) -> Result<Self, SecurityError> {
        let raw = raw.trim();
        if let Some(rest) = raw.strip_prefix("sha256-") {
            return Self::from_base64(rest);
        }
        if let Some(rest) = raw.strip_prefix("sha256:") {
            return Self::from_hex(rest);
        }
        if let Some((algo, _)) = raw.split_once(':') {
            return Err(SecurityError::UnsupportedAlgorithm(algo.to_string()));
        }
        if raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Self::from_hex(raw);
        }
        Err(SecurityError::DigestSyntax(raw.to_string()))
    }

    fn from_hex(value: &str) -> Result<Self, SecurityError> {
        if value.len() != 64 {
            return Err(SecurityError::DigestSyntax(format!("sha256:{value}")));
        }
        let bytes =
            hex::decode(value).map_err(|_| SecurityError::DigestSyntax(value.to_string()))?;
        let array: [u8; 32] = bytes
            .try_into()
            .map_err(|_| SecurityError::DigestSyntax(value.to_string()))?;
        Ok(Self(array))
    }

    fn from_base64(value: &str) -> Result<Self, SecurityError> {
        let bytes = base64_decode(value)
            .ok_or_else(|| SecurityError::DigestSyntax(format!("sha256-{value}")))?;
        let array: [u8; 32] = bytes
            .try_into()
            .map_err(|_| SecurityError::DigestSyntax(value.to_string()))?;
        Ok(Self(array))
    }

    /// Raw bytes of the digest.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0_u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let mut buffer = [0_u8; 3];
        let slot = buffer.get_mut(..chunk.len()).unwrap_or(&mut []);
        slot.copy_from_slice(chunk);
        let n = (u32::from(buffer[0]) << 16) | (u32::from(buffer[1]) << 8) | u32::from(buffer[2]);
        let sextets = [(n >> 18) & 63, (n >> 12) & 63, (n >> 6) & 63, n & 63];
        for (index, sextet) in sextets.iter().enumerate() {
            if index <= chunk.len() {
                if let Some(symbol) = B64.get(*sextet as usize) {
                    out.push(char::from(*symbol));
                }
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut values = Vec::with_capacity(input.len());
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => continue,
            _ => return None,
        };
        values.push(value);
    }
    if values.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(values.len() * 3 / 4);
    for chunk in values.chunks(4) {
        let mut quad = [0_u8; 4];
        let slot = quad.get_mut(..chunk.len()).unwrap_or(&mut []);
        slot.copy_from_slice(chunk);
        let n = (u32::from(quad[0]) << 18)
            | (u32::from(quad[1]) << 12)
            | (u32::from(quad[2]) << 6)
            | u32::from(quad[3]);
        out.push((n >> 16 & 0xff) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8 & 0xff) as u8);
        }
        if chunk.len() > 3 {
            out.push((n & 0xff) as u8);
        }
    }
    Some(out)
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sha256:{}", hex::encode(self.0))
    }
}

impl std::str::FromStr for Digest {
    type Err = SecurityError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<String> for Digest {
    type Error = SecurityError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<Digest> for String {
    fn from(value: Digest) -> Self {
        value.to_string()
    }
}

/// Convenience: hash a path and return the [`PathBuf`] with its digest, for audit logs.
///
/// # Errors
/// Propagates [`Digest::of_file`] errors.
pub fn describe_file(
    path: impl AsRef<Path>,
    max_bytes: u64,
) -> Result<(PathBuf, Digest, u64), SecurityError> {
    let path = path.as_ref().to_path_buf();
    let size = std::fs::metadata(&path)
        .map_err(|e| SecurityError::Metadata(format!("{}: {e}", path.display())))?
        .len();
    let digest = Digest::of_file(&path, max_bytes)?;
    Ok((path, digest, size))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn known_sha256_vector() {
        // SHA-256 of "abc" is a well-known FIPS test vector.
        let d = Digest::sha256(b"abc");
        assert_eq!(
            d.to_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sri_round_trip() {
        let d = Digest::sha256(b"abc");
        let sri = d.to_sri();
        assert_eq!(Digest::parse(&sri).unwrap(), d);
        assert_eq!(Digest::parse(&d.to_string()).unwrap(), d);
        assert_eq!(Digest::parse(&d.to_hex()).unwrap(), d);
    }

    #[test]
    fn rejects_bad_digests() {
        assert!(Digest::parse("md5:deadbeef").is_err());
        assert!(Digest::parse("sha256:zz").is_err());
        assert!(Digest::parse("nonsense").is_err());
    }

    #[test]
    fn verifies_and_detects_mismatch() {
        let d = Digest::sha256(b"payload");
        assert!(d.verify_bytes(b"payload").is_ok());
        assert!(matches!(
            d.verify_bytes(b"tampered"),
            Err(SecurityError::DigestMismatch { .. })
        ));
    }

    #[test]
    fn enforces_size_cap() {
        let err = Digest::of_reader(std::io::repeat(0), 10, "repeat").unwrap_err();
        assert!(matches!(err, SecurityError::LimitExceeded { .. }));
    }

    #[test]
    fn hashes_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("blob");
        std::fs::write(&path, b"abc").unwrap();
        let d = Digest::of_file(&path, DEFAULT_MAX_HASH_BYTES).unwrap();
        assert_eq!(d, Digest::sha256(b"abc"));
        assert!(d.verify_file(&path, DEFAULT_MAX_HASH_BYTES).is_ok());
        std::fs::write(&path, b"abd").unwrap();
        assert!(d.verify_file(&path, DEFAULT_MAX_HASH_BYTES).is_err());
    }

    #[test]
    fn base64_matches_known_encoding() {
        assert_eq!(base64_encode(b"abc"), "YWJj");
        assert_eq!(base64_encode(b"ab"), "YWI=");
        assert_eq!(base64_encode(b"a"), "YQ==");
        assert_eq!(base64_decode("YWJj").unwrap(), b"abc");
    }
}
