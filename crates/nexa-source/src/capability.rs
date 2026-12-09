//! What a source can do, said before it is asked to do it.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// One operation a source might support.
///
/// This is a **separate vocabulary from [`nexa_backend::Capability`]** on purpose. That enum answers
/// "what can this distribution manager do to this machine"; this one answers "what can this source
/// tell me, or fetch for me". A source that only searches (a catalogue index) has no business
/// appearing to be a backend, and a backend has no business claiming `resolve` or `download`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceCapability {
    /// Can say whether it exists on this machine at all (nix installed, AUR only on Arch, ...).
    Detect,
    /// Can search its catalogue for a query.
    Search,
    /// Can answer detailed metadata for one package.
    Info,
    /// Can choose a version and an artifact for this machine (the resolver's question).
    Resolve,
    /// Can list what is installed through it.
    ListInstalled,
    /// Can install.
    Install,
    /// Can remove.
    Remove,
    /// Can upgrade.
    Upgrade,
    /// Can refresh its own metadata.
    Refresh,
    /// Can fetch the bytes of an artifact.
    Download,
    /// Verifies bytes it fetched against an expected digest from a trusted source.
    ///
    /// **No source claims this yet, and the `Adapter` trait has no method for it.** The checks that
    /// do exist are not this: [`crate::download::Downloaded::verified`] compares arrived bytes with
    /// the digest the *caller* passed to `download`, which is a different question with its own
    /// honest answer (`false` when nothing was published). A checksum sitting in
    /// [`crate::candidate::PackageMetadata`] is a third thing: it is what the source *said*, not
    /// something Nexa checked.
    ///
    /// Signature checking and post-install integrity checking do not exist at all.
    Verify,
    /// Historically: "can say whether a candidate is compatible with this machine".
    ///
    /// **No adapter claims this and none should.** Even the wording was wrong: deciding whether a
    /// candidate fits is the resolver's job, computed centrally from the candidate's own metadata,
    /// and no source is asked. The `Adapter` trait has no method for it.
    ///
    /// The variant is kept, not deleted, so that a `nexa source info --json` document written by an
    /// older build still deserialises and a stored capability set still round-trips. It is
    /// recognisable and inert: see `docs/sources/adapter-api.md` for the migration note. If the
    /// variant is ever reused, it must mean something an adapter can actually be asked to do.
    ValidateCompatibility,
    /// Can check for a newer version of what it installed.
    CheckUpdates,
}

impl SourceCapability {
    /// Every capability.
    pub const ALL: &'static [Self] = &[
        Self::Detect,
        Self::Search,
        Self::Info,
        Self::Resolve,
        Self::ListInstalled,
        Self::Install,
        Self::Remove,
        Self::Upgrade,
        Self::Refresh,
        Self::Download,
        Self::Verify,
        Self::ValidateCompatibility,
        Self::CheckUpdates,
    ];

    /// Machine name, used in JSON and in `nexa source list`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Detect => "detect",
            Self::Search => "search",
            Self::Info => "info",
            Self::Resolve => "resolve",
            Self::ListInstalled => "list_installed",
            Self::Install => "install",
            Self::Remove => "remove",
            Self::Upgrade => "upgrade",
            Self::Refresh => "refresh",
            Self::Download => "download",
            Self::Verify => "verify",
            Self::ValidateCompatibility => "validate_compatibility",
            Self::CheckUpdates => "check_updates",
        }
    }

    /// What the capability means, for `nexa source info`.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Detect => "reports whether it is usable on this machine",
            Self::Search => "searches its own catalogue",
            Self::Info => "returns detailed metadata for one package",
            Self::Resolve => "chooses a version and an artifact for this machine",
            Self::ListInstalled => "lists what is installed through it",
            Self::Install => "installs a package",
            Self::Remove => "removes a package",
            Self::Upgrade => "upgrades a package",
            Self::Refresh => "refreshes its own metadata",
            Self::Download => "fetches an artifact's bytes",
            Self::Verify => "checks fetched bytes against an expected digest from a trusted source",
            // Printed only if something claims it, which nothing does. Kept accurate anyway so a
            // future reuse cannot inherit a stale sentence.
            Self::ValidateCompatibility => {
                "reserved; no source can answer this, because the resolver decides compatibility"
            }
            Self::CheckUpdates => "reports newer versions of what it installed",
        }
    }
}

impl std::fmt::Display for SourceCapability {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A source's capability set.
///
/// Ordered and deduplicated, so two adapters that claim the same things print the same list and a
/// test can compare sets rather than orderings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SourceCapabilities(BTreeSet<SourceCapability>);

impl SourceCapabilities {
    /// The empty set.
    #[must_use]
    pub fn none() -> Self {
        Self(BTreeSet::new())
    }

    /// From a list.
    #[must_use]
    pub fn from_iter_caps(caps: impl IntoIterator<Item = SourceCapability>) -> Self {
        Self(caps.into_iter().collect())
    }

    /// Whether this set contains `capability`.
    #[must_use]
    pub fn has(&self, capability: SourceCapability) -> bool {
        self.0.contains(&capability)
    }

    /// Add one.
    pub fn insert(&mut self, capability: SourceCapability) {
        self.0.insert(capability);
    }

    /// Everything in the set, in canonical order.
    ///
    /// No `#[must_use]`: the iterator type already carries one, and a second was a lint error.
    pub fn iter(&self) -> impl Iterator<Item = SourceCapability> + '_ {
        self.0.iter().copied()
    }

    /// How many.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the set is empty. A source with no capabilities is a configuration mistake, and
    /// [`crate::Adapter`] implementations are tested for it.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn every_capability_has_a_name_and_a_meaning() {
        for capability in SourceCapability::ALL {
            assert!(!capability.as_str().is_empty());
            assert!(!capability.description().is_empty());
            // The name is snake_case and stable: it is a JSON field and a CLI string.
            assert!(
                capability
                    .as_str()
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_'),
                "{capability}"
            );
        }
    }

    #[test]
    fn the_set_is_ordered_and_deduplicated() {
        let caps = SourceCapabilities::from_iter_caps([
            SourceCapability::Install,
            SourceCapability::Search,
            SourceCapability::Install,
        ]);
        assert_eq!(caps.len(), 2);
        let names: Vec<&str> = caps.iter().map(SourceCapability::as_str).collect();
        assert_eq!(names, ["search", "install"]);
    }

    #[test]
    fn an_empty_set_answers_honestly() {
        let caps = SourceCapabilities::none();
        assert!(caps.is_empty());
        assert!(!caps.has(SourceCapability::Detect));
    }

    #[test]
    fn a_capability_set_serialises_as_a_plain_list() {
        let caps = SourceCapabilities::from_iter_caps([SourceCapability::Search]);
        let text = serde_json::to_string(&caps).unwrap();
        assert_eq!(text, r#"["search"]"#);
    }
}
