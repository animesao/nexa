//! `nexa list` - what is actually installed in a profile.
//!
//! The backend is asked, never the database: the profile is the truth, and a stale cache must
//! not be able to claim a package is present.

use anyhow::Result;
use nexa_backend::PackageBackend as _;
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// One installed package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// Display name as the backend reports it.
    pub name: String,
    /// Store path, when the backend exposes one.
    pub store_path: Option<String>,
    /// Package id recovered from the store path, when it has a version suffix.
    pub id: Option<String>,
    /// Version recovered from the store path.
    pub version: Option<String>,
}

/// Run the command.
///
/// # Errors
/// Backend failures other than a missing profile (which prints an empty list).
pub async fn run(ctx: &Context, profile_name: &str, format: Format) -> Result<()> {
    let profile = ctx.user_profile(profile_name)?;
    let installed = match ctx.backend().list_installed(&profile).await {
        Ok(packages) => packages,
        Err(nexa_backend::BackendError::NotFound { .. }) => Vec::new(),
        Err(error) => return Err(error.into()),
    };

    let rows: Vec<Row> = installed
        .into_iter()
        .map(|package| {
            let split = package
                .store_path
                .as_ref()
                .and_then(|path| nexa_resolver::split_store_name(path.name()));
            Row {
                name: package.name.clone(),
                store_path: package.store_path.map(|path| path.to_string()),
                id: split.as_ref().map(|(id, _)| id.clone()),
                version: split.map(|(_, version)| version.to_string()),
            }
        })
        .collect();

    if format.is_json() {
        return output::json(&rows);
    }
    if rows.is_empty() {
        output::note(format!(
            "profile `{profile_name}` ({}) is empty",
            profile.path.display()
        ));
        return Ok(());
    }
    let width = rows
        .iter()
        .map(|row| row.name.len())
        .max()
        .unwrap_or(4)
        .min(60);
    for row in &rows {
        let version = row.version.as_deref().unwrap_or("-");
        let id = row.id.as_deref().unwrap_or("-");
        output::line(format!(
            "{:<width$}  {:<12}  {id}",
            row.name,
            version,
            width = width
        ));
    }
    Ok(())
}
