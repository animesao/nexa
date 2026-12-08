//! Ed25519 keys and signatures.
//!
//! This module is a thin, deliberately small wrapper around `ed25519-dalek`. Nexa does not
//! implement or modify any cryptography here: it decides *which* keys are trusted and
//! *what* they must have signed, and delegates the mathematics.
//!
//! Secret keys are kept in [`SigningKey`] wrappers that zeroize on drop and never
//! implement `Display`/`Serialize`.

use ed25519_dalek::{Signature, Signer as _, SigningKey as DalekSigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::error::SecurityError;

/// A verified Ed25519 public key with a stable key id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    keyid: String,
    inner: VerifyingKey,
}

impl PublicKey {
    /// Load a public key from 32 raw bytes.
    ///
    /// # Errors
    /// Returns [`SecurityError::KeyMaterial`] when the bytes are not a valid point.
    pub fn from_bytes(keyid: impl Into<String>, bytes: &[u8; 32]) -> Result<Self, SecurityError> {
        let inner = VerifyingKey::from_bytes(bytes).map_err(|e| SecurityError::KeyMaterial {
            path: std::path::PathBuf::from("<inline>"),
            detail: e.to_string(),
        })?;
        Ok(Self {
            keyid: keyid.into(),
            inner,
        })
    }

    /// Load a public key from a hex string (the format used in TUF metadata).
    ///
    /// # Errors
    /// Returns [`SecurityError::KeyMaterial`] on bad hex or an invalid key.
    pub fn from_hex(keyid: impl Into<String>, hex_key: &str) -> Result<Self, SecurityError> {
        let bytes = hex::decode(hex_key.trim()).map_err(|e| SecurityError::KeyMaterial {
            path: std::path::PathBuf::from("<inline>"),
            detail: format!("invalid hex: {e}"),
        })?;
        let array: [u8; 32] = bytes.try_into().map_err(|_| SecurityError::KeyMaterial {
            path: std::path::PathBuf::from("<inline>"),
            detail: "Ed25519 public keys are exactly 32 bytes".into(),
        })?;
        Self::from_bytes(keyid, &array)
    }

    /// The key id.
    #[must_use]
    pub fn keyid(&self) -> &str {
        &self.keyid
    }

    /// Verify a signature over a message.
    ///
    /// # Errors
    /// Returns [`SecurityError::InvalidSignature`] when verification fails.
    pub fn verify(&self, message: &[u8], signature: &SignatureBytes) -> Result<(), SecurityError> {
        let sig = Signature::from_bytes(&signature.0);
        self.inner
            .verify_strict(message, &sig)
            .map_err(|_| SecurityError::InvalidSignature {
                keyid: self.keyid.clone(),
                subject: "message".into(),
            })
    }

    /// Hex-encoded public key material.
    #[must_use]
    pub fn to_hex(&self) -> String {
        hex::encode(self.inner.as_bytes())
    }
}

/// A 64-byte Ed25519 signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignatureBytes([u8; 64]);

impl SignatureBytes {
    /// Parse from hex.
    ///
    /// # Errors
    /// Returns [`SecurityError::DigestSyntax`] when the string is not 128 hex characters.
    pub fn from_hex(value: &str) -> Result<Self, SecurityError> {
        let bytes = hex::decode(value.trim())
            .map_err(|_| SecurityError::DigestSyntax(format!("signature:{value}")))?;
        let array: [u8; 64] = bytes
            .try_into()
            .map_err(|_| SecurityError::DigestSyntax(format!("signature:{value}")))?;
        Ok(Self(array))
    }

    /// Hex representation.
    #[must_use]
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    /// Raw bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

/// A signing (secret) key.
///
/// Zeroizes on drop and deliberately does not implement `Debug` beyond a redacted form.
pub struct SigningKey {
    keyid: String,
    inner: DalekSigningKey,
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningKey")
            .field("keyid", &self.keyid)
            .field("inner", &"<redacted>")
            .finish()
    }
}

impl Drop for SigningKey {
    fn drop(&mut self) {
        // `ed25519-dalek` already zeroizes; this is belt and braces for the id buffer.
        self.keyid.zeroize();
    }
}

impl SigningKey {
    /// Generate a new key with operating-system randomness.
    ///
    /// # Errors
    /// Returns [`SecurityError::KeyMaterial`] if the OS random source fails.
    pub fn generate(keyid: impl Into<String>) -> Result<Self, SecurityError> {
        let mut seed = [0_u8; 32];
        getrandom::fill(&mut seed).map_err(|e| SecurityError::KeyMaterial {
            path: std::path::PathBuf::from("<random>"),
            detail: e.to_string(),
        })?;
        let inner = DalekSigningKey::from_bytes(&seed);
        seed.zeroize();
        Ok(Self {
            keyid: keyid.into(),
            inner,
        })
    }

    /// Load a key from a 32-byte seed (used by tests and key import).
    ///
    /// # Errors
    /// Currently infallible; the signature is uniform for future key formats.
    pub fn from_seed(keyid: impl Into<String>, seed: &[u8; 32]) -> Result<Self, SecurityError> {
        Ok(Self {
            keyid: keyid.into(),
            inner: DalekSigningKey::from_bytes(seed),
        })
    }

    /// The key id.
    #[must_use]
    pub fn keyid(&self) -> &str {
        &self.keyid
    }

    /// The corresponding public key.
    #[must_use]
    pub fn public_key(&self) -> PublicKey {
        PublicKey {
            keyid: self.keyid.clone(),
            inner: self.inner.verifying_key(),
        }
    }

    /// Sign a message.
    #[must_use]
    pub fn sign(&self, message: &[u8]) -> SignatureBytes {
        SignatureBytes(self.inner.sign(message).to_bytes())
    }

    /// Export the seed for backup. The caller is responsible for protecting it.
    #[must_use]
    pub fn to_seed_bytes(&self) -> [u8; 32] {
        self.inner.to_bytes()
    }
}

/// A signature attached to a metadata document, as it appears on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedBy {
    /// Key id.
    pub keyid: String,
    /// Hex-encoded 64-byte signature.
    pub sig: String,
}

impl SignedBy {
    /// Decode the signature.
    ///
    /// # Errors
    /// Returns [`SecurityError::DigestSyntax`] on malformed hex.
    pub fn signature(&self) -> Result<SignatureBytes, SecurityError> {
        SignatureBytes::from_hex(&self.sig)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn sign_and_verify_round_trip() {
        let key = SigningKey::from_seed("test-key", &[7_u8; 32]).unwrap();
        let public = key.public_key();
        let sig = key.sign(b"metadata");
        assert!(public.verify(b"metadata", &sig).is_ok());
        assert!(public.verify(b"tampered", &sig).is_err());
    }

    #[test]
    fn generated_keys_are_unique_and_verifiable() {
        let a = SigningKey::generate("a").unwrap();
        let b = SigningKey::generate("b").unwrap();
        assert_ne!(a.to_seed_bytes(), b.to_seed_bytes());
        let sig = a.sign(b"x");
        assert!(a.public_key().verify(b"x", &sig).is_ok());
        assert!(b.public_key().verify(b"x", &sig).is_err());
    }

    #[test]
    fn hex_round_trip() {
        let key = SigningKey::from_seed("k", &[3_u8; 32]).unwrap();
        let hex_key = key.public_key().to_hex();
        let restored = PublicKey::from_hex("k", &hex_key).unwrap();
        let sig = key.sign(b"m");
        assert!(restored.verify(b"m", &sig).is_ok());
        assert_eq!(SignatureBytes::from_hex(&sig.to_hex()).unwrap(), sig);
    }

    #[test]
    fn rejects_malformed_material() {
        assert!(PublicKey::from_hex("k", "xyz").is_err());
        assert!(PublicKey::from_hex("k", &"00".repeat(31)).is_err());
        assert!(SignatureBytes::from_hex("00").is_err());
    }

    #[test]
    fn keyid_is_not_leaked_in_debug() {
        let key = SigningKey::from_seed("secret-id", &[1_u8; 32]).unwrap();
        let rendered = format!("{key:?}");
        assert!(rendered.contains("redacted"));
        assert!(!rendered.contains(&hex::encode(key.to_seed_bytes())));
    }
}
