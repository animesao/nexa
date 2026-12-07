//! `nexa verify` - check that installed store paths are intact.

use anyhow::Result;
use nexa_backend::PackageBackend as _;
use nexa_backend::StorePath;
use nexa_state::{OperationKind, OperationStatus, Scope as StoreScope};
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// The verification report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// Paths that verified.
    pub ok: usize,
    /// Paths whose content is wrong.
    pub corrupt: Vec<String>,
    /// Paths the profile references but the store does not have.
    pub missing: Vec<String>,
}

impl Report {
    /// Whether everything is intact.
    #[must_use]
    pub fn is_healthy(&self) -> bool {
        self.corrupt.is_empty() && self.missing.is_empty()
    }
}

/// Run the command.
///
/// # Errors
/// Backend failures, or a state failure while recording the operation.
pub async fn run(ctx: &Context, profile_name: &str, format: Format) -> Result<Report> {
    let profile = ctx.user_profile(profile_name)?;
    let installed = match ctx.backend().list_installed(&profile).await {
        Ok(packages) => packages,
        Err(nexa_backend::BackendError::NotFound { .. }) => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    let paths: Vec<StorePath> = installed
        .iter()
        .filter_map(|package| package.store_path.clone())
        .collect();

    let operation = ctx.state().begin_operation(
        OperationKind::Verify,
        StoreScope::User,
        &serde_json::json!({ "profile": profile_name }).to_string(),
        false,
    )?;
    let result = ctx.backend().verify(&paths).await;
    let report = match result {
        Ok(verification) => {
            ctx.state().finish_operation_with_generation(
                operation,
                if verification.is_healthy() {
                    OperationStatus::Succeeded
                } else {
                    OperationStatus::Failed
                },
                None,
                None,
            )?;
            Report {
                ok: verification.ok.len(),
                corrupt: verification
                    .corrupt
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                missing: verification
                    .missing
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
            }
        }
        Err(error) => {
            let detail = error.to_string();
            ctx.state()
                .finish_operation(operation, OperationStatus::Failed, Some(&detail))?;
            return Err(error.into());
        }
    };

    if format.is_json() {
        return output::json(&report).map(|()| report);
    }
    output::line(format!("{} path(s) verified", report.ok));
    for path in &report.corrupt {
        output::line(format!("  corrupt  {path}"));
    }
    for path in &report.missing {
        output::line(format!("  missing  {path}"));
    }
    if !report.is_healthy() {
        output::warn("store damage detected; reinstall the affected packages");
    }
    Ok(report)
}
