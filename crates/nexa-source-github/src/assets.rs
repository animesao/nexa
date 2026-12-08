//! Choosing which release asset belongs on *this* machine.
//!
//! The brief says matching must not be "filename alone", and that is right, because a filename is
//! the *claim* while the machine is the *fact*. So selection is scored on four independent
//! dimensions, each of which can disqualify rather than merely reduce a score:
//!
//! | Dimension | Disqualifies when |
//! |---|---|
//! | architecture | the asset names a different CPU |
//! | libc | the asset names musl and the machine is glibc-binary-only, or vice versa |
//! | ABI/version | the asset requires a newer glibc than the machine reports |
//! | format | the asset is a system package for a manager this machine does not have |
//!
//! A disqualification is not an error: it is how Nexa comes to say "this repository publishes no
//! asset for aarch64" instead of installing an x86_64 binary onto an ARM machine, which is the
//! failure this module exists to prevent.

use nexa_source::ArtifactFormat;

/// What this machine can run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// Nexa's architecture name (`x86_64`, `aarch64`, ...).
    pub arch: String,
    /// The libc family: `glibc`, `musl`, or `unknown`.
    pub libc: String,
    /// glibc version the machine has, when known (`2.35`).
    pub glibc_version: Option<String>,
    /// Managers this machine has, so a `.deb` is only offered for apt.
    pub managers: Vec<String>,
}

impl Machine {
    /// This machine, as far as can be told from the build target and the running libc.
    ///
    /// `managers` is passed rather than detected: the caller already has a backend registry, and a
    /// second detection path is a second thing that can disagree.
    #[must_use]
    pub fn current(managers: Vec<String>) -> Self {
        let arch = match std::env::consts::ARCH {
            // `std::env::consts::ARCH` says `x86` for i686; the release world says `x86_64`/`i686`.
            "x86_64" => "x86_64",
            "aarch64" => "aarch64",
            other => other,
        }
        .to_string();
        Self {
            arch,
            // Deliberately not guessed: a static musl binary reports no usable glibc, and claiming
            // one would let a glibc-only asset be selected. `detect_libc` is the caller's job.
            libc: "unknown".to_string(),
            glibc_version: None,
            managers,
        }
    }

    /// Override the libc, from the platform crate's detection.
    #[must_use]
    pub fn with_libc(mut self, libc: impl Into<String>, version: Option<String>) -> Self {
        self.libc = libc.into();
        self.glibc_version = version;
        self
    }
}

/// Why an asset was disqualified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    /// Built for another CPU.
    Architecture {
        /// What the asset names.
        asset: String,
    },
    /// Built against a libc the machine does not have.
    Libc {
        /// What the asset names.
        asset: String,
    },
    /// Needs a newer glibc than the machine has.
    GlibcTooOld {
        /// What the asset needs.
        needs: String,
        /// What the machine has.
        has: String,
    },
    /// A system package for a manager that is not installed.
    Manager {
        /// The manager the format requires.
        needs: String,
    },
    /// Not something Nexa installs (a checksum file, a signature, a source tarball).
    NotAnArtifact,
}

impl Rejection {
    /// The sentence shown to a user who asks why a release was not offered.
    #[must_use]
    pub fn explain(&self) -> String {
        match self {
            Self::Architecture { asset } => format!("built for {asset}"),
            Self::Libc { asset } => format!("needs {asset}"),
            Self::GlibcTooOld { needs, has } => {
                format!("needs glibc {needs}, this machine has {has}")
            }
            Self::Manager { needs } => format!("is a {needs} package and {needs} is not installed"),
            Self::NotAnArtifact => "is not an installable artifact".to_string(),
        }
    }
}

/// A release asset, as the API describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// File name.
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// Download URL (`browser_download_url`).
    pub url: String,
    /// Digest, when the API reports one (`sha256:<hex>`), which GitHub now does for newer assets.
    pub digest: Option<String>,
}

/// The outcome of selecting among assets: what was chosen, and what each alternative was refused for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    /// The best asset, when one fits.
    pub chosen: Option<Asset>,
    /// Every asset that did not fit, with the reason. Reported to the user rather than dropped,
    /// because "no asset" and "three assets, all for other machines" are different situations.
    pub rejected: Vec<(String, Rejection)>,
}

impl Selection {
    /// A sentence explaining the outcome, for an install refusal or a `--verbose` install.
    #[must_use]
    pub fn explain(&self) -> String {
        match (&self.chosen, self.rejected.is_empty()) {
            (Some(asset), _) => format!("selected {}", asset.name),
            (None, true) => "the release has no downloadable assets".to_string(),
            (None, false) => {
                use std::fmt::Write as _;
                let mut out = String::from("no asset fits this machine:");
                for (name, reason) in &self.rejected {
                    // A write to a String cannot fail; the result is consumed rather than ignored
                    // so the lint that forbids `format!` appended to a String stays satisfied.
                    let _ = write!(out, "\n  {name} {}", reason.explain());
                }
                out
            }
        }
    }
}

/// Pick the asset for `machine` from `assets`.
///
/// Preference order among fitting assets: a portable format over a system package, a checksummed
/// asset over an unchecksummed one, then smaller (a `.tar.gz` over a `.tar.zst` is not preferred;
/// this only breaks ties between otherwise identical names).
#[must_use]
pub fn select(assets: &[Asset], machine: &Machine) -> Selection {
    let mut selection = Selection::default();
    let mut fitting: Vec<(Asset, bool)> = Vec::new();
    for asset in assets {
        match fits(asset, machine) {
            Ok(format) => fitting.push((asset.clone(), is_portable(format))),
            Err(reason) => selection.rejected.push((asset.name.clone(), reason)),
        }
    }
    // Portable before manager-bound, then checksummed before not, then by name so the choice is
    // reproducible across API orderings.
    fitting.sort_by(|(a, a_portable), (b, b_portable)| {
        b_portable
            .cmp(a_portable)
            .then_with(|| b.digest.is_some().cmp(&a.digest.is_some()))
            .then_with(|| a.name.cmp(&b.name))
    });
    selection.chosen = fitting.into_iter().next().map(|(asset, _)| asset);
    selection
}

/// Whether one asset fits, and as what.
fn fits(asset: &Asset, machine: &Machine) -> Result<ArtifactFormat, Rejection> {
    // Lowercased on both sides, so `Tool-X86_64.TAR.GZ` is read the way a publisher who capitalised
    // it expects; comparing a lowercased haystack against a mixed-case needle (or the reverse) is
    // the case-sensitivity trap this comment exists to keep closed.
    let lowered = asset.name.to_ascii_lowercase();
    // Files that exist to help verify, not to install.
    const NOT_ARTIFACTS: &[&str] = &[
        ".sha256",
        ".sha256sum",
        ".sha256sums",
        ".sig",
        ".asc",
        ".sbom",
        ".json",
        ".txt",
        ".md",
    ];
    if NOT_ARTIFACTS
        .iter()
        .any(|suffix| lowered.ends_with(&suffix.to_ascii_lowercase()))
    {
        return Err(Rejection::NotAnArtifact);
    }
    let format = ArtifactFormat::from_file_name(&asset.name).ok_or(Rejection::NotAnArtifact)?;
    if let Some(manager) = format.required_backend() {
        if !machine.managers.iter().any(|have| have == manager) {
            return Err(Rejection::Manager {
                needs: manager.to_string(),
            });
        }
    }
    if let Some(named) = named_architecture(&lowered) {
        if named != machine.arch {
            return Err(Rejection::Architecture { asset: named });
        }
    } else if !is_architecture_neutral(&lowered) {
        // No architecture in the name and no "universal" marker: this cannot be *trusted* to fit.
        // Offering it would be the filename luck the brief warns about, so it is refused and the
        // user is told to use `--asset`.
        return Err(Rejection::Architecture {
            asset: "an unstated architecture".to_string(),
        });
    }
    if let Some(named) = named_libc(&lowered) {
        if machine.libc != "unknown" && named != machine.libc {
            return Err(Rejection::Libc { asset: named });
        }
    }
    if let Some(needs) = required_glibc(&lowered) {
        if let (Some(has), Some(needs)) = (machine.glibc_version.as_deref(), Some(needs.as_str())) {
            if version_less(has, needs) {
                return Err(Rejection::GlibcTooOld {
                    needs: needs.to_string(),
                    has: has.to_string(),
                });
            }
        }
    }
    Ok(format)
}

/// The CPU an asset name mentions, if any.
fn named_architecture(name: &str) -> Option<String> {
    // Ordered so `x86_64` is tested before `x86`, and `aarch64` before `arm`.
    const NAMES: &[(&str, &str)] = &[
        ("x86_64", "x86_64"),
        ("amd64", "x86_64"),
        ("x64", "x86_64"),
        ("aarch64", "aarch64"),
        ("arm64", "aarch64"),
        ("i686", "i686"),
        ("i386", "i686"),
        ("386", "i686"),
        ("armv7", "arm"),
        ("armhf", "arm"),
        ("riscv64", "riscv64"),
        ("ppc64le", "ppc64le"),
    ];
    NAMES
        .iter()
        .find(|(needle, _)| contains_word(name, needle))
        .map(|(_, arch)| (*arch).to_string())
}

fn named_libc(name: &str) -> Option<String> {
    if contains_word(name, "musl") {
        return Some("musl".to_string());
    }
    if contains_word(name, "gnu") || contains_word(name, "glibc") {
        return Some("glibc".to_string());
    }
    None
}

/// A `glibc2.35` or `glibc-2.35` requirement, if the name states one.
fn required_glibc(name: &str) -> Option<String> {
    let index = name.find("glibc")?;
    let rest = name.get(index + "glibc".len()..)?;
    let digits: String = rest
        .trim_start_matches(['-', '_', '.'])
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let trimmed = digits.trim_matches('.').to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Whether an asset claims to run anywhere (`noarch`, `universal`, `any`).
fn is_architecture_neutral(name: &str) -> bool {
    ["noarch", "universal", "any", "all-platforms"]
        .iter()
        .any(|word| contains_word(name, word))
}

/// Whether the format is one Nexa installs itself, without a package manager.
fn is_portable(format: ArtifactFormat) -> bool {
    format.is_portable()
}

/// Whether `needle` appears in `haystack` as a delimited token rather than as part of a longer word.
///
/// `x86_64` must not match inside `x86_64x`, and `any` must not match inside `company`, which is the
/// kind of false positive that would install the wrong thing.
fn contains_word(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(index) = haystack.get(start..).and_then(|rest| rest.find(needle)) {
        let absolute = start + index;
        let before = haystack
            .get(..absolute)
            .and_then(|prefix| prefix.chars().next_back());
        let after = haystack
            .get(absolute + needle.len()..)
            .and_then(|suffix| suffix.chars().next());
        let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_ascii_alphanumeric());
        if boundary(before) && boundary(after) {
            return true;
        }
        start = absolute + needle.len();
    }
    false
}

/// Compare dotted version strings numerically, not lexicographically.
///
/// `2.9` is older than `2.35`, and a string comparison gets that backwards - which would install a
/// binary that cannot start.
fn version_less(left: &str, right: &str) -> bool {
    let mut l = left.split('.');
    let mut r = right.split('.');
    loop {
        match (l.next(), r.next()) {
            (None, None) => return false,
            (None, Some(_)) => return true,
            (Some(_), None) => return false,
            (Some(l), Some(r)) => {
                let l = l.parse::<u64>().unwrap_or(0);
                let r = r.parse::<u64>().unwrap_or(0);
                if l != r {
                    return l < r;
                }
            }
        }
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

    fn machine() -> Machine {
        Machine {
            arch: "x86_64".to_string(),
            libc: "glibc".to_string(),
            glibc_version: Some("2.35".to_string()),
            managers: vec!["pacman".to_string()],
        }
    }

    fn asset(name: &str) -> Asset {
        Asset {
            name: name.to_string(),
            size: 1024,
            url: format!("https://example.org/{name}"),
            digest: Some("sha256:00".to_string()),
        }
    }

    #[test]
    fn the_right_architecture_is_chosen_and_the_other_refused() {
        let selection = select(
            &[
                asset("tool-1.0-aarch64.tar.gz"),
                asset("tool-1.0-x86_64.tar.gz"),
            ],
            &machine(),
        );
        assert_eq!(
            selection.chosen.as_ref().map(|a| a.name.as_str()),
            Some("tool-1.0-x86_64.tar.gz")
        );
        assert_eq!(selection.rejected.len(), 1);
        assert_eq!(selection.rejected[0].0, "tool-1.0-aarch64.tar.gz");
        assert!(selection.rejected[0].1.explain().contains("aarch64"));
    }

    #[test]
    fn a_binary_for_another_machine_is_never_selected() {
        // The failure this module exists to prevent.
        let selection = select(&[asset("tool-1.0-aarch64.tar.gz")], &machine());
        assert!(selection.chosen.is_none());
        assert!(selection.explain().contains("no asset fits this machine"));
    }

    #[test]
    fn musl_is_not_offered_to_a_glibc_only_machine() {
        let selection = select(
            &[asset("tool-1.0-x86_64-musl.tar.gz")],
            &machine().with_libc("glibc", Some("2.35".into())),
        );
        assert!(selection.chosen.is_none());
        assert!(selection.rejected[0].1.explain().contains("musl"));
    }

    #[test]
    fn a_static_musl_machine_takes_the_musl_build() {
        let selection = select(
            &[
                asset("tool-1.0-x86_64-gnu.tar.gz"),
                asset("tool-1.0-x86_64-musl.tar.gz"),
            ],
            &machine().with_libc("musl", None),
        );
        assert_eq!(
            selection.chosen.as_ref().map(|a| a.name.as_str()),
            Some("tool-1.0-x86_64-musl.tar.gz")
        );
    }

    #[test]
    fn a_glibc_requirement_newer_than_the_machine_is_refused() {
        let selection = select(
            &[asset("tool-1.0-x86_64-glibc2.39.tar.gz")],
            &machine().with_libc("glibc", Some("2.35".into())),
        );
        assert!(selection.chosen.is_none());
        let reason = &selection.rejected[0].1;
        assert_eq!(
            *reason,
            Rejection::GlibcTooOld {
                needs: "2.39".into(),
                has: "2.35".into()
            }
        );
    }

    #[test]
    fn version_comparison_is_numeric_not_lexicographic() {
        // The lexical trap: "2.9" < "2.35" is false as strings, true as versions.
        assert!(version_less("2.9", "2.35"));
        assert!(!version_less("2.35", "2.9"));
        assert!(!version_less("2.35", "2.35"));
        assert!(version_less("2.35", "2.35.1"));
    }

    #[test]
    fn a_fitting_glibc_requirement_is_accepted() {
        let selection = select(
            &[asset("tool-1.0-x86_64-glibc2.28.tar.gz")],
            &machine().with_libc("glibc", Some("2.35".into())),
        );
        assert!(selection.chosen.is_some());
    }

    #[test]
    fn a_deb_is_refused_on_a_machine_without_dpkg() {
        let selection = select(&[asset("tool_1.0_amd64.deb")], &machine());
        assert!(selection.chosen.is_none());
        assert!(selection.rejected[0].1.explain().contains("apt"));
    }

    #[test]
    fn a_deb_is_offered_where_apt_exists() {
        let selection = select(
            &[asset("tool_1.0_amd64.deb")],
            &Machine {
                managers: vec!["apt".to_string()],
                ..machine()
            },
        );
        assert_eq!(
            selection.chosen.as_ref().map(|a| a.name.as_str()),
            Some("tool_1.0_amd64.deb")
        );
    }

    #[test]
    fn a_portable_archive_beats_a_system_package() {
        // Both fit; Nexa should prefer the one it can install without a manager, because that needs
        // no root and no package database.
        let selection = select(
            &[asset("tool_1.0_amd64.deb"), asset("tool-1.0-x86_64.tar.gz")],
            &Machine {
                managers: vec!["apt".to_string()],
                ..machine()
            },
        );
        assert_eq!(
            selection.chosen.as_ref().map(|a| a.name.as_str()),
            Some("tool-1.0-x86_64.tar.gz")
        );
    }

    #[test]
    fn checksum_and_signature_files_are_not_artifacts() {
        let selection = select(
            &[
                asset("tool-1.0-x86_64.tar.gz.sha256"),
                asset("tool-1.0-x86_64.tar.gz.asc"),
                asset("tool-1.0-x86_64.tar.gz"),
            ],
            &machine(),
        );
        assert_eq!(
            selection.chosen.as_ref().map(|a| a.name.as_str()),
            Some("tool-1.0-x86_64.tar.gz")
        );
        assert_eq!(selection.rejected.len(), 2);
    }

    #[test]
    fn an_architecture_neutral_artifact_is_accepted_anywhere() {
        let selection = select(&[asset("tool-1.0-noarch.tar.gz")], &machine());
        assert!(selection.chosen.is_some());
        let arm = Machine {
            arch: "aarch64".to_string(),
            ..machine()
        };
        assert!(
            select(&[asset("tool-1.0-noarch.tar.gz")], &arm)
                .chosen
                .is_some()
        );
    }

    #[test]
    fn an_asset_that_names_no_architecture_is_refused_rather_than_guessed() {
        // This is the "not filename luck" rule: `tool-1.0.tar.gz` could be anything.
        let selection = select(&[asset("tool-1.0.tar.gz")], &machine());
        assert!(selection.chosen.is_none());
        assert!(
            selection
                .rejected
                .iter()
                .any(|(_, reason)| matches!(reason, Rejection::Architecture { .. }))
        );
    }

    #[test]
    fn a_word_boundary_stops_a_false_positive() {
        assert!(contains_word("tool-x86_64.tar.gz", "x86_64"));
        assert!(!contains_word("company-tool.tar.gz", "any"));
        assert!(!contains_word("tool-x86_64x.tar.gz", "x86_64"));
        assert!(contains_word("tool_x86_64_linux.tar.gz", "x86_64"));
    }

    #[test]
    fn the_api_digest_is_carried_into_the_choice() {
        // A release asset with no digest can still be installed (GitHub is the transport), but the
        // plan has to say so rather than imply verification.
        let mut unverified = asset("tool-1.0-x86_64.tar.gz");
        unverified.digest = None;
        let selection = select(&[unverified], &machine());
        assert!(selection.chosen.as_ref().unwrap().digest.is_none());
    }

    #[test]
    fn the_explanation_names_every_rejected_asset() {
        let selection = select(
            &[
                asset("tool-1.0-aarch64.tar.gz"),
                asset("tool-1.0-x86_64-musl.tar.gz"),
            ],
            &machine(),
        );
        let text = selection.explain();
        assert!(text.contains("tool-1.0-aarch64.tar.gz"), "{text}");
        assert!(text.contains("tool-1.0-x86_64-musl.tar.gz"), "{text}");
    }
}
