//! Turning `os-release` into a distribution, with `ID_LIKE` as a *fallback*, never as the source
//! of truth.

use serde::{Deserialize, Serialize};

use crate::os_release::OsRelease;

/// A distribution family: the lineage that determines which package manager convention applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DistroFamily {
    /// Debian and its descendants (apt/dpkg).
    Debian,
    /// Fedora, RHEL and the RPM family with dnf/yum.
    Fedora,
    /// openSUSE and SUSE (zypper/rpm).
    Suse,
    /// Arch and its descendants (pacman).
    Arch,
    /// Alpine (apk).
    Alpine,
    /// Void Linux (xbps).
    Void,
    /// Gentoo (portage).
    Gentoo,
    /// NixOS itself.
    Nixos,
    /// A distribution that declares a family Nexa has no backend for.
    Other,
}

impl DistroFamily {
    /// The canonical name used in JSON and in `nexa platform` output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debian => "debian",
            Self::Fedora => "fedora",
            Self::Suse => "suse",
            Self::Arch => "arch",
            Self::Alpine => "alpine",
            Self::Void => "void",
            Self::Gentoo => "gentoo",
            Self::Nixos => "nixos",
            Self::Other => "other",
        }
    }

    /// Family for a single `ID`/`ID_LIKE` token.
    #[must_use]
    pub fn from_token(token: &str) -> Self {
        match token {
            "debian" | "ubuntu" | "linuxmint" | "pop" | "raspbian" | "elementary" | "zorin"
            | "kali" | "devuan" | "neon" | "tuxedo" | "deepin" => Self::Debian,
            "fedora" | "rhel" | "centos" | "rocky" | "almalinux" | "ol" | "amzn" | "oracle"
            | "scientific" | "cloudlinux" => Self::Fedora,
            "opensuse"
            | "opensuse-leap"
            | "opensuse-tumbleweed"
            | "suse"
            | "sles"
            | "opensuse-slowroll" => Self::Suse,
            "arch" | "archlinux" | "endeavouros" | "manjaro" | "garuda" | "artix" | "cachyos"
            | "arcolinux" | "steamos" => Self::Arch,
            "alpine" | "postmarketos" => Self::Alpine,
            "void" => Self::Void,
            "gentoo" | "funtoo" | "calculate" => Self::Gentoo,
            "nixos" => Self::Nixos,
            _ => Self::Other,
        }
    }
}

impl std::fmt::Display for DistroFamily {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The distribution this machine declares itself to be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Distribution {
    /// `ID`, lowercased, when the file declared one.
    pub id: Option<String>,
    /// `ID_LIKE`, in file order.
    pub id_like: Vec<String>,
    /// `VERSION_ID`.
    pub version_id: Option<String>,
    /// `VERSION_CODENAME`, or `UBUNTU_CODENAME` when the former is absent.
    pub codename: Option<String>,
    /// `PRETTY_NAME` (or `NAME`).
    pub pretty_name: Option<String>,
    /// Family, resolved from `ID` first and `ID_LIKE` only if `ID` is unknown.
    pub family: DistroFamily,
    /// How the family was decided, so the CLI can explain it instead of asserting it.
    pub family_source: FamilySource,
}

/// Which field decided the family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FamilySource {
    /// The `ID` token is a known distribution.
    Id,
    /// `ID` was unknown and one of the `ID_LIKE` tokens matched.
    IdLike,
    /// Neither matched; the family is [`DistroFamily::Other`].
    Unknown,
}

impl FamilySource {
    /// Machine name for JSON.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::IdLike => "id-like",
            Self::Unknown => "unknown",
        }
    }
}

impl Distribution {
    /// Build from a parsed os-release.
    #[must_use]
    pub fn from_os_release(release: &OsRelease) -> Self {
        let id = release.id();
        let id_like = release.id_like();
        let (family, family_source) = match id.as_deref().map(DistroFamily::from_token) {
            Some(family) if family != DistroFamily::Other => (family, FamilySource::Id),
            _ => {
                // `ID` was missing or unknown. A declared lineage is still evidence, but it is
                // weaker evidence, and the source says so.
                match id_like
                    .iter()
                    .map(|token| DistroFamily::from_token(token))
                    .find(|family| *family != DistroFamily::Other)
                {
                    Some(family) => (family, FamilySource::IdLike),
                    None => (DistroFamily::Other, FamilySource::Unknown),
                }
            }
        };
        Self {
            id,
            id_like,
            version_id: release.field("VERSION_ID").map(ToString::to_string),
            codename: release
                .field("VERSION_CODENAME")
                .or_else(|| release.field("UBUNTU_CODENAME"))
                .map(ToString::to_string),
            pretty_name: release.pretty_name(),
            family,
            family_source,
        }
    }

    /// A distribution record for a machine with no `os-release` at all.
    #[must_use]
    pub fn unknown() -> Self {
        Self {
            id: None,
            id_like: Vec::new(),
            version_id: None,
            codename: None,
            pretty_name: None,
            family: DistroFamily::Other,
            family_source: FamilySource::Unknown,
        }
    }

    /// Whether the machine *declares* itself to be this distribution id.
    #[must_use]
    pub fn declares(&self, id: &str) -> bool {
        self.id.as_deref() == Some(id) || self.id_like.iter().any(|token| token == id)
    }

    /// Human summary, e.g. `Debian GNU/Linux 12 (bookworm)`.
    #[must_use]
    pub fn summary(&self) -> String {
        self.pretty_name
            .clone()
            .or_else(|| self.id.clone())
            .unwrap_or_else(|| "unknown distribution".to_string())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn distro(text: &str) -> Distribution {
        Distribution::from_os_release(&OsRelease::parse(text))
    }

    #[test]
    fn every_documented_id_maps_to_its_family() {
        for (id, family) in [
            ("debian", DistroFamily::Debian),
            ("ubuntu", DistroFamily::Debian),
            ("linuxmint", DistroFamily::Debian),
            ("pop", DistroFamily::Debian),
            ("fedora", DistroFamily::Fedora),
            ("rhel", DistroFamily::Fedora),
            ("rocky", DistroFamily::Fedora),
            ("opensuse-tumbleweed", DistroFamily::Suse),
            ("arch", DistroFamily::Arch),
            ("endeavouros", DistroFamily::Arch),
            ("manjaro", DistroFamily::Arch),
            ("alpine", DistroFamily::Alpine),
            ("void", DistroFamily::Void),
            ("gentoo", DistroFamily::Gentoo),
            ("nixos", DistroFamily::Nixos),
        ] {
            assert_eq!(DistroFamily::from_token(id), family, "{id}");
        }
    }

    #[test]
    fn an_unknown_id_falls_back_to_id_like() {
        let d = distro("ID=nixos-adjacent\nID_LIKE=\"debian\"\n");
        assert_eq!(d.family, DistroFamily::Debian);
        assert_eq!(d.family_source, FamilySource::IdLike);
    }

    #[test]
    fn a_known_id_wins_over_id_like() {
        // Linux Mint declares `ID_LIKE=ubuntu debian`; the id is what counts.
        let d = distro("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n");
        assert_eq!(d.family, DistroFamily::Debian);
        assert_eq!(d.family_source, FamilySource::Id);
        assert!(d.declares("ubuntu"));
    }

    #[test]
    fn no_os_release_is_unknown_not_an_error() {
        let d = Distribution::unknown();
        assert_eq!(d.family, DistroFamily::Other);
        assert_eq!(d.family_source, FamilySource::Unknown);
        assert_eq!(d.summary(), "unknown distribution");
    }

    #[test]
    fn a_declared_but_unmapped_distribution_is_other_but_keeps_its_id() {
        let d = distro("ID=exotic\nID_LIKE=\"exotic2\"\nPRETTY_NAME=\"Exotic Linux\"\n");
        assert_eq!(d.family, DistroFamily::Other);
        assert_eq!(d.family_source, FamilySource::Unknown);
        assert_eq!(d.id.as_deref(), Some("exotic"));
        assert_eq!(d.summary(), "Exotic Linux");
    }

    #[test]
    fn codename_prefers_version_codename_then_ubuntu_codename() {
        assert_eq!(
            distro("ID=debian\nVERSION_CODENAME=bookworm\n")
                .codename
                .as_deref(),
            Some("bookworm")
        );
        assert_eq!(
            distro("ID=ubuntu\nUBUNTU_CODENAME=noble\n")
                .codename
                .as_deref(),
            Some("noble")
        );
    }
}
