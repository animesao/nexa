//! `nexa clean` - garbage-collect store paths no profile references.

use anyhow::Result;
use nexa_backend::PackageBackend as _;
use nexa_state::{OperationKind, OperationStatus, Scope as StoreScope};

use crate::context::Context;
use crate::output::{self, Format};

/// Run the command.
///
/// The backend refuses to remove paths reachable from any profile or GC root, so this only
/// reclaims what nothing references. `--dry-run` asks the backend what it *would* free without
/// collecting: it reports the size of the profile's live closure instead, which is the
/// information a user needs before running the real thing.
///
/// # Errors
/// Backend or state failures.
pub async fn run(ctx: &Context, profile_name: &str, dry_run: bool, format: Format) -> Result<()> {
    let profile = ctx.user_profile(profile_name)?;
    let operation = ctx.state().begin_operation(
        OperationKind::Clean,
        StoreScope::User,
        &serde_json::json!({ "profile": profile_name }).to_string(),
        dry_run,
    )?;
    ctx.state()
        .set_operation_profile(operation, &profile.path.display().to_string(), None)?;

    if dry_run {
        let installed = ctx
            .backend()
            .list_installed(&profile)
            .await
            .unwrap_or_default();
        let mut bytes = 0_u64;
        let mut paths = 0_usize;
        for package in &installed {
            let Some(path) = &package.store_path else {
                continue;
            };
            if let Ok(report) = ctx.backend().realise(path).await {
                bytes = bytes.saturating_add(report.size_bytes.unwrap_or(0));
                paths += 1;
            }
        }
        ctx.state()
            .finish_operation(operation, OperationStatus::Succeeded, None)?;
        if format.is_json() {
            return output::json(&serde_json::json!({
                "dry_run": true,
                "live_paths": paths,
                "live_bytes": bytes,
            }));
        }
        output::line(format!(
            "{paths} live path(s), {} (nothing was deleted)",
            human_bytes(bytes)
        ));
        return Ok(());
    }

    match ctx.backend().collect_garbage().await {
        Ok(freed) => {
            ctx.state()
                .finish_operation(operation, OperationStatus::Succeeded, None)?;
            if format.is_json() {
                return output::json(&serde_json::json!({ "freed_bytes": freed }));
            }
            output::line(format!("{} reclaimed", human_bytes(freed)));
            Ok(())
        }
        Err(error) => {
            let detail = error.to_string();
            ctx.state()
                .finish_operation(operation, OperationStatus::Failed, Some(&detail))?;
            Err(error.into())
        }
    }
}

/// Format a byte count for humans.
#[must_use]
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS.get(unit).copied().unwrap_or("B"))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::human_bytes;

    #[test]
    fn formats_sizes() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1024), "1.0 KiB");
        assert_eq!(human_bytes(1024 * 1024 * 3 / 2), "1.5 MiB");
        assert_eq!(human_bytes(5 * 1024 * 1024 * 1024), "5.0 GiB");
    }
}
