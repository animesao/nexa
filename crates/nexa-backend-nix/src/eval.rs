//! Evaluation of an attribute's identity without building it.

use nexa_backend::BackendError;
use nexa_backend::model::PackageInfo;
use serde::Deserialize;

use crate::commands::NixBackend;
use crate::installable::Installable;

/// Response of a NixOS module's search, used by system-scope discovery.
#[derive(Debug, Clone, Deserialize)]
pub struct ModuleSearchHit {
    /// Attribute name.
    pub attr: String,
    /// Package name.
    pub name: Option<String>,
    /// Package version.
    pub version: Option<String>,
}

impl NixBackend {
    /// Evaluate `<flake>#<attr>.{name,version,meta.description}`.
    ///
    /// # Errors
    /// [`BackendError::NotFound`] when the attribute does not exist,
    /// [`BackendError::Parse`] when the output cannot be interpreted.
    pub(crate) async fn eval_package(
        &self,
        installable: &Installable,
        system: &str,
    ) -> Result<PackageInfo, BackendError> {
        #[derive(Deserialize)]
        struct Evaluated {
            #[serde(default)]
            name: Option<String>,
            #[serde(default)]
            version: Option<String>,
            #[serde(default)]
            description: Option<String>,
        }

        let expression = format!(
            "let pkg = builtins.getFlake \"{flake}\".packages.\"{system}\".{attr}; in {{ \
                name = pkg.name or null; version = pkg.version or null; \
                description = pkg.meta.description or null; }}",
            flake = installable.flake,
            system = system,
            attr = installable.attribute,
        );

        let outcome = self
            .base_command()
            .args(["eval", "--json", "--expr", &expression])
            .timeout(self.config.eval_timeout)
            .run_allow_failure()
            .await?;

        if outcome.status != 0 {
            let stderr = outcome.stderr.to_ascii_lowercase();
            if stderr.contains("does not provide attribute")
                || stderr.contains("attribute missing")
                || stderr.contains("is not a flake")
                || stderr.contains("undefined variable")
            {
                return Err(BackendError::NotFound {
                    kind: "package",
                    id: installable.reference(),
                });
            }
            return Err(BackendError::CommandFailed {
                program: outcome.program,
                args: outcome.args,
                code: outcome.status,
                stderr: outcome.stderr.chars().take(2000).collect(),
            });
        }

        let evaluated: Evaluated = outcome.json("nix eval output")?;
        Ok(PackageInfo {
            attribute: installable.attribute.clone(),
            name: evaluated.name,
            version: evaluated.version,
            description: evaluated.description,
            system: system.to_string(),
            store_path: None,
        })
    }
}
