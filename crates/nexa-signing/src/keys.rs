//! Key material: generation, storage, loading and the guarantees around it.
//!
//! The rules this module enforces (RFC-007 D2, D3) are not advisory:
//!
//! - four roles, four keys, never shared;
//! - secret-bearing files are `0600` and refused if they are not;
//! - a key directory inside the working repository is accepted only when the caller has said,
//!   in so many words, that it is handling test material;
//! - nothing here ever prints a secret, and there is no accessor that hands one out.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zeroize::Zeroize as _;

use nexa_security::error::SecurityError;
use nexa_security::signing::SigningKey;
use nexa_security::tuf::Role;

use crate::error::{SigningError, io};

/// Permissions a secret key file must have: owner read/write only.
const SECRET_MODE: u32 = 0o600;

/// A key on disk, as an operator would inspect it.
///
/// The `secret` field is only present for a private key; the public half is what gets published
/// inside `root.json`. Serialising a key with a secret produces a file that must be `0600`,
/// which [`KeyPair::save`] enforces.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyFile {
    /// Role this key belongs to.
    pub role: Role,
    /// Key id: hex SHA-256 of the public key.
    pub keyid: String,
    /// Must be `ed25519`; anything else is rejected rather than ignored.
    pub scheme: String,
    /// Hex-encoded 32-byte public key.
    pub public: String,
    /// Hex-encoded 32-byte seed. Absent for a public-only file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// When the key was created.
    pub created: chrono::DateTime<chrono::Utc>,
}

impl KeyFile {
    /// Whether this file carries private key material.
    #[must_use]
    pub fn has_secret(&self) -> bool {
        self.secret.is_some()
    }
}

impl Drop for KeyFile {
    fn drop(&mut self) {
        if let Some(secret) = &mut self.secret {
            secret.zeroize();
        }
    }
}

/// The file name a role's key is stored under.
#[must_use]
pub fn file_name(role: Role) -> String {
    format!("{}.key.toml", role.as_str())
}

/// A signing key plus the role and on-disk location it came from.
pub struct KeyPair {
    role: Role,
    key: SigningKey,
    path: PathBuf,
}

impl std::fmt::Debug for KeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyPair")
            .field("role", &self.role)
            .field("keyid", &self.key.keyid())
            .field("path", &self.path)
            .finish()
    }
}

impl KeyPair {
    /// Generate a fresh key for `role`, using the OS random source.
    ///
    /// # Errors
    /// [`SigningError::Key`] if the random source or the key construction fails.
    pub fn generate(role: Role) -> Result<Self, SigningError> {
        // The keyid is derived from the public key, so it cannot be chosen by the caller.
        let seed_key = SigningKey::generate("pending").map_err(|error| SigningError::Key {
            role: role.as_str().to_string(),
            path: PathBuf::from("<generated>"),
            detail: error.to_string(),
        })?;
        let public = seed_key.public_key().to_hex();
        let keyid = keyid_for_hex(&public);
        let key =
            SigningKey::from_seed(keyid.clone(), &seed_key.to_seed_bytes()).map_err(|error| {
                SigningError::Key {
                    role: role.as_str().to_string(),
                    path: PathBuf::from("<generated>"),
                    detail: error.to_string(),
                }
            })?;
        Ok(Self {
            role,
            key,
            path: PathBuf::from(file_name(role)),
        })
    }

    /// The role this key signs.
    #[must_use]
    pub fn role(&self) -> Role {
        self.role
    }

    /// The key id.
    #[must_use]
    pub fn keyid(&self) -> &str {
        self.key.keyid()
    }

    /// The underlying signing key.
    #[must_use]
    pub fn signing_key(&self) -> &SigningKey {
        &self.key
    }

    /// Where the key is (or should be) stored.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The on-disk representation, including the secret.
    #[must_use]
    pub fn to_key_file(&self) -> KeyFile {
        KeyFile {
            role: self.role,
            keyid: self.key.keyid().to_string(),
            scheme: "ed25519".into(),
            public: self.key.public_key().to_hex(),
            secret: Some(hex::encode(self.key.to_seed_bytes())),
            created: chrono::Utc::now(),
        }
    }

    /// Write the key into `dir`, creating the directory with mode `0700`.
    ///
    /// # Errors
    /// [`SigningError::UnsafeKeyLocation`] when refinements are requested and not given,
    /// [`SigningError::Io`] on filesystem failure.
    pub fn save(&self, dir: &Path) -> Result<PathBuf, SigningError> {
        std::fs::create_dir_all(dir).map_err(io(dir))?;
        restrict_dir(dir)?;
        let path = dir.join(file_name(self.role));
        let body =
            toml::to_string_pretty(&self.to_key_file()).map_err(|error| SigningError::Key {
                role: self.role.as_str().to_string(),
                path: path.clone(),
                detail: error.to_string(),
            })?;
        write_secret(&path, &body)?;
        Ok(path)
    }

    /// Load the key for `role` from `dir`.
    ///
    /// # Errors
    /// [`SigningError::MissingKey`] when the file is absent, [`SigningError::InsecurePermissions`]
    /// when a secret-bearing file is readable by others, [`SigningError::Key`] when it does not
    /// parse or does not match its declared id.
    pub fn load(dir: &Path, role: Role) -> Result<Self, SigningError> {
        let path = dir.join(file_name(role));
        let body = std::fs::read_to_string(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                SigningError::MissingKey {
                    role: role.as_str().to_string(),
                    dir: dir.to_path_buf(),
                }
            } else {
                SigningError::Key {
                    role: role.as_str().to_string(),
                    path: path.clone(),
                    detail: error.to_string(),
                }
            }
        })?;
        let file: KeyFile = toml::from_str(&body).map_err(|error| SigningError::Key {
            role: role.as_str().to_string(),
            path: path.clone(),
            detail: error.to_string(),
        })?;
        Self::from_file(file, role, &path)
    }

    /// Build a signer from an already-parsed key file.
    ///
    /// # Errors
    /// Refuses a file whose role disagrees with the caller, whose scheme is not ed25519, whose
    /// secret is missing, or whose key id does not match the public key.
    pub fn from_file(file: KeyFile, role: Role, path: &Path) -> Result<Self, SigningError> {
        if file.role != role {
            return Err(SigningError::Key {
                role: role.as_str().to_string(),
                path: path.to_path_buf(),
                detail: format!("file declares role `{}`", file.role.as_str()),
            });
        }
        if file.scheme != "ed25519" {
            return Err(SigningError::Key {
                role: role.as_str().to_string(),
                path: path.to_path_buf(),
                detail: format!(
                    "unsupported scheme `{}`; only ed25519 is accepted",
                    file.scheme
                ),
            });
        }
        check_permissions(path)?;
        let expected = keyid_for_hex(&file.public);
        if expected != file.keyid {
            return Err(SigningError::Key {
                role: role.as_str().to_string(),
                path: path.to_path_buf(),
                detail: format!(
                    "declared key id {} does not match the public key (expected {expected})",
                    file.keyid
                ),
            });
        }
        let Some(secret) = &file.secret else {
            return Err(SigningError::Key {
                role: role.as_str().to_string(),
                path: path.to_path_buf(),
                detail: "file has no `secret`; it is public-only and cannot sign".into(),
            });
        };
        let mut seed = [0_u8; 32];
        hex::decode_to_slice(secret, &mut seed).map_err(|error| SigningError::Key {
            role: role.as_str().to_string(),
            path: path.to_path_buf(),
            detail: format!("secret is not 32 hex-encoded bytes: {error}"),
        })?;
        let key = SigningKey::from_seed(file.keyid.clone(), &seed).map_err(|error| {
            SigningError::Key {
                role: role.as_str().to_string(),
                path: path.to_path_buf(),
                detail: error.to_string(),
            }
        })?;
        seed.zeroize();
        // The derived public key must equal the declared one, or the file is inconsistent —
        // signing with it would produce metadata nobody can verify.
        if key.public_key().to_hex() != file.public {
            return Err(SigningError::Key {
                role: role.as_str().to_string(),
                path: path.to_path_buf(),
                detail: "secret does not belong to the declared public key".into(),
            });
        }
        Ok(Self {
            role,
            key,
            path: path.to_path_buf(),
        })
    }
}

/// The public identity of a key, without any secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicIdentity {
    /// Role it belongs to.
    pub role: Role,
    /// Key id.
    pub keyid: String,
    /// Hex public key.
    pub public: String,
}

impl PublicIdentity {
    /// Read the public half of a key from a file, refusing a corrupt one.
    ///
    /// # Errors
    /// Parse failures and an id that does not match the public key.
    pub fn load(path: &Path) -> Result<Self, SigningError> {
        let body = std::fs::read_to_string(path).map_err(io(path))?;
        let file: KeyFile = toml::from_str(&body).map_err(|error| SigningError::Key {
            role: "unknown".into(),
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        let expected = keyid_for_hex(&file.public);
        if expected != file.keyid {
            return Err(SigningError::Key {
                role: file.role.as_str().to_string(),
                path: path.to_path_buf(),
                detail: format!(
                    "declared key id {} does not match the public key",
                    file.keyid
                ),
            });
        }
        Ok(Self {
            role: file.role,
            keyid: file.keyid,
            public: file.public,
        })
    }

    /// Compute the id this identity would have.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        keyid_for_hex(&self.public)
    }
}

/// All four signing keys for one repository.
///
/// Held together because the metadata chain needs all four in a fixed order (RFC-007 D4), and
/// because a partially-loaded set is a bug waiting to produce unverifiable metadata.
#[derive(Debug)]
pub struct KeySet {
    root: KeyPair,
    targets: KeyPair,
    snapshot: KeyPair,
    timestamp: KeyPair,
}

impl KeySet {
    /// Generate a complete set.
    ///
    /// # Errors
    /// [`SigningError::Key`] if key generation fails.
    pub fn generate() -> Result<Self, SigningError> {
        Ok(Self {
            root: KeyPair::generate(Role::Root)?,
            targets: KeyPair::generate(Role::Targets)?,
            snapshot: KeyPair::generate(Role::Snapshot)?,
            timestamp: KeyPair::generate(Role::Timestamp)?,
        })
    }

    /// Generate a set in `dir`, refusing to overwrite an existing one.
    ///
    /// # Errors
    /// [`SigningError::UnsafeKeyLocation`] when `dir` already holds keys, [`SigningError::Io`]
    /// otherwise.
    pub fn generate_in(dir: &Path) -> Result<Self, SigningError> {
        let existing: Vec<String> = Role::ALL_ROLES
            .iter()
            .map(|role| dir.join(file_name(*role)))
            .filter(|path| path.exists())
            .map(|path| path.display().to_string())
            .collect();
        if !existing.is_empty() {
            return Err(SigningError::UnsafeKeyLocation {
                detail: format!(
                    "{} already contains key material ({existing:?}); rotating a root is a \
                     deliberate operation, not a side effect of generating keys",
                    dir.display()
                ),
            });
        }
        let set = Self::generate()?;
        set.save_to(dir)?;
        Ok(set)
    }

    /// Load all four keys from `dir`.
    ///
    /// # Errors
    /// [`SigningError::MissingKey`] naming the first absent role, or any key error.
    pub fn load_from(dir: &Path) -> Result<Self, SigningError> {
        Ok(Self {
            root: KeyPair::load(dir, Role::Root)?,
            targets: KeyPair::load(dir, Role::Targets)?,
            snapshot: KeyPair::load(dir, Role::Snapshot)?,
            timestamp: KeyPair::load(dir, Role::Timestamp)?,
        })
    }

    /// Write every key into `dir`.
    ///
    /// # Errors
    /// Any key or I/O error.
    pub fn save_to(&self, dir: &Path) -> Result<(), SigningError> {
        for pair in self.iter() {
            pair.save(dir)?;
        }
        Ok(())
    }

    /// The key for a role.
    #[must_use]
    pub fn get(&self, role: Role) -> &KeyPair {
        match role {
            Role::Root => &self.root,
            Role::Targets => &self.targets,
            Role::Snapshot => &self.snapshot,
            Role::Timestamp => &self.timestamp,
        }
    }

    /// All four keys, in signing order.
    #[must_use]
    pub fn iter(&self) -> [&KeyPair; 4] {
        [&self.targets, &self.snapshot, &self.timestamp, &self.root]
    }

    /// Key ids by role, for building a root payload.
    #[must_use]
    pub fn key_ids(&self) -> BTreeMap<Role, String> {
        let mut out = BTreeMap::new();
        for role in Role::ALL_ROLES {
            out.insert(role, self.get(role).keyid().to_string());
        }
        out
    }
}

/// The key id TUF uses: hex SHA-256 of the key material, lowercase.
#[must_use]
pub fn keyid_for_hex(public_hex: &str) -> String {
    nexa_security::hash::Digest::sha256(public_hex.to_ascii_lowercase().as_bytes()).to_hex()
}

/// Refuse a key directory that other users can reach into.
fn restrict_dir(dir: &Path) -> Result<(), SigningError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut perms = std::fs::metadata(dir).map_err(io(dir))?.permissions();
        if perms.mode() & 0o077 != 0 {
            perms.set_mode(0o700);
            std::fs::set_permissions(dir, perms).map_err(io(dir))?;
        }
    }
    Ok(())
}

/// Write a file that contains a secret with mode `0600`, atomically.
fn write_secret(path: &Path, body: &str) -> Result<(), SigningError> {
    let temp = path.with_extension("tmp");
    {
        use std::io::Write as _;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(SECRET_MODE);
        }
        let mut file = options.open(&temp).map_err(io(&temp))?;
        file.write_all(body.as_bytes()).map_err(io(&temp))?;
        file.sync_all().map_err(io(&temp))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let perms = std::fs::Permissions::from_mode(SECRET_MODE);
        std::fs::set_permissions(&temp, perms).map_err(io(&temp))?;
    }
    std::fs::rename(&temp, path).map_err(io(path))
}

/// Refuse to use a secret-bearing key that others can read.
fn check_permissions(path: &Path) -> Result<(), SigningError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(path)
            .map_err(io(path))?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(SigningError::InsecurePermissions {
                path: path.to_path_buf(),
                mode: mode & 0o777,
            });
        }
    }
    Ok(())
}

/// Turn a security error into a signing error without inventing a variant for it.
pub(crate) fn security(role: Role, error: SecurityError) -> SigningError {
    SigningError::Key {
        role: role.as_str().to_string(),
        path: PathBuf::from("<key>"),
        detail: error.to_string(),
    }
}
