//! Reading what `nix search --json` prints, across the versions that changed their mind.
//!
//! Three shapes exist in the wild, and the parser accepts all three rather than pinning one Nix
//! release:
//!
//! ```json
//! // 2.4 - 2.8: a map of attribute path to metadata
//! {"legacyPackages.x86_64-linux.firefox": {"pname": "firefox", "version": "128.0", "description": "..."}}
//! // 2.9 - 2.20: the same, but the key lost the "legacyPackages." prefix in some releases
//! {"firefox": {"pname": "firefox", ...}}
//! // 2.21+: a list, so that ordering is not an accident of JSON object iteration
//! {"version": 2, "results": [{"attrPath": "legacyPackages.x86_64-linux.firefox", "name": "firefox", "version": "...", "description": "..."}]}
//! ```
//!
//! A shape the parser does not recognise is an error with an excerpt, never a guess: a wrong table
//! would make Nexa report versions that are not the ones a user would get.

use serde_json::Value;

/// One search hit, normalised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NixSearchEntry {
    /// Attribute path, still carrying whatever prefix the Nix version used.
    pub attr_path: String,
    /// Version, when the entry has one (`nix search` omits it for some packages).
    pub version: String,
    /// One-line description.
    pub description: String,
}

/// Parse the JSON `nix search --json` printed.
///
/// # Errors
/// A sentence describing what was found instead, with an excerpt of the output.
pub fn parse_search_json(text: &str) -> Result<Vec<NixSearchEntry>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        // No output at all is "no results", not a parse failure: `nix search` prints nothing when a
        // filter matches nothing and exits 0 on current versions.
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_str(trimmed).map_err(|error| {
        format!(
            "nix search did not print JSON ({error}): {}",
            excerpt(trimmed)
        )
    })?;
    // 2.21+ list form.
    if let Some(results) = value.get("results").and_then(Value::as_array) {
        return Ok(results.iter().filter_map(from_result).collect());
    }
    if let Some(object) = value.as_object() {
        return Ok(object
            .iter()
            .filter_map(|(key, meta)| from_map_entry(key, meta))
            .collect());
    }
    Err(format!(
        "nix search printed neither a map nor a result list: {}",
        excerpt(trimmed)
    ))
}

/// Reduce an attribute path to the attribute itself.
///
/// `legacyPackages.x86_64-linux.firefox` → `firefox`;
/// `legacyPackages.x86_64-linux.python3Packages.requests` → `python3Packages.requests`.
///
/// # Errors
/// When the path has no system component, which means the output did not come from `nix search`.
pub fn split_attribute(attr_path: &str) -> Result<&str, String> {
    let path = attr_path.trim();
    let mut parts = path.split('.');
    let first = parts.next().unwrap_or_default();
    if first != "legacyPackages" && first != "packages" {
        return Err(format!(
            "`{path}` is not a package attribute path (expected `legacyPackages.<system>.<name>`)"
        ));
    }
    let system = parts.next().ok_or_else(|| {
        format!("`{path}` has no system component; expected `legacyPackages.<system>.<name>`")
    })?;
    if !system.contains('-') {
        return Err(format!(
            "`{path}` names `{system}` where a system (such as `x86_64-linux`) was expected"
        ));
    }
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        return Err(format!("`{path}` names no package"));
    }
    // The remainder is the attribute, which may itself be a path
    // (`python3Packages.requests`), so it is rejoined rather than truncated.
    let offset = first.len() + 1 + system.len() + 1;
    let attribute = path.get(offset..).unwrap_or_default();
    if attribute.is_empty() {
        return Err(format!("`{path}` names no package"));
    }
    Ok(attribute)
}

/// The attribute an entry names, whether the path is fully qualified or bare.
///
/// Older Nix printed `firefox` as the key; newer prints `legacyPackages.x86_64-linux.firefox`. Both
/// name `firefox`, and a parser that insisted on one form would report an empty nixpkgs on the
/// other.
///
/// # Errors
/// When the text is a qualified path this parser does not understand.
pub fn attribute_of(attr_path: &str) -> Result<&str, String> {
    let path = attr_path.trim();
    if path.starts_with("legacyPackages.") || path.starts_with("packages.") {
        return split_attribute(path);
    }
    if path.is_empty() {
        return Err("an empty attribute path".to_string());
    }
    Ok(path)
}

fn from_result(entry: &Value) -> Option<NixSearchEntry> {
    let attr_path = entry
        .get("attrPath")
        .and_then(Value::as_str)
        .or_else(|| entry.get("name").and_then(Value::as_str))?
        .to_string();
    Some(NixSearchEntry {
        attr_path,
        version: string_or_default(entry.get("version")),
        description: string_or_default(entry.get("description")),
    })
}

fn from_map_entry(key: &str, meta: &Value) -> Option<NixSearchEntry> {
    // A key without a system may be a bare attribute on newer Nix; keep it rather than drop a real
    // result, and let `split_attribute` decide at the point where the attribute is needed.
    Some(NixSearchEntry {
        attr_path: key.to_string(),
        version: string_or_default(meta.get("version")),
        description: string_or_default(meta.get("description")),
    })
}

fn string_or_default(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn excerpt(text: &str) -> String {
    let taken: String = text.chars().take(300).collect();
    if taken.len() < text.len() {
        format!("{taken}…")
    } else {
        taken
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn the_2_4_map_form_parses() {
        let json = r#"{
            "legacyPackages.x86_64-linux.firefox": {
                "pname": "firefox", "version": "128.0", "description": "A web browser"
            },
            "legacyPackages.x86_64-linux.hello": {
                "pname": "hello", "version": "2.12.1", "description": "A program that greets"
            }
        }"#;
        let entries = parse_search_json(json).unwrap();
        assert_eq!(entries.len(), 2);
        let hello = entries
            .iter()
            .find(|entry| entry.attr_path.ends_with("hello"))
            .unwrap();
        assert_eq!(hello.version, "2.12.1");
        assert_eq!(hello.description, "A program that greets");
    }

    #[test]
    fn the_2_21_list_form_parses() {
        let json = r#"{
            "version": 2,
            "results": [
                {"attrPath": "legacyPackages.aarch64-linux.ripgrep", "name": "ripgrep",
                 "version": "14.1.1", "description": "A fast grep"}
            ]
        }"#;
        let entries = parse_search_json(json).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].version, "14.1.1");
    }

    #[test]
    fn a_bare_attribute_key_still_parses() {
        // Some 2.9-2.20 releases dropped the prefix; dropping those results would make Nexa claim
        // nixpkgs has nothing on a Nix version that works fine.
        let json = r#"{"firefox": {"version": "128.0", "description": "browser"}}"#;
        let entries = parse_search_json(json).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].attr_path, "firefox");
    }

    #[test]
    fn an_entry_without_a_version_is_kept_with_an_empty_one() {
        // Honest: nixpkgs has packages whose derivation declares no version.
        let json = r#"{"legacyPackages.x86_64-linux.thing": {"description": "no version here"}}"#;
        let entries = parse_search_json(json).unwrap();
        assert_eq!(entries[0].version, "");
    }

    #[test]
    fn no_output_is_no_results_not_an_error() {
        assert!(parse_search_json("   ").unwrap().is_empty());
        assert!(parse_search_json("").unwrap().is_empty());
    }

    #[test]
    fn something_else_is_an_error_with_an_excerpt() {
        let error = parse_search_json("error: experimental Nix feature disabled").unwrap_err();
        assert!(error.contains("did not print JSON"), "{error}");
        assert!(error.contains("experimental"), "{error}");
        // A JSON value that is neither shape is refused rather than silently empty.
        let error = parse_search_json("[1, 2, 3]").unwrap_err();
        assert!(error.contains("neither a map nor a result list"), "{error}");
    }

    #[test]
    fn an_attribute_path_becomes_the_attribute() {
        assert_eq!(
            split_attribute("legacyPackages.x86_64-linux.firefox").unwrap(),
            "firefox"
        );
        // The nested case is why this is a function: dropping the last segment would name the wrong
        // package, and naming `requests` instead of `python3Packages.requests` is a real difference.
        assert_eq!(
            split_attribute("legacyPackages.x86_64-linux.python3Packages.requests").unwrap(),
            "python3Packages.requests"
        );
        assert_eq!(split_attribute("packages.aarch64-darwin.rg").unwrap(), "rg");
    }

    #[test]
    fn a_path_that_is_not_one_is_refused() {
        for bad in [
            "legacyPackages.firefox",
            "legacyPackages.x86_64-linux",
            "somethingElse.x86_64-linux.firefox",
        ] {
            assert!(split_attribute(bad).is_err(), "`{bad}` should be refused");
        }
        // A bare name is not a qualified path, but it is still a usable attribute.
        assert_eq!(attribute_of("firefox").unwrap(), "firefox");
        assert!(attribute_of("   ").is_err());
    }
}
