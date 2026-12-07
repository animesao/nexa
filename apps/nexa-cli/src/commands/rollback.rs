//! `nexa rollback` - switch a profile to an earlier generation.

use anyhow::{Context as _, Result};
use nexa_backend::model::RollbackRequest;
use nexa_backend::PackageBackend as _;
use nexa_state::{OperationKind, OperationStatus, Scope as StoreScope};

use crate::context::Context;
use crate::output::{self, Format};

/// Run the command.
///
/// # Errors
/// Backend failures (including a target generation that does not exist) and state failures.
pub async fn run(
    ctx: &Context,
    profile_name: &str,
    generation: Option<u64>,
    format: Format,
) -> Result<()> {
    let profile = ctx.user_profile(profile_name)?;
    let before = ctx
        .backend()
        .generations(&profile)
        .await
        .ok()
        .and_then(|generations| {
            generations
                .into_iter()
                .find(|generation| generation.current)
                .map(|generation| generation.number)
        });

    let operation = ctx.state().begin_operation(
        OperationKind::Rollback,
        StoreScope::User,
        &serde_json::json!({ "to_generation": generation }).to_string(),
        false,
    )?;
    ctx.state().set_operation_profile(
        operation,
        &profile.path.display().to_string(),
        before,
    )?;

    let result = ctx
        .backend()
        .rollback(&RollbackRequest {
            profile: profile.clone(),
            to_generation: generation,
        })
        .await;

    match result {
        Ok(active) => {
            ctx.state().finish_operation_with_generation(
                operation,
                OperationStatus::Succeeded,
                None,
                Some(active),
            )?;
            if format.is_json() {
                return output::json(&serde_json::json!({
                    "generation": active,
                    "previous": before,
                }));
            }
            output::line(format!("generation {active} is now active"));
            Ok(())
        }
        Err(error) => {
            let detail = error.to_string();
            ctx.state().finish_operation(
                operation,
                OperationStatus::Failed,
                Some(&detail),
            )?;
            Err(error).context("rollback failed; the active generation was not changed")
        }
    }
}
