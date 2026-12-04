//! The historical profile accepts one published root lock and one Mathlib revision.
use super::Result;
use crate::{configuration::canonical_json, declarations::whitespace};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const PROFILE: &str = "lean-eval-4.34.1-v1";
pub const COMMIT: &str = "4ae7061fe4b0b70dcb7fe24fdee067b68636226b";
pub const CREDITS: &str = "historical-benchmark:no-live-credits";
const LOCK: &str = "c3c219aedffad64d63d9571dc48f598274eb0eff5e137d51fc911e5d81922e8c";
const MATHLIB: &str = "d13f23b723b8a846827a245b89c10fc7d3f11612";

pub fn manifest(root_lock: &str, lakefile: &str, toolchain: &str) -> Result<String> {
    if format!("{:x}", Sha256::digest(root_lock)) != LOCK {
        return Err("lean_eval_historical_root_lock_changed".into());
    }
    if toolchain.trim_matches(whitespace) != "leanprover/lean4:v4.34.1" {
        return Err("lean_eval_historical_toolchain_changed".into());
    }
    let config: Value = toml::from_str(lakefile).map_err(|e| e.to_string())?;
    let invalid = "lean_eval_historical_project_dependencies_changed";
    let name = config["name"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
        .ok_or(invalid)?;
    let requirements = config["require"].as_array().ok_or(invalid)?;
    let [requirement] = requirements.as_slice() else {
        return Err(invalid.into());
    };
    if requirement.as_object().is_none_or(|m| m.len() != 3)
        || requirement["name"] != "mathlib"
        || requirement["git"] != "https://github.com/leanprover-community/mathlib4.git"
        || requirement["rev"] != MATHLIB
    {
        return Err(invalid.into());
    }
    let mut manifest: Value = serde_json::from_str(root_lock).map_err(|e| e.to_string())?;
    manifest["packages"]
        .as_array_mut()
        .ok_or(invalid)?
        .retain(|p| p["name"] != "«lean-eval-generator»");
    manifest["name"] = name.into();
    manifest["lakeDir"] = ".lake".into();
    manifest["packagesDir"] = ".lake/packages".into();
    Ok(canonical_json(&manifest))
}
