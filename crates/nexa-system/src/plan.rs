//! What a rebuild would change, computed before anything is done.
//!
//! The plan is the safety mechanism, not a summary of it: `nexa system rebuild` refuses to act
//! without one, and the plan is produced from data only — the declaration, the verified packages,
//! and the NixOS generations — so reviewing it costs nothing and cannot change the machine.

use serde::Serialize;

use nexa_manifest::Channel;

use crate::declaration::Declaration;
use crate::generations::SystemState;

/// One action a rebuild would take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Step {
    /// A repository would be synced first.
    Sync {
        /// Repository id.
        repository: String,
        /// Base URL.
        url: String,
    },
    /// A package would be added to the system profile.
    Install {
        /// Package id.
        id: String,
        /// Version that would be installed.
        version: String,
        /// Channel it came from.
        channel: Channel,
    },
    /// A package is already present at the wanted version.
    Keep {
        /// Package id.
        id: String,
        /// Version present.
        version: String,
    },
    /// A package would be removed from the system profile.
    Remove {
        /// Package id.
        id: String,
        /// Version present.
        version: String,
    },
}

/// The plan for one machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    /// The system this plan is for.
    pub system: String,
    /// Channel the declaration selects.
    pub channel: Channel,
    /// Repository ids that would be synced.
    pub repositories: Vec<String>,
    /// Ordered steps; `Sync` steps come first because the rest depend on them.
    pub steps: Vec<Step>,
    /// Generation that is active now, if any.
    pub current_generation: Option<u64>,
    /// Whether a rebuild is permitted by the declaration.
    pub rebuild_allowed: bool,
    /// Why the plan cannot be applied, if it cannot.
    pub blocked: Option<String>,
}

impl Plan {
    /// Build a plan from a declaration and the current state.
    ///
    /// `installed` is `(id, version)` for the packages currently in the system profile, as the
    /// backend reports them. It is passed in rather than read here so this module stays free of
    /// process execution and can be tested exhaustively.
    #[must_use]
    pub fn build(
        declaration: &Declaration,
        system: &str,
        installed: &[(String, String)],
        available: &dyn Fn(&str) -> Option<String>,
        state: Option<&SystemState>,
    ) -> Self {
        let mut steps = Vec::new();
        let mut repositories = Vec::new();
        for (id, url) in declaration.repositories_to_sync() {
            repositories.push(id.clone());
            steps.push(Step::Sync {
                repository: id,
                url,
            });
        }

        let mut wanted: Vec<String> = declaration.system_packages.clone();
        wanted.sort();
        wanted.dedup();
        for id in &wanted {
            match installed
                .iter()
                .find(|(installed_id, _)| installed_id == id)
            {
                Some((_, version)) => steps.push(Step::Keep {
                    id: id.clone(),
                    version: version.clone(),
                }),
                None => match available(id) {
                    Some(version) => steps.push(Step::Install {
                        id: id.clone(),
                        version,
                        channel: declaration.channel,
                    }),
                    // A package the declaration wants but no configured source has is a plan that
                    // cannot be applied; it is reported rather than silently dropped.
                    None => steps.push(Step::Install {
                        id: id.clone(),
                        version: "<not in any configured repository>".into(),
                        channel: declaration.channel,
                    }),
                },
            }
        }

        // Removal is not part of this release: Nexa never deletes a system package from a
        // declaration it did not also install, and it cannot yet tell the difference reliably.
        let mut foreign: Vec<&(String, String)> = installed
            .iter()
            .filter(|(id, _)| !wanted.contains(id))
            .collect();
        foreign.sort_by(|left, right| left.0.cmp(&right.0));

        let blocked = if !declaration.enable {
            Some(
                "`enable` is false; the declaration does not ask Nexa to manage this system".into(),
            )
        } else if !declaration.targets(system) {
            Some(format!(
                "the declaration is restricted to {:?} and this machine is {system}",
                declaration.systems
            ))
        } else if matches!(
            steps.iter().find(|step| matches!(step, Step::Install { .. })),
            Some(Step::Install { version, .. }) if version.starts_with("<not in")
        ) {
            Some(
                "at least one declared package is not available from any enabled repository; run \
                 `nexa sync` first, or check the declaration"
                    .into(),
            )
        } else {
            None
        };

        Self {
            system: system.to_string(),
            channel: declaration.channel,
            repositories,
            steps,
            current_generation: state.and_then(|state| state.current),
            rebuild_allowed: declaration.allow_rebuild,
            blocked,
        }
    }

    /// A one-line summary, for text output.
    #[must_use]
    pub fn summary(&self) -> String {
        let installs = self
            .steps
            .iter()
            .filter(|step| matches!(step, Step::Install { .. }))
            .count();
        let keeps = self
            .steps
            .iter()
            .filter(|step| matches!(step, Step::Keep { .. }))
            .count();
        format!(
            "{} to install, {} already present, {} repositories",
            installs,
            keeps,
            self.repositories.len()
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::generations::SystemState;

    fn declaration(packages: &[&str], allow_rebuild: bool) -> Declaration {
        Declaration {
            format: 1,
            enable: true,
            channel: Channel::Stable,
            repositories: std::collections::BTreeMap::new(),
            enabled_repositories: Vec::new(),
            system_packages: packages
                .iter()
                .map(std::string::ToString::to_string)
                .collect(),
            cache: None,
            use_cache: true,
            allow_rebuild,
            systems: Vec::new(),
        }
    }

    #[test]
    fn a_plan_installs_what_is_missing_and_keeps_what_is_present() {
        let declaration = declaration(&["hello", "firefox"], false);
        let installed = vec![("hello".to_string(), "1.0.0".to_string())];
        let available = |id: &str| {
            if id == "firefox" {
                Some("128.0.0".into())
            } else {
                None
            }
        };
        let plan = Plan::build(&declaration, "x86_64-linux", &installed, &available, None);
        assert!(plan.blocked.is_none(), "{:?}", plan.blocked);
        let firefox = plan
            .steps
            .iter()
            .find(|step| matches!(step, Step::Install { id, .. } if id == "firefox"));
        assert_eq!(
            firefox,
            Some(&Step::Install {
                id: "firefox".into(),
                version: "128.0.0".into(),
                channel: Channel::Stable
            })
        );
        assert!(plan.steps.contains(&Step::Keep {
            id: "hello".into(),
            version: "1.0.0".into()
        }));
        assert_eq!(
            plan.summary(),
            "1 to install, 1 already present, 0 repositories"
        );
    }

    #[test]
    fn a_missing_package_blocks_the_plan() {
        let declaration = declaration(&["ghost"], false);
        let plan = Plan::build(&declaration, "x86_64-linux", &[], &|_| None, None);
        assert!(
            plan.blocked
                .as_deref()
                .unwrap_or("")
                .contains("not available")
        );
    }

    #[test]
    fn a_disabled_declaration_does_nothing() {
        let mut declaration = declaration(&["hello"], true);
        declaration.enable = false;
        let plan = Plan::build(
            &declaration,
            "x86_64-linux",
            &[],
            &|_| Some("1".into()),
            None,
        );
        assert!(plan.blocked.as_deref().unwrap_or("").contains("enable"));
    }

    #[test]
    fn a_declaration_for_another_system_is_refused() {
        let mut declaration = declaration(&["hello"], true);
        declaration.systems = vec!["aarch64-linux".into()];
        let plan = Plan::build(
            &declaration,
            "x86_64-linux",
            &[],
            &|_| Some("1".into()),
            None,
        );
        assert!(plan.blocked.as_deref().unwrap_or("").contains("restricted"));
    }

    #[test]
    fn sync_steps_come_first() {
        let mut declaration = declaration(&["hello"], false);
        declaration
            .repositories
            .insert("official".into(), "https://example.org/".into());
        declaration.enabled_repositories = vec!["official".into()];
        let plan = Plan::build(
            &declaration,
            "x86_64-linux",
            &[],
            &|_| Some("1".into()),
            None,
        );
        assert!(matches!(plan.steps.first(), Some(Step::Sync { .. })));
        assert_eq!(plan.repositories, vec!["official".to_string()]);
    }

    #[test]
    fn installed_packages_not_declared_are_not_planned_for_removal() {
        let declaration = declaration(&["hello"], false);
        let installed = vec![
            ("hello".to_string(), "1.0.0".to_string()),
            ("vim".to_string(), "9.1".to_string()),
        ];
        let plan = Plan::build(
            &declaration,
            "x86_64-linux",
            &installed,
            &|_| Some("1".into()),
            None,
        );
        assert!(
            !plan
                .steps
                .iter()
                .any(|step| matches!(step, Step::Remove { .. }))
        );
    }

    #[test]
    fn the_current_generation_is_reported() {
        let declaration = declaration(&[], false);
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("system-1-link")).unwrap();
        std::fs::create_dir_all(dir.path().join("system-2-link")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("system-2-link"), dir.path().join("system"))
            .unwrap();
        let state = SystemState::read(dir.path()).unwrap();
        let plan = Plan::build(
            &declaration,
            "x86_64-linux",
            &[],
            &|_| Some("1".into()),
            Some(&state),
        );
        assert_eq!(plan.current_generation, Some(2));
    }

    #[test]
    fn a_plan_reports_whether_rebuild_is_allowed() {
        let plan = Plan::build(
            &declaration(&[], false),
            "x86_64-linux",
            &[],
            &|_| None,
            None,
        );
        assert!(!plan.rebuild_allowed);
        let plan = Plan::build(
            &declaration(&[], true),
            "x86_64-linux",
            &[],
            &|_| None,
            None,
        );
        assert!(plan.rebuild_allowed);
    }
}
