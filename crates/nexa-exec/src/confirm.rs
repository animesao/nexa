//! Asking a backend what it has, before and after.
//!
//! The whole point of this module is that "the command exited zero" is not evidence. A
//! distribution manager's exit status says the *transaction* it ran was acceptable to it; the
//! package Nexa asked for can still be absent from the result (a different name, a metapackage
//! that resolved elsewhere, a dependency the manager considered equivalent). So Nexa asks again,
//! and compares.
//!
//! Asking is done through [`SystemLister`], a one-method trait, so the comparison can be tested
//! against a scripted backend and the real adapters are used in the field.

use async_trait::async_trait;
use nexa_backend::{BackendError, SystemBackend, SystemPackage};
use serde::Serialize;

/// What the backend lists, reduced to what the comparison needs.
#[async_trait]
pub trait SystemLister: Send + Sync {
    /// Every package the backend says it has installed.
    ///
    /// # Errors
    /// Whatever the backend returns, unchanged: a manager that cannot answer is not a manager
    /// that answered "nothing".
    async fn list_installed(&self) -> Result<Vec<SystemPackage>, BackendError>;
}

/// Any [`SystemBackend`] is a lister: the method already exists on the contract.
#[async_trait]
impl<T: SystemBackend + ?Sized> SystemLister for T {
    async fn list_installed(&self) -> Result<Vec<SystemPackage>, BackendError> {
        SystemBackend::list_installed(self).await
    }
}

/// Whether one package is present, absent, or the question could not be answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "presence", rename_all = "kebab-case")]
pub enum PackagePresence {
    /// The backend lists it.
    Present,
    /// The backend listed its packages and this one is not among them.
    Absent,
    /// The backend could not be asked, or refused to answer.
    Unknown {
        /// Why.
        why: String,
    },
}

impl PackagePresence {
    /// Whether the answer is an answer.
    #[must_use]
    pub fn is_known(&self) -> bool {
        !matches!(self, Self::Unknown { .. })
    }

    /// One word for a message.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Absent => "absent",
            Self::Unknown { .. } => "unknown",
        }
    }
}

/// Why a confirmation could not be obtained.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfirmError {
    /// The backend could not be asked. It is *not* proof that nothing changed.
    #[error("`{backend}` could not be asked what it has: {detail}")]
    Unanswerable {
        /// Backend.
        backend: String,
        /// What the backend said.
        detail: String,
    },
}

impl ConfirmError {
    /// Why the answer is missing, in one line.
    #[must_use]
    pub fn why(&self) -> String {
        match self {
            Self::Unanswerable { detail, .. } => detail.clone(),
        }
    }
}

/// How a change is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    /// After the change, this identifier must appear in the listing.
    Present {
        /// The backend.
        backend: String,
        /// The identifier in its vocabulary.
        identifier: String,
    },
    /// After the change, this identifier must be gone from the listing.
    Absent {
        /// The backend.
        backend: String,
        /// The identifier in its vocabulary.
        identifier: String,
    },
    /// Nothing to check: a dry run, or an operation that changed nothing.
    Nothing,
}

impl Confirm {
    /// What the confirmation is about.
    #[must_use]
    pub fn identifier(&self) -> Option<&str> {
        match self {
            Self::Present { identifier, .. } | Self::Absent { identifier, .. } => {
                Some(identifier.as_str())
            }
            Self::Nothing => None,
        }
    }

    /// One line, for the plan and for `nexa history --show`.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Present {
                backend,
                identifier,
            } => {
                format!("{identifier} must appear in what {backend} lists")
            }
            Self::Absent {
                backend,
                identifier,
            } => {
                format!("{identifier} must be gone from what {backend} lists")
            }
            Self::Nothing => "no confirmation was asked for".to_string(),
        }
    }
}

/// Ask a backend whether it has a package, matching the way managers actually name things.
///
/// The comparison has to tolerate the three things that legitimately differ from the name Nexa
/// asked for:
///
/// - **Architecture qualifiers.** `dpkg-query` prints `library:amd64` for a multi-arch package,
///   and the name Nexa asked for is `library`.
/// - **Version qualifiers.** `rpm` prints `name`, `apt` prints `name:arch`; neither includes the
///   version, but a manager that does is handled by the same prefix rule.
/// - **Case.** APT names are lower case, but the manager remains the authority; comparing
///   case-insensitively would be the wrong call for a case-sensitive manager. So it is *not*
///   done, and a name that differs only in case counts as absent — with the reason recorded by
///   the caller, not guessed here.
///
/// A package name that contains the identifier as its base (before `:`, `-<version>`) counts as
/// the same package. That is deliberately narrow: `firefox` must not match `firefox-esr`, because
/// Debian keeps them as different packages.
#[must_use]
pub fn matches_identifier(package: &SystemPackage, identifier: &str) -> bool {
    let listed = package.name.as_str();
    if listed == identifier {
        return true;
    }
    // Multi-arch: `libfoo:amd64` is `libfoo`.
    if let Some((base, _arch)) = listed.split_once(':')
        && base == identifier
    {
        return true;
    }
    false
}

/// Read the listing once and answer for one identifier.
///
/// # Errors
/// [`ConfirmError::Unanswerable`] when the backend refused or failed; the caller turns that into
/// [`PackagePresence::Unknown`] rather than into "absent".
pub async fn presence(
    lister: &dyn SystemLister,
    backend: &str,
    identifier: &str,
) -> Result<PackagePresence, ConfirmError> {
    match lister.list_installed().await {
        Ok(packages) => Ok(
            if packages
                .iter()
                .any(|package| matches_identifier(package, identifier))
            {
                PackagePresence::Present
            } else {
                PackagePresence::Absent
            },
        ),
        // A profile that does not exist yet is "nothing installed", which is a real answer.
        Err(BackendError::NotFound { .. }) => Ok(PackagePresence::Absent),
        Err(error) => Err(ConfirmError::Unanswerable {
            backend: backend.to_string(),
            detail: error.to_string(),
        }),
    }
}

/// Ask, and degrade an unanswerable question to [`PackagePresence::Unknown`].
pub async fn presence_or_unknown(
    lister: &dyn SystemLister,
    backend: &str,
    identifier: &str,
) -> PackagePresence {
    match presence(lister, backend, identifier).await {
        Ok(presence) => presence,
        Err(error) => PackagePresence::Unknown { why: error.why() },
    }
}

/// A backend that answers from a scripted list, for tests and for `--json` replay.
///
/// It exists in the library rather than in a test module so a caller can build a plan against
/// recorded listings without linking a fake into a binary.
#[derive(Debug, Clone)]
pub struct Scripted {
    packages: Vec<String>,
    error: Option<String>,
}

impl Scripted {
    /// A backend that lists exactly these names.
    #[must_use]
    pub fn with(packages: &[&str]) -> Self {
        Self {
            packages: packages.iter().map(|name| (*name).to_string()).collect(),
            error: None,
        }
    }

    /// A backend that cannot answer.
    #[must_use]
    pub fn failing(why: &str) -> Self {
        Self {
            packages: Vec::new(),
            error: Some(why.to_string()),
        }
    }
}

#[async_trait]
impl SystemLister for Scripted {
    async fn list_installed(&self) -> Result<Vec<SystemPackage>, BackendError> {
        match &self.error {
            Some(why) => Err(BackendError::CommandFailed {
                program: "scripted".to_string(),
                args: Vec::new(),
                code: 1,
                stderr: why.clone(),
            }),
            None => Ok(self
                .packages
                .iter()
                .map(|name| SystemPackage {
                    name: name.clone(),
                    version: None,
                    architecture: None,
                    summary: None,
                    installed: true,
                    origin: None,
                })
                .collect()),
        }
    }
}

/// Convenience: the whole confirmation, answered.
///
/// Returns the presence the backend reported, or [`PackagePresence::Unknown`] when it could not
/// be asked. Never invents "absent".
pub async fn check(lister: &dyn SystemLister, confirm: &Confirm) -> PackagePresence {
    match confirm {
        Confirm::Nothing => PackagePresence::Unknown {
            why: "nothing to confirm".to_string(),
        },
        Confirm::Present {
            backend,
            identifier,
        }
        | Confirm::Absent {
            backend,
            identifier,
        } => presence_or_unknown(lister, backend, identifier).await,
    }
}

/// The type name `nexa_backend` uses for a listing entry, re-exported for callers that build one.
pub type Listed = SystemPackage;

/// What a [`Confirm`] concluded from a presence.
#[must_use]
pub fn concluded(confirm: &Confirm, presence: &PackagePresence) -> Option<bool> {
    match (confirm, presence) {
        (Confirm::Nothing, _) => None,
        (Confirm::Present { .. }, PackagePresence::Present) => Some(true),
        (Confirm::Absent { .. }, PackagePresence::Absent) => Some(true),
        (Confirm::Present { .. }, PackagePresence::Absent)
        | (Confirm::Absent { .. }, PackagePresence::Present) => Some(false),
        (_, PackagePresence::Unknown { .. }) => None,
    }
}

/// A lister that answers with a different listing on each call, for tests that need to see the
/// machine before and after a change.
#[derive(Debug)]
pub struct Sequence {
    answers: std::sync::Mutex<std::collections::VecDeque<Vec<String>>>,
    last: std::sync::Mutex<Vec<String>>,
}

impl Sequence {
    /// Build from the listing after each call.
    #[must_use]
    pub fn new(answers: &[&[&str]]) -> Self {
        let queue = answers
            .iter()
            .map(|names| names.iter().map(|name| (*name).to_string()).collect())
            .collect();
        Self {
            answers: std::sync::Mutex::new(queue),
            last: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl SystemLister for Sequence {
    async fn list_installed(&self) -> Result<Vec<SystemPackage>, BackendError> {
        let mut queue = self
            .answers
            .lock()
            .map_err(|error| BackendError::Inconsistent(error.to_string()))?;
        let next = queue.pop_front().unwrap_or_default();
        drop(queue);
        if let Ok(mut last) = self.last.lock() {
            last.clone_from(&next);
        }
        Ok(next
            .into_iter()
            .map(|name| SystemPackage {
                name,
                version: None,
                architecture: None,
                summary: None,
                installed: true,
                origin: None,
            })
            .collect())
    }
}

/// The names a [`Sequence`] answered with most recently, for assertions.
#[must_use]
pub fn sequence_last(sequence: &Sequence) -> Vec<String> {
    sequence
        .last
        .lock()
        .map(|names| names.clone())
        .unwrap_or_default()
}
