//! Freeze a selected Web catalog before the solver or any model starts.
use super::{Result, frozen};
use serde_json::Value;
use std::path::{Path, PathBuf};
use theoremos_lean::{configuration::canonical_json, environment::Env, image::hash};
use theoremos_library::{
    io,
    knowledge::{LIMIT, archive::Archive},
};
use tokio::process::Command;

pub(super) const INVALID: &str = "math_knowledge_identity_changed";
pub(crate) const PIN_ENV: &str = "THEOREMOS_WEB_SOLVER_KNOWLEDGE_DIGEST";
const FILE: &str = "theorem-knowledge.json";

pub(super) struct Snapshot {
    file: PathBuf,
    digest: String,
}

impl Snapshot {
    pub(super) fn freeze(directory: &Path, request: &Value) -> Result<Option<Self>> {
        let pin = &request["input"]["knowledgeDigest"];
        let catalog = &request["knowledgeCatalog"];
        if pin.is_null() && catalog.is_null() {
            return Ok(None);
        }
        let digest = pin.as_str().ok_or(INVALID)?;
        let validated = Archive::validate_inline(catalog.clone())?;
        let text = canonical_json(&validated) + "\n";
        if hash(&text) != digest || text.len() > LIMIT {
            return Err(INVALID.into());
        }
        let file = directory.join("input-knowledge.json");
        frozen(&file, &text)?;
        Ok(Some(Self {
            file,
            digest: digest.into(),
        }))
    }

    pub(super) fn project(&self, directory: &Path, solver: &mut Command) -> Result<()> {
        let text = io::text(&self.file, LIMIT)?;
        if hash(&text) != self.digest {
            return Err(INVALID.into());
        }
        frozen(&directory.join(FILE), &text)?;
        solver.env(PIN_ENV, &self.digest);
        Ok(())
    }
}

pub(crate) fn check(host: &Env) -> Result<Option<&str>> {
    let Some(digest) = host.get(PIN_ENV).and_then(Value::as_str) else {
        return Ok(None);
    };
    let directory = host
        .get("THEOREMOS_WEB_SOLVER_TOOLS")
        .and_then(Value::as_str)
        .ok_or(INVALID)?;
    if hash(io::text(&Path::new(directory).join(FILE), LIMIT)?) != digest {
        return Err(INVALID.into());
    }
    Ok(Some(digest))
}
