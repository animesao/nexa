//! `nexa publish validate|inspect|build|package|sign|publish|status|init`.
//!
//! This module parses nothing and decides nothing about metadata: `nexa-publish-core` owns the
//! pipeline, `nexa-signing` owns the keys and the chain, and the backend owns the build. What is
//! here is the glue an operator actually types, plus the reporting that makes each step
//! reviewable before the next one happens.
//!
//! The commands form a sequence with a single hand-off file, `nexa-build.json`, written by
//! `build` and required by `publish`. Publication refuses a build that was made from different
//! manifest bytes, so "I edited the manifest after building" cannot silently publish an artefact
//! that nobody built from the manifest being signed.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use serde::Serialize;

use nexa_backend::model::{BuildRequest, DerivationSpec, ProgressSink};
use nexa_manifest::{Channel, Manifest};
use nexa_publish_core::build::BuildRecord;
use nexa_publish_core::pipeline::{self, PublishRequest};
use nexa_publish_core::record::PublishedOutput;
use nexa_publish_core::repo::Repository;
use nexa_publish_core::validate::{TARGET_SYSTEMS, validate};
use nexa_publish_core::{PathSegment, PublishError};
use nexa_repository::index::{RepositoryIndex, RepositoryKind};
use nexa_security::hash::Digest;
use nexa_signing::keys::KeySet;

use crate::context::Context;
use crate::output::{self, Format};

/// Everything the operator said, in one value.
#[derive(Debug, Clone)]
pub struct ManifestSource<'a> {
    /// The `package.toml`.
    pub manifest: &'a Path,
    /// Where the build record lives, when it is not beside the manifest.
    pub record: Option<&'a Path>,
}

impl ManifestSource<'_> {
    /// Read the manifest bytes exactly as they are on disk.
    ///
    /// The bytes matter: every digest in the pipeline is over these bytes, not over a re-rendered
    /// copy, so a publisher that reformatted a manifest would break the promise it is making.
    fn read(&self) -> Result<(String, Manifest)> {
        let text = std::fs::read_to_string(self.manifest)
            .with_context(|| format!("cannot read {}", self.manifest.display()))?;
        let manifest = Manifest::from_toml_str(&text).map_err(|error| {
            anyhow::anyhow!(
                "{} is not a valid package.toml: {error}",
                self.manifest.display()
            )
        })?;
        Ok((text, manifest))
    }

    fn record_path(&self) -> PathBuf {
        self.record
            .map_or_else(|| BuildRecord::path_for(self.manifest), Path::to_path_buf)
    }
}

/// A diagnostic as reported by `validate --json`.
#[derive(Debug, Clone, Serialize)]
struct ReportedDiagnostic {
    code: String,
    severity: String,
    path: String,
    message: String,
    suggestion: Option<String>,
}

/// The outcome of `validate`.
#[derive(Debug, Clone, Serialize)]
struct ValidationReport {
    manifest: PathBuf,
    id: Option<String>,
    version: Option<String>,
    channel: Option<String>,
    valid: bool,
    errors: Vec<String>,
    warnings: Vec<String>,
    diagnostics: Vec<ReportedDiagnostic>,
    tested_systems: Vec<String>,
}

/// `nexa publish validate`.
///
/// Validation here means "could this be published": the format rules, plus the publication rules
/// (pinned revision, supported backend, at least one system, a channel that exists). A TOML file
/// that parses is not a valid package, and this command exists to say which check failed.
///
/// # Errors
/// A manifest that does not parse, or one that fails any publication requirement.
pub fn validate_cmd(source: &ManifestSource<'_>, format: Format) -> Result<()> {
    let mut report = ValidationReport {
        manifest: source.manifest.to_path_buf(),
        id: None,
        version: None,
        channel: None,
        valid: false,
        errors: Vec::new(),
        warnings: Vec::new(),
        diagnostics: Vec::new(),
        tested_systems: TARGET_SYSTEMS.iter().map(ToString::to_string).collect(),
    };

    let text = match std::fs::read_to_string(source.manifest) {
        Ok(text) => text,
        Err(error) => {
            report.errors.push(format!(
                "cannot read {}: {error}",
                source.manifest.display()
            ));
            return fail_validation(&report, format, "cannot read the manifest");
        }
    };
    let manifest = match Manifest::from_toml_str(&text) {
        Ok(manifest) => manifest,
        Err(error) => {
            report.errors.push(error.to_string());
            // `ManifestError::Invalid` carries the per-field diagnostics that make the message
            // actionable; anything else is a syntax or shape error with one cause.
            for diagnostic in error.diagnostics() {
                report.diagnostics.push(ReportedDiagnostic {
                    code: diagnostic.code.to_string(),
                    severity: diagnostic.severity.to_string(),
                    path: diagnostic.path.clone(),
                    message: diagnostic.message.clone(),
                    suggestion: diagnostic.suggestion.clone(),
                });
            }
            return fail_validation(&report, format, "the manifest is invalid");
        }
    };
    report.id = Some(manifest.package.id.to_string());
    report.version = Some(manifest.package.version.to_string());
    report.channel = Some(manifest.repository.channel.as_str().to_string());

    // The format check already ran inside `from_toml_str` for the schema; `validate` adds the
    // manifest invariants and the publication requirements in one place.
    match validate(&manifest) {
        Ok(validated) => {
            report.valid = true;
            report.warnings = validated.warnings;
        }
        Err(error) => {
            report.errors.push(error.to_string());
            if let PublishError::Manifest(detail) = &error {
                report.errors.push(detail.clone());
            }
            return fail_validation(&report, format, "the manifest cannot be published");
        }
    }
    // The format validator and the publication validator report on the same manifest; both sets
    // of diagnostics are shown so a user fixes one file, once.
    match manifest.validate() {
        Ok(outcome) => {
            for diagnostic in outcome.diagnostics() {
                report.diagnostics.push(ReportedDiagnostic {
                    code: diagnostic.code.to_string(),
                    severity: diagnostic.severity.to_string(),
                    path: diagnostic.path.clone(),
                    message: diagnostic.message.clone(),
                    suggestion: diagnostic.suggestion.clone(),
                });
            }
        }
        Err(error) => {
            for diagnostic in error.diagnostics() {
                report.diagnostics.push(ReportedDiagnostic {
                    code: diagnostic.code.to_string(),
                    severity: diagnostic.severity.to_string(),
                    path: diagnostic.path.clone(),
                    message: diagnostic.message.clone(),
                    suggestion: diagnostic.suggestion.clone(),
                });
            }
            report.errors.push(error.to_string());
        }
    }

    if format.is_json() {
        return output::json(&report);
    }
    let id = report.id.as_deref().unwrap_or("?");
    let version = report.version.as_deref().unwrap_or("?");
    let channel = report.channel.as_deref().unwrap_or("?");
    output::line(format!(
        "{id} {version}  {channel}  {}",
        manifest.compatibility.systems.join(", ")
    ));
    output::line(format!(
        "  build     {}#{}",
        manifest.build.flake.raw, manifest.build.attribute
    ));
    output::line(format!("  licence   {}", manifest.package.license));
    // Diagnostics include warnings (a missing category, say), and a manifest with warnings is
    // still publishable; "all passed" means no error-severity diagnostic was reported.
    let failed = report
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == "error");
    if !failed {
        output::line("  checks    all passed");
    }
    for diagnostic in &report.diagnostics {
        output::line(format!(
            "  {} {}: {}",
            diagnostic.severity, diagnostic.path, diagnostic.message
        ));
    }
    for warning in &report.warnings {
        output::warn(warning);
    }
    Ok(())
}

fn fail_validation(report: &ValidationReport, format: Format, context: &str) -> Result<()> {
    if format.is_json() {
        output::json(report)?;
    }
    for diagnostic in &report.diagnostics {
        let suggestion = diagnostic
            .suggestion
            .as_ref()
            .map_or_else(String::new, |text| format!(" (suggestion: {text})"));
        output::line(format!(
            "{}: {} [{}]{suggestion}",
            diagnostic.severity, diagnostic.message, diagnostic.path
        ));
    }
    let cause = report
        .errors
        .last()
        .cloned()
        .unwrap_or_else(|| context.to_string());
    bail!("{context}: {cause}")
}

/// `nexa publish inspect`: what a manifest describes and whether it could be published.
///
/// # Errors
/// A manifest that does not parse.
pub fn inspect(
    source: &ManifestSource<'_>,
    repository: Option<&Path>,
    format: Format,
) -> Result<()> {
    let (text, manifest) = source.read()?;
    let validation = validate(&manifest);
    let digest = Digest::sha256(text.as_bytes()).to_string();

    let (registered, metadata_version, publication) = match repository {
        Some(root) => {
            let repo = Repository::open(root)
                .with_context(|| format!("cannot open the repository at {}", root.display()))?;
            let registered = matches!(
                repo.channel_index(manifest.repository.channel),
                Ok(index) if index
                    .packages
                    .iter()
                    .any(|entry| entry.id == manifest.package.id.as_str()
                        && entry.version == manifest.package.version)
            );
            let metadata_version = read_metadata_version(root);
            let publication = serde_json::json!({
                "repository": root,
                "registered_in_channel": registered,
                "metadata_version": metadata_version,
            });
            (registered, metadata_version, publication)
        }
        None => (false, None, serde_json::Value::Null),
    };

    let record_path = source.record_path();
    let build = BuildRecord::load(&record_path).ok();
    let build_state = if !record_path.exists() {
        "absent"
    } else if build
        .as_ref()
        .is_some_and(|record| record.was_built_from(&text))
    {
        "current"
    } else {
        "stale"
    };

    let built_outputs: Vec<serde_json::Value> = build.as_ref().map_or_else(Vec::new, |record| {
        record
            .outputs
            .iter()
            .filter_map(|item| serde_json::to_value(item).ok())
            .collect()
    });
    let recorded_size_bytes: Option<u64> = build.as_ref().map(|record| {
        record
            .outputs
            .iter()
            .filter_map(|item| item.size)
            .sum::<u64>()
    });

    let report = serde_json::json!({
        "manifest": source.manifest,
        "id": manifest.package.id.to_string(),
        "name": manifest.package.name,
        "version": manifest.package.version.to_string(),
        "description": manifest.package.description,
        "license": manifest.package.license.to_string(),
        "channel": manifest.repository.channel.as_str(),
        "systems": manifest.compatibility.systems,
        "backend": manifest.build.backend,
        "flake": manifest.build.flake.raw,
        "flake_revision": manifest.build.flake.revision,
        "attribute": manifest.build.attribute,
        "sources": manifest.build.sources.iter().map(|source| serde_json::json!({
            "kind": source.kind,
            "url": source.url,
            "rev": source.rev,
            "hash": source.hash,
        })).collect::<Vec<_>>(),
        "locked_inputs": manifest.build.locked_inputs,
        "manifest_sha256": digest,
        "publishable": validation.is_ok(),
        "warnings": validation.as_ref().map(|validated| validated.warnings.clone()).unwrap_or_default(),
        "error": validation.as_ref().err().map(ToString::to_string),
        "build": { "record": record_path, "state": build_state },
        "outputs": built_outputs,
        "recorded_size_bytes": recorded_size_bytes,
        "publication": publication,
    });

    if format.is_json() {
        return output::json(&report);
    }
    output::line(format!(
        "{} {}  ({})",
        manifest.package.id, manifest.package.version, manifest.package.name
    ));
    output::line(format!("  summary      {}", manifest.package.description));
    output::line(format!("  licence      {}", manifest.package.license));
    output::line(format!(
        "  systems      {}",
        manifest.compatibility.systems.join(", ")
    ));
    output::line(format!(
        "  channel      {}",
        manifest.repository.channel.as_str()
    ));
    output::line(format!("  backend      {}", manifest.build.backend));
    output::line(format!(
        "  build        {}#{}",
        manifest.build.flake.raw, manifest.build.attribute
    ));
    for source in &manifest.build.sources {
        output::line(format!(
            "  source       {:?} {} {}",
            source.kind,
            source.url,
            source.rev.as_deref().unwrap_or("-")
        ));
    }
    output::line(format!("  manifest     {digest}"));
    match build_state {
        "absent" => output::line("  build record absent; `nexa publish build` makes one"),
        "current" => output::line("  build record current for these manifest bytes"),
        _ => output::line(
            "  build record is stale: the manifest changed after the build; rebuild before publishing",
        ),
    }
    if let Some(record) = &build {
        for item in &record.outputs {
            output::line(format!(
                "  output       {} ({})",
                item.store_path,
                item.size.map_or_else(
                    || "size unknown".to_string(),
                    |size| format!("{size} bytes")
                )
            ));
        }
        if let Some(total) = recorded_size_bytes {
            output::line(format!(
                "  output size  {total} bytes (recorded outputs, not closure)"
            ));
        }
    }
    if !registered && repository.is_some() {
        output::line("  publication  not in the channel index");
    }
    if let Some(version) = metadata_version {
        output::line(format!("  metadata     targets v{version}"));
    }
    match &validation {
        Ok(validated) => {
            output::line("  checks       publishable");
            for warning in &validated.warnings {
                output::warn(warning);
            }
        }
        Err(error) => output::warn(format!("not publishable: {error}")),
    }
    Ok(())
}

/// `nexa publish build`: realise the derivations and record exactly what was built.
///
/// # Errors
/// A manifest that fails validation, a backend failure, or an unwritable record.
pub async fn build(
    ctx: &Context,
    source: &ManifestSource<'_>,
    no_substitute: bool,
    format: Format,
) -> Result<()> {
    let (text, manifest) = source.read()?;
    validate(&manifest).map_err(|error| anyhow::anyhow!("{error}"))?;
    if !manifest
        .compatibility
        .systems
        .iter()
        .any(|system| system == &ctx.system())
    {
        output::warn(format!(
            "the manifest does not list this machine's system ({}); building anyway, but the \
             result is not claimed to work here",
            ctx.system()
        ));
    }
    let spec = DerivationSpec {
        flake: manifest.build.flake.raw.clone(),
        attribute: manifest.build.attribute.clone(),
        locked_inputs: manifest.build.locked_inputs.clone(),
        drv_path: None,
    };
    let request = BuildRequest {
        spec,
        allow_substitution: !no_substitute,
        timeout: None,
    };
    let built = ctx
        .backend()
        .build(&request, &() as &dyn ProgressSink)
        .await
        .context("build failed")?;

    // Sizes come from the store, not from the build output: a substituted path reports no size
    // in `nix build --json`, and guessing one would put a false figure in the publication record.
    let mut outputs = Vec::with_capacity(built.outputs.len());
    for path in &built.outputs {
        let size = ctx
            .backend()
            .realise(path)
            .await
            .ok()
            .and_then(|r| r.size_bytes);
        outputs.push(PublishedOutput {
            store_path: path.to_string(),
            nar_sha256: None,
            size,
        });
    }

    // A flake whose metadata cannot be read is not a publication failure: the manifest already
    // pins the reference, and `locked_inputs` is audit material rather than the binding.
    let locked_inputs = ctx
        .backend()
        .locked_inputs(&manifest.build.flake.raw)
        .await
        .unwrap_or_else(|_| manifest.build.locked_inputs.clone());

    let mut record = BuildRecord::for_manifest(&manifest, &text);
    record.outputs = outputs;
    record.derivation.clone_from(&built.derivation);
    record.substituted = built.substituted;
    record.locked_inputs = locked_inputs;
    let path = source.record_path();
    record.save(&path)?;

    if format.is_json() {
        return output::json(&serde_json::json!({
            "record": path,
            "build": record,
        }));
    }
    for output_entry in &record.outputs {
        output::line(format!(
            "{}  {}",
            output_entry.store_path,
            output_entry
                .size
                .map_or_else(|| "-".to_string(), |size| format!("{size} bytes"))
        ));
    }
    if let Some(derivation) = &record.derivation {
        output::line(format!("derivation {derivation}"));
    }
    output::note(format!("wrote {}", path.display()));
    Ok(())
}

/// `nexa publish package`: assemble the files a publication would write, without a repository.
///
/// The result is deliberately not a new archive format. A Nexa package *is* its `package.toml`
/// plus the `publication.json` record beside it: the manifest is the signed artefact and the
/// record is what promotion copies. Inventing a `.nexa` container would add a second way to
/// identify a package and a second thing to keep consistent.
///
/// # Errors
/// A manifest that fails validation, a missing or stale build record, or I/O failure.
pub fn package(source: &ManifestSource<'_>, output_dir: &Path, format: Format) -> Result<()> {
    let (text, manifest) = source.read()?;
    let validated = validate(&manifest).map_err(|error| anyhow::anyhow!("{error}"))?;
    let record = load_current_build(source, &text, &validated.id)?;
    if record.outputs.len() != 1 {
        bail!(
            "the build record names {} outputs; a published package has exactly one",
            record.outputs.len()
        );
    }
    let id = PathSegment::parse(&validated.id, &validated.id)?;
    let version = PathSegment::parse(&validated.id, &validated.version)?;
    let destination = output_dir
        .join("packages")
        .join(id.as_str())
        .join(version.as_str());
    std::fs::create_dir_all(&destination)
        .with_context(|| format!("cannot create {}", destination.display()))?;

    let manifest_path = destination.join("package.toml");
    std::fs::write(&manifest_path, &text)
        .with_context(|| format!("cannot write {}", manifest_path.display()))?;
    let outputs = record.outputs();
    let publication = nexa_publish_core::record::Publication {
        id: validated.id.clone(),
        version: validated.version.clone(),
        channel: validated.channel,
        systems: validated.systems.clone(),
        manifest_sha256: Digest::sha256(text.as_bytes()).to_string(),
        derivation: record.derivation,
        outputs,
        locked_inputs: record.locked_inputs,
        license: manifest.package.license.to_string(),
        maintainer: manifest.metadata.maintainer.clone(),
        published_by: "nexa publish package".to_string(),
        published_at: chrono::Utc::now(),
    };
    let record_path = destination.join("publication.json");
    let body = serde_json::to_vec_pretty(&publication)?;
    std::fs::write(&record_path, &body)
        .with_context(|| format!("cannot write {}", record_path.display()))?;
    // The descriptor sits one level up, keyed by package id: it is what a NixOS module evaluates
    // to turn `systemPackages = [ "hello" ]` into a derivation.
    let descriptor_path = output_dir
        .join("packages")
        .join(validated.id.as_str())
        .join(nexa_publish_core::descriptor::DESCRIPTOR_FILE);
    std::fs::write(
        &descriptor_path,
        nexa_publish_core::descriptor::render(&manifest)?,
    )
    .with_context(|| format!("cannot write {}", descriptor_path.display()))?;

    if format.is_json() {
        return output::json(&serde_json::json!({
            "directory": destination,
            "files": [manifest_path, record_path, descriptor_path],
            "descriptor": descriptor_path,
            "publication": publication,
        }));
    }
    output::line(manifest_path.display());
    output::line(record_path.display());
    output::line(descriptor_path.display());
    output::note(
        "this is the exact content `nexa publish publish` writes; it is not an archive, because a \
Nexa package is its manifest plus its publication record",
    );
    Ok(())
}

/// `nexa publish sign`: re-sign an existing repository's metadata with the keys given.
///
/// Separated from `publish` because signing is the operation that makes a promise, and an
/// operator should be able to re-sign after a rotation (or check that the keys they hold are the
/// keys the repository uses) without publishing anything.
///
/// # Errors
/// Unreadable keys, a repository whose content no longer matches its index, or a signing failure.
pub fn sign(repository: &Path, key_dir: &Path, format: Format) -> Result<()> {
    let keys = load_keys(key_dir)?;
    let repo = Repository::open(repository)
        .with_context(|| format!("cannot open the repository at {}", repository.display()))?;
    let chain = pipeline::resign(&keys, &repo, &nexa_signing::ExpiryPolicy::default())
        .context("cannot sign the repository metadata")?;
    let written = nexa_signing::write_chain(repo.root(), &chain)?;
    if format.is_json() {
        return output::json(&serde_json::json!({
            "repository": repo.root(),
            "metadata": written.metadata_dir,
            "files": written.files,
            "versions": written.versions,
        }));
    }
    for file in &written.files {
        output::line(format!(
            "signed {}",
            written.metadata_dir.join(file).display()
        ));
    }
    Ok(())
}

/// The flags `nexa publish publish` accepts, grouped so the command keeps a readable signature.
#[derive(Debug, Clone, Copy)]
pub struct PublishOptions<'a> {
    /// Target channel; `None` means the channel the manifest declares.
    pub channel: Option<Channel>,
    /// Directory holding the signing keys.
    pub key_dir: &'a Path,
    /// Compute the plan and stop, without touching the repository.
    pub dry_run: bool,
    /// Name recorded in the publication.
    pub published_by: &'a str,
}

/// `nexa publish publish`.
///
/// # Errors
/// Validation, a missing or stale build record, a refused publication (an existing version with
/// different content), a signing failure, or an unwritable repository.
pub fn publish(
    ctx: &Context,
    source: &ManifestSource<'_>,
    repository: &Path,
    options: &PublishOptions<'_>,
    format: Format,
) -> Result<()> {
    let (text, manifest) = source.read()?;
    let validated = validate(&manifest).map_err(|error| anyhow::anyhow!("{error}"))?;
    let channel = options.channel.unwrap_or(validated.channel);
    if channel != manifest.repository.channel {
        bail!(
            "the manifest declares channel `{}` but `--channel {}` was requested; edit the \
             manifest or drop the flag",
            manifest.repository.channel.as_str(),
            channel.as_str()
        );
    }
    let record = load_current_build(source, &text, &validated.id)?;

    let repo =
        if options.dry_run {
            // A dry run does not need a repository to exist, but it does need to say what it would
            // target, and a conflict check needs a real index to compare against.
            Repository::open(repository).ok()
        } else {
            Some(Repository::open(repository).with_context(|| {
                format!("cannot open the repository at {}", repository.display())
            })?)
        };

    let existing = repo
        .as_ref()
        .and_then(|repo| repo.channel_index(channel).ok())
        .and_then(|index| {
            index.packages.into_iter().find(|entry| {
                entry.id == validated.id && entry.version.to_string() == validated.version
            })
        });
    let conflict = existing
        .as_ref()
        .is_some_and(|entry| entry.manifest_sha256 != Digest::sha256(text.as_bytes()).to_string());
    let current_targets = read_metadata_version(repository);

    if options.dry_run {
        let plan = serde_json::json!({
            "dry_run": true,
            "repository": repository,
            "channel": channel.as_str(),
            "package": validated.id,
            "version": validated.version,
            "manifest_sha256": Digest::sha256(text.as_bytes()).to_string(),
            "artefact": record.outputs.first().map(|o| o.store_path.clone()),
            "derivation": record.derivation,
            "already_published": existing.is_some(),
            "conflict": conflict,
            "metadata": {
                "targets_now": current_targets,
                "targets_after": current_targets.map(|v| v + 1),
            },
            "warnings": validated.warnings,
        });
        if format.is_json() {
            return output::json(&plan);
        }
        output::line(format!(
            "would publish {} {} to {}",
            validated.id,
            validated.version,
            channel.as_str()
        ));
        output::line(format!("  repository  {}", repository.display()));
        if let Some(artefact) = record.outputs.first() {
            output::line(format!("  artefact    {}", artefact.store_path));
        }
        if let Some(targets) = current_targets {
            output::line(format!(
                "  metadata    targets v{targets} -> v{}",
                targets.saturating_add(1)
            ));
        }
        if conflict {
            output::warn(
                "this version is already published with different content; the real run would be \
                 refused (D-021)",
            );
        } else if existing.is_some() {
            output::note("this exact version is already published; the real run would be a no-op");
        }
        output::note("nothing was written: --dry-run never touches the repository");
        return Ok(());
    }

    let Some(repo) = repo else {
        bail!(
            "{} is not a repository; create one with `nexa publish init`",
            repository.display()
        );
    };
    let keys = load_keys(options.key_dir)?;
    let plan_json = serde_json::to_string(&serde_json::json!({
        "package": validated.id,
        "version": validated.version,
        "channel": channel.as_str(),
        "repository": repository,
        "artefact": record.outputs.first().map(|o| o.store_path.clone()),
        "manifest_sha256": Digest::sha256(text.as_bytes()).to_string(),
    }))?;
    let operation = ctx.state().begin_operation(
        nexa_state::OperationKind::Publish,
        nexa_state::Scope::User,
        &plan_json,
        false,
    )?;

    let outcome = pipeline::publish(
        &keys,
        &PublishRequest {
            repository: &repo,
            manifest_text: &text,
            channel,
            published_by: options.published_by.to_string(),
            build: &record,
        },
        &nexa_signing::ExpiryPolicy::default(),
    );

    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            ctx.state().finish_operation(
                operation,
                nexa_state::OperationStatus::Failed,
                Some(&error.to_string()),
            )?;
            return Err(error).context("publication failed");
        }
    };

    let summary = format!(
        "published {} {} to {} ({}metadata v{})",
        outcome.id,
        outcome.version,
        outcome.channel.as_str(),
        if outcome.changed { "" } else { "no change; " },
        outcome.metadata.targets.unwrap_or(0)
    );
    ctx.state().finish_operation(
        operation,
        nexa_state::OperationStatus::Succeeded,
        Some(&summary),
    )?;

    if format.is_json() {
        return output::json(&serde_json::json!({
            "published": true,
            "changed": outcome.changed,
            "id": outcome.id,
            "version": outcome.version,
            "channel": outcome.channel.as_str(),
            "manifest_sha256": outcome.manifest_sha256,
            "metadata": {
                "root": outcome.metadata.root,
                "targets": outcome.metadata.targets,
                "snapshot": outcome.metadata.snapshot,
                "timestamp": outcome.metadata.timestamp,
            },
            "warnings": outcome.warnings,
        }));
    }
    output::line(&summary);
    for warning in &outcome.warnings {
        output::warn(warning);
    }
    output::note(format!(
        "clients accept it after `nexa sync`; publish the tree now at {}",
        repository.display()
    ));
    Ok(())
}

/// `nexa publish status`: the state of one package version in one repository.
///
/// # Errors
/// An unparseable manifest, or an unreadable repository.
pub fn status(source: &ManifestSource<'_>, repository: &Path, format: Format) -> Result<()> {
    let (text, manifest) = source.read()?;
    let id = manifest.package.id.to_string();
    let version = manifest.package.version.to_string();
    let channel = manifest.repository.channel;

    let repo_exists = repository.join("repository.json").exists();
    let mut channels = Vec::new();
    let mut errors = Vec::new();
    let mut published = None;
    if repo_exists {
        let repo = Repository::open(repository)?;
        let descriptor = repo.descriptor()?;
        for served in descriptor.channels {
            let index = match repo.channel_index(served) {
                Ok(index) => index,
                Err(error) => {
                    errors.push(format!("{}: {error}", served.as_str()));
                    continue;
                }
            };
            let entry = index
                .packages
                .iter()
                .find(|entry| entry.id == id && entry.version.to_string() == version)
                .cloned();
            if served == channel {
                published.clone_from(&entry);
            }
            channels.push(serde_json::json!({
                "channel": served.as_str(),
                "published": entry.is_some(),
                "manifest_sha256": entry.map(|entry| entry.manifest_sha256),
            }));
        }
        // A channel index a client cannot read is a broken repository, not a missing package.
        if let Ok(registry) = nexa_repository::LocalRegistry::open(repository) {
            if registry.channel_index(channel).is_none() {
                errors.push(format!("{} is declared but not readable", channel.as_str()));
            }
        }
    } else {
        errors.push(format!(
            "{} holds no repository ({} is missing)",
            repository.display(),
            repository.join("repository.json").display()
        ));
    }

    let record_path = source.record_path();
    let record = BuildRecord::load(&record_path).ok();
    let build_state = if !record_path.exists() {
        "absent"
    } else if record
        .as_ref()
        .is_some_and(|record| record.was_built_from(&text))
    {
        "current"
    } else {
        "stale"
    };
    let signed = repository.join("metadata/timestamp.json").exists();
    let metadata_version = read_metadata_version(repository);

    let report = serde_json::json!({
        "manifest": source.manifest,
        "id": id,
        "version": version,
        "channel": channel.as_str(),
        "repository": repository,
        "repository_exists": repo_exists,
        "build": {
            "record": record_path,
            "state": build_state,
            "outputs": record.as_ref().map(BuildRecord::outputs),
        },
        "signed": signed,
        "metadata_version": metadata_version,
        "published_here": published.is_some(),
        "manifest_sha256_matches": published.as_ref().is_some_and(|entry| {
            entry.manifest_sha256 == Digest::sha256(text.as_bytes()).to_string()
        }),
        "channels": channels,
        "errors": errors,
    });
    if format.is_json() {
        output::json(&report)?;
    } else {
        output::line(format!("{id} {version}  {}", channel.as_str()));
        output::line(format!(
            "  repository    {}",
            if repo_exists { "present" } else { "absent" }
        ));
        output::line(format!("  build         {build_state}"));
        output::line(format!(
            "  signature     {}",
            if signed {
                format!(
                    "metadata v{}",
                    metadata_version.map_or_else(|| "?".to_string(), |value| value.to_string())
                )
            } else {
                "no metadata yet".to_string()
            }
        ));
        output::line(format!(
            "  published     {}",
            if published.is_some() { "yes" } else { "no" }
        ));
        for entry in &channels {
            output::line(format!(
                "  {} {}",
                entry["channel"].as_str().unwrap_or("?"),
                if entry["published"].as_bool().unwrap_or(false) {
                    "published"
                } else {
                    "-"
                }
            ));
        }
        for error in &errors {
            output::note(error);
        }
    }
    if !errors.is_empty() {
        bail!("{}", errors.join("; "));
    }
    Ok(())
}

/// What `nexa publish init` creates: the identity a client will pin.
#[derive(Debug, Clone, Copy)]
pub struct RepositorySpec<'a> {
    /// Repository id.
    pub id: &'a str,
    /// Human-readable name.
    pub name: &'a str,
    /// `official`, `community` or `local`.
    pub kind: &'a str,
    /// Base URL clients fetch from.
    pub base_url: &'a str,
}

/// `nexa publish init`: create an empty repository.
///
/// # Errors
/// An existing descriptor, an invalid kind or channel, or I/O failure.
pub fn init(
    root: &Path,
    spec: &RepositorySpec<'_>,
    channels: &[String],
    test_keys: Option<&Path>,
    format: Format,
) -> Result<()> {
    let kind = match spec.kind {
        "official" => RepositoryKind::Official,
        "community" => RepositoryKind::Community,
        "local" => RepositoryKind::Local,
        other => bail!("unknown repository kind `{other}`; use official, community or local"),
    };
    let parsed = url::Url::parse(spec.base_url)
        .map_err(|error| anyhow::anyhow!("`{}` is not a URL: {error}", spec.base_url))?;
    if parsed.scheme() != "https" && parsed.scheme() != "file" {
        bail!("a repository base URL must be https (or file for a local mirror)");
    }
    let channels: Vec<Channel> = if channels.is_empty() {
        vec![Channel::Stable]
    } else {
        let mut out = Vec::with_capacity(channels.len());
        for name in channels {
            let channel = Channel::parse(name).ok_or_else(|| {
                anyhow::anyhow!("unknown channel `{name}`; use stable, testing or edge")
            })?;
            if out.contains(&channel) {
                bail!("channel `{name}` was given twice");
            }
            out.push(channel);
        }
        out
    };
    let repository =
        Repository::create(root, spec.id, spec.name, kind, spec.base_url, &channels)
            .with_context(|| format!("cannot create a repository in {}", root.display()))?;
    let descriptor: RepositoryIndex = repository.descriptor()?;

    let generated = match test_keys {
        Some(dir) => {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("cannot create {}", dir.display()))?;
            let keys = KeySet::generate_in(dir).with_context(|| {
                format!(
                    "cannot generate test keys in {}: it already holds key material",
                    dir.display()
                )
            })?;
            Some(keys)
        }
        None => None,
    };

    if format.is_json() {
        return output::json(&serde_json::json!({
            "repository": root,
            "descriptor": descriptor,
            "channels": channels.iter().map(|channel| channel.as_str()).collect::<Vec<_>>(),
            "test_keys": test_keys,
        }));
    }
    output::line(format!(
        "created repository `{}` at {}",
        spec.id,
        root.display()
    ));
    for channel in &channels {
        output::line(format!("  channel {}", channel.as_str()));
    }
    if let Some(dir) = test_keys {
        output::note(format!(
            "generated TEST keys in {}: these are for a local registry and must never sign \
             anything users install",
            dir.display()
        ));
        if generated.is_some() {
            output::note("the root key belongs offline in production; do not keep it here");
        }
    }
    Ok(())
}

fn load_keys(dir: &Path) -> Result<KeySet> {
    KeySet::load_from(dir).with_context(|| {
        format!(
            "cannot load the signing keys in {}; expected root.key, targets.key, snapshot.key and \
             timestamp.key",
            dir.display()
        )
    })
}

fn load_current_build(source: &ManifestSource<'_>, text: &str, id: &str) -> Result<BuildRecord> {
    let path = source.record_path();
    let record = BuildRecord::load(&path).map_err(|error| anyhow::anyhow!("{error}"))?;
    if !record.was_built_from(text) {
        bail!(
            "{} was built from different manifest bytes; run `nexa publish build` after the last \
             edit (a published package promises the build of the manifest it ships)",
            path.display()
        );
    }
    if record.package != id {
        bail!(
            "{} describes package `{}`, not `{id}`",
            path.display(),
            record.package
        );
    }
    Ok(record)
}

fn read_metadata_version(root: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(root.join("metadata/targets.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value
        .get("signed")
        .and_then(|signed| signed.get("version"))
        .and_then(serde_json::Value::as_u64)
}
