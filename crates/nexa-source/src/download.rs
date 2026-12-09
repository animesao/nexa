//! Fetching an artifact and checking that what arrived is what was promised.
//!
//! The capability `download` is only honest if a source can also say whether the bytes match the
//! digest it published. [`verify_bytes`] is the one place that comparison happens, so a source
//! cannot implement "download" by fetching and forgetting.

use crate::adapter::SourceError;

/// Bytes that arrived, and what was proven about them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    /// The bytes.
    pub bytes: Vec<u8>,
    /// `sha256:<hex>` of what actually arrived, computed rather than trusted.
    pub sha256: String,
    /// The digest the source published, when it published one.
    pub expected: Option<String>,
}

impl Downloaded {
    /// Whether the bytes matched a published digest.
    ///
    /// `false` when nothing was published: "no digest to check" is not "verified", and a caller
    /// that treats it as such would be inventing assurance.
    #[must_use]
    pub fn verified(&self) -> bool {
        matches!(&self.expected, Some(expected) if *expected == self.sha256)
    }

    /// How many bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Whether nothing arrived.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

/// The `sha256:<hex>` digest of a byte slice.
#[must_use]
pub fn digest_of(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    use std::fmt::Write as _;
    let mut out = String::with_capacity(7 + digest.len() * 2);
    out.push_str("sha256:");
    for byte in digest {
        // A write to a String cannot fail; the result is consumed so the lint that forbids a
        // `format!` appended to a String stays satisfied.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Check bytes against a published digest, refusing a mismatch.
///
/// # Errors
/// [`SourceError::Invalid`] naming both digests when they differ. A mismatch is never downgraded to a
/// warning: the whole point of the digest is that the answer is yes or no.
pub fn verify_bytes(
    origin: &str,
    bytes: Vec<u8>,
    expected: Option<&str>,
) -> Result<Downloaded, SourceError> {
    let actual = digest_of(&bytes);
    if let Some(expected) = expected {
        if !digest_eq(expected, &actual) {
            return Err(SourceError::Invalid {
                origin: origin.to_string(),
                detail: format!(
                    "the downloaded artifact is not what was published: expected {expected}, got {actual}"
                ),
            });
        }
    }
    Ok(Downloaded {
        bytes,
        sha256: actual,
        expected: expected.map(str::to_string),
    })
}

/// Compare two `sha256:<hex>` strings, ignoring case and an omitted prefix.
///
/// A publisher writing `SHA256:ABC…` or bare hex is describing the same digest, and refusing it on
/// spelling would be a bug that looks like a security feature.
#[must_use]
pub fn digest_eq(left: &str, right: &str) -> bool {
    fn body(value: &str) -> &str {
        let lowered = value.trim();
        lowered
            .strip_prefix("sha256:")
            .or_else(|| lowered.strip_prefix("SHA256:"))
            .unwrap_or(lowered)
    }
    body(left).eq_ignore_ascii_case(body(right))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn a_digest_is_the_usual_sha256_of_the_bytes() {
        // The well-known digest of the empty string, which pins the implementation to real SHA-256
        // rather than to "something that looks like a hash".
        assert_eq!(
            digest_of(b""),
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            digest_of(b"abc"),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn matching_bytes_are_accepted_and_reported_as_verified() {
        let expected = digest_of(b"hello");
        let downloaded = verify_bytes("test", b"hello".to_vec(), Some(&expected)).unwrap();
        assert!(downloaded.verified());
        assert_eq!(downloaded.len(), 5);
    }

    #[test]
    fn a_mismatch_is_refused_with_both_digests() {
        let error = verify_bytes("test", b"tampered".to_vec(), Some(&digest_of(b"hello")))
            .expect_err("mismatch");
        let text = error.to_string();
        assert!(text.contains("not what was published"), "{text}");
        assert!(text.contains(&digest_of(b"hello")), "{text}");
        assert!(text.contains(&digest_of(b"tampered")), "{text}");
    }

    #[test]
    fn no_published_digest_is_not_verified() {
        let downloaded = verify_bytes("test", b"anything".to_vec(), None).unwrap();
        assert!(
            !downloaded.verified(),
            "nothing was checked, so nothing is proven"
        );
        assert_eq!(downloaded.expected, None);
    }

    #[test]
    fn a_digest_is_compared_regardless_of_prefix_case() {
        let digest = digest_of(b"x");
        let hex = digest.trim_start_matches("sha256:");
        assert!(digest_eq(&digest, hex));
        assert!(digest_eq(&digest, &digest.to_uppercase()));
        assert!(!digest_eq(&digest, &digest_of(b"y")));
    }
}
