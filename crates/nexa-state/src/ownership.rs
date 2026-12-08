//! Who owns a package: Nexa, somebody else, or nobody any more.
//!
//! A package manager cannot answer this. `apt` knows `firefox-esr` is installed; it has no idea
//! whether the user asked for it or Nexa did, and it must not be guessed from a package's origin
//! or its installation time. The only honest source is Nexa's own ledger: an item recorded by a
//! *succeeded* install operation through the *same* backend.
//!
//! That gives four distinguishable answers, and the fourth is not a failure:
//!
//! | Listing has it | Nexa recorded it | Answer |
//! | --- | --- | --- |
//! | yes | yes | [`Ownership::InstalledByNexa`] |
//! | yes | no | [`Ownership::External`] |
//! | no | yes | [`Ownership::PreviouslyInstalledNowAbsent`] |
//! | — | — | [`Ownership::Unknown`] when the question could not be answered at all |
//!
//! [`Ownership::Unknown`] exists so a caller never has to choose between lying and panicking: if
//! the backend could not be asked, or the ledger could not be read, the answer is "unknown" and
//! [`Ownership::may_remove_without_asking`] is false. The safe default is the one that protects a
//! package Nexa did not install.

use std::collections::BTreeMap;

use serde::Serialize;

/// One package's ownership, as the ledger and the backend's listing together determine it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "ownership", rename_all = "kebab-case")]
pub enum Ownership {
    /// A Nexa operation installed it, and the backend still has it.
    InstalledByNexa {
        /// The operation that installed it.
        operation: i64,
        /// Backend that performed it.
        backend: String,
        /// The identifier in that backend's vocabulary.
        package: String,
    },
    /// The backend has it, and no Nexa operation ever recorded installing it.
    ///
    /// This covers both "the user installed it before Nexa existed" and "the user installed it
    /// with `apt` a minute ago"; the ledger cannot tell those apart, and neither claim would be
    /// safe to make.
    External {
        /// Backend that has it.
        backend: String,
        /// Its identifier.
        package: String,
    },
    /// Nexa recorded installing it, and the backend no longer lists it.
    ///
    /// Somebody removed it with the manager's own tools, or the manager's database was rebuilt.
    PreviouslyInstalledNowAbsent {
        /// The operation that installed it.
        operation: i64,
        /// Backend that performed it.
        backend: String,
        /// Its identifier.
        package: String,
    },
    /// Nexa cannot answer: the backend could not be asked, or the ledger could not be read.
    Unknown {
        /// Backend in question.
        backend: String,
        /// Its identifier.
        package: String,
        /// Why the answer is unknown.
        why: String,
    },
}

impl Ownership {
    /// The identifier in the backend's vocabulary.
    #[must_use]
    pub fn package(&self) -> &str {
        match self {
            Self::InstalledByNexa { package, .. }
            | Self::External { package, .. }
            | Self::PreviouslyInstalledNowAbsent { package, .. }
            | Self::Unknown { package, .. } => package,
        }
    }

    /// The backend.
    #[must_use]
    pub fn backend(&self) -> &str {
        match self {
            Self::InstalledByNexa { backend, .. }
            | Self::External { backend, .. }
            | Self::PreviouslyInstalledNowAbsent { backend, .. }
            | Self::Unknown { backend, .. } => backend,
        }
    }

    /// Whether `nexa remove` may take it away as part of an ordinary removal.
    ///
    /// Only a package Nexa installed qualifies. Everything else — a package somebody else put
    /// there, one Nexa once installed and someone else removed, or one Nexa cannot classify —
    /// needs a separate, explicit action that names what is being taken over.
    #[must_use]
    pub fn may_remove_without_asking(&self) -> bool {
        matches!(self, Self::InstalledByNexa { .. })
    }

    /// The machine name used in JSON and in messages.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InstalledByNexa { .. } => "installed-by-nexa",
            Self::External { .. } => "external",
            Self::PreviouslyInstalledNowAbsent { .. } => "previously-installed-now-absent",
            Self::Unknown { .. } => "unknown",
        }
    }

    /// Why a removal is refused, when it is.
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        match self {
            Self::InstalledByNexa { .. } => None,
            Self::External { backend, package } => Some(format!(
                "`{package}` is installed by {backend}, not by Nexa. Removing it would undo a \
                 decision Nexa did not make; pass `--take-over` to say you mean it"
            )),
            Self::PreviouslyInstalledNowAbsent {
                backend, package, ..
            } => Some(format!(
                "Nexa installed `{package}` through {backend}, but {backend} no longer has it — \
                 somebody removed it already, so there is nothing to remove"
            )),
            Self::Unknown {
                backend,
                package,
                why,
            } => Some(format!(
                "Nexa cannot tell who installed `{package}` from {backend}: {why}. It will not \
                 guess; pass `--take-over` to remove it anyway"
            )),
        }
    }
}

/// One package's ownership, in the backend's own vocabulary on both sides.
///
/// The listing says what the manager has, `records` says what Nexa installed, and `removals` says
/// what Nexa has since taken away. A record only counts when a later, confirmed removal has not
/// superseded it — otherwise a package Nexa installed and then removed would look like one it still
/// owns, and `nexa verify` would report it absent for ever. The live apt job found exactly that.
///
/// Only records for *this* identifier are considered, so two packages a manager knows under
/// different names cannot be confused for one another.
///
/// `records` may hold several successes (install, remove with `--take-over`, install again); the
/// newest operation wins, because that is the one `history` should point at.
#[must_use]
pub fn classify_one(
    backend: &str,
    identifier: &str,
    listed: bool,
    records: &[InstallRecord],
    removals: &[RemovalRecord],
) -> Ownership {
    let latest = records
        .iter()
        .filter(|record| record.backend == backend && record.package == identifier)
        .max_by_key(|record| record.operation, &[]);
    let removed_after = removals
        .iter()
        .filter(|removal| removal.backend == backend && removal.package == identifier)
        .map(|removal| removal.operation)
        .max();
    let latest = match (latest, removed_after) {
        (Some(record), Some(removed)) if removed > record.operation => None,
        (record, _) => record,
    };
    match (listed, latest) {
        (true, Some(record)) => Ownership::InstalledByNexa {
            operation: record.operation,
            backend: backend.to_string(),
            package: identifier.to_string(),
        },
        (true, None) => Ownership::External {
            backend: backend.to_string(),
            package: identifier.to_string(),
        },
        (false, Some(record)) => Ownership::PreviouslyInstalledNowAbsent {
            operation: record.operation,
            backend: backend.to_string(),
            package: identifier.to_string(),
        },
        (false, None) => Ownership::Unknown {
            backend: backend.to_string(),
            package: identifier.to_string(),
            why: "the backend does not list it and Nexa has no record of installing it".to_string(),
        },
    }
}

/// A fact from the ledger: this operation installed this identifier through this backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallRecord {
    /// Backend that performed the operation.
    pub backend: String,
    /// The identifier the *backend* uses, which is what a listing and a `remove` both speak. The
    /// Nexa id the user typed is the item's `package_id` and is not needed to answer ownership.
    pub package: String,
    /// Operation id.
    pub operation: i64,
    /// When it succeeded.
    pub finished_at: Option<String>,
}

/// A fact from the ledger: this operation took this identifier away through this backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalRecord {
    /// Backend that performed the removal.
    pub backend: String,
    /// The identifier in the backend's vocabulary.
    pub package: String,
    /// Operation id.
    pub operation: i64,
}

/// Installs that a later, confirmed removal has not taken away.
///
/// `nexa verify` asks the manager about every recorded install. Without this filter a package Nexa
/// installed and then removed stays in the question for ever, and a clean machine keeps reporting
/// it absent — which is precisely what the live apt job did after a confirmed removal.
#[must_use]
pub fn still_installed(
    installs: Vec<InstallRecord>,
    removals: &[RemovalRecord],
) -> Vec<InstallRecord> {
    installs
        .into_iter()
        .filter(|install| {
            let removed_after = removals
                .iter()
                .filter(|removal| {
                    removal.backend == install.backend && removal.package == install.package
                })
                .map(|removal| removal.operation)
                .max();
            !removed_after.is_some_and(|operation| operation > install.operation)
        })
        .collect()
}

/// Classify the packages a backend lists.
///
/// `records` is the ledger, already filtered to succeeded installs; `listing` is what the backend
/// says it has. The result is ordered like `listing`, so a caller can zip the two.
///
/// A record whose package is not in the listing becomes
/// [`Ownership::PreviouslyInstalledNowAbsent`] — the caller passes those in `records`, not in
/// `listing`, so it can report a package somebody removed behind Nexa's back. Records for other
/// backends are ignored.
#[must_use]
pub fn classify(backend: &str, listing: &[String], records: &[InstallRecord]) -> Vec<Ownership> {
    let mut by_package: BTreeMap<&str, &InstallRecord> = BTreeMap::new();
    for record in records {
        if record.backend != backend {
            continue;
        }
        // The most recent success wins: a package installed, removed and installed again is
        // owned by the latest operation, which is the one `history` should point at.
        let replace = by_package
            .get(record.package.as_str())
            .is_none_or(|current| record.operation > current.operation);
        if replace {
            by_package.insert(record.package.as_str(), record);
        }
    }

    let mut out = Vec::new();
    for package in listing {
        match by_package.get(package.as_str()) {
            Some(record) => out.push(Ownership::InstalledByNexa {
                operation: record.operation,
                backend: backend.to_string(),
                package: package.clone(),
            }),
            None => out.push(Ownership::External {
                backend: backend.to_string(),
                package: package.clone(),
            }),
        }
    }
    for (package, record) in by_package {
        if !listing.iter().any(|installed| installed == package) {
            out.push(Ownership::PreviouslyInstalledNowAbsent {
                operation: record.operation,
                backend: backend.to_string(),
                package: package.to_string(),
            });
        }
    }
    out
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

    fn record(package: &str, operation: i64) -> InstallRecord {
        InstallRecord {
            backend: "apt".into(),
            package: package.into(),
            operation,
            finished_at: Some("2026-01-01T00:00:00Z".into()),
        }
    }

    #[test]
    fn a_package_the_ledger_recorded_is_nexas() {
        let ownership = classify(
            "apt",
            &["firefox-esr".to_string()],
            &[record("firefox-esr", 3)],
        );
        assert_eq!(ownership.len(), 1);
        assert_eq!(ownership[0].as_str(), "installed-by-nexa");
        assert!(ownership[0].may_remove_without_asking());
        assert!(ownership[0].refusal().is_none());
    }

    #[test]
    fn a_record_owns_the_identifier_the_backend_uses() {
        // The ledger records the manager's own name (`org.gnome.Calculator`), not the Nexa id the
        // user typed. Ownership is decided against the listing, which speaks that same name —
        // migration 7 made the ledger able to state it, after the live apt job showed the two
        // spellings being compared against each other.
        let records = vec![InstallRecord {
            backend: "flatpak".into(),
            package: "org.gnome.Calculator".into(),
            operation: 7,
            finished_at: None,
        }];
        let verdict = classify_one("flatpak", "org.gnome.Calculator", true, &records, &[]);
        assert!(verdict.may_remove_without_asking());
        assert_eq!(verdict.package(), "org.gnome.Calculator");
        assert!(matches!(
            verdict,
            Ownership::InstalledByNexa { operation: 7, .. }
        ));
        // A record under a *different* identifier is somebody else's package.
        let other = classify_one("flatpak", "org.gnome.Maps", true, &records, &[]);
        assert!(!other.may_remove_without_asking());
    }

    #[test]
    fn a_listed_package_with_no_record_for_this_backend_is_external() {
        let records = vec![InstallRecord {
            backend: "apt".into(),
            package: "calculator".into(),
            operation: 3,
            finished_at: None,
        }];
        let verdict = classify_one("flatpak", "org.gnome.Calculator", true, &records, &[]);
        assert_eq!(
            verdict,
            Ownership::External {
                backend: "flatpak".into(),
                package: "org.gnome.Calculator".into(),
            }
        );
        assert!(!verdict.may_remove_without_asking());
    }

    #[test]
    fn a_record_without_the_package_in_the_listing_is_nothing_to_remove() {
        let records = vec![record("calculator", 4)];
        let verdict = classify_one("apt", "calculator", false, &records, &[]);
        assert!(matches!(
            verdict,
            Ownership::PreviouslyInstalledNowAbsent { operation: 4, .. }
        ));
        assert!(!verdict.may_remove_without_asking());
    }

    #[test]
    fn the_newest_install_is_the_one_history_points_at() {
        let records = vec![record("calculator", 2), record("calculator", 9)];
        let verdict = classify_one("apt", "calculator", true, &records, &[]);
        assert!(matches!(
            verdict,
            Ownership::InstalledByNexa { operation: 9, .. }
        ));
    }

    #[test]
    fn a_confirmed_removal_after_the_install_leaves_nothing_to_own() {
        // The live apt job: install, remove, then `verify` still asked apt about `hello` and
        // reported a clean machine as broken. A record a later removal has superseded is history,
        // not ownership.
        let records = vec![record("hello", 3)];
        let removals = vec![RemovalRecord {
            backend: "apt".into(),
            package: "hello".into(),
            operation: 5,
        }];
        let verdict = classify_one("apt", "hello", false, &records, &removals);
        assert!(matches!(verdict, Ownership::Unknown { .. }), "{verdict:?}");
        // And with the package still listed — somebody reinstalled it — it is theirs, not Nexa's.
        let back = classify_one("apt", "hello", true, &records, &removals);
        assert!(!back.may_remove_without_asking(), "{back:?}");
    }

    #[test]
    fn an_install_after_the_removal_is_the_newest_word() {
        // Install, remove, install again. That is Nexa's package, and the removal must not keep
        // answering for it.
        let records = vec![record("hello", 6)];
        let removals = vec![RemovalRecord {
            backend: "apt".into(),
            package: "hello".into(),
            operation: 5,
        }];
        let verdict = classify_one("apt", "hello", true, &records, &removals);
        assert!(matches!(
            verdict,
            Ownership::InstalledByNexa { operation: 6, .. }
        ));
    }

    #[test]
    fn a_removal_of_another_package_does_not_clear_this_one() {
        let records = vec![record("hello", 3)];
        let removals = vec![RemovalRecord {
            backend: "apt".into(),
            package: "hello-world".into(),
            operation: 9,
        }];
        let verdict = classify_one("apt", "hello", true, &records, &removals);
        assert!(verdict.may_remove_without_asking(), "{verdict:?}");
    }

    #[test]
    fn still_installed_drops_only_what_a_later_removal_took_away() {
        let installs = vec![record("a", 1), record("b", 2)];
        let removals = vec![RemovalRecord {
            backend: "apt".into(),
            package: "a".into(),
            operation: 4,
        }];
        let left = still_installed(installs, &removals);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].package, "b");
    }

    #[test]
    fn a_package_the_ledger_never_saw_is_external_and_cannot_be_removed_silently() {
        let ownership = classify("apt", &["nginx".to_string()], &[]);
        assert_eq!(ownership[0].as_str(), "external");
        assert!(!ownership[0].may_remove_without_asking());
        let refusal = ownership[0].refusal().expect("a refusal");
        assert!(refusal.contains("not by Nexa"), "{refusal}");
        assert!(refusal.contains("--take-over"), "{refusal}");
    }

    #[test]
    fn a_record_for_a_package_the_backend_lost_is_reported_as_absent() {
        let ownership = classify("apt", &[], &[record("firefox-esr", 4)]);
        assert_eq!(ownership.len(), 1);
        assert_eq!(ownership[0].as_str(), "previously-installed-now-absent");
        assert!(!ownership[0].may_remove_without_asking());
        assert!(
            ownership[0]
                .refusal()
                .expect("a refusal")
                .contains("no longer has it")
        );
    }

    #[test]
    fn records_for_another_backend_are_ignored() {
        let mut other = record("firefox-esr", 9);
        other.backend = "dnf".into();
        let ownership = classify("apt", &["firefox-esr".to_string()], &[other]);
        assert_eq!(ownership[0].as_str(), "external");
    }

    #[test]
    fn the_latest_operation_owns_the_package() {
        let ownership = classify(
            "apt",
            &["firefox-esr".to_string()],
            &[record("firefox-esr", 2), record("firefox-esr", 7)],
        );
        match &ownership[0] {
            Ownership::InstalledByNexa { operation, .. } => assert_eq!(*operation, 7),
            other => panic!("expected ownership, got {other:?}"),
        }
    }

    #[test]
    fn listing_order_is_preserved_so_a_caller_can_zip() {
        let listing = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let ownership = classify("apt", &listing, &[record("b", 1)]);
        assert_eq!(
            ownership.iter().map(Ownership::package).collect::<Vec<_>>(),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn unknown_is_a_state_and_it_refuses_rather_than_guesses() {
        let ownership = Ownership::Unknown {
            backend: "apt".into(),
            package: "nginx".into(),
            why: "the ledger is unreadable".into(),
        };
        assert_eq!(ownership.as_str(), "unknown");
        assert!(!ownership.may_remove_without_asking());
        assert!(
            ownership
                .refusal()
                .expect("a refusal")
                .contains("will not guess")
        );
    }
}
