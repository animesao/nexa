//! Reading the AUR's RPC responses, and deciding what a PKGBUILD review has to show.
//!
//! The AUR is not a binary repository. It is a set of recipes that run on *the user's machine*, as
//! the user, executing whatever `build()` says. Two consequences shape this module:
//!
//! * A package from the AUR is [`TrustLevel::Untrusted`](nexa_source::TrustLevel::Untrusted) by
//!   construction. There is no signature to check, so "trusted" would be a claim Nexa cannot
//!   support.
//! * The review is not a warning dialog. [`Review`] collects the specific facts a person needs to
//!   make a decision - which sources are fetched, which commands run as root, whether a checksum is
//!   missing - because "be careful" is not information.

use serde_json::Value;

/// One AUR search hit, normalised from whatever fields the API version returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AurEntry {
    /// Package base, which is what you clone and build.
    pub name: String,
    /// Version as the RPC reports it.
    pub version: String,
    /// Description.
    pub description: String,
    /// Votes, used only for ordering.
    pub votes: u64,
    /// Out-of-date marker, when the maintainer flagged it.
    pub out_of_date: bool,
    /// The `URL` field: where the source archive comes from.
    pub url: String,
}

/// Why an RPC response could not be used.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RpcError {
    /// Not JSON.
    #[error("the AUR RPC returned something that is not JSON: {0}")]
    NotJson(String),
    /// JSON, but not a search result.
    #[error("the AUR RPC returned JSON in an unexpected shape: {0}")]
    Shape(String),
    /// The API said it failed.
    #[error("the AUR RPC reported an error: {0}")]
    Api(String),
}

/// Parse a `type=search` response.
///
/// The AUR has two response versions. `v5` wraps results in `{"resultcount": n, "results": [...]}`;
/// `v6` has the same shape but different field names (`Name`/`Version` keep their case, `NumVotes`
/// became `NumVotes`). Both are read, because which one you get depends on the URL, and a Nexa that
/// only understood one would report an empty AUR for no reason a user could see.
///
/// # Errors
/// [`RpcError`] with the shape it found, never an empty list for a malformed answer.
pub fn parse_search(text: &str) -> Result<Vec<AurEntry>, RpcError> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| RpcError::NotJson(format!("{error}")))?;
    if let Some(kind) = value.get("type").and_then(Value::as_str) {
        if kind == "error" {
            let message = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("no message");
            return Err(RpcError::Api(message.to_string()));
        }
    }
    let results = value
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| RpcError::Shape("no `results` array".to_string()))?;
    // `resultcount: 0` with no results is a legitimate "nothing matched".
    Ok(results.iter().map(entry_from).collect())
}

fn entry_from(entry: &Value) -> AurEntry {
    AurEntry {
        name: string_field(entry, &["Name", "name"]),
        version: string_field(entry, &["Version", "version"]),
        description: string_field(entry, &["Description", "description"]),
        votes: entry
            .get("NumVotes")
            .or_else(|| entry.get("numvotes"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        out_of_date: entry
            .get("OutOfDate")
            .or_else(|| entry.get("outofdate"))
            .is_some_and(|value| !value.is_null()),
        url: string_field(entry, &["URL", "url"]),
    }
}

fn string_field(entry: &Value, names: &[&str]) -> String {
    names
        .iter()
        .find_map(|name| entry.get(*name).and_then(Value::as_str))
        .unwrap_or_default()
        .to_string()
}

/// One line of a PKGBUILD that a reviewer should see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewLine {
    /// 1-based line number in the file, so the message points at something.
    pub line: usize,
    /// What it is.
    pub kind: ReviewKind,
    /// The text, trimmed.
    pub text: String,
}

/// The kinds of line the review reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReviewKind {
    /// A remote source downloaded at build time.
    Source,
    /// A command that will run as root (`pacman -U`, `sudo`, `systemctl`, ...).
    Privileged,
    /// An install script the package declares.
    InstallScript,
    /// A source with no checksum in `sha256sums`/`b2sums`.
    UnverifiedSource,
    /// Something the reviewer may be uninterested in but should not be surprised by.
    Notable,
}

impl ReviewKind {
    /// Machine name, used in JSON.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Privileged => "privileged",
            Self::InstallScript => "install-script",
            Self::UnverifiedSource => "unverified-source",
            Self::Notable => "notable",
        }
    }
}

/// What a review found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    /// The lines worth showing.
    pub lines: Vec<ReviewLine>,
    /// Whether the PKGBUILD runs anything as root.
    pub runs_privileged: bool,
    /// Whether any source lacks a checksum.
    pub has_unverified_source: bool,
    /// Whether it declares an install script.
    pub has_install_script: bool,
}

impl Review {
    /// A one-sentence summary for the plan, distinct from the detail.
    #[must_use]
    pub fn headline(&self) -> String {
        match (self.runs_privileged, self.has_unverified_source) {
            (true, true) => {
                "this PKGBUILD runs privileged commands and fetches at least one source without a \
                 checksum"
                    .to_string()
            }
            (true, false) => "this PKGBUILD runs privileged commands".to_string(),
            (false, true) => {
                "this PKGBUILD fetches at least one source without a checksum".to_string()
            }
            (false, false) => "this PKGBUILD downloads sources and builds them locally".to_string(),
        }
    }

    /// Whether anything in the review should stop an unattended install.
    #[must_use]
    pub fn needs_attention(&self) -> bool {
        self.runs_privileged || self.has_unverified_source
    }
}

/// Commands that only make sense as root, and therefore indicate the build is meant to be run with
/// privileges - which Nexa never does.
const PRIVILEGED_MARKERS: &[&str] = &[
    "sudo ",
    "pacman -U",
    "pacman -S",
    "pacman -R",
    "systemctl ",
    "useradd ",
    "groupadd ",
    "chown root",
    "install -o root",
    "/usr/bin/sudo",
];

/// Review a PKGBUILD.
///
/// This is deliberately a *reader*, not a shell parser: PKGBUILDs are bash, and any analyser that
/// claims to decide whether one is safe is wrong. What it can do honestly is show the lines that
/// matter - the sources, the privileged commands, the missing checksums - and let the person
/// decide, which is what the AUR's own model assumes.
#[must_use]
pub fn review_pkgbuild(text: &str) -> Review {
    let mut review = Review::default();
    // A `sha256sums` that contains `SKIP` is the absence of a checksum, not a checksum.
    let mut has_checksums = false;
    let mut has_skips = false;

    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with("sha256sums=")
            || trimmed.starts_with("b2sums=")
            || trimmed.starts_with("md5sums=")
        {
            has_checksums = true;
            if trimmed.contains("SKIP") {
                has_skips = true;
            }
            continue;
        }
        if trimmed.starts_with("source=")
            || trimmed.starts_with("source_x86_64=")
            || trimmed.starts_with("source_aarch64=")
        {
            if trimmed.contains("://") {
                review.lines.push(ReviewLine {
                    line,
                    kind: ReviewKind::Source,
                    text: trimmed.to_string(),
                });
            }
            continue;
        }
        if trimmed.starts_with("install=") || trimmed.starts_with("install ") {
            review.has_install_script = true;
            review.lines.push(ReviewLine {
                line,
                kind: ReviewKind::InstallScript,
                text: trimmed.to_string(),
            });
            continue;
        }
        let lowered = trimmed.to_ascii_lowercase();
        if PRIVILEGED_MARKERS
            .iter()
            .any(|marker| lowered.contains(marker))
        {
            review.runs_privileged = true;
            review.lines.push(ReviewLine {
                line,
                kind: ReviewKind::Privileged,
                text: trimmed.to_string(),
            });
            continue;
        }
        // A network call outside `source=` is a fetch the reviewer cannot see in the source list.
        if lowered.contains("curl ") || lowered.contains("wget ") || lowered.contains("git clone") {
            review.lines.push(ReviewLine {
                line,
                kind: ReviewKind::Notable,
                text: trimmed.to_string(),
            });
        }
    }

    if review
        .lines
        .iter()
        .any(|line| line.kind == ReviewKind::Source)
        && (!has_checksums || has_skips)
    {
        review.has_unverified_source = true;
        if let Some(source) = review
            .lines
            .iter()
            .find(|line| line.kind == ReviewKind::Source)
        {
            review.lines.push(ReviewLine {
                line: source.line,
                kind: ReviewKind::UnverifiedSource,
                text: if has_skips {
                    "a checksum array contains SKIP".to_string()
                } else {
                    "no checksum array is declared".to_string()
                },
            });
        }
    }
    review.lines.sort_by_key(|line| line.line);
    review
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

    #[test]
    fn the_v5_search_shape_parses() {
        let json = r#"{"resultcount": 1, "results": [
            {"Name": "yay", "Version": "12.3.5-1", "Description": "Yet another yogurt",
             "NumVotes": 2300, "OutOfDate": null, "URL": "https://github.com/Jguer/yay"}
        ]}"#;
        let entries = parse_search(json).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "yay");
        assert_eq!(entries[0].version, "12.3.5-1");
        assert_eq!(entries[0].votes, 2300);
        assert!(!entries[0].out_of_date);
    }

    #[test]
    fn an_out_of_date_package_is_marked() {
        let json = r#"{"resultcount": 1, "results": [
            {"Name": "old", "Version": "1-1", "Description": "", "NumVotes": 1,
             "OutOfDate": 1700000000}
        ]}"#;
        let entries = parse_search(json).unwrap();
        assert!(entries[0].out_of_date);
    }

    #[test]
    fn no_results_is_an_empty_list_not_an_error() {
        let entries = parse_search(r#"{"resultcount": 0, "results": []}"#).unwrap();
        assert!(entries.is_empty());
    }

    #[test]
    fn an_api_error_is_surfaced() {
        let error =
            parse_search(r#"{"type": "error", "error": "Incorrect request type specified."}"#)
                .unwrap_err();
        assert!(matches!(error, RpcError::Api(_)));
        assert!(error.to_string().contains("Incorrect request type"));
    }

    #[test]
    fn a_shape_that_is_not_a_search_is_refused() {
        let error = parse_search(r#"{"whatever": 1}"#).unwrap_err();
        assert!(matches!(error, RpcError::Shape(_)));
        let error = parse_search("<html>").unwrap_err();
        assert!(matches!(error, RpcError::NotJson(_)));
    }

    #[test]
    fn a_privileged_command_is_found_and_flagged() {
        let review = review_pkgbuild(
            "pkgname=thing\nbuild() {\n  make\n  sudo cp thing /usr/bin/thing\n}\n",
        );
        assert!(review.runs_privileged);
        assert!(review.needs_attention());
        assert!(review.headline().contains("privileged"));
        let privileged = review
            .lines
            .iter()
            .find(|line| line.kind == ReviewKind::Privileged)
            .unwrap();
        assert_eq!(privileged.line, 4, "the line number must point at the line");
    }

    #[test]
    fn a_source_without_a_checksum_is_flagged() {
        let review =
            review_pkgbuild("pkgname=thing\nsource=(\"https://example.org/thing-1.0.tar.gz\")\n");
        assert!(review.has_unverified_source);
        assert!(review.headline().contains("without a checksum"));
        assert!(
            review
                .lines
                .iter()
                .any(|line| line.kind == ReviewKind::UnverifiedSource)
        );
    }

    #[test]
    fn a_source_with_a_real_checksum_is_not_flagged() {
        let review = review_pkgbuild(
            "pkgname=thing\nsource=(\"https://example.org/thing-1.0.tar.gz\")\n\
             sha256sums=('0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef')\n",
        );
        assert!(!review.has_unverified_source);
        assert!(!review.needs_attention());
        assert!(review.headline().contains("builds them locally"));
    }

    #[test]
    fn skip_counts_as_no_checksum() {
        // This is the pattern that gets slipped into a "fixed" PKGBUILD.
        let review = review_pkgbuild(
            "pkgname=thing\nsource=(\"https://example.org/t.tar.gz\")\nsha256sums=('SKIP')\n",
        );
        assert!(review.has_unverified_source);
    }

    #[test]
    fn an_install_script_is_reported() {
        let review = review_pkgbuild("pkgname=thing\ninstall=thing.install\n");
        assert!(review.has_install_script);
        assert!(
            review
                .lines
                .iter()
                .any(|line| line.kind == ReviewKind::InstallScript)
        );
        // An install script alone is not grounds for refusal; it is grounds for telling the user.
        assert!(!review.needs_attention() || !review.has_unverified_source);
    }

    #[test]
    fn a_network_call_outside_source_is_visible() {
        let review =
            review_pkgbuild("pkgname=thing\nbuild() {\n  curl -L https://example.org/x -o x\n}\n");
        assert!(
            review
                .lines
                .iter()
                .any(|line| line.kind == ReviewKind::Notable && line.text.contains("curl"))
        );
    }

    #[test]
    fn comments_and_blank_lines_are_ignored() {
        let review = review_pkgbuild("# sudo make install\n\n   \n");
        assert!(review.lines.is_empty());
        assert!(!review.runs_privileged);
    }
}
