//! Who provides a package, spelled so that two different things cannot share a name.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// The kind of source a package comes from.
///
/// This is deliberately *not* [`nexa_platform::BackendId`]. That enum names the eleven things Nexa
/// can drive; this one names the eleven *places software comes from*, which is a different question:
/// `aur` is not a backend (pacman installs what it builds), and `nexa` is a catalogue rather than a
/// program. Converting between the two is explicit ([`SourceKind::backend`]) so neither vocabulary
/// grows a member the other cannot honour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    /// The distribution's own manager: apt, dnf, pacman, zypper, apk, xbps, portage.
    ///
    /// The *specific* manager is in the identifier (`apt:firefox`), because "native" is not a
    /// source a user can name.
    Native,
    /// Nixpkgs, through the Nix CLI.
    Nixpkgs,
    /// A Nix flake pinned by a Nexa manifest, which is not the same as asking nixpkgs.
    Nix,
    /// The Arch User Repository: recipes, built locally, never a binary repository.
    Aur,
    /// A Nexa catalogue: official or community, signed or not.
    Nexa,
    /// A GitHub repository's releases.
    Github,
    /// A Flatpak remote the user configured.
    Flatpak,
    /// A snap.
    Snap,
    /// A file Nexa stores and registers itself.
    AppImage,
    /// A portable binary or archive Nexa installs into its own directory.
    Portable,
}

impl SourceKind {
    /// Every kind, in the documented order.
    pub const ALL: &'static [Self] = &[
        Self::Native,
        Self::Nixpkgs,
        Self::Nix,
        Self::Aur,
        Self::Nexa,
        Self::Github,
        Self::Flatpak,
        Self::Snap,
        Self::AppImage,
        Self::Portable,
    ];

    /// The canonical lowercase name, which is also what an identifier prefix uses.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Nixpkgs => "nixpkgs",
            Self::Nix => "nix",
            Self::Aur => "aur",
            Self::Nexa => "nexa",
            Self::Github => "github",
            Self::Flatpak => "flatpak",
            Self::Snap => "snap",
            Self::AppImage => "appimage",
            Self::Portable => "portable",
        }
    }

    /// The backend that performs an installation for this kind, when one exists.
    ///
    /// `None` means the kind is not installed by a manager: AUR builds with `makepkg` and hands the
    /// result to pacman (so the *backend* is `pacman` but this is not a mapping), and a portable
    /// artifact is installed by Nexa's own strategy code.
    #[must_use]
    pub fn backend(self) -> Option<&'static str> {
        match self {
            Self::Native => None,
            Self::Nixpkgs | Self::Nix => Some("nix"),
            Self::Aur => Some("pacman"),
            Self::Flatpak => Some("flatpak"),
            Self::Snap => Some("snap"),
            Self::AppImage | Self::Portable | Self::Nexa | Self::Github => None,
        }
    }
}

impl fmt::Display for SourceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SourceKind {
    type Err = IdentifierError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let lowered = raw.trim().to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|kind| kind.as_str() == lowered)
            .ok_or_else(|| IdentifierError::UnknownSource(lowered))
    }
}

/// Why an identifier could not be parsed.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum IdentifierError {
    /// The text has no `<source>:` prefix.
    #[error(
        "`{0}` does not name a source; write `<source>:<name>` (for example `nixpkgs:firefox`)"
    )]
    NoPrefix(String),
    /// The prefix is not a source Nexa knows.
    #[error("`{0}` is not a source Nexa knows")]
    UnknownSource(String),
    /// The name part is empty.
    #[error("`{0}` names no package")]
    EmptyName(String),
    /// The name part contains something that cannot be a package name in any source.
    #[error("`{0}` contains {1:?}, which no package name may contain")]
    BadName(String, char),
    /// A `native` identifier did not say which manager.
    #[error(
        "`{0}` does not name the manager; native packages are addressed as `apt:firefox`, \
         `pacman:firefox`, ... because a name means nothing without the manager that resolves it"
    )]
    NativeWithoutBackend(String),
}

/// A package's identity *and* its provenance, in one string: `nixpkgs:firefox`, `aur:yay`,
/// `github:owner/repository`, `apt:python3-requests`.
///
/// The point of the type is that the two halves cannot be separated by accident. A bare
/// `String` name is what let the ledger compare `hello` with `nexa-live-test` in an earlier
/// milestone; a [`PackageIdentifier`] always knows where the name came from, so "is this the same
/// package?" has an answer that does not depend on spelling.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PackageIdentifier {
    kind: SourceKind,
    /// For `native`, the manager (`apt`, `pacman`, ...). For a repository-backed kind, the
    /// repository id when one is known (`nexa-official`, `community`).
    provider: Option<String>,
    name: String,
}

impl PackageIdentifier {
    /// Build one, validating both halves.
    ///
    /// # Errors
    /// [`IdentifierError`] when the kind and the provider disagree, or the name cannot be a package
    /// name in any source.
    pub fn new(
        kind: SourceKind,
        provider: Option<impl Into<String>>,
        name: impl Into<String>,
    ) -> Result<Self, IdentifierError> {
        let name = name.into();
        if name.is_empty() {
            return Err(IdentifierError::EmptyName(name));
        }
        if let Some(bad) = name
            .chars()
            .find(|c| c.is_control() || c.is_whitespace() || *c == ':' || *c == '\0')
        {
            return Err(IdentifierError::BadName(name, bad));
        }
        let provider = provider.map(Into::into);
        // A native name is only meaningful next to the manager that resolves it. Without one, this
        // is a `native:firefox` that two distributions spell differently and behave differently on.
        if kind == SourceKind::Native && provider.as_deref().is_none_or(str::is_empty) {
            return Err(IdentifierError::NativeWithoutBackend(name));
        }
        Ok(Self {
            kind,
            provider,
            name,
        })
    }

    /// A package from a distribution manager: `apt:firefox`.
    ///
    /// # Errors
    /// When the manager name or the package name is unusable.
    pub fn native(
        manager: impl Into<String>,
        name: impl Into<String>,
    ) -> Result<Self, IdentifierError> {
        Self::new(SourceKind::Native, Some(manager), name)
    }

    /// A package from a source that needs no provider: `nixpkgs:firefox`, `aur:yay`.
    ///
    /// # Errors
    /// When the name is unusable.
    pub fn simple(kind: SourceKind, name: impl Into<String>) -> Result<Self, IdentifierError> {
        Self::new(kind, None::<String>, name)
    }

    /// The source kind.
    #[must_use]
    pub fn kind(&self) -> SourceKind {
        self.kind
    }

    /// The provider, when this kind has one.
    #[must_use]
    pub fn provider(&self) -> Option<&str> {
        self.provider.as_deref()
    }

    /// The name *in the source's own vocabulary*.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The prefix part: `apt` for `apt:firefox`, `nixpkgs` for `nixpkgs:firefox`.
    #[must_use]
    pub fn prefix(&self) -> &str {
        self.provider
            .as_deref()
            .unwrap_or_else(|| self.kind.as_str())
    }

    /// Whether this identifier is addressed to a given source.
    ///
    /// For `native` this compares the manager; for everything else the kind, with an explicit
    /// provider (a repository id) required to match when both sides have one.
    #[must_use]
    pub fn is_served_by(&self, kind: SourceKind, provider: Option<&str>) -> bool {
        if self.kind != kind {
            return false;
        }
        match (self.provider.as_deref(), provider) {
            (Some(mine), Some(theirs)) => mine == theirs,
            // A package that names a provider is not served by a source that names none, and the
            // reverse is true as well except for `native`, where the manager *is* the provider.
            (Some(_), None) => kind == SourceKind::Native,
            (None, _) => true,
        }
    }

    /// The same package, from a different source. Used by the explicit source switch, never
    /// automatically.
    #[must_use]
    pub fn with_source(&self, kind: SourceKind, provider: Option<&str>) -> Self {
        Self {
            kind,
            provider: provider.map(str::to_string),
            name: self.name.clone(),
        }
    }
}

impl fmt::Display for PackageIdentifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.prefix(), self.name)
    }
}

impl FromStr for PackageIdentifier {
    type Err = IdentifierError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let raw = raw.trim();
        let Some((prefix, name)) = raw.split_once(':') else {
            return Err(IdentifierError::NoPrefix(raw.to_string()));
        };
        if name.is_empty() {
            return Err(IdentifierError::EmptyName(raw.to_string()));
        }
        // `github:owner/repo` is one source with a two-part name; `nexa-official:foo` is a provider.
        // The distinction is made by what the prefix *is*, never by guessing from the name.
        match prefix.to_ascii_lowercase().as_str() {
            "apt" | "dnf" | "pacman" | "zypper" | "apk" | "xbps" | "portage" => {
                Self::native(prefix.to_ascii_lowercase(), name)
            }
            "nixpkgs" => Self::simple(SourceKind::Nixpkgs, name),
            "nix" => Self::simple(SourceKind::Nix, name),
            "aur" => Self::simple(SourceKind::Aur, name),
            "github" => Self::simple(SourceKind::Github, name),
            "flatpak" => Self::simple(SourceKind::Flatpak, name),
            "snap" => Self::simple(SourceKind::Snap, name),
            "appimage" => Self::simple(SourceKind::AppImage, name),
            "portable" => Self::simple(SourceKind::Portable, name),
            // `nexa:com.example.supereditor` is the brief's spelling; `nexa-official:foo` and
            // `some-community:foo` are a specific catalogue. Both are the `nexa` kind.
            "nexa" => Self::simple(SourceKind::Nexa, name),
            other => Self::new(SourceKind::Nexa, Some(other), name),
        }
    }
}

impl TryFrom<String> for PackageIdentifier {
    type Error = IdentifierError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<PackageIdentifier> for String {
    fn from(value: PackageIdentifier) -> Self {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn every_source_spells_itself_canonically() {
        let cases = [
            ("apt:firefox", SourceKind::Native, Some("apt"), "firefox"),
            (
                "pacman:firefox",
                SourceKind::Native,
                Some("pacman"),
                "firefox",
            ),
            ("nixpkgs:firefox", SourceKind::Nixpkgs, None, "firefox"),
            ("aur:yay", SourceKind::Aur, None, "yay"),
            (
                "nexa:com.example.supereditor",
                SourceKind::Nexa,
                None,
                "com.example.supereditor",
            ),
            (
                "nexa-official:com.example.supereditor",
                SourceKind::Nexa,
                Some("nexa-official"),
                "com.example.supereditor",
            ),
            (
                "github:owner/repository",
                SourceKind::Github,
                None,
                "owner/repository",
            ),
        ];
        for (text, kind, provider, name) in cases {
            let id: PackageIdentifier = text.parse().unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!(id.kind(), kind, "{text}");
            assert_eq!(id.provider(), provider, "{text}");
            assert_eq!(id.name(), name, "{text}");
            assert_eq!(id.to_string(), text, "{text} round-trips");
        }
    }

    #[test]
    fn the_same_name_in_two_sources_is_two_packages() {
        let nix: PackageIdentifier = "nixpkgs:firefox".parse().unwrap();
        let pacman: PackageIdentifier = "pacman:firefox".parse().unwrap();
        let aur: PackageIdentifier = "aur:firefox".parse().unwrap();
        assert_ne!(nix, pacman);
        assert_ne!(pacman, aur);
        // ...and none of them is "served by" another source.
        assert!(!nix.is_served_by(SourceKind::Native, Some("pacman")));
        assert!(!pacman.is_served_by(SourceKind::Nixpkgs, None));
    }

    #[test]
    fn a_native_name_without_its_manager_is_refused() {
        // The mistake the ledger made once: `hello` is apt's `hello`, and nothing else.
        let error = "native:hello".parse::<PackageIdentifier>().unwrap_err();
        assert!(
            matches!(error, IdentifierError::UnknownSource(_)),
            "{error}"
        );
        assert!(
            IdentifierError::NativeWithoutBackend("hello".into())
                .to_string()
                .contains("apt:firefox")
        );
    }

    #[test]
    fn a_name_that_could_be_two_things_is_refused() {
        for bad in ["apt:", "apt:a b", "apt:a:b", "apt:a\u{0}b"] {
            assert!(
                bad.parse::<PackageIdentifier>().is_err(),
                "`{bad}` should not parse"
            );
        }
    }

    #[test]
    fn a_bare_name_does_not_parse() {
        let error = "firefox".parse::<PackageIdentifier>().unwrap_err();
        assert!(matches!(error, IdentifierError::NoPrefix(_)), "{error}");
    }

    #[test]
    fn a_repository_identifier_matches_only_its_own_repository() {
        let official: PackageIdentifier = "nexa-official:supereditor".parse().unwrap();
        assert!(official.is_served_by(SourceKind::Nexa, Some("nexa-official")));
        assert!(!official.is_served_by(SourceKind::Nexa, Some("community")));
        // A source that names no provider still serves an unqualified `nexa:` package.
        let unqualified: PackageIdentifier = "nexa:supereditor".parse().unwrap();
        assert!(unqualified.is_served_by(SourceKind::Nexa, None));
        assert!(unqualified.is_served_by(SourceKind::Nexa, Some("community")));
    }

    #[test]
    fn a_kind_maps_to_a_backend_only_when_a_manager_installs_it() {
        assert_eq!(SourceKind::Nixpkgs.backend(), Some("nix"));
        assert_eq!(SourceKind::Aur.backend(), Some("pacman"));
        assert_eq!(SourceKind::Native.backend(), None);
        assert_eq!(SourceKind::Nexa.backend(), None);
        assert_eq!(SourceKind::Github.backend(), None);
    }

    #[test]
    fn an_explicit_source_switch_keeps_the_name() {
        let nix: PackageIdentifier = "nixpkgs:firefox".parse().unwrap();
        let pacman = nix.with_source(SourceKind::Native, Some("pacman"));
        assert_eq!(pacman.to_string(), "pacman:firefox");
    }
}
