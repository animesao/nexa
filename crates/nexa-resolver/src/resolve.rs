//! Resolution: requests → verified manifests → ordered steps.

use std::collections::{BTreeMap, BTreeSet};

use semver::Version;
use tracing::debug;

use nexa_manifest::{Channel, DependencyKind, Manifest};
use nexa_repository::{LocalRegistry, PackageEntry};

use crate::error::ResolverError;
use crate::graph::{ResolutionGraph, ResolvedNode};
use crate::plan::{InstallReason, Plan, Step, SystemChange};

/// Maximum dependency depth before the resolver refuses to continue.
pub const MAX_DEPTH: usize = 64;

/// One thing the user asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Package id.
    pub id: String,
    /// Optional version requirement (semver syntax).
    pub requirement: Option<String>,
}

impl Request {
    /// A request for a package id.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            requirement: None,
        }
    }

    /// A request constrained by a version requirement.
    ///
    /// # Errors
    /// [`ResolverError::NoMatchingVersion`] with the parser message when the requirement is
    /// malformed.
    pub fn with_requirement(
        id: impl Into<String>,
        requirement: impl Into<String>,
    ) -> Result<Self, ResolverError> {
        let id = id.into();
        let requirement = requirement.into();
        semver::VersionReq::parse(&requirement).map_err(|e| ResolverError::NoMatchingVersion {
            id: id.clone(),
            requirement: requirement.clone(),
            available: e.to_string(),
        })?;
        Ok(Self {
            id,
            requirement: Some(requirement),
        })
    }
}

/// What is already installed, used to decide keep/upgrade and to check conflicts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstalledState {
    /// Installed package id → version.
    pub packages: BTreeMap<String, Version>,
    /// Installed package names that Nexa did not plan (used for conflict checks only).
    pub foreign: BTreeSet<String>,
}

impl InstalledState {
    /// Record an installed package.
    pub fn insert(&mut self, id: impl Into<String>, version: Version) {
        self.packages.insert(id.into(), version);
    }

    /// Derive the state from a backend listing.
    ///
    /// Backends report what the profile holds, not Nexa's ids: a Nix profile lists
    /// `firefox-128.0.0` (or an attribute path). This recovers `(id, version)` from the
    /// store-path name by finding the longest suffix that parses as SemVer, and records names
    /// it cannot split as foreign, so they still take part in conflict checks.
    #[must_use]
    pub fn from_backend(packages: &[nexa_backend::InstalledPackage]) -> Self {
        let mut state = Self::default();
        for package in packages {
            let name = package
                .store_path
                .as_ref()
                .map_or(package.name.as_str(), nexa_backend::StorePath::name);
            match split_store_name(name) {
                Some((id, version)) => {
                    state.packages.insert(id, version);
                }
                None => {
                    state.foreign.insert(package.name.clone());
                    if name != package.name {
                        state.foreign.insert(name.to_string());
                    }
                }
            }
        }
        state
    }

    /// Whether a package is installed.
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.packages.contains_key(id)
    }
}

/// Resolution state for one `plan()` call.
///
/// Bundling the graph, the cycle stack and the resolved manifests keeps [`Walk::visit`] a plain
/// recursive method rather than a function with eight parameters, and it makes the intermediate
/// state impossible to observe from outside the resolver.
#[derive(Debug)]
struct Walk<'r, 'a> {
    resolver: &'r Resolver<'a>,
    installed: &'r InstalledState,
    graph: ResolutionGraph,
    visiting: Vec<String>,
    resolved: BTreeMap<String, (Manifest, PackageEntry, Channel)>,
}

impl<'r, 'a> Walk<'r, 'a> {
    fn new(resolver: &'r Resolver<'a>, installed: &'r InstalledState) -> Self {
        Self {
            resolver,
            installed,
            graph: ResolutionGraph::default(),
            visiting: Vec::new(),
            resolved: BTreeMap::new(),
        }
    }

    fn visit(
        &mut self,
        request: &Request,
        parent: Option<&str>,
        depth: usize,
    ) -> Result<(), ResolverError> {
        if depth > MAX_DEPTH {
            return Err(ResolverError::TooDeep(MAX_DEPTH));
        }
        if let Some(position) = self.visiting.iter().position(|id| id == &request.id) {
            let mut chain: Vec<String> = self.visiting.get(position..).unwrap_or_default().to_vec();
            chain.push(request.id.clone());
            return Err(ResolverError::Cycle { chain });
        }
        if self.graph.contains(&request.id) {
            // Already resolved: check the requirement is satisfied by the chosen version.
            if let (Some(requirement), Some(version)) = (
                request.requirement.as_deref(),
                self.graph.version_of(&request.id),
            ) {
                if !requirement_matches(requirement, version) {
                    return Err(ResolverError::NoMatchingVersion {
                        id: request.id.clone(),
                        requirement: requirement.to_string(),
                        available: version.to_string(),
                    });
                }
            }
            return Ok(());
        }

        let resolver = self.resolver;
        let (channel, entry) = resolver
            .registry
            .resolve(
                &request.id,
                resolver.channel,
                &resolver.system,
                resolver.allow_fallback,
            )
            .map_err(map_lookup_error)?;
        let entry = entry.clone();

        // A package that conflicts with something already installed or already planned is
        // rejected before it ever reaches the plan, whatever order it was requested in.
        Self::check_new_node_conflicts(
            &request.id,
            &resolver.registry.manifest(&entry)?,
            self.installed,
            &self.graph,
        )?;

        if let Some(requirement) = &request.requirement {
            if !requirement_matches(requirement, &entry.version) {
                let available = resolver
                    .registry
                    .versions(&request.id)
                    .iter()
                    .map(|(_, e)| e.version.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(ResolverError::NoMatchingVersion {
                    id: request.id.clone(),
                    requirement: requirement.clone(),
                    available,
                });
            }
        }

        let manifest = resolver.registry.manifest(&entry)?;
        check_identity(&manifest, &entry)?;
        Self::check_reproducible(&manifest)?;
        self.resolved.insert(
            request.id.clone(),
            (manifest.clone(), entry.clone(), channel),
        );

        self.visiting.push(request.id.clone());
        for dependency in &manifest.dependencies {
            if dependency.kind != DependencyKind::Runtime {
                continue;
            }
            let child = Request {
                id: dependency.id.to_string(),
                requirement: dependency.version.clone(),
            };
            self.visit(&child, Some(&request.id), depth + 1)?;
        }
        self.visiting.pop();

        self.graph.insert(ResolvedNode {
            id: request.id.clone(),
            version: entry.version.clone(),
            manifest_path: entry.manifest_path.clone(),
            repository: self.resolver.registry.descriptor().id.clone(),
            channel: channel.to_string(),
            dependencies: manifest
                .dependencies
                .iter()
                .filter(|d| d.kind == DependencyKind::Runtime)
                .map(|d| d.id.to_string())
                .collect(),
            requested: parent.is_none(),
        });
        debug!(id = %request.id, version = %entry.version, "resolved");
        Ok(())
    }
    fn check_reproducible(manifest: &Manifest) -> Result<(), ResolverError> {
        if manifest.build.flake.is_local() {
            return Err(ResolverError::NotReproducible {
                id: manifest.package.id.to_string(),
                reason: "the build input is a local path rather than a pinned revision".into(),
            });
        }
        if manifest.build.flake.revision.is_none() && manifest.build.locked_inputs.is_empty() {
            return Err(ResolverError::NotReproducible {
                id: manifest.package.id.to_string(),
                reason: "neither a pinned flake revision nor locked inputs are recorded".into(),
            });
        }
        Ok(())
    }

    fn check_new_node_conflicts(
        id: &str,
        manifest: &Manifest,
        installed: &InstalledState,
        graph: &ResolutionGraph,
    ) -> Result<(), ResolverError> {
        for dependency in &manifest.dependencies {
            if dependency.kind != DependencyKind::Conflict {
                continue;
            }
            let other = dependency.id.to_string();
            if graph.contains(&other) {
                return Err(ResolverError::Conflict {
                    a: id.to_string(),
                    b: other,
                });
            }
            if installed.contains(&other) || installed.foreign.contains(&other) {
                return Err(ResolverError::InstalledConflict {
                    package: id.to_string(),
                    installed: other,
                });
            }
        }
        Ok(())
    }

    fn check_conflicts(
        resolved: &BTreeMap<String, (Manifest, PackageEntry, Channel)>,
        installed: &InstalledState,
    ) -> Result<(), ResolverError> {
        let planned: BTreeSet<&String> = resolved.keys().collect();
        for (id, (manifest, _, _)) in resolved {
            for dependency in &manifest.dependencies {
                if dependency.kind != DependencyKind::Conflict {
                    continue;
                }
                let other = dependency.id.to_string();
                if planned.contains(&other) {
                    return Err(ResolverError::Conflict {
                        a: id.clone(),
                        b: other,
                    });
                }
                if installed.contains(&other) || installed.foreign.contains(&other) {
                    return Err(ResolverError::InstalledConflict {
                        package: id.clone(),
                        installed: other,
                    });
                }
            }
        }
        Ok(())
    }
}

/// Resolver over one registry.
#[derive(Debug)]
pub struct Resolver<'a> {
    registry: &'a LocalRegistry,
    channel: Channel,
    system: String,
    allow_fallback: bool,
}

impl<'a> Resolver<'a> {
    /// Create a resolver.
    #[must_use]
    pub fn new(
        registry: &'a LocalRegistry,
        channel: Channel,
        system: impl Into<String>,
        allow_fallback: bool,
    ) -> Self {
        Self {
            registry,
            channel,
            system: system.into(),
            allow_fallback,
        }
    }

    /// Resolve requests into a plan.
    ///
    /// # Errors
    /// Any [`ResolverError`]: unknown package, no matching version, cycle, conflict, or a
    /// manifest that is not reproducible.
    pub fn plan(
        &self,
        requests: &[Request],
        installed: &InstalledState,
    ) -> Result<Plan, ResolverError> {
        if requests.is_empty() {
            return Ok(Plan::new(self.channel, self.system.clone()));
        }

        let mut walk = Walk::new(self, installed);
        for request in requests {
            walk.visit(request, None, 0)?;
        }
        Walk::check_conflicts(&walk.resolved, installed)?;

        let graph = walk.graph;
        let mut plan = Plan::new(self.channel, self.system.clone());
        for id in graph.order() {
            let node = graph
                .get(id)
                .ok_or_else(|| ResolverError::NotFound(id.clone()))?;
            let reason = if node.requested {
                InstallReason::Requested
            } else {
                InstallReason::Dependency {
                    parent: parent_of(&graph, id).unwrap_or_default(),
                }
            };
            match installed.packages.get(id) {
                Some(current) if *current == node.version => {
                    plan.steps.push(Step::Change(SystemChange::Keep {
                        id: id.clone(),
                        version: node.version.clone(),
                        reason,
                    }));
                }
                Some(current) => {
                    plan.steps.push(Step::Change(SystemChange::Upgrade {
                        id: id.clone(),
                        from: current.clone(),
                        to: node.version.clone(),
                        node: node.clone(),
                    }));
                }
                None => {
                    plan.steps.push(Step::Change(SystemChange::Install {
                        node: node.clone(),
                        reason,
                    }));
                }
            }
        }
        Ok(plan)
    }
}

/// Split a store-path name (`firefox-128.0.0`, `python3.11-requests-2.31.0`) into id and
/// version.
///
/// Versions are matched from the right: the longest suffix that is valid SemVer wins, which
/// keeps hyphenated ids intact. `hello-2.12.1` and `libre-office-24.2.5` both split correctly;
/// `bash` alone has no version and is reported as `None`.
#[must_use]
pub fn split_store_name(name: &str) -> Option<(String, Version)> {
    for (index, _) in name.match_indices('-') {
        let candidate = name.get(index + 1..)?;
        if let Ok(version) = Version::parse(candidate) {
            let id = name.get(..index)?;
            if !id.is_empty() {
                return Some((id.to_string(), version));
            }
        }
    }
    None
}

/// Translate repository lookup failures into resolver errors, so callers see one error type.
fn map_lookup_error(error: nexa_repository::RepositoryError) -> ResolverError {
    use nexa_repository::RepositoryError as Repo;
    match error {
        Repo::PackageNotFound(id) => ResolverError::NotFound(id),
        Repo::NotAvailable {
            id,
            channel,
            system,
        } => ResolverError::Incompatible {
            id,
            system,
            channel,
        },
        other => ResolverError::Repository(other),
    }
}

fn requirement_matches(requirement: &str, version: &Version) -> bool {
    semver::VersionReq::parse(requirement).is_ok_and(|req| req.matches(version))
}

fn check_identity(manifest: &Manifest, entry: &PackageEntry) -> Result<(), ResolverError> {
    if manifest.package.id.as_str() != entry.id || manifest.package.version != entry.version {
        return Err(ResolverError::Repository(
            nexa_repository::RepositoryError::ManifestMismatch {
                id: entry.id.clone(),
            },
        ));
    }
    Ok(())
}

fn parent_of(graph: &ResolutionGraph, id: &str) -> Option<String> {
    graph
        .nodes()
        .into_iter()
        .find(|node| node.dependencies.iter().any(|dependency| dependency == id))
        .map(|node| node.id.clone())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use nexa_repository::testing::FixtureRepo;

    use super::*;

    fn repo() -> FixtureRepo {
        FixtureRepo::new()
    }

    fn plan_for(repo: &FixtureRepo, ids: &[&str]) -> Result<Plan, ResolverError> {
        let registry = LocalRegistry::open(repo.path()).unwrap();
        let resolver = Resolver::new(&registry, Channel::Stable, "x86_64-linux", false);
        let requests: Vec<Request> = ids.iter().map(|id| Request::new(*id)).collect();
        resolver.plan(&requests, &InstalledState::default())
    }

    #[test]
    fn resolves_a_single_package() {
        let repo = repo();
        let plan = plan_for(&repo, &["firefox"]).unwrap();
        assert_eq!(plan.steps.len(), 1);
        let Step::Change(SystemChange::Install { node, reason }) = &plan.steps[0] else {
            panic!("expected install");
        };
        assert_eq!(node.id, "firefox");
        assert_eq!(reason, &InstallReason::Requested);
        assert!(plan.changes_profile());
    }

    #[test]
    fn reports_missing_packages() {
        let repo = repo();
        assert!(matches!(
            plan_for(&repo, &["notapackage"]),
            Err(ResolverError::NotFound(_))
        ));
    }

    #[test]
    fn orders_dependencies_before_dependants() {
        let repo = repo();
        nexa_repository::testing::write_manifest(
            &repo,
            "prog",
            "1.0.0",
            "stable",
            &["x86_64-linux"],
            &[("libx", DependencyKind::Runtime, None)],
            &[],
        );
        nexa_repository::testing::write_manifest(
            &repo,
            "libx",
            "2.0.0",
            "stable",
            &["x86_64-linux"],
            &[],
            &[],
        );

        let plan = plan_for(&repo, &["prog"]).unwrap();
        let ids: Vec<&str> = plan.steps.iter().map(Step::package).collect();
        assert_eq!(ids, vec!["libx", "prog"]);
        let Step::Change(SystemChange::Install { reason, .. }) = &plan.steps[0] else {
            panic!("expected install");
        };
        assert_eq!(
            reason,
            &InstallReason::Dependency {
                parent: "prog".into()
            }
        );
    }

    #[test]
    fn detects_cycles() {
        let repo = repo();
        nexa_repository::testing::write_manifest(
            &repo,
            "liba",
            "1.0.0",
            "stable",
            &["x86_64-linux"],
            &[("libb", DependencyKind::Runtime, None)],
            &[],
        );
        nexa_repository::testing::write_manifest(
            &repo,
            "libb",
            "1.0.0",
            "stable",
            &["x86_64-linux"],
            &[("liba", DependencyKind::Runtime, None)],
            &[],
        );
        let err = plan_for(&repo, &["liba"]).unwrap_err();
        match err {
            ResolverError::Cycle { chain } => {
                assert!(chain.first() == chain.last());
                assert!(chain.len() >= 3);
            }
            other => panic!("expected cycle, got {other:?}"),
        }
    }

    #[test]
    fn honours_version_requirements() {
        let repo = repo();
        let registry = LocalRegistry::open(repo.path()).unwrap();
        let resolver = Resolver::new(&registry, Channel::Stable, "x86_64-linux", false);
        let request = Request::with_requirement("firefox", ">=200").unwrap();
        let err = resolver
            .plan(&[request], &InstalledState::default())
            .unwrap_err();
        assert!(matches!(err, ResolverError::NoMatchingVersion { .. }));

        let ok = Request::with_requirement("firefox", ">=128, <129").unwrap();
        assert!(resolver.plan(&[ok], &InstalledState::default()).is_ok());
    }

    #[test]
    fn rejects_malformed_requirements() {
        assert!(Request::with_requirement("firefox", "not-a-version").is_err());
    }

    #[test]
    fn marks_installed_packages_as_kept_or_upgraded() {
        let repo = repo();
        let registry = LocalRegistry::open(repo.path()).unwrap();
        let resolver = Resolver::new(&registry, Channel::Stable, "x86_64-linux", false);

        let mut installed = InstalledState::default();
        installed.insert("firefox", Version::parse("128.0.0").unwrap());
        let plan = resolver
            .plan(&[Request::new("firefox")], &installed)
            .unwrap();
        assert_eq!(plan.steps.len(), 1);
        assert!(matches!(
            plan.steps[0],
            Step::Change(SystemChange::Keep { .. })
        ));
        assert!(!plan.changes_profile());

        let mut older = InstalledState::default();
        older.insert("firefox", Version::parse("120.0.0").unwrap());
        let plan = resolver.plan(&[Request::new("firefox")], &older).unwrap();
        assert!(matches!(
            plan.steps[0],
            Step::Change(SystemChange::Upgrade { .. })
        ));
        assert!(plan.explain().contains("upgrade"));
    }

    #[test]
    fn detects_conflicts_with_the_plan_and_with_installed_packages() {
        let repo = repo();
        nexa_repository::testing::write_manifest(
            &repo,
            "old-shell",
            "1.0.0",
            "stable",
            &["x86_64-linux"],
            &[],
            &[("hello", DependencyKind::Conflict, None)],
        );

        let registry = LocalRegistry::open(repo.path()).unwrap();
        let resolver = Resolver::new(&registry, Channel::Stable, "x86_64-linux", false);

        // `hello` is part of the same request set, so the declared conflict must be detected
        // while both packages are being planned.
        let err = resolver
            .plan(
                &[Request::new("old-shell"), Request::new("hello")],
                &InstalledState::default(),
            )
            .unwrap_err();
        assert!(err.is_user_error());
        match err {
            ResolverError::Conflict { a, b } => {
                assert!(a == "old-shell" || b == "old-shell");
                assert!(a == "hello" || b == "hello");
            }
            other => panic!("expected conflict, got {other:?}"),
        }

        // A foreign (backend-owned) package whose name the manifest declares as conflicting is
        // reported separately from a plan-internal conflict.
        let mut installed = InstalledState::default();
        installed.foreign.insert("hello".into());
        let err = resolver
            .plan(&[Request::new("old-shell")], &installed)
            .unwrap_err();
        match err {
            ResolverError::InstalledConflict { .. } => {}
            other => panic!("expected installed conflict, got {other:?}"),
        }
    }

    #[test]
    fn refuses_unpinned_local_builds() {
        let repo = repo();
        nexa_repository::testing::write_manifest_with_flake(
            &repo,
            "local-build",
            "1.0.0",
            "path:/home/user/src/local-build",
        );
        let err = plan_for(&repo, &["local-build"]).unwrap_err();
        assert!(matches!(err, ResolverError::NotReproducible { .. }));
    }

    #[test]
    fn wrong_system_is_reported() {
        let registry_holder = repo();
        let registry = LocalRegistry::open(registry_holder.path()).unwrap();
        let resolver = Resolver::new(&registry, Channel::Stable, "riscv64-linux", false);
        let err = resolver
            .plan(&[Request::new("firefox")], &InstalledState::default())
            .unwrap_err();
        assert!(matches!(err, ResolverError::Incompatible { .. }));
    }

    #[test]
    fn recovers_installed_state_from_a_backend_listing() {
        let version = |raw: &str| Version::parse(raw).unwrap();
        let package = |path: &str| nexa_backend::InstalledPackage {
            name: "ignored".into(),
            store_path: Some(nexa_backend::StorePath::parse(path).unwrap()),
        };

        let state = InstalledState::from_backend(&[
            package("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-firefox-128.0.0"),
            package("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-python3.11-requests-2.31.0"),
        ]);
        assert_eq!(state.packages.get("firefox"), Some(&version("128.0.0")));
        assert_eq!(
            state.packages.get("python3.11-requests"),
            Some(&version("2.31.0")),
            "hyphenated ids must survive"
        );
        assert!(state.foreign.is_empty());

        // A path with no version cannot be attributed to a Nexa package, but is remembered so
        // that conflict checks still see it.
        let state = InstalledState::from_backend(&[nexa_backend::InstalledPackage {
            name: "bash".into(),
            store_path: Some(
                nexa_backend::StorePath::parse("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-bash")
                    .unwrap(),
            ),
        }]);
        assert!(state.packages.is_empty());
        assert!(state.foreign.contains("bash"));
    }

    #[test]
    fn splits_store_names_on_the_version_suffix() {
        assert_eq!(
            split_store_name("libre-office-24.2.5"),
            Some((
                "libre-office".to_string(),
                Version::parse("24.2.5").unwrap()
            ))
        );
        assert_eq!(split_store_name("bash"), None);
        assert_eq!(split_store_name("-1.0.0"), None);
    }

    #[test]
    fn plan_text_is_readable() {
        let repo = repo();
        let plan = plan_for(&repo, &["hello"]).unwrap();
        let text = plan.explain();
        assert!(text.contains("install  hello 1.0.0"));
        assert!(text.contains("1 to install"));
        let (installs, upgrades, removals) = plan.summary();
        assert_eq!((installs, upgrades, removals), (1, 0, 0));
    }
}
