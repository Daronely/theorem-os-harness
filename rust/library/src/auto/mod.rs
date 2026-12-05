//! Read published Auto module records and their source identities.
use crate::{
    catalog::hash,
    io,
    knowledge::{archive::arr, schema::parse_root},
    terms::re,
};
use serde_json::Value;
use std::{fs, path::Path};

pub mod build;
pub mod cli;
mod cli_profile;
mod harness;
pub mod planner;
pub mod pool;
pub mod replay;

/// Bind the executable and profile for a sealed role using the frozen workflow harness contract.
pub fn configure_sealed_role(
    flags: &std::collections::HashMap<&str, &str>,
    config: &mut Value,
    profile: &Path,
) -> std::result::Result<(), String> {
    harness::configure(flags, "", config, profile)
}
pub fn verify_sealed_role(role: &Value) -> std::result::Result<(), String> {
    check_sealed_role(role)?;
    if let Some(expected) = role.get("agentHarness") {
        let actual = harness::binding(
            s(&expected["id"]),
            s(&expected["executable"]),
            Path::new(s(&expected["profile"])),
            s(&role["model"]),
        )?;
        if actual != *expected {
            return Err("math_harness_identity_changed".into());
        }
    }
    Ok(())
}
pub fn check_sealed_role(role: &Value) -> std::result::Result<(), String> {
    if let Some(binding) = role.get("agentHarness") {
        if role["profile"] != binding["profile"] || role["executable"] != binding["executable"] {
            return Err("math_workflow_harness_binding_mismatch".into());
        }
        if binding["id"] == "cli"
            && cli_profile::config(Path::new(s(&role["profile"])))?
                .get("sealedRole")
                .is_none()
        {
            return Err("math_cli_sealed_role_configuration_required".into());
        }
    }
    Ok(())
}
/// Open the declarative CLI configuration and resolve its optional interpreter and resources.
pub fn sealed_cli_configuration(role: &Value) -> Result<(Value, Option<Value>)> {
    verify_sealed_role(role)?;
    let config = cli_profile::config(Path::new(s(&role["profile"])))?;
    let runtime = config["sealedRole"]
        .get("runtime")
        .map(|runtime| cli_profile::runtime(Path::new(s(&role["executable"])), runtime))
        .transpose()?;
    Ok((config, runtime))
}

/// Check the declarative schema and apply its defaults before resolving any local files.
pub fn normalize_cli_configuration(value: &Value) -> Result<Value> {
    crate::knowledge::schema::parse_root("cliConfiguration", value)
        .ok_or_else(|| "math_cli_configuration_invalid".into())
}

pub fn sealed_responses_configuration(config: &Value) -> bool {
    config["sealedRole"]["provider"]["wireApi"] == "responses"
        && matches!(
            s(&config["session"]["mode"]),
            "fresh" | "generated" | "reported"
        )
}

pub fn supports_sealed_responses_cli(role: &Value) -> bool {
    role["agentHarness"]["id"] == "cli"
        && sealed_cli_configuration(role)
            .is_ok_and(|(config, _)| sealed_responses_configuration(&config))
}
mod inspect;
mod pack;
mod prepare;
mod usage;
type Result<T> = std::result::Result<T, String>;
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn parse_record(raw: &str) -> Result<Value> {
    let value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let record = parse_root("autoRecord", &value)
        .ok_or("auto_library_record_invalid: invalid record shape")?;
    let mut issues = Vec::new();
    if record["file"] != format!("Submission/Library/Auto/{}.lean", s(&record["name"])) {
        issues.push("file does not match the name");
    }
    if record["sourceDigest"] != hash(s(&record["source"])) {
        issues.push("sourceDigest does not match the source");
    }
    let visible = arr(&record["visible"]);
    if visible
        .windows(2)
        .any(|w| s(&w[0]).encode_utf16().cmp(s(&w[1]).encode_utf16()).is_ge())
        || visible.contains(&record["file"])
    {
        issues.push("visible must be sorted, unique and exclude the module itself");
    }
    let requires = arr(&record["requires"]);
    if let Some(provenance) = record.get("provenance") {
        let pinned = arr(&provenance["visible"]);
        if !pinned.iter().map(|p| &p["file"]).eq(visible.iter())
            || requires.iter().any(|item| {
                pinned
                    .iter()
                    .find(|p| p["file"] == item["file"])
                    .map(|p| &p["digest"])
                    != Some(&item["digest"])
            })
        {
            issues.push("provenance must bind every visible and required source");
        }
    } else if requires.iter().any(|r| !visible.contains(&r["file"])) {
        issues.push("visible must contain every required file");
    }
    if issues.is_empty() {
        Ok(record)
    } else {
        Err(format!(
            "auto_library_record_invalid: {}",
            issues.join("; ")
        ))
    }
}

pub fn read_pool(pool: &Path) -> Result<Vec<Value>> {
    let directory = io::resolve(pool)?.join("modules");
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut files = entries
        .map(|e| e.map(|e| e.file_name()))
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    files.sort();
    let mut records = Vec::new();
    for file in files
        .iter()
        .filter_map(|f| f.to_str())
        .filter(|f| re!(r"^[A-Z][A-Za-z0-9]*\.json$").is_match(f))
    {
        let record = parse_record(&io::text(
            &directory.join(file),
            2 * 160 * 1024 + 1024 * 1024,
        )?)?;
        let name = s(&record["name"]);
        if file.strip_suffix(".json") != Some(name) {
            return Err(format!("auto_library_record_invalid: {file} names {name}"));
        }
        records.push(record);
    }
    records.sort_by(|a, b| {
        (s(&a["publishedAt"]), s(&a["name"])).cmp(&(s(&b["publishedAt"]), s(&b["name"])))
    });
    Ok(records)
}
