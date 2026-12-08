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
    /// A non-native identifier named a manager.
    #[error("`{0}` is not a native package, so `{1}` has nothing to resolve it; write `{0}`")]
    ForeignManager(String, String),
}

/// A package's identity *and* its provenance, in one string: `nixpkgs:firefox`, `aur:yay`,
/// `github:owner/repository`, `apt:python3-requests`.
///
/// The point of the type is that the two halves cannot be separated by accident. A bare
/// `String` name is what let the ledger compare `hello` with `nexa-live-test` in an earlier
/// milestone; a [`PackageIdentifier`] always knows where the name came from, so "is this the same
/// package?" has an answer that does not depend on spelling.
///
/// A native package additionally carries the manager that resolves the name, because `firefox`
/// means three different packages to apt, dnf and pacman. Which *catalogue* serves a `nexa:`
/// package is a separate question, answered by configuration and `--repo`, so it is not part of
/// the text: two catalogues both serve `nexa:foo`, and priority decides between them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PackageIdentifier {
    kind: SourceKind,
    /// For `native`, the manager. `None` for every other kind.
    manager: Option<String>,
    name: String,
}

impl PackageIdentifier {
    /// Build one, validating both halves.
    ///
    /// # Errors
    /// [`IdentifierError`] when the kind and the manager disagree, or the name cannot be a package
    /// name in any source.
    pub fn new(
        kind: SourceKind,
        manager: Option<impl Into<String>>,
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
        let manager = manager.map(Into::into).filter(|m| !m.is_empty());
        match (kind, manager.as_deref()) {
            // A native name is only meaningful next to the manager that resolves it. Without one,
            // this is a `firefox` that two distributions spell and behave differently on.
            (SourceKind::Native, None) => return Err(IdentifierError::NativeWithoutBackend(name)),
            (SourceKind::Native, Some(_)) => {}
            // A manager is only meaningful for native packages: `aur:foo` already says who builds
            // it, and a second qualifier would only allow two spellings of one package.
            (_, Some(other)) => {
                return Err(IdentifierError::ForeignManager(name, other.to_string()));
            }
            (_, None) => {}
        }
        Ok(Self {
            kind,
            manager,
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

    /// A package from a source that needs no manager: `nixpkgs:firefox`, `aur:yay`.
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

    /// The manager, when this is a native package.
    #[must_use]
    pub fn manager(&self) -> Option<&str> {
        self.manager.as_deref()
    }

    /// The name *in the source's own vocabulary*.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The prefix part: `apt` for `apt:firefox`, `nixpkgs` for `nixpkgs:firefox`.
    #[must_use]
    pub fn prefix(&self) -> &str {
        self.manager
            .as_deref()
            .unwrap_or_else(|| self.kind.as_str())
    }

    /// Whether this identifier is addressed to a given source.
    ///
    /// A native name only belongs to the manager it names; every other kind belongs to its source
    /// kind, so a `nixpkgs:` name is never offered to pacman.
    #[must_use]
    pub fn is_served_by(&self, kind: SourceKind, manager: Option<&str>) -> bool {
        if self.kind != kind {
            return false;
        }
        match kind {
            SourceKind::Native => self.manager.as_deref() == manager,
            _ => true,
        }
    }

    /// The same name, from a different source. Used by the explicit source switch, never
    /// automatically: nothing in Nexa turns `nixpkgs:firefox` into `pacman:firefox` on its own.
    #[must_use]
    pub fn with_source(&self, kind: SourceKind, manager: Option<&str>) -> Self {
        Self {
            kind,
            manager: if kind == SourceKind::Native {
                manager.map(str::to_string)
            } else {
                None
            },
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
        let lowered = prefix.trim().to_ascii_lowercase();
        // A distribution manager's name is its own: `apt:firefox` knows apt resolves `firefox`.
        if DOWNSTREAM_MANAGERS.contains(&lowered.as_str()) {
            return Self::native(lowered, name);
        }
        // `native:` names no manager, so it names nothing. Refused rather than guessed.
        if lowered == "native" {
            return Err(IdentifierError::NativeWithoutBackend(name.to_string()));
        }
        for kind in SourceKind::ALL {
            if kind.as_str() == lowered && *kind != SourceKind::Native {
                return Self::simple(*kind, name);
            }
        }
        // Not a prefix Nexa knows. Refusing is the only safe answer: treating an unknown prefix as
        // a catalogue id would turn a typo (`pacmn:firefox`) into a silent search elsewhere.
        Err(IdentifierError::UnknownSource(lowered))
    }
}

/// The managers a native identifier may name.
const DOWNSTREAM_MANAGERS: &[&str] = &["apt", "dnf", "pacman", "zypper", "apk", "xbps", "portage"];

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
            ("portable:ripgrep", SourceKind::Portable, None, "ripgrep"),
        ];
        for (text, kind, manager, name) in cases {
            let id: PackageIdentifier = text.parse().unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!(id.kind(), kind, "{text}");
            assert_eq!(id.manager(), manager, "{text}");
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
        // `native:` names no manager, so the name means nothing. Both spellings of the mistake
        // have to fail, and neither may quietly become a catalogue called "native".
        let error = "native:hello".parse::<PackageIdentifier>().unwrap_err();
        assert!(
            matches!(error, IdentifierError::NativeWithoutBackend(_)),
            "{error}"
        );
        assert!(error.to_string().contains("apt:firefox"), "{error}");
        // An unknown prefix is refused rather than guessed at: `pacmn:firefox` is a typo, not a
        // request to search every catalogue.
        let typo = "pacmn:firefox".parse::<PackageIdentifier>().unwrap_err();
        assert!(matches!(typo, IdentifierError::UnknownSource(_)), "{typo}");
    }

    #[test]
    fn a_non_native_identifier_cannot_name_a_manager() {
        // `aur:yay` already says who builds it; a second qualifier would allow two spellings of
        // one package, and two spellings is how deduplication goes wrong.
        let error = PackageIdentifier::new(SourceKind::Aur, Some("pacman"), "yay").unwrap_err();
        assert_eq!(
            error.to_string(),
            "`yay` is not a native package, so `pacman` has nothing to resolve it; write `yay`"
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
    fn a_catalogue_name_is_served_by_any_catalogue_in_priority_order() {
        // Which catalogue serves `nexa:supereditor` is a configuration question, not part of the
        // identity, so both the official and a community catalogue may offer it and priority picks.
        let qualified: PackageIdentifier = "nexa:supereditor".parse().unwrap();
        assert!(qualified.is_served_by(SourceKind::Nexa, None));
        assert!(qualified.is_served_by(SourceKind::Nexa, Some("nexa-official")));
        assert!(qualified.is_served_by(SourceKind::Nexa, Some("community")));
        assert!(!qualified.is_served_by(SourceKind::Nixpkgs, None));
    }

    #[test]
    fn a_native_name_belongs_to_one_manager_only() {
        let apt: PackageIdentifier = "apt:firefox".parse().unwrap();
        assert!(apt.is_served_by(SourceKind::Native, Some("apt")));
        assert!(!apt.is_served_by(SourceKind::Native, Some("dnf")));
        assert!(!apt.is_served_by(SourceKind::Native, None));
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
