//! Verify the sandbox receipt against the sealed protocol and Lean environment.
use serde_json::{Value, json};
use theoremos_lean::image::hash;

pub struct ReviewRole {
    pub toolchain: String,
    pub dependency_digest: String,
    pub mathlib: bool,
    pub allow_source_packages: bool,
    pub input: String,
    pub instructions: String,
    pub schema: String,
    pub library_digest: Option<String>,
    pub cli_profile_digest: Option<String>,
}

fn digest(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn packages_match(packages: &Value, role: &ReviewRole) -> bool {
    let Some(fields) = packages.as_object() else {
        return false;
    };
    if !fields
        .keys()
        .all(|name| matches!(name.as_str(), "kind" | "identity" | "root" | "contents"))
    {
        return false;
    }
    let root = fields.get("root");
    let identity = fields.get("identity");
    let contents = fields.get("contents");
    if root.is_some_and(|v| v != "/opt/lean-packages")
        || identity.is_some_and(|v| v.as_str().is_none_or(str::is_empty))
        || contents.is_some_and(|v| v != "sources" || !role.allow_source_packages || !role.mathlib)
    {
        return false;
    }
    if role.mathlib {
        packages["kind"] == "sealed" && root.is_some() && identity.is_some()
    } else {
        packages["kind"] == "none"
    }
}

pub fn check(role: &ReviewRole, receipt: Option<&Value>) -> Result<(), String> {
    let invalid = || String::from("formalization_review_isolation_invalid");
    let receipt = receipt.ok_or_else(invalid)?;
    let expected = json!({
        "schema": "theorem-os.formalization-sandbox.v2",
        "backend": "bwrap",
        "workspace": "/workspace",
        "profile": "/profile",
        "namespaces": ["user", "mount", "pid", "ipc", "uts", "net"],
        "network": "role-model-relay-only",
        "credentials": "host-only",
        "input": "read-only",
        "canary": "passed",
        "toolchain": role.toolchain,
        "environmentDigest": role.dependency_digest,
        "inputSha256": hash(&role.input),
        "roleInstructionsSha256": hash(&role.instructions),
        "outputSchemaSha256": hash(&role.schema),
    });
    let provider_matches = match role.cli_profile_digest.as_deref() {
        Some(profile) => receipt["providerId"] == "cli" && receipt["profileDigest"] == profile,
        None => matches!(
            receipt["providerId"].as_str(),
            Some("sub2api" | "web_provider")
        ),
    };
    if !provider_matches
        || expected
            .as_object()
            .unwrap()
            .iter()
            .any(|(k, v)| receipt.get(k) != Some(v))
        || !digest(&receipt["executableSha256"])
        || !digest(&receipt["profileDigest"])
        || !packages_match(&receipt["packages"], role)
    {
        return Err(invalid());
    }
    match (role.library_digest.as_deref(), receipt.get("library")) {
        (None, None) => Ok(()),
        (Some(catalog), Some(mount))
            if mount.as_object().is_some_and(|o| o.len() == 3)
                && mount["root"] == "/opt/theoremos-library"
                && digest(&mount["catalogDigest"])
                && mount["catalogDigest"] == catalog
                && digest(&mount["buildReceiptSha256"]) =>
        {
            Ok(())
        }
        _ => Err(invalid()),
    }
}
