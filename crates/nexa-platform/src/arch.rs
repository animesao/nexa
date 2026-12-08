//! CPU architecture, kernel architecture and userspace architecture.
//!
//! These are three different things and conflating them is how a cross-build silently produces a
//! binary that will not run: `uname -m` describes the kernel, `/proc/self/exe` describes the
//! userspace the process was built for, and `std::env::consts::ARCH` describes the *compiler's*
//! target, which is right only when nothing is being emulated or multi-arched.

use serde::{Deserialize, Serialize};

/// A CPU architecture in the form Nix and Nexa both use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CpuArch {
    /// `x86_64` / `amd64`.
    X86_64,
    /// `aarch64` / `arm64`.
    Aarch64,
    /// 32-bit x86.
    X86,
    /// 32-bit ARM.
    Armv7,
    /// RISC-V 64.
    Riscv64,
    /// IBM Power, little endian.
    Powerpc64le,
    /// IBM Z.
    S390x,
    /// LoongArch 64.
    Loongarch64,
    /// A machine whose architecture string Nexa does not know.
    Unknown,
}

impl CpuArch {
    /// Canonical lowercase name, as used in `x86_64-linux`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
            Self::X86 => "i686",
            Self::Armv7 => "armv7l",
            Self::Riscv64 => "riscv64",
            Self::Powerpc64le => "powerpc64le",
            Self::S390x => "s390x",
            Self::Loongarch64 => "loongarch64",
            Self::Unknown => "unknown",
        }
    }

    /// Parse a `uname -m` / `arch` style string.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "x86_64" | "amd64" | "x64" => Self::X86_64,
            "aarch64" | "arm64" | "armv8l" => Self::Aarch64,
            "i386" | "i486" | "i586" | "i686" | "x86" => Self::X86,
            "armv6l" | "armv7l" | "armv8b" | "arm" => Self::Armv7,
            "riscv64" | "riscv64gc" => Self::Riscv64,
            "ppc64le" | "powerpc64le" => Self::Powerpc64le,
            "s390x" => Self::S390x,
            "loongarch64" | "loong64" => Self::Loongarch64,
            _ => Self::Unknown,
        }
    }

    /// The architecture the current binary was compiled for.
    #[must_use]
    pub fn build_target() -> Self {
        Self::parse(std::env::consts::ARCH)
    }
}

impl std::fmt::Display for CpuArch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which libc the architecture runs on: this changes which artifacts are usable and which
/// `uname -m` names are conventional.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Userland {
    /// glibc, the common case on the major distributions.
    Gnu,
    /// musl, as on Alpine and a static Nix install.
    Musl,
    /// Neither was identifiable.
    Unknown,
}

impl Userland {
    /// Machine name, as used in `x86_64-linux-gnu` and in Nexa's JSON output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gnu => "gnu",
            Self::Musl => "musl",
            Self::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for Userland {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The complete architecture picture of a machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Architecture {
    /// Architecture as reported by `uname -m` (the kernel).
    pub machine: CpuArch,
    /// Architecture this binary was compiled for.
    pub build_target: CpuArch,
    /// Userspace libc flavour.
    pub userland: Userland,
    /// Raw `uname -m` string, kept so an unknown architecture can still be reported verbatim.
    pub raw_machine: String,
}

impl Architecture {
    /// Assemble from parts.
    #[must_use]
    pub fn new(raw_machine: &str, userland: Userland) -> Self {
        Self {
            machine: CpuArch::parse(raw_machine),
            build_target: CpuArch::build_target(),
            userland,
            raw_machine: raw_machine.trim().to_string(),
        }
    }

    /// Whether the kernel architecture and the build target agree.
    ///
    /// `false` is not an error: an aarch64 userspace under x86_64 emulation is a legitimate
    /// setup. It is reported so a wrong `system` string is a visible decision, not a surprise.
    #[must_use]
    pub fn matches_build_target(&self) -> bool {
        self.machine == self.build_target || self.machine == CpuArch::Unknown
    }

    /// The Nexa/Nix system string, e.g. `x86_64-linux`.
    #[must_use]
    pub fn system(&self) -> String {
        format!("{}-linux", self.machine)
    }

    /// The GNU multiarch triple prefix, e.g. `x86_64-linux-gnu`.
    #[must_use]
    pub fn triple(&self) -> String {
        format!("{}-linux-{}", self.machine, self.userland)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn parses_the_common_uname_values() {
        assert_eq!(CpuArch::parse("x86_64"), CpuArch::X86_64);
        assert_eq!(CpuArch::parse("aarch64"), CpuArch::Aarch64);
        assert_eq!(CpuArch::parse("arm64"), CpuArch::Aarch64);
        assert_eq!(CpuArch::parse("i686"), CpuArch::X86);
        assert_eq!(CpuArch::parse("armv7l"), CpuArch::Armv7);
        assert_eq!(CpuArch::parse("riscv64"), CpuArch::Riscv64);
        assert_eq!(CpuArch::parse("s390x"), CpuArch::S390x);
    }

    #[test]
    fn an_unknown_machine_is_kept_verbatim() {
        let architecture = Architecture::new("sparc64\n", Userland::Gnu);
        assert_eq!(architecture.machine, CpuArch::Unknown);
        assert_eq!(architecture.raw_machine, "sparc64");
        assert_eq!(architecture.system(), "unknown-linux");
    }

    #[test]
    fn system_and_triple_use_the_kernel_architecture() {
        let architecture = Architecture::new("x86_64", Userland::Musl);
        assert_eq!(architecture.system(), "x86_64-linux");
        assert_eq!(architecture.triple(), "x86_64-linux-musl");
    }

    #[test]
    fn emulated_userland_is_reported_not_rejected() {
        let architecture = Architecture {
            machine: CpuArch::Aarch64,
            build_target: CpuArch::X86_64,
            userland: Userland::Gnu,
            raw_machine: "aarch64".into(),
        };
        assert!(!architecture.matches_build_target());
    }

    #[test]
    fn unknown_machine_does_not_claim_a_mismatch() {
        let architecture = Architecture::new("", Userland::Unknown);
        assert!(architecture.matches_build_target());
        assert_eq!(architecture.userland.as_str(), "unknown");
    }
}
