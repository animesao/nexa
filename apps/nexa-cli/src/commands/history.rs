//! `nexa history` - what Nexa did, and why.

use anyhow::Result;
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// One history row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// Operation id.
    pub id: i64,
    /// Operation kind.
    pub kind: String,
    /// Scope.
    pub scope: String,
    /// Terminal (or running) status.
    pub status: String,
    /// Start time, RFC 3339.
    pub started_at: String,
    /// End time, RFC 3339, when finished.
    pub finished_at: Option<String>,
    /// Profile operated on.
    pub profile: Option<String>,
    /// Generation before.
    pub generation_before: Option<u64>,
    /// Generation after.
    pub generation_after: Option<u64>,
    /// Whether it was a dry run.
    pub dry_run: bool,
}

/// Run the command.
///
/// # Errors
/// State store failures, or an unknown operation id with `--show`.
pub fn run(ctx: &Context, limit: u32, show: Option<i64>, format: Format) -> Result<()> {
    if let Some(id) = show {
        let operation = ctx.state().operation(id)?;
        if format.is_json() {
            return output::json(&serde_json::json!({
                "id": operation.entry.id,
                "kind": operation.entry.kind.to_string(),
                "scope": operation.entry.scope.to_string(),
                "status": operation.entry.status.to_string(),
                // A dry run is a row that records an intention; without the flag, a reader cannot
                // tell it from an operation that changed something.
                "dry_run": operation.entry.dry_run,
                "started_at": operation.entry.started_at.to_rfc3339(),
                "finished_at": operation.entry.finished_at.map(|time| time.to_rfc3339()),
                "error": operation.error,
                "plan": serde_json::from_str::<serde_json::Value>(&operation.plan_json)
                    .unwrap_or(serde_json::Value::Null),
                // `backend` and `source` are what make a row attributable: without them a record
                // that says "installed firefox" cannot be told apart from a Nix build, an `apt`
                // package or a Flatpak, and `nexa remove` could not safely decide ownership from
                // it. `null` means the row predates migration 5.
                "items": operation.items.iter().map(|item| serde_json::json!({
                    "package": item.package_id,
                    "version": item.version,
                    "action": item.action,
                    "status": item.status,
                    "store_path": item.store_path,
                    "detail": item.detail,
                    "backend": item.backend,
                    "source": item.source,
                })).collect::<Vec<_>>(),
            }));
        }
        output::line(format!(
            "operation {id}: {} {} ({})",
            operation.entry.kind, operation.entry.status, operation.entry.scope
        ));
        if let Some(error) = &operation.error {
            output::line(format!("  error: {error}"));
        }
        for item in &operation.items {
            output::line(format!(
                "  {:<9} {:<24} {:<12} {:<10} {}",
                item.action,
                item.package_id,
                item.version.as_deref().unwrap_or("-"),
                item.status,
                item.backend.as_deref().unwrap_or("-")
            ));
        }
        return Ok(());
    }

    let entries = ctx.state().history(limit)?;
    let rows: Vec<Row> = entries
        .into_iter()
        .map(|entry| Row {
            id: entry.id,
            kind: entry.kind.to_string(),
            scope: entry.scope.to_string(),
            status: entry.status.to_string(),
            started_at: entry.started_at.to_rfc3339(),
            finished_at: entry.finished_at.map(|time| time.to_rfc3339()),
            profile: entry.profile,
            generation_before: entry.generation_before,
            generation_after: entry.generation_after,
            dry_run: entry.dry_run,
        })
        .collect();

    if format.is_json() {
        return output::json(&rows);
    }
    if rows.is_empty() {
        output::note("no operations recorded yet");
        return Ok(());
    }
    for row in &rows {
        let generation = match (row.generation_before, row.generation_after) {
            (_, Some(after)) => format!("-> {after}"),
            (Some(before), None) => format!("{before} -> -"),
            (None, None) => "-".to_string(),
        };
        let dry = if row.dry_run { " (dry run)" } else { "" };
        output::line(format!(
            "{:<4} {:<10} {:<10} {:<8} {generation:<10}{dry}",
            row.id,
            row.kind,
            row.status,
            row.started_at.get(..19).unwrap_or(&row.started_at)
        ));
    }
    Ok(())
}
