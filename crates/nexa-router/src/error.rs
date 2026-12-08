//! What the router says when it cannot decide.
//!
//! Every variant of [`RouteError`] is a *structural* answer: the machine, the manifest and the
//! user's flags were examined in full and the conclusion is that there is no route. None of them
//! means "try something else instead", which is why the type has no `fallback` field and no
//! `From<RouteError> for Route` conversion.

use nexa_backend::{RejectedCandidate, Rejection};

/// The selection checks, reported in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionFailure {
    /// Package the selection was for.
    pub package: String,
    /// Every candidate that was considered and why it lost.
    pub rejected: Vec<RejectedCandidate>,
    /// How many candidates were examined.
    pub considered: usize,
    /// Whether *every* rejection was on platform grounds.
    ///
    /// This is the difference between "your machine cannot run this program" and "your machine can
    /// run it but nothing here can install it", and it is the first thing a user needs to know.
    pub platform_only: bool,
}

impl SelectionFailure {
    /// One line per rejected variant, for a terminal.
    #[must_use]
    pub fn explain(&self) -> String {
        self.rejected
            .iter()
            .map(|rejected| format!("{}: {}", rejected.name, rejected.rejection.explain()))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// The rejections that were *not* about this machine's platform.
    ///
    /// These are the ones a user can act on: install a backend, configure a source, allow a
    /// capability.
    #[must_use]
    pub fn actionable(&self) -> Vec<&RejectedCandidate> {
        self.rejected
            .iter()
            .filter(|rejected| !matches!(rejected.rejection, Rejection::Platform { .. }))
            .collect()
    }
}

/// Why a package could not be routed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RouteError {
    /// The manifest declares no variants at all.
    ///
    /// Not a selection failure: there was nothing to select between, which means the manifest is
    /// broken rather than the machine.
    #[error("package `{package}` declares no variants, so there is nothing to install")]
    NoVariants {
        /// Package id.
        package: String,
    },

    /// Every variant lost, and the reasons are listed.
    #[error("no variant of `{package}` can be used here ({})", failure.explain())]
    NoVariant {
        /// Package id.
        package: String,
        /// The checks, in full.
        failure: Box<SelectionFailure>,
    },

    /// The user named a variant that this manifest does not have.
    #[error("package `{package}` has no variant `{wanted}`; it has: {}", available.join(", "))]
    UnknownVariant {
        /// Package id.
        package: String,
        /// The name the user asked for.
        wanted: String,
        /// The variants the manifest does have.
        available: Vec<String>,
    },

    /// The user named a backend that Nexa does not know, or one no variant here uses.
    #[error("package `{package}` has no variant for backend `{wanted}`; it has: {}", available.join(", "))]
    UnknownBackend {
        /// Package id.
        package: String,
        /// The backend the user asked for.
        wanted: String,
        /// The backends the manifest's variants name.
        available: Vec<String>,
    },

    /// A manifest variant cannot be turned into something a backend could act on.
    ///
    /// This is a manifest bug — a `native` variant with no package name, an `appimage` variant
    /// with no URL — and it is reported as such rather than as a machine limitation.
    #[error("variant `{variant}` of `{package}` cannot be used: {reason}")]
    Unrepresentable {
        /// Package id.
        package: String,
        /// Variant name.
        variant: String,
        /// What is wrong with it.
        reason: String,
    },

    /// An explicitly pinned backend and variant cannot be used here.
    ///
    /// Only produced by [`crate::Router::route_pinned`], which exists for the fallback procedure:
    /// the user was shown one alternative and confirmed it, so a different choice would be
    /// substituting something they did not agree to.
    #[error(
        "`{package}` cannot be installed with backend `{backend}` (variant `{variant}`) on this machine"
    )]
    PinnedUnavailable {
        /// Package id.
        package: String,
        /// Backend that was pinned.
        backend: String,
        /// Variant that was pinned.
        variant: String,
    },

    /// A manifest variant names a backend Nexa cannot drive.
    ///
    /// Separate from [`Self::UnknownBackend`]: this one is a manifest bug and says so.
    #[error(
        "variant `{variant}` of `{package}` names backend `{backend}`, which Nexa cannot drive"
    )]
    UnsupportedBackend {
        /// Package id.
        package: String,
        /// Variant name.
        variant: String,
        /// Backend name from the manifest.
        backend: String,
    },
}

impl RouteError {
    /// Whether the failure is about this machine being unable to run the program at all.
    ///
    /// Only [`Self::NoVariant`] can say yes, and only when every rejection was a platform one.
    #[must_use]
    pub fn is_platform_failure(&self) -> bool {
        matches!(self, Self::NoVariant { failure, .. } if failure.platform_only)
    }

    /// The selection checks, when the failure was a selection.
    #[must_use]
    pub fn failure(&self) -> Option<&SelectionFailure> {
        match self {
            Self::NoVariant { failure, .. } => Some(failure),
            _ => None,
        }
    }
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

    fn rejected(name: &str, rejection: Rejection) -> RejectedCandidate {
        RejectedCandidate {
            name: name.to_string(),
            rejection,
        }
    }

    fn failure(rejected: Vec<RejectedCandidate>) -> SelectionFailure {
        let platform_only = !rejected.is_empty()
            && rejected
                .iter()
                .all(|r| matches!(r.rejection, Rejection::Platform { .. }));
        SelectionFailure {
            package: "firefox".into(),
            considered: rejected.len(),
            rejected,
            platform_only,
        }
    }

    #[test]
    fn a_platform_only_failure_says_so_and_offers_nothing_actionable() {
        let error = RouteError::NoVariant {
            package: "firefox".into(),
            failure: Box::new(failure(vec![rejected(
                "arm",
                Rejection::Platform {
                    machine: "x86_64-linux".into(),
                    wanted: vec!["aarch64-linux".into()],
                },
            )])),
        };
        assert!(error.is_platform_failure());
        assert!(error.failure().unwrap().actionable().is_empty());
        let message = error.to_string();
        assert!(message.contains("aarch64-linux"), "{message}");
        assert!(message.contains("x86_64-linux"), "{message}");
    }

    #[test]
    fn a_missing_backend_is_actionable_and_is_not_called_a_platform_failure() {
        let error = RouteError::NoVariant {
            package: "firefox".into(),
            failure: Box::new(failure(vec![rejected(
                "debian",
                Rejection::BackendUnavailable {
                    backend: "apt".into(),
                    why: "`apt-get` is not installed".into(),
                },
            )])),
        };
        assert!(!error.is_platform_failure());
        let actionable = error.failure().unwrap().actionable();
        assert_eq!(actionable.len(), 1);
        assert!(actionable[0].rejection.explain().contains("not installed"));
    }

    #[test]
    fn a_manifest_with_no_variants_is_a_manifest_bug_not_a_machine_verdict() {
        let error = RouteError::NoVariants {
            package: "ghost".into(),
        };
        assert!(!error.is_platform_failure());
        assert!(error.failure().is_none());
        assert!(error.to_string().contains("declares no variants"));
    }

    #[test]
    fn an_unknown_variant_lists_what_the_manifest_does_have() {
        let error = RouteError::UnknownVariant {
            package: "firefox".into(),
            wanted: "fedora".into(),
            available: vec!["debian".into(), "flatpak".into()],
        };
        let message = error.to_string();
        assert!(message.contains("`fedora`"), "{message}");
        assert!(message.contains("debian, flatpak"), "{message}");
    }
}
