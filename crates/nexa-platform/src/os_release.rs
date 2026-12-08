//! `/etc/os-release` parsing.
//!
//! The format is a shell-like list of `KEY=value` assignments with quoting, defined by the
//! systemd project and adopted by nearly every distribution. Nexa implements the parsing rules
//! it needs and *keeps every unknown key*, because distribution detection should not need a code
//! change to read a field that is already in the file.

use std::collections::BTreeMap;

use crate::PlatformError;

/// Parsed `/etc/os-release`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OsRelease {
    values: BTreeMap<String, String>,
}

impl OsRelease {
    /// Parse the contents of an `os-release` file.
    ///
    /// Malformed lines are skipped rather than fatal: an os-release file is written by humans and
    /// by generators, and one odd line must not make a whole machine undetectable.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut values = BTreeMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            // `export FOO=bar` is legal in os-release per the spec's shell-compatibility section.
            let line = line.strip_prefix("export ").map_or(line, str::trim_start);
            let Some((key, raw)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            if key.is_empty()
                || !key
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            {
                continue;
            }
            values.insert(key.to_string(), unquote(raw.trim()));
        }
        Self { values }
    }

    /// Read and parse an os-release file.
    ///
    /// # Errors
    /// [`PlatformError::Unreadable`] when the file is missing or unreadable. Callers that can
    /// work without it (a container with no `/etc/os-release`) are expected to treat this as
    /// "unknown distribution", not as a fatal error.
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, PlatformError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|error| PlatformError::Unreadable {
            path: path.display().to_string(),
            reason: error.to_string(),
        })?;
        Ok(Self::parse(&text))
    }

    /// Look up a raw key.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// A non-empty value, which is what every consumer actually wants: an empty `ID=` must not
    /// be reported as the distribution id.
    #[must_use]
    pub fn field(&self, key: &str) -> Option<&str> {
        self.get(key)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// `ID`, lowercased.
    #[must_use]
    pub fn id(&self) -> Option<String> {
        self.field("ID").map(|value| value.to_ascii_lowercase())
    }

    /// `ID_LIKE`, split on whitespace and lowercased, in file order.
    #[must_use]
    pub fn id_like(&self) -> Vec<String> {
        self.field("ID_LIKE").map_or_else(Vec::new, |value| {
            value
                .split_whitespace()
                .map(|part| part.to_ascii_lowercase())
                .collect()
        })
    }

    /// `PRETTY_NAME`, falling back to `NAME`, then to the id.
    #[must_use]
    pub fn pretty_name(&self) -> Option<String> {
        self.field("PRETTY_NAME")
            .or_else(|| self.field("NAME"))
            .or_else(|| self.field("ID"))
            .map(ToString::to_string)
    }

    /// How many keys were parsed. Used by tests and by `nexa platform --json`.
    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Whether nothing was parsed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Every parsed key, sorted.
    #[must_use]
    pub fn keys(&self) -> Vec<&str> {
        self.values.keys().map(String::as_str).collect()
    }
}

/// Remove one layer of matching quotes and process the escapes the spec allows inside them.
fn unquote(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let quoted = bytes.len() >= 2
        && (raw.starts_with('"') && raw.ends_with('"')
            || raw.starts_with('\'') && raw.ends_with('\''));
    if !quoted {
        return raw.to_string();
    }
    let inner = raw.get(1..raw.len() - 1).unwrap_or_default();
    if raw.starts_with('\'') {
        // Single quotes are literal in the spec.
        return inner.to_string();
    }
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('$') => out.push('$'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    const DEBIAN: &str = r#"
PRETTY_NAME="Debian GNU/Linux 12 (bookworm)"
NAME="Debian GNU/Linux"
VERSION_ID="12"
VERSION="12 (bookworm)"
VERSION_CODENAME=bookworm
ID=debian
HOME_URL="https://www.debian.org/"
"#;

    #[test]
    fn parses_the_debian_file() {
        let release = OsRelease::parse(DEBIAN);
        assert_eq!(release.id().as_deref(), Some("debian"));
        assert_eq!(release.field("VERSION_ID"), Some("12"));
        assert_eq!(release.field("VERSION_CODENAME"), Some("bookworm"));
        assert_eq!(
            release.pretty_name().as_deref(),
            Some("Debian GNU/Linux 12 (bookworm)")
        );
        assert!(release.id_like().is_empty());
    }

    #[test]
    fn parses_id_like_into_words() {
        let release = OsRelease::parse("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n");
        assert_eq!(release.id_like(), vec!["ubuntu", "debian"]);
    }

    #[test]
    fn tolerates_garbage_and_keeps_unknown_keys() {
        let release = OsRelease::parse(
            "# comment\nnot a pair\n\nEMPTY=\nX_CUSTOM=1\nexport EXPORTED=yes\nlower=rejected\n",
        );
        assert_eq!(release.field("EMPTY"), None);
        assert_eq!(release.field("X_CUSTOM"), Some("1"));
        assert_eq!(release.field("EXPORTED"), Some("yes"));
        assert_eq!(release.field("lower"), None);
        assert_eq!(release.len(), 3);
    }

    #[test]
    fn handles_quotes_and_escapes() {
        let release = OsRelease::parse(
            "A=\"plain\"\nB='single $literal'\nC=\"with \\\"quotes\\\" and \\\\ slash\"\nD=bare\n",
        );
        assert_eq!(release.get("A"), Some("plain"));
        assert_eq!(release.get("B"), Some("single $literal"));
        assert_eq!(release.get("C"), Some("with \"quotes\" and \\ slash"));
        assert_eq!(release.get("D"), Some("bare"));
    }

    #[test]
    fn a_value_containing_equals_is_kept_whole() {
        let release = OsRelease::parse("HOME_URL=\"https://x/?a=b\"\n");
        assert_eq!(release.field("HOME_URL"), Some("https://x/?a=b"));
    }

    #[test]
    fn empty_input_is_empty_but_valid() {
        let release = OsRelease::parse("");
        assert!(release.is_empty());
        assert_eq!(release.id(), None);
        assert_eq!(release.pretty_name(), None);
    }

    #[test]
    fn missing_file_reports_the_path() {
        let error = OsRelease::load("/nonexistent/os-release").unwrap_err();
        let message = error.to_string();
        assert!(message.contains("/nonexistent/os-release"), "{message}");
    }
}
