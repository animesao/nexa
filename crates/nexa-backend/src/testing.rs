//! In-memory backend used by tests of higher layers.

use std::collections::BTreeSet;
use std::sync::Mutex;

use async_trait::async_trait;

use crate::behaviour::PackageBackend;
use crate::error::{BackendError, Result};
use crate::model::*;

/// A backend that keeps profiles in memory. It performs real logic (set arithmetic,
/// generation numbering) but touches no disk, which lets the transaction engine be tested
/// without root, a store, or Nix.
#[derive(Debug, Default)]
pub struct NullBackend {
    profiles: Mutex<std::collections::BTreeMap<String, Vec<GenState>>>,
    next_hash: Mutex<u32>,
    fail_next_build: Mutex<Option<String>>,
    builds: Mutex<u32>,
}

#[derive(Debug, Clone, Default)]
struct GenState {
    number: u64,
    packages: BTreeSet<String>,
}

impl NullBackend {
    /// Create an empty backend with one empty generation for `profile`.
    pub fn with_profile(profile: &ProfileRef) -> Self {
        let backend = Self::default();
        backend.ensure_profile(profile);
        backend
    }

    fn key(profile: &ProfileRef) -> String {
        profile.path.display().to_string()
    }

    fn ensure_profile(&self, profile: &ProfileRef) {
        let mut guard = self
            .profiles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.entry(Self::key(profile)).or_insert_with(|| {
            vec![GenState {
                number: 1,
                packages: BTreeSet::new(),
            }]
        });
    }

    /// Make the next build fail with the given message.
    pub fn fail_next_build(&self, message: impl Into<String>) {
        *self
            .fail_next_build
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(message.into());
    }

    /// How many builds have been attempted.
    pub fn build_attempts(&self) -> u32 {
        *self
            .builds
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A deterministic derivation path for a build of `name`.
    ///
    /// Deliberately not a store path type: a `.drv` is a store object Nexa never opens, and
    /// wrapping it in `StorePath` would suggest it is one it may walk.
    pub fn fake_derivation(&self, name: &str) -> String {
        let path = self.fake_store_path(&format!("{name}.drv"));
        path.to_string()
    }

    fn fake_store_path(&self, name: &str) -> StorePath {
        let mut hash = self
            .next_hash
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *hash += 1;
        // Nix store hashes are 32 characters from a base32 alphabet that omits
        // `e`, `o`, `u` and `t`; a plain hex digest would be rejected by `StorePath::parse`.
        const ALPHABET: &[u8] = b"0123456789abcdfghijklmnpqrsvwxyz";
        let mut digest = String::with_capacity(32);
        let mut value = u128::from(*hash).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        for _ in 0..32 {
            let index = (value & 0x1F) as usize;
            digest.push(ALPHABET.get(index).map_or('0', |c| char::from(*c)));
            value >>= 5;
        }
        StorePath::parse(format!("/nix/store/{digest}-{name}"))
            .unwrap_or_else(|_| unreachable!("generated store path is always valid"))
    }

    fn push_generation(&self, profile: &ProfileRef, packages: BTreeSet<String>) -> Result<u64> {
        let mut guard = self
            .profiles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let gens = guard
            .get_mut(&Self::key(profile))
            .ok_or_else(|| BackendError::NotFound {
                kind: "profile",
                id: Self::key(profile),
            })?;
        let number = gens.last().map_or(1, |g| g.number + 1);
        gens.push(GenState { number, packages });
        Ok(number)
    }

    fn current_packages(&self, profile: &ProfileRef) -> Result<BTreeSet<String>> {
        let guard = self
            .profiles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .get(&Self::key(profile))
            .and_then(|gens| gens.last())
            .map(|g| g.packages.clone())
            .ok_or_else(|| BackendError::NotFound {
                kind: "profile",
                id: Self::key(profile),
            })
    }
}

#[async_trait]
impl PackageBackend for NullBackend {
    fn name(&self) -> &'static str {
        "null"
    }

    async fn identify(&self) -> Result<BackendIdentity> {
        Ok(BackendIdentity {
            name: "null",
            version: "testkit".into(),
            reachable: true,
            store_dir: Some("/nix/store".into()),
        })
    }

    async fn package_info(&self, query: &AttributeQuery) -> Result<PackageInfo> {
        Ok(PackageInfo {
            attribute: query.attribute.clone(),
            name: Some(query.attribute.clone()),
            version: Some("1.0.0".into()),
            description: Some(format!("test package {}", query.attribute)),
            system: query.system.clone(),
            store_path: Some(self.fake_store_path(&query.attribute)),
        })
    }

    async fn find_attributes(&self, query: &AttributeQuery) -> Result<Vec<AttributeCandidate>> {
        Ok(vec![AttributeCandidate {
            flake: query.flake.clone(),
            attribute: query.attribute.clone(),
            version: Some("1.0.0".into()),
            pinned_inputs: BTreeSet::new(),
        }])
    }

    async fn build(&self, request: &BuildRequest, _sink: &dyn ProgressSink) -> Result<BuildOutput> {
        *self
            .builds
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        let queued_failure = {
            let mut slot = self
                .fail_next_build
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slot.take()
        };
        if let Some(message) = queued_failure {
            return Err(BackendError::CommandFailed {
                program: "null-build".into(),
                args: vec![request.spec.attribute.clone()],
                code: 1,
                stderr: message,
            });
        }
        Ok(BuildOutput {
            derivation: Some(self.fake_derivation(&request.spec.attribute)),
            outputs: vec![self.fake_store_path(&request.spec.attribute)],
            substituted: true,
            attestation: None,
        })
    }

    async fn realise(&self, path: &StorePath) -> Result<RealisationReport> {
        Ok(RealisationReport {
            store_path: path.clone(),
            size_bytes: Some(1_024),
            substituted: true,
        })
    }

    async fn install(
        &self,
        request: &InstallRequest,
        _sink: &dyn ProgressSink,
    ) -> Result<AppliedChange> {
        self.ensure_profile(&request.profile);
        let before = self.current_packages(&request.profile)?;
        let mut after = before.clone();
        after.extend(request.packages.iter().map(ToString::to_string));
        let added = after.difference(&before).count();
        let generation = self.push_generation(&request.profile, after)?;
        Ok(AppliedChange {
            generation,
            added,
            removed: 0,
            unchanged: request.packages.len() - added,
        })
    }

    async fn remove(&self, request: &RemoveRequest) -> Result<AppliedChange> {
        let before = self.current_packages(&request.profile)?;
        let drop: BTreeSet<String> = request.packages.iter().map(ToString::to_string).collect();
        for pkg in &drop {
            if !before.contains(pkg) {
                return Err(BackendError::NotFound {
                    kind: "package",
                    id: pkg.clone(),
                });
            }
        }
        let after: BTreeSet<String> = before.difference(&drop).cloned().collect();
        let generation = self.push_generation(&request.profile, after)?;
        Ok(AppliedChange {
            generation,
            added: 0,
            removed: drop.len(),
            unchanged: 0,
        })
    }

    async fn list_installed(&self, profile: &ProfileRef) -> Result<Vec<InstalledPackage>> {
        Ok(self
            .current_packages(profile)?
            .into_iter()
            .map(|p| InstalledPackage {
                name: StorePath::parse(p.clone())
                    .map_or_else(|_| p.clone(), |s| s.name().to_string()),
                store_path: StorePath::parse(p).ok(),
            })
            .collect())
    }

    async fn generations(&self, profile: &ProfileRef) -> Result<Vec<Generation>> {
        let guard = self
            .profiles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let gens = guard
            .get(&Self::key(profile))
            .ok_or_else(|| BackendError::NotFound {
                kind: "profile",
                id: Self::key(profile),
            })?;
        let last = gens.last().map(|g| g.number);
        Ok(gens
            .iter()
            .rev()
            .map(|g| Generation {
                number: g.number,
                created: None,
                path: None,
                current: Some(g.number) == last,
            })
            .collect())
    }

    async fn rollback(&self, request: &RollbackRequest) -> Result<u64> {
        let key = Self::key(&request.profile);
        let mut guard = self
            .profiles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let gens = guard.get_mut(&key).ok_or_else(|| BackendError::NotFound {
            kind: "profile",
            id: key.clone(),
        })?;
        let current = gens.len();
        let target_index = match request.to_generation {
            Some(number) => gens
                .iter()
                .position(|g| g.number == number)
                .ok_or_else(|| BackendError::NotFound {
                    kind: "generation",
                    id: number.to_string(),
                })?,
            None => current
                .checked_sub(2)
                .ok_or_else(|| BackendError::NotFound {
                    kind: "generation",
                    id: "previous".into(),
                })?,
        };
        let snapshot = gens
            .get(target_index)
            .cloned()
            .ok_or_else(|| BackendError::NotFound {
                kind: "generation",
                id: "index".into(),
            })?;
        let number = gens.last().map_or(1, |g| g.number + 1);
        gens.push(GenState {
            number,
            packages: snapshot.packages,
        });
        Ok(number)
    }

    async fn verify(&self, paths: &[StorePath]) -> Result<StoreVerification> {
        Ok(StoreVerification {
            ok: paths.to_vec(),
            corrupt: Vec::new(),
            missing: Vec::new(),
        })
    }

    async fn collect_garbage(&self) -> Result<u64> {
        Ok(0)
    }
}
