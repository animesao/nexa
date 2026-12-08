//! Parsers for the JSON documents `nix` emits.
//!
//! Each parser is written against a deliberately narrow subset of the documented schema and
//! fails loudly on anything unexpected, so a Nix upgrade that changes output shapes produces
//! a clear error instead of silently mis-parsing.

use nexa_backend::BackendError;
use nexa_backend::model::{InstalledPackage, StorePath};
use serde::Deserialize;

/// One element of `nix profile list --json` in Nix >= 2.19:
/// `{"elements": {name: {"storePaths": [...], "originalUrl": ..., "attrPath": ...}}}`
#[derive(Debug, Deserialize)]
struct ProfileList {
    elements: std::collections::BTreeMap<String, ProfileElement>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileElement {
    #[serde(default)]
    store_paths: Vec<String>,
    #[serde(default)]
    original_url: Option<String>,
    #[serde(default)]
    attr_path: Option<String>,
    #[serde(default)]
    active: Option<bool>,
}

/// Parse `nix profile list --json`.
///
/// # Errors
/// [`BackendError::Parse`] when the document does not match the expected shape.
pub fn profile_list(json: &str) -> Result<Vec<InstalledPackage>, BackendError> {
    let document: ProfileList =
        serde_json::from_str(json).map_err(|e| parse_error("nix profile list", e))?;
    let mut out = Vec::with_capacity(document.elements.len());
    for (name, element) in document.elements {
        if element.active == Some(false) {
            continue;
        }
        let store_path = element
            .store_paths
            .iter()
            .find(|p| StorePath::parse((*p).clone()).is_ok())
            .and_then(|p| StorePath::parse(p.clone()).ok());
        let display = element
            .attr_path
            .or(element.original_url)
            .unwrap_or_else(|| name.clone());
        out.push(InstalledPackage {
            name: display,
            store_path,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// One entry of `nix profile history --json` (array form) or the object form.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryEntry {
    #[serde(default)]
    generation: Option<u64>,
    #[serde(default)]
    created: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    active: Option<bool>,
}

/// Parse `nix profile history --json`.
///
/// Nix emits an object map (`{"generations": [...]}`) in some versions and an array in
/// others; both documented shapes are accepted.
///
/// # Errors
/// [`BackendError::Parse`] for anything else.
pub fn profile_history(json: &str) -> Result<Vec<nexa_backend::model::Generation>, BackendError> {
    let entries: Vec<HistoryEntry> = match serde_json::from_str::<Vec<HistoryEntry>>(json) {
        Ok(list) => list,
        Err(_) => {
            #[derive(Deserialize)]
            struct Wrapped {
                generations: Vec<HistoryEntry>,
            }
            let wrapped: Wrapped =
                serde_json::from_str(json).map_err(|e| parse_error("nix profile history", e))?;
            wrapped.generations
        }
    };
    let mut generations: Vec<nexa_backend::model::Generation> = entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| nexa_backend::model::Generation {
            number: entry.generation.unwrap_or(index as u64 + 1),
            created: entry
                .created
                .as_deref()
                .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
                .map(|t| t.with_timezone(&chrono::Utc)),
            path: entry.path.and_then(|p| StorePath::parse(p).ok()),
            current: entry.active.unwrap_or(false),
        })
        .collect();
    generations.sort_by(|a, b| b.number.cmp(&a.number));
    Ok(generations)
}

/// `nix path-info --json` — an array with one object per queried path.
#[derive(Debug, Deserialize)]
struct PathInfo {
    #[serde(default)]
    nar_size: Option<u64>,
    #[serde(default)]
    path: Option<String>,
}

/// Parse `nix path-info --json` for sizes.
///
/// # Errors
/// [`BackendError::Parse`] for malformed output.
pub fn path_info_sizes(
    json: &str,
) -> Result<std::collections::BTreeMap<String, u64>, BackendError> {
    let items: Vec<PathInfo> =
        serde_json::from_str(json).map_err(|e| parse_error("nix path-info", e))?;
    let mut out = std::collections::BTreeMap::new();
    for item in items {
        if let (Some(path), Some(size)) = (item.path, item.nar_size) {
            out.insert(path, size);
        }
    }
    Ok(out)
}

/// One `nix build --json` result: the outputs and the derivation they came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildResult {
    /// Store outputs, `out` first.
    pub outputs: Vec<StorePath>,
    /// `drvPath`, when Nix reported one.
    pub derivation: Option<String>,
}

/// Parse `nix build --json` output: an array of
/// `{"drvPath": "/nix/store/x.drv", "outputs": {"out": "/nix/store/..."}}`.
///
/// The derivation is returned because the publishing pipeline records it: two builds of the same
/// attribute from different inputs produce different drv paths, and the path is what a
/// `publication.json` can be audited against later.
///
/// # Errors
/// [`BackendError::Parse`] when there is no usable output path.
pub fn build_result(json: &str) -> Result<BuildResult, BackendError> {
    #[derive(Debug, Deserialize)]
    struct Raw {
        #[serde(default, rename = "drvPath")]
        drv_path: Option<String>,
        #[serde(default)]
        outputs: std::collections::BTreeMap<String, String>,
    }
    let results: Vec<Raw> =
        serde_json::from_str(json).map_err(|e| parse_error("nix build", e))?;
    let mut paths: Vec<StorePath> = Vec::new();
    let mut derivation: Option<String> = None;
    for result in results {
        if derivation.is_none() {
            derivation = result.drv_path.clone();
        }
        // `out` first, then anything else deterministically.
        let mut outputs: Vec<(String, String)> = result.outputs.into_iter().collect();
        outputs.sort_by(|a, b| {
            let rank = |key: &str| u8::from(key != "out");
            rank(&a.0).cmp(&rank(&b.0)).then_with(|| a.0.cmp(&b.0))
        });
        for (_, value) in outputs {
            let path = StorePath::parse(value.clone()).map_err(|_| BackendError::Parse {
                subject: "nix build output".into(),
                detail: format!("`{value}` is not a store path"),
            })?;
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    if paths.is_empty() {
        return Err(BackendError::Parse {
            subject: "nix build output".into(),
            detail: "the build produced no output paths".into(),
        });
    }
    Ok(BuildResult {
        outputs: paths,
        derivation,
    })
}

/// The outputs alone, for callers that do not record the derivation.
///
/// # Errors
/// As [`build_result`].
pub fn build_outputs(json: &str) -> Result<Vec<StorePath>, BackendError> {
    build_result(json).map(|result| result.outputs)
}

/// Parse `nix flake metadata --json` into `{input: revision}`.
///
/// # Errors
/// [`BackendError::Parse`] for malformed output.
pub fn flake_locked_inputs(
    json: &str,
) -> Result<std::collections::BTreeMap<String, String>, BackendError> {
    #[derive(Debug, Deserialize)]
    struct Metadata {
        #[serde(default)]
        locks: std::collections::BTreeMap<String, LockedNode>,
        #[serde(default)]
        nodes: std::collections::BTreeMap<String, LockedNode>,
    }
    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct LockedNode {
        #[serde(default)]
        locked: Option<LockedRef>,
        #[serde(default)]
        original: Option<LockedRef>,
    }
    #[derive(Debug, Deserialize)]
    struct LockedRef {
        #[serde(default)]
        rev: Option<String>,
        #[serde(default)]
        nar_hash: Option<String>,
        #[serde(default)]
        r#type: Option<String>,
        #[serde(default)]
        owner: Option<String>,
        #[serde(default)]
        repo: Option<String>,
    }

    let metadata: Metadata =
        serde_json::from_str(json).map_err(|e| parse_error("nix flake metadata", e))?;
    let mut out = std::collections::BTreeMap::new();
    let source = if metadata.locks.is_empty() {
        metadata.nodes
    } else {
        metadata.locks
    };
    for (name, node) in source {
        if let Some(locked) = node.locked {
            if let Some(rev) = locked.rev {
                out.insert(name, rev);
            } else if let Some(hash) = locked.nar_hash {
                out.insert(name, format!("narHash:{}", hash));
            } else if let (Some(owner), Some(repo)) = (locked.owner, locked.repo) {
                out.insert(name, format!("{owner}/{repo}"));
            } else if let Some(kind) = locked.r#type {
                out.insert(name, kind);
            }
        } else if let Some(original) = node.original {
            if let Some(rev) = original.rev {
                out.insert(name, rev);
            }
        }
    }
    Ok(out)
}

/// What `nix store verify` said about individual paths.
///
/// `nix store verify` exits `0` when every path verified and `1` when at least one did not, but
/// it never says *which* on stdout: the paths appear in stderr. Both kinds of stderr line are
/// collected here so the caller can tell "this path is gone" from "this path is damaged".
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VerifyDamage {
    /// Paths reported as untrusted, corrupted or hash-mismatched.
    pub damaged: Vec<String>,
    /// Paths reported as absent from the store.
    pub absent: Vec<String>,
}

impl VerifyDamage {}

/// Interpret the stderr of `nix store verify`.
#[must_use]
pub fn store_verify_damage(stderr: &str) -> VerifyDamage {
    let mut report = VerifyDamage::default();
    for line in stderr.lines() {
        let absent = line.contains("does not exist")
            || line.contains("no such file")
            || line.contains("is not valid")
            || line.contains("cannot find");
        let damaged = line.contains("is untrusted")
            || line.contains("cannot verify")
            || line.contains("is corrupted")
            || line.contains("hash mismatch")
            || line.contains("is not substitutable");
        if !absent && !damaged {
            continue;
        }
        let Some(path) = line
            .split_whitespace()
            .map(|token| token.trim_matches(['\'', '"']))
            .find(|token| token.starts_with("/nix/store/"))
            .map(|token| token.trim_end_matches([':', ',']).to_string())
        else {
            continue;
        };
        if absent {
            report.absent.push(path);
        } else {
            report.damaged.push(path);
        }
    }
    report.damaged.sort();
    report.damaged.dedup();
    report.absent.sort();
    report.absent.dedup();
    report
}

fn parse_error(subject: &str, error: serde_json::Error) -> BackendError {
    BackendError::Parse {
        subject: subject.to_string(),
        detail: error.to_string(),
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

    const STORE: &str = "/nix/store/0123456789abcdfghijklmnpqrsvwxyz";

    #[test]
    fn parses_profile_list() {
        let json = format!(
            r#"{{"elements": {{
                "firefox": {{"active": true, "storePaths": ["{STORE}-firefox-128.0.0"], "attrPath": "firefox"}},
                "hello": {{"storePaths": ["{STORE}-hello-2.12.1"], "originalUrl": "nixpkgs#hello"}}
            }}}}"#
        );
        let packages = profile_list(&json).unwrap();
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "firefox");
        assert_eq!(packages[1].name, "nixpkgs#hello");
        assert!(packages[0].store_path.is_some());
    }

    #[test]
    fn skips_inactive_elements() {
        let json = format!(
            r#"{{"elements": {{"old": {{"active": false, "storePaths": ["{STORE}-old"]}}}}}}"#
        );
        assert!(profile_list(&json).unwrap().is_empty());
    }

    #[test]
    fn rejects_malformed_profile_list() {
        assert!(profile_list("[]").is_err());
        assert!(profile_list("{}").is_err());
    }

    #[test]
    fn parses_history_array_and_object_forms() {
        let array = format!(
            r#"[{{"generation": 2, "created": "2026-12-01T10:00:00Z", "path": "{STORE}-profile", "active": true}},
                {{"generation": 1, "created": "2026-11-01T10:00:00Z"}}]"#
        );
        let generations = profile_history(&array).unwrap();
        assert_eq!(generations.len(), 2);
        assert_eq!(generations[0].number, 2);
        assert!(generations[0].current);

        let wrapped = r#"{"generations": [{"generation": 3}]}"#;
        assert_eq!(profile_history(wrapped).unwrap()[0].number, 3);
    }

    #[test]
    fn parses_build_outputs_including_multi_output() {
        let json = format!(
            r#"[{{"drvPath": "/nix/store/x.drv", "outputs": {{"out": "{STORE}-firefox", "dev": "{STORE}-firefox-dev"}}}}]"#
        );
        let outputs = build_outputs(&json).unwrap();
        assert_eq!(outputs.len(), 2);
        assert!(outputs[0].name().ends_with("firefox"));
        assert!(build_outputs("[]").is_err());
    }

    #[test]
    fn parses_path_info() {
        let json = format!(r#"[{{"path": "{STORE}-firefox", "nar_size": 1234}}]"#);
        let sizes = path_info_sizes(&json).unwrap();
        assert_eq!(sizes.values().next().copied(), Some(1234));
    }

    #[test]
    fn parses_locked_inputs() {
        let json = r#"{"locks": {"nixpkgs": {"locked": {"rev": "abc123", "narHash": "sha256-x"}, "original": {"type": "github"}}}}"#;
        let inputs = flake_locked_inputs(json).unwrap();
        assert_eq!(inputs.get("nixpkgs").map(String::as_str), Some("abc123"));
    }

    #[test]
    fn detects_store_damage_lines() {
        let stderr = "warning: /nix/store/0123456789abcdfghijklmnpqrsvwxyz-firefox is untrusted\n\
                      error: /nix/store/0123456789abcdfghijklmnpqrsvwxyz-hello hash mismatch\n\
                      unrelated noise";
        let report = store_verify_damage(stderr);
        assert_eq!(report.damaged.len(), 2);
        assert!(report.damaged[0].ends_with("firefox"));
        assert!(report.absent.is_empty());
    }

    #[test]
    fn tells_a_missing_path_from_a_damaged_one() {
        let stderr = "error: path '/nix/store/0123456789abcdfghijklmnpqrsvwxyz-gone' does not exist\n\
                      warning: /nix/store/0123456789abcdfghijklmnpqrsvwxyz-broken is untrusted\n\
                      error: 1 store paths were not verified";
        let report = store_verify_damage(stderr);
        assert_eq!(report.absent.len(), 1);
        assert!(report.absent[0].ends_with("gone"));
        assert_eq!(report.damaged.len(), 1);
        assert!(report.damaged[0].ends_with("broken"));
        let nothing = store_verify_damage("");
        assert!(nothing.damaged.is_empty() && nothing.absent.is_empty());
    }
}
