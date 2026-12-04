//! Bind the exact protocol shown to an authoring role across dispatch, retry and recovery.
use super::Result;
use crate::{catalog::hash, formal_eval::role_workspace, io};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

pub struct Protocol {
    input: String,
    instructions: String,
    schema: String,
}

impl Protocol {
    pub fn new(input: String, instructions: String, schema: String) -> Self {
        Self {
            input,
            instructions,
            schema,
        }
    }

    pub fn contract(&self) -> Value {
        json!({
            "schema": "theorem-os.formalization-role-contract.v1",
            "roleInstructionsSha256": hash(&self.instructions),
            "outputSchemaSha256": hash(&self.schema),
        })
    }

    pub fn prepare(&self, round: &Path, name: &str) -> Result<PathBuf> {
        if Path::new(name).file_name().and_then(|s| s.to_str()) != Some(name) {
            return Err("math_path_invalid".into());
        }
        io::canonical(round)?;
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(round)
            .map_err(|e| e.to_string())?;
        let base = round.join(name);
        let workspace = if base.try_exists().map_err(|e| e.to_string())? {
            let uuid =
                fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e| e.to_string())?;
            let retry = round.join(format!("retry-{}", uuid.trim()));
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&retry)
                .map_err(|e| e.to_string())?;
            retry.join(name)
        } else {
            base
        };
        role_workspace::prepare(&workspace, &self.input, &self.instructions, &self.schema)?;
        Ok(workspace)
    }

    pub fn check(&self, workspace: &Path, repairing: bool) -> Result<()> {
        io::canonical(workspace)?;
        if io::bytes(&workspace.join("INPUT.json"), 8_000_000)? != self.input.as_bytes() {
            return Err(if repairing {
                "formalization_role_contract_changed"
            } else {
                "formalization_role_input_changed"
            }
            .into());
        }
        if io::bytes(&workspace.join("ROLE.md"), 1_000_000)? != self.instructions.as_bytes()
            || io::bytes(&workspace.join("OUTPUT.schema.json"), 1_000_000)?
                != self.schema.as_bytes()
        {
            return Err("formalization_role_contract_changed".into());
        }
        Ok(())
    }

    // The caller authenticates the canonical output digest and applies the current role validator.
    pub fn restore(
        &self,
        round: &Path,
        workspace: &Path,
        saved_contract: &Value,
    ) -> Result<String> {
        if !workspace.starts_with(round) || saved_contract != &self.contract() {
            return Err("formalization_role_contract_changed".into());
        }
        self.check(workspace, false)?;
        io::text(&workspace.join("OUTPUT.json"), 2_000_000)
    }
}
