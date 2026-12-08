//! Structured validation diagnostics.
//!
//! Every problem identifies a stable machine-readable [`DiagnosticCode`], a JSON-pointer-like
//! `path` into the manifest, and a suggestion. Machine-readable codes let tooling (CI,
//! `nexa-build validate --json`) gate on specific failures instead of parsing prose.

use std::fmt;

use serde::Serialize;

/// How serious a diagnostic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Informational; the manifest is valid.
    Info,
    /// The manifest is valid, but a maintainability or convention issue exists.
    Warning,
    /// The manifest is rejected.
    Error,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        })
    }
}

/// Stable diagnostic identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum DiagnosticCode {
    /// The id does not match the allowed pattern.
    IdSyntax,
    /// The id is reserved.
    IdReserved,
    /// The id and manifest directory disagree.
    IdDirectoryMismatch,
    /// A version is not valid SemVer.
    VersionSyntax,
    /// A dependency is specified more than once.
    DependencyDuplicate,
    /// A dependency refers to the package itself.
    DependencySelfReference,
    /// A conflict refers to the package itself.
    ConflictSelfReference,
    /// The same system is listed twice.
    DuplicateSystem,
    /// No systems are declared.
    NoSystems,
    /// A system is not in `arch-os` form.
    SystemSyntax,
    /// A flake reference is not pinned to an immutable revision.
    FlakeUnpinned,
    /// A flake reference could not be parsed.
    FlakeSyntax,
    /// The attribute path is empty or malformed.
    AttributeSyntax,
    /// The licence is not an SPDX identifier this build knows.
    LicenseUnknown,
    /// The declared channel does not exist.
    ChannelUnknown,
    /// The project URL is not absolute `https`.
    UrlInsecure,
    /// The project URL is not a valid URL.
    UrlSyntax,
    /// A required field is empty.
    EmptyField,
    /// A text field exceeds its documented maximum length.
    FieldTooLong,
    /// The package name is present but does not start with a capital letter.
    NameConvention,
    /// A source entry is missing a required field.
    SourceIncomplete,
    /// A category is unknown.
    CategoryUnknown,
    /// No build backend was declared.
    BuildBackendIncomplete,
    /// A schema-2 manifest has no variants at all.
    NoVariants,
    /// A variant is missing a field its source kind requires.
    VariantIncomplete,
    /// A `native` variant does not name the package or the backend that resolves it.
    NativeVariantIncomplete,
    /// A `native` variant names a backend Nexa cannot drive.
    NativeBackendUnknown,
    /// A variant requires a backend that contradicts its own source.
    VariantBackendMismatch,
    /// Two variants share a name.
    VariantDuplicateName,
    /// Two variants resolve to the same package.
    VariantDuplicate,
    /// A variant sets a field its source kind ignores.
    VariantRedundantField,
}

impl fmt::Display for DiagnosticCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(ToString::to_string))
            .unwrap_or_else(|| format!("{self:?}"));
        f.write_str(&s)
    }
}

/// One problem with a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    /// Stable identifier.
    pub code: DiagnosticCode,
    /// Severity.
    pub severity: Severity,
    /// Location inside `package.toml`, e.g. `package.id`.
    pub path: String,
    /// Human-readable explanation.
    pub message: String,
    /// What to do about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

impl Diagnostic {
    /// Build an error diagnostic.
    #[must_use]
    pub fn error(
        code: DiagnosticCode,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            severity: Severity::Error,
            path: path.into(),
            message: message.into(),
            suggestion: None,
        }
    }

    /// Build a warning diagnostic.
    #[must_use]
    pub fn warning(
        code: DiagnosticCode,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            severity: Severity::Warning,
            path: path.into(),
            message: message.into(),
            suggestion: None,
        }
    }

    /// Attach a suggestion.
    #[must_use]
    pub fn with_suggestion(mut self, suggestion: impl Into<String>) -> Self {
        self.suggestion = Some(suggestion.into());
        self
    }

    /// Whether this diagnostic rejects the manifest.
    #[must_use]
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    /// The stable machine-readable code.
    #[must_use]
    pub fn code(&self) -> DiagnosticCode {
        self.code
    }

    /// The human-readable explanation.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}: {}", self.severity, self.path, self.message)?;
        if let Some(suggestion) = &self.suggestion {
            write!(f, " (hint: {suggestion})")?;
        }
        Ok(())
    }
}
