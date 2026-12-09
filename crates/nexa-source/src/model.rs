//! The shapes every source speaks in.

use serde::{Deserialize, Serialize};

use crate::capability::SourceCapabilities;
use crate::identity::{PackageIdentifier, SourceKind};

/// How much a source is trusted, as a value that *changes behaviour*.
///
/// The ladder is ordered from least to most trusted, so a policy can be written as a threshold
/// (`>= Community`) and a test can assert that an unsigned source cannot reach an install without
/// an explicit flag. It is not a label: [`TrustLevel::requires_consent`] is what the install path
/// asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrustLevel {
    /// Bytes from somewhere nobody vouched for. Cannot be installed without `--allow-untrusted`.
    Untrusted,
    /// A catalogue with no signature: its index is readable, its packages need explicit consent.
    Unsigned,
    /// A catalogue the *user* added and pinned by fingerprint.
    UserTrusted,
    /// A community catalogue with a verified TUF root the user accepted on first use.
    CommunityTrusted,
    /// The official Nexa catalogue.
    OfficialTrusted,
}

impl TrustLevel {
    /// Every level, least to most trusted.
    pub const ALL: &'static [Self] = &[
        Self::Untrusted,
        Self::Unsigned,
        Self::UserTrusted,
        Self::CommunityTrusted,
        Self::OfficialTrusted,
    ];

    /// Machine name, used in JSON and in the trust prompt.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Untrusted => "untrusted",
            Self::Unsigned => "unsigned",
            Self::UserTrusted => "user-trusted",
            Self::CommunityTrusted => "community-trusted",
            Self::OfficialTrusted => "official",
        }
    }

    /// Whether installing from this level needs an explicit acknowledgement from the user.
    ///
    /// This is the whole reason the level exists: a caller that ignores it is a caller that has
    /// broken the supply-chain rule, and the install path is tested to prove it does not.
    #[must_use]
    pub fn requires_consent(self) -> bool {
        matches!(self, Self::Untrusted | Self::Unsigned)
    }

    /// The lowest level that may be installed from without an extra flag.
    #[must_use]
    pub fn consent_threshold() -> Self {
        Self::UserTrusted
    }
}

impl std::fmt::Display for TrustLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a source is reached. Not a promise about the transport's security — that is
/// [`TrustLevel`]'s job — but what a user has to have on their machine for it to work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    /// A program on this machine (nix, pacman, makepkg).
    Local,
    /// An HTTPS API (GitHub, AUR RPC).
    Http,
    /// A git remote (a community catalogue's source repository).
    Git,
    /// A directory on disk.
    Directory,
}

impl Transport {
    /// Machine name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Http => "http",
            Self::Git => "git",
            Self::Directory => "directory",
        }
    }
}

/// What a source says about itself before being asked anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceDescriptor {
    /// Stable id: `nixpkgs`, `aur`, `apt`, `nexa-official`, `github`.
    pub id: String,
    /// Human name.
    pub name: String,
    /// The kind of thing it provides.
    pub kind: SourceKind,
    /// How it is reached.
    pub transport: Transport,
    /// What it can do.
    pub capabilities: SourceCapabilities,
    /// Its trust level, before any per-repository refinement.
    pub trust: TrustLevel,
    /// The distribution manager this source speaks for, for a native source only (`apt`, `pacman`).
    ///
    /// This is what makes `apt:firefox` reach the apt source and nothing else. For every other
    /// kind it is `None`: an AUR source is not pacman even though pacman installs what it builds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager: Option<String>,
    /// Whether the user has it enabled.
    pub enabled: bool,
}

impl SourceDescriptor {
    /// A descriptor for a source that is known but disabled.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        kind: SourceKind,
        transport: Transport,
        capabilities: SourceCapabilities,
        trust: TrustLevel,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            transport,
            capabilities,
            trust,
            manager: None,
            enabled: true,
        }
    }

    /// Mark this source as the one that speaks for a distribution manager.
    #[must_use]
    pub fn for_manager(mut self, manager: impl Into<String>) -> Self {
        self.manager = Some(manager.into());
        self
    }
}

/// One downloadable artifact a source offers for a candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    /// File name as the publisher named it.
    pub file_name: String,
    /// Where to get it. HTTPS only, except for a `file://` URL in a test or a local catalogue.
    pub url: String,
    /// `sha256:<hex>`, when the publisher provides one. A source that cannot provide a digest and
    /// whose trust is below [`TrustLevel::consent_threshold`] cannot be installed from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Size in bytes when known, so a plan can say it and a download can refuse a surprise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// What kind of thing the bytes are: `appimage`, `tar.gz`, `zip`, `binary`, `deb`, ...
    pub format: ArtifactFormat,
    /// The architecture the artifact was built for, as the publisher states it (`x86_64`,
    /// `aarch64`), not as Nexa guesses it.
    pub architecture: String,
    /// libc requirement when stated (`glibc`, `musl`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub libc: Option<String>,
}

/// The container format of an artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArtifactFormat {
    /// A self-contained executable that mounts itself.
    AppImage,
    /// A gzip-compressed tar archive.
    TarGz,
    /// An xz-compressed tar archive.
    TarXz,
    /// A zstd-compressed tar archive.
    TarZst,
    /// A zip archive.
    Zip,
    /// A bare executable.
    Binary,
    /// A Debian package: installable only through apt.
    Deb,
    /// An RPM package: installable only through dnf or zypper.
    Rpm,
    /// A pacman package: installable only through pacman.
    Pacman,
}

impl ArtifactFormat {
    /// Every format.
    pub const ALL: &'static [Self] = &[
        Self::AppImage,
        Self::TarGz,
        Self::TarXz,
        Self::TarZst,
        Self::Zip,
        Self::Binary,
        Self::Deb,
        Self::Rpm,
        Self::Pacman,
    ];

    /// Machine name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AppImage => "appimage",
            Self::TarGz => "tar.gz",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
            Self::Zip => "zip",
            Self::Binary => "binary",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Pacman => "pacman",
        }
    }

    /// The manager that must perform the installation, when the format is a system package.
    ///
    /// A `.deb` is not "a portable archive that happens to contain a postinst": installing it by
    /// unpacking would skip the maintainer scripts and the dependency metadata dpkg wrote it with.
    /// Nexa refuses to do that, so this field is how the refusal is expressed.
    #[must_use]
    pub fn required_backend(self) -> Option<&'static str> {
        match self {
            Self::Deb => Some("apt"),
            Self::Rpm => None, // ambiguous: dnf or zypper, decided from the machine
            Self::Pacman => Some("pacman"),
            _ => None,
        }
    }

    /// Whether Nexa unpacks or stores this format into its own directory.
    #[must_use]
    pub fn is_portable(self) -> bool {
        matches!(
            self,
            Self::AppImage | Self::TarGz | Self::TarXz | Self::TarZst | Self::Zip | Self::Binary
        )
    }

    /// Guess the format from a file name, for a publisher that does not say.
    ///
    /// Guessing here is acceptable because the guess is *recorded* in the candidate and shown in the
    /// plan, and because a wrong guess fails at extraction rather than at install: the extraction
    /// path checks the magic bytes, not the extension.
    #[must_use]
    pub fn from_file_name(name: &str) -> Option<Self> {
        let lowered = name.to_ascii_lowercase();
        // Longest suffix first. `.pkg.tar.zst` is a pacman package, and reading it as `.tar.zst`
        // would unpack an archive whose `.PKGINFO` and install script Nexa would then ignore -
        // the same class of mistake as installing a `.deb` by unpacking it.
        let ordered = [
            (".pkg.tar.zst", Self::Pacman),
            (".appimage", Self::AppImage),
            (".tar.gz", Self::TarGz),
            (".tar.xz", Self::TarXz),
            (".tar.zst", Self::TarZst),
            (".tgz", Self::TarGz),
            (".txz", Self::TarXz),
            (".tzst", Self::TarZst),
            (".zip", Self::Zip),
            (".deb", Self::Deb),
            (".rpm", Self::Rpm),
        ];
        for (suffix, format) in ordered {
            if lowered.ends_with(suffix) {
                return Some(format);
            }
        }
        None
    }
}

/// A candidate: one source's answer to "what could satisfy this request".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// Who it is.
    pub id: PackageIdentifier,
    /// Version, as the source states it.
    pub version: String,
    /// Short description.
    pub summary: String,
    /// Architecture the source says it is for; `any` for a source that is architecture-neutral.
    pub architecture: String,
    /// Trust of the source that produced it.
    pub trust: TrustLevel,
    /// The artifact to fetch, when the source provides one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<Artifact>,
    /// Where the installation would be recorded as coming from.
    pub source_id: String,
    /// Channel (`stable`, `testing`, `edge`).
    pub channel: String,
    /// Anything a user should read before choosing this: a prerelease, an unsigned artifact, a
    /// package that needs a build.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl Candidate {
    /// Whether the candidate can be installed with no further consent.
    #[must_use]
    pub fn is_installable_without_consent(&self) -> bool {
        !self.trust.requires_consent()
    }

    /// Why installation would be refused, when it would.
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        if self.is_installable_without_consent() {
            return None;
        }
        Some(format!(
            "`{}` comes from an {} source ({}); pass `--allow-untrusted` to install it anyway",
            self.id, self.trust, self.source_id
        ))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn trust_is_ordered_and_only_the_low_two_need_consent() {
        assert!(TrustLevel::Untrusted < TrustLevel::Unsigned);
        assert!(TrustLevel::Unsigned < TrustLevel::UserTrusted);
        assert!(TrustLevel::UserTrusted < TrustLevel::CommunityTrusted);
        assert!(TrustLevel::CommunityTrusted < TrustLevel::OfficialTrusted);
        assert!(TrustLevel::Untrusted.requires_consent());
        assert!(TrustLevel::Unsigned.requires_consent());
        assert!(!TrustLevel::UserTrusted.requires_consent());
        assert!(!TrustLevel::OfficialTrusted.requires_consent());
    }

    #[test]
    fn a_system_package_names_the_manager_that_must_install_it() {
        assert_eq!(ArtifactFormat::Deb.required_backend(), Some("apt"));
        assert_eq!(ArtifactFormat::Pacman.required_backend(), Some("pacman"));
        // An RPM is dnf or zypper depending on the machine, so it names no single backend.
        assert_eq!(ArtifactFormat::Rpm.required_backend(), None);
        assert!(!ArtifactFormat::Deb.is_portable());
        assert!(ArtifactFormat::TarGz.is_portable());
    }

    #[test]
    fn a_format_is_recognised_from_the_longest_suffix() {
        // `.tar.gz` must not be read as a bare `.gz`, and `.pkg.tar.zst` must not be read as
        // `.tar.zst`: both are pacman packages, and unpacking one as a tarball would be a bug.
        assert_eq!(
            ArtifactFormat::from_file_name("app-1.0-x86_64.tar.gz"),
            Some(ArtifactFormat::TarGz)
        );
        assert_eq!(
            ArtifactFormat::from_file_name("hello-1.0-1-x86_64.pkg.tar.zst"),
            Some(ArtifactFormat::Pacman)
        );
        assert_eq!(
            ArtifactFormat::from_file_name("App.AppImage"),
            Some(ArtifactFormat::AppImage)
        );
        assert_eq!(ArtifactFormat::from_file_name("README"), None);
    }

    #[test]
    fn an_untrusted_candidate_says_what_to_do_about_it() {
        let id: PackageIdentifier = "github:owner/repo".parse().unwrap();
        let candidate = Candidate {
            id,
            version: "1.0.0".into(),
            summary: "a thing".into(),
            architecture: "x86_64".into(),
            trust: TrustLevel::Unsigned,
            artifact: None,
            source_id: "github".into(),
            channel: "stable".into(),
            warnings: Vec::new(),
        };
        assert!(!candidate.is_installable_without_consent());
        let refusal = candidate.refusal().unwrap();
        assert!(refusal.contains("--allow-untrusted"), "{refusal}");
        assert!(refusal.contains("github:owner/repo"), "{refusal}");
    }

    #[test]
    fn a_trusted_candidate_needs_no_flag() {
        let id: PackageIdentifier = "nixpkgs:firefox".parse().unwrap();
        let candidate = Candidate {
            id,
            version: "128.0".into(),
            summary: "browser".into(),
            architecture: "x86_64".into(),
            trust: TrustLevel::OfficialTrusted,
            artifact: None,
            source_id: "nixpkgs".into(),
            channel: "stable".into(),
            warnings: Vec::new(),
        };
        assert!(candidate.refusal().is_none());
    }
}
