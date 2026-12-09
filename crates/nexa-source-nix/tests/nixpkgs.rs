//! What the adapter does, against a runner that answers from a script.
//!
//! No `nix` is installed in CI, and that is the point: these tests exercise the adapter's decisions
//! (which command, how the JSON is read, what it refuses) rather than Nix itself. The parts that
//! need a real Nix - the exact output of a version - are named in the report as not proven.

// The workspace forbids these in library code because a panic in a library is a caught exception in
// a user's install. In a test the panic *is* the failure report, and the repository's other
// integration tests are allowed for the same reason.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use nexa_backend::CommandOutcome;
use nexa_source::{Adapter, PackageIdentifier, Runner, RunnerError, SearchQuery, SourceCapability};
use nexa_source_nix::{NixSourceConfig, NixpkgsSource};

/// Answers invocations in order, recording what it was asked.
#[derive(Debug)]
struct Scripted {
    replies: Mutex<VecDeque<Reply>>,
    seen: Mutex<Vec<Vec<String>>>,
}

#[derive(Debug, Clone)]
enum Reply {
    Ok {
        stdout: &'static str,
        stderr: &'static str,
        status: i32,
    },
    Missing,
    Timeout,
}

impl Scripted {
    fn new(replies: Vec<Reply>) -> Self {
        Self {
            replies: Mutex::new(replies.into()),
            seen: Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<Vec<String>> {
        self.seen
            .lock()
            .map(|seen| seen.clone())
            .unwrap_or_default()
    }
}

#[async_trait]
impl Runner for Scripted {
    async fn run(
        &self,
        invocation: &nexa_source::Invocation,
    ) -> Result<CommandOutcome, RunnerError> {
        if let Ok(mut seen) = self.seen.lock() {
            seen.push(invocation.args.clone());
        }
        let reply = self
            .replies
            .lock()
            .ok()
            .and_then(|mut queue| queue.pop_front());
        match reply {
            Some(Reply::Ok {
                stdout,
                stderr,
                status,
            }) => Ok(CommandOutcome {
                program: invocation.program.clone(),
                args: invocation.args.clone(),
                status,
                stdout: stdout.to_string(),
                stderr: stderr.to_string(),
                duration: Duration::from_millis(1),
            }),
            Some(Reply::Missing) => Err(RunnerError::NotInstalled {
                program: invocation.program.clone(),
            }),
            Some(Reply::Timeout) => Err(RunnerError::Timeout {
                program: invocation.program.clone(),
                timeout: Duration::from_secs(1),
            }),
            // A missing reply means the adapter called more than the test expected.
            None => panic!(
                "the adapter ran an unexpected command: {:?}",
                invocation.args
            ),
        }
    }
}

fn source(scripted: Vec<Reply>) -> NixpkgsSource {
    NixpkgsSource::new(
        std::sync::Arc::new(Scripted::new(scripted)),
        NixSourceConfig::default(),
    )
}

const SEARCH_JSON: &str = r#"{
    "legacyPackages.x86_64-linux.firefox": {"pname": "firefox", "version": "128.0", "description": "A web browser"},
    "legacyPackages.x86_64-linux.firefoxpwa": {"pname": "firefoxpwa", "version": "2.14", "description": "Install web apps as Firefox PWAs"},
    "legacyPackages.x86_64-linux.chromium": {"pname": "chromium", "version": "130", "description": "An open source web browser"}
}"#;

#[tokio::test]
async fn a_search_returns_nixpkgs_candidates_with_provenance() {
    let adapter = source(vec![Reply::Ok {
        stdout: SEARCH_JSON,
        stderr: "",
        status: 0,
    }]);
    let page = adapter
        .search(SearchQuery {
            text: "firefox",
            limit: 10,
        })
        .await
        .expect("search succeeds");
    assert_eq!(page.candidates.len(), 3);
    assert!(!page.truncated);
    for candidate in &page.candidates {
        // The identity is the point: a nixpkgs result can never be mistaken for a pacman one.
        assert_eq!(candidate.id.to_string().split(':').next(), Some("nixpkgs"));
        assert_eq!(candidate.source_id, "nixpkgs");
    }
    assert!(page.candidates.iter().any(|c| c.id.name() == "firefox"));
    assert!(
        page.candidates.iter().any(|c| c.id.name() == "firefoxpwa"),
        "a prefix match is a real result, not noise to be filtered"
    );
}

#[tokio::test]
async fn the_limit_truncates_and_says_so() {
    let adapter = source(vec![Reply::Ok {
        stdout: SEARCH_JSON,
        stderr: "",
        status: 0,
    }]);
    let page = adapter
        .search(SearchQuery {
            text: "firefox",
            limit: 2,
        })
        .await
        .expect("search succeeds");
    assert_eq!(page.candidates.len(), 2);
    // Truncation is reported: a user who sees two results must be able to learn there were three.
    assert!(page.truncated);
}

#[tokio::test]
async fn results_are_ordered_so_two_runs_agree() {
    let adapter = source(vec![Reply::Ok {
        stdout: SEARCH_JSON,
        stderr: "",
        status: 0,
    }]);
    let page = adapter
        .search(SearchQuery {
            text: "firefox",
            limit: 10,
        })
        .await
        .expect("search succeeds");
    let names: Vec<&str> = page.candidates.iter().map(|c| c.id.name()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "JSON object order must not leak into the UI");
}

#[tokio::test]
async fn the_command_used_is_the_json_search_for_the_configured_flake() {
    let scripted = std::sync::Arc::new(Scripted::new(vec![Reply::Ok {
        stdout: SEARCH_JSON,
        stderr: "",
        status: 0,
    }]));
    let adapter = NixpkgsSource::new(scripted.clone(), NixSourceConfig::default());
    adapter
        .search(SearchQuery {
            text: "firefox",
            limit: 1,
        })
        .await
        .expect("search succeeds");
    let asked = scripted.asked();
    assert_eq!(asked.len(), 1);
    let args = &asked[0];
    assert_eq!(args[0], "search");
    assert_eq!(args[1], "nixpkgs");
    assert_eq!(args[2], "^firefox", "the query is anchored, not fuzzy");
    assert!(args.contains(&"--json".to_string()));
}

#[tokio::test]
async fn an_empty_query_is_refused_before_nix_is_run() {
    let scripted = std::sync::Arc::new(Scripted::new(Vec::new()));
    let adapter = NixpkgsSource::new(scripted.clone(), NixSourceConfig::default());
    let error = adapter
        .search(SearchQuery {
            text: "  ",
            limit: 10,
        })
        .await
        .expect_err("an empty query is refused");
    assert!(error.to_string().contains("whole of nixpkgs"), "{error}");
    assert!(scripted.asked().is_empty(), "nothing was run");
}

#[tokio::test]
async fn a_missing_nix_is_unavailable_with_a_reason() {
    let adapter = source(vec![Reply::Missing]);
    let error = adapter
        .search(SearchQuery {
            text: "hello",
            limit: 1,
        })
        .await
        .expect_err("no nix");
    let text = error.to_string();
    assert!(text.contains("`nix` is not installed"), "{text}");
    assert!(!error.is_transient(), "installing nix is a user action");
}

#[tokio::test]
async fn a_timeout_is_transient_because_the_first_evaluation_is_slow() {
    let adapter = source(vec![Reply::Timeout]);
    let error = adapter
        .search(SearchQuery {
            text: "hello",
            limit: 1,
        })
        .await
        .expect_err("timeout");
    assert!(error.is_transient(), "{error}");
}

#[tokio::test]
async fn unparseable_output_is_reported_not_guessed() {
    let adapter = source(vec![Reply::Ok {
        stdout: "error: experimental Nix feature 'nix-command' is disabled",
        stderr: "",
        status: 0,
    }]);
    let error = adapter
        .search(SearchQuery {
            text: "hello",
            limit: 1,
        })
        .await
        .expect_err("not json");
    assert!(error.to_string().contains("will not use"), "{error}");
}

#[tokio::test]
async fn info_reads_one_attribute_including_its_platforms() {
    let adapter = source(vec![Reply::Ok {
        stdout: r#"{"name": "firefox", "version_text": "128.0", "description": "A web browser",
                    "license": "MPL 2.0", "platforms": ["x86_64-linux", "aarch64-linux"]}"#,
        stderr: "",
        status: 0,
    }]);
    let id: PackageIdentifier = "nixpkgs:firefox".parse().expect("valid id");
    let candidate = adapter.info(&id).await.expect("info succeeds");
    assert_eq!(candidate.version, "128.0");
    assert_eq!(candidate.summary, "A web browser");
    assert!(candidate.warnings.is_empty(), "{:?}", candidate.warnings);
}

#[tokio::test]
async fn a_package_nixpkgs_says_is_not_built_here_carries_a_warning() {
    // The honest compatibility answer: nixpkgs' own platform list, surfaced rather than ignored.
    let adapter = source(vec![Reply::Ok {
        stdout: r#"{"version_text": "1.0", "description": "x", "platforms": ["riscv64-linux"]}"#,
        stderr: "",
        status: 0,
    }]);
    let id: PackageIdentifier = "nixpkgs:thing".parse().expect("valid id");
    let candidate = adapter.info(&id).await.expect("info succeeds");
    assert_eq!(candidate.warnings.len(), 1);
    assert!(candidate.warnings[0].contains("riscv64-linux"));
}

#[tokio::test]
async fn an_unknown_attribute_is_not_found() {
    let adapter = source(vec![Reply::Ok {
        stdout: "",
        stderr: "error: attribute 'nope' missing",
        status: 1,
    }]);
    let id: PackageIdentifier = "nixpkgs:nope".parse().expect("valid id");
    let error = adapter.info(&id).await.expect_err("not there");
    assert!(error.to_string().contains("is not in `nixpkgs`"), "{error}");
}

#[tokio::test]
async fn a_pacman_identifier_is_not_answered_by_nixpkgs() {
    let adapter = source(Vec::new());
    let id: PackageIdentifier = "pacman:firefox".parse().expect("valid id");
    let error = adapter.info(&id).await.expect_err("wrong source");
    assert!(error.to_string().contains("is not in `nixpkgs`"), "{error}");
}

#[test]
fn no_adapter_claims_a_capability_the_trait_has_no_method_for() {
    // The claim→method contract, from the direction that matters: a capability with no method is a
    // false claim wherever it appears. `ValidateCompatibility` was claimed by all four adapters and
    // implemented by none; `Verify` is claimed by none and implemented by none.
    let adapter = source(Vec::new());
    for unbacked in [
        SourceCapability::ValidateCompatibility,
        SourceCapability::Verify,
    ] {
        assert!(
            !adapter.supports(unbacked),
            "`{unbacked}` has no method on `Adapter`"
        );
    }
}

#[test]
fn the_adapter_claims_only_what_it_implements() {
    let adapter = source(Vec::new());
    // These are implemented above, in this file, and each has a test that exercises the method.
    for claimed in [
        SourceCapability::Detect,
        SourceCapability::Search,
        SourceCapability::Info,
        SourceCapability::Resolve,
    ] {
        assert!(adapter.supports(claimed), "{claimed} is implemented");
    }
    // `ValidateCompatibility` used to be in the list above. It has no trait method and this adapter
    // never implemented it, so requiring it here made the test certify a claim that did not exist.
    // Compatibility is computed by the resolver from the candidate's own metadata.
    for absent_in_fact in [
        SourceCapability::ValidateCompatibility,
        SourceCapability::Verify,
    ] {
        assert!(
            !adapter.supports(absent_in_fact),
            "{absent_in_fact} has no method on `Adapter` and must not be claimed"
        );
    }
    // These are not, and the adapter does not pretend: installation belongs to the Nix backend,
    // removal to the profile machinery, and nixpkgs has no "refresh" of its own.
    for absent in [
        SourceCapability::Install,
        SourceCapability::Remove,
        SourceCapability::Upgrade,
        SourceCapability::Download,
        SourceCapability::Refresh,
        SourceCapability::ListInstalled,
        SourceCapability::CheckUpdates,
    ] {
        assert!(!adapter.supports(absent), "{absent} is not implemented");
    }
}
