//! The one place that knows which sources exist, in what order, and whether they are usable.

use crate::adapter::{Adapter, SourceError};
use crate::capability::SourceCapability;
use crate::identity::{PackageIdentifier, SourceKind};
use crate::model::TrustLevel;

/// A configured source and its position in the priority order.
#[derive(Debug)]
pub struct Entry {
    /// The adapter.
    pub adapter: Box<dyn Adapter>,
    /// Lower wins. Ties are broken by id, so the order is total and reproducible.
    pub priority: u32,
}

/// Every source Nexa knows about, enabled or not, in priority order.
///
/// The registry is deliberately a plain collection rather than a service locator with global state:
/// adding a source is one `register` call, and a test builds a registry with exactly the sources it
/// is about. Nothing in the resolver names a concrete source; it asks the registry.
#[derive(Debug, Default)]
pub struct Registry {
    entries: Vec<Entry>,
}

impl Registry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a source. A second registration with the same id replaces the first, so a test or a
    /// configuration can refine a default rather than accumulating duplicates.
    pub fn register(&mut self, adapter: Box<dyn Adapter>, priority: u32) {
        let id = adapter.descriptor().id.clone();
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|entry| entry.adapter.descriptor().id == id)
        {
            *existing = Entry { adapter, priority };
        } else {
            self.entries.push(Entry { adapter, priority });
        }
        self.entries.sort_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then_with(|| a.adapter.descriptor().id.cmp(&b.adapter.descriptor().id))
        });
    }

    /// Every source, in priority order.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// One source by id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&dyn Adapter> {
        self.entries
            .iter()
            .find(|entry| entry.adapter.descriptor().id == id)
            .map(|entry| entry.adapter.as_ref())
    }

    /// Every source with a capability, in priority order.
    #[must_use]
    pub fn supporting(&self, capability: SourceCapability) -> Vec<&dyn Adapter> {
        self.entries
            .iter()
            .filter(|entry| entry.adapter.supports(capability))
            .map(|entry| entry.adapter.as_ref())
            .collect()
    }

    /// The sources that could serve this identifier, in priority order.
    ///
    /// Identifier-driven rather than name-driven: a `github:` id is never matched against a
    /// catalogue that happens to contain a package of the same name. A native name reaches only
    /// the manager it names; a catalogue name reaches every configured catalogue, and priority
    /// decides which one answers first.
    #[must_use]
    pub fn serving(&self, id: &PackageIdentifier) -> Vec<&dyn Adapter> {
        self.entries
            .iter()
            .filter(|entry| {
                let descriptor = entry.adapter.descriptor();
                let manager = descriptor.manager.as_deref();
                id.is_served_by(descriptor.kind, manager)
            })
            .map(|entry| entry.adapter.as_ref())
            .collect()
    }

    /// The sources that are usable right now, with the reason each unusable one gave.
    ///
    /// A search across every source calls this once and reports the unavailable ones as rows rather
    /// than silently omitting them: "no results" and "three sources were unreachable" are different
    /// answers, and only one of them means the package does not exist.
    #[must_use]
    pub fn usable(&self) -> (Vec<&dyn Adapter>, Vec<(String, SourceError)>) {
        let mut usable = Vec::new();
        let mut unusable = Vec::new();
        for entry in &self.entries {
            let adapter = entry.adapter.as_ref();
            if !adapter.descriptor().enabled {
                continue;
            }
            match adapter.available() {
                Ok(()) => usable.push(adapter),
                Err(error) => unusable.push((adapter.descriptor().id.clone(), error)),
            }
        }
        (usable, unusable)
    }

    /// How many sources are registered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The lowest trust any source in a set of candidates has, for a plan's summary line.
    #[must_use]
    pub fn lowest_trust(&self) -> Option<TrustLevel> {
        self.entries
            .iter()
            .filter(|entry| entry.adapter.descriptor().enabled)
            .map(|entry| entry.adapter.descriptor().trust)
            .min()
    }
}

/// Whether a source kind can ever be installed from by Nexa itself, as opposed to by a manager it
/// delegates to. Used by the resolver to decide whether the artifact path applies.
#[must_use]
pub fn installs_artifacts(kind: SourceKind) -> bool {
    matches!(
        kind,
        SourceKind::Nexa
            | SourceKind::Github
            | SourceKind::AppImage
            | SourceKind::Portable
            | SourceKind::Nix
            | SourceKind::Nixpkgs
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use async_trait::async_trait;

    use super::*;
    use crate::capability::SourceCapabilities;
    use crate::model::{SourceDescriptor, Transport};

    #[derive(Debug)]
    struct Stub {
        descriptor: SourceDescriptor,
        usable: bool,
    }

    impl Stub {
        fn new(id: &str, kind: SourceKind, caps: &[SourceCapability], usable: bool) -> Self {
            let mut descriptor = SourceDescriptor::new(
                id,
                id,
                kind,
                Transport::Local,
                SourceCapabilities::from_iter_caps(caps.iter().copied()),
                TrustLevel::UserTrusted,
            );
            if kind == SourceKind::Native {
                descriptor = descriptor.for_manager(id);
            }
            Self { descriptor, usable }
        }
    }

    #[async_trait]
    impl Adapter for Stub {
        fn descriptor(&self) -> &SourceDescriptor {
            &self.descriptor
        }

        fn available(&self) -> Result<(), SourceError> {
            if self.usable {
                Ok(())
            } else {
                Err(SourceError::Unavailable {
                    origin: self.descriptor.id.clone(),
                    detail: "the tool is not installed".into(),
                })
            }
        }
    }

    fn registry() -> Registry {
        let mut registry = Registry::new();
        registry.register(
            Box::new(Stub::new(
                "apt",
                SourceKind::Native,
                &[SourceCapability::Search, SourceCapability::Install],
                true,
            )),
            10,
        );
        registry.register(
            Box::new(Stub::new(
                "nixpkgs",
                SourceKind::Nixpkgs,
                &[SourceCapability::Search, SourceCapability::Install],
                true,
            )),
            40,
        );
        registry.register(
            Box::new(Stub::new(
                "aur",
                SourceKind::Aur,
                &[SourceCapability::Search],
                false,
            )),
            50,
        );
        registry
    }

    #[test]
    fn sources_come_out_in_priority_order() {
        let registry = registry();
        let ids: Vec<&str> = registry
            .entries()
            .iter()
            .map(|entry| entry.adapter.descriptor().id.as_str())
            .collect();
        assert_eq!(ids, ["apt", "nixpkgs", "aur"]);
    }

    #[test]
    fn registering_twice_replaces_rather_than_duplicates() {
        let mut registry = registry();
        registry.register(
            Box::new(Stub::new(
                "apt",
                SourceKind::Native,
                &[SourceCapability::Search],
                true,
            )),
            5,
        );
        assert_eq!(registry.len(), 3);
        let ids: Vec<&str> = registry
            .entries()
            .iter()
            .map(|entry| entry.adapter.descriptor().id.as_str())
            .collect();
        assert_eq!(ids, ["apt", "nixpkgs", "aur"], "apt moved to the front");
    }

    #[test]
    fn an_unusable_source_is_named_rather_than_dropped() {
        let registry = registry();
        let (usable, unusable) = registry.usable();
        assert_eq!(usable.len(), 2);
        assert_eq!(unusable.len(), 1);
        let (id, error) = unusable
            .first()
            .map(|(id, error)| (id.as_str(), error.to_string()))
            .expect("aur is the one unusable source");
        assert_eq!(id, "aur");
        assert!(error.contains("not installed"), "{error}");
    }

    #[test]
    fn a_search_asks_only_the_sources_that_claim_it() {
        let registry = registry();
        let ids: Vec<&str> = registry
            .supporting(SourceCapability::Search)
            .iter()
            .map(|adapter| adapter.descriptor().id.as_str())
            .collect();
        assert_eq!(ids, ["apt", "nixpkgs", "aur"]);
        // Nothing claims refresh here, so the list is empty rather than the whole registry.
        assert!(registry.supporting(SourceCapability::Refresh).is_empty());
    }

    #[test]
    fn a_native_name_reaches_only_the_manager_it_names() {
        // Two native sources on one machine is the ordinary case (apt and a snap or flatpak
        // source); asking for `apt:firefox` must not ask dnf's namesake or a catalogue's.
        let mut registry = registry();
        registry.register(
            Box::new(Stub::new(
                "dnf",
                SourceKind::Native,
                &[SourceCapability::Search],
                true,
            )),
            20,
        );
        let apt: PackageIdentifier = "apt:firefox".parse().unwrap();
        let ids: Vec<&str> = registry
            .serving(&apt)
            .iter()
            .map(|adapter| adapter.descriptor().id.as_str())
            .collect();
        assert_eq!(ids, ["apt"]);
        let dnf: PackageIdentifier = "dnf:firefox".parse().unwrap();
        let ids: Vec<&str> = registry
            .serving(&dnf)
            .iter()
            .map(|adapter| adapter.descriptor().id.as_str())
            .collect();
        assert_eq!(ids, ["dnf"]);
    }

    #[test]
    fn an_identifier_reaches_only_its_own_kind() {
        let registry = registry();
        let nix: PackageIdentifier = "nixpkgs:firefox".parse().unwrap();
        let ids: Vec<&str> = registry
            .serving(&nix)
            .iter()
            .map(|adapter| adapter.descriptor().id.as_str())
            .collect();
        assert_eq!(ids, ["nixpkgs"]);
        let aur: PackageIdentifier = "aur:yay".parse().unwrap();
        assert_eq!(registry.serving(&aur).len(), 1);
        // A native name reaches the native source, and never the catalogue with the same name.
        let apt: PackageIdentifier = "apt:firefox".parse().unwrap();
        let ids: Vec<&str> = registry
            .serving(&apt)
            .iter()
            .map(|adapter| adapter.descriptor().id.as_str())
            .collect();
        assert_eq!(ids, ["apt"]);
    }

    #[test]
    fn the_lowest_trust_is_reported_from_enabled_sources() {
        let registry = registry();
        assert_eq!(registry.lowest_trust(), Some(TrustLevel::UserTrusted));
    }
}
