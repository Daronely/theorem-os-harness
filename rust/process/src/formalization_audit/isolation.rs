//! Bind the isolated review session to the host's role files, toolchain and mounts.
use napi::{Error, Result};
use napi_derive::napi;
use serde_json::Value;
use theoremos_library::formal_eval::isolation;

#[napi(object)]
pub struct ReviewRole {
    pub toolchain: String,
    pub dependency_digest: String,
    pub mathlib: bool,
    pub allow_source_packages: bool,
    pub input: String,
    pub instructions: String,
    pub schema: String,
    pub library_digest: Option<String>,
}

#[napi]
pub fn formalization_review_isolation(role: ReviewRole, receipt: Option<Value>) -> Result<()> {
    isolation::check(
        &isolation::ReviewRole {
            toolchain: role.toolchain,
            dependency_digest: role.dependency_digest,
            mathlib: role.mathlib,
            allow_source_packages: role.allow_source_packages,
            input: role.input,
            instructions: role.instructions,
            schema: role.schema,
            library_digest: role.library_digest,
            cli_profile_digest: None,
        },
        receipt.as_ref(),
    )
    .map_err(Error::from_reason)
}
