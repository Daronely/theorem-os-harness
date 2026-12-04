//! Validate the declarative generic CLI configuration used by planner and prover bindings.
use super::{Result, s};
use crate::{
    io,
    knowledge::{archive::arr, schema::parse_root},
    terms::re,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub(super) fn config(profile: &Path) -> Result<Value> {
    let file = profile.join("cli.json");
    io::canonical(&file)?;
    let invalid = "math_cli_configuration_invalid";
    let raw = io::text(&file, isize::MAX as usize).map_err(|_| invalid)?;
    let value = parse_root(
        "cliConfiguration",
        &serde_json::from_str(&raw).map_err(|_| invalid)?,
    )
    .ok_or(invalid)?;
    let session = &value["session"];
    let fresh = session["mode"] == "fresh";
    let common = arr(&value["args"])
        .iter()
        .chain(value["environment"].as_object().unwrap().values())
        .map(s)
        .collect::<Vec<_>>();
    let commands = if fresh {
        vec![common]
    } else {
        ["startArgs", "resumeArgs"]
            .iter()
            .map(|key| {
                common
                    .iter()
                    .copied()
                    .chain(arr(&session[*key]).iter().map(s))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let any = |term: &str| commands.iter().flatten().any(|arg| arg.contains(term));
    let missing = |term: &str| {
        commands
            .iter()
            .any(|cmd| !cmd.iter().any(|arg| arg.contains(term)))
    };
    for arg in commands.iter().flatten() {
        for c in re!(r"\{([A-Za-z][A-Za-z0-9]*)\}").captures_iter(arg) {
            if !matches!(
                &c[1],
                "model"
                    | "effort"
                    | "profile"
                    | "workspace"
                    | "prompt"
                    | "promptFile"
                    | "sessionId"
                    | "turnId"
            ) {
                return Err("math_cli_placeholder_unsupported".into());
            }
        }
    }
    if missing("{model}") {
        return Err("math_cli_model_binding_missing".into());
    }
    if arr(&value["efforts"]).iter().any(|effort| effort != "none") && missing("{effort}") {
        return Err("math_cli_effort_binding_missing".into());
    }
    for (mode, key) in [("argument", "{prompt}"), ("file", "{promptFile}")] {
        if if value["prompt"] == mode {
            missing(key)
        } else {
            any(key)
        } {
            return Err("math_cli_prompt_binding_invalid".into());
        }
    }
    let session_id = |field: &str| {
        arr(&session[field])
            .iter()
            .any(|arg| s(arg).contains("{sessionId}"))
    };
    if fresh && any("{sessionId}")
        || !fresh
            && (!session_id("resumeArgs")
                || session["mode"] == "generated" && !session_id("startArgs")
                || session["mode"] == "reported"
                    && (value["output"]["format"] == "text"
                        || value["output"].get("sessionId").is_none()))
    {
        return Err("math_cli_resume_binding_invalid".into());
    }
    if fresh && value["output"]["usage"]["scope"] == "session" {
        return Err("math_cli_usage_scope_invalid".into());
    }
    let inherited = arr(&value["inheritEnvironment"])
        .iter()
        .map(s)
        .collect::<HashSet<_>>();
    let fixed = value["environment"].as_object().unwrap();
    if fixed
        .keys()
        .map(String::as_str)
        .chain(inherited.iter().copied())
        .any(|name| {
            re!(r"^(?:TMPDIR|TMP|TEMP|XDG_.+|DEEPSCIENTIST_.+|THEOREMOS_.+)$").is_match(name)
        })
        || inherited
            .iter()
            .any(|name| re!(r"^(?:HOME|PATH|ELAN_HOME|LAKE_HOME|LEAN_.+)$").is_match(name))
    {
        return Err("math_cli_runtime_environment_reserved".into());
    }
    if let Some(provider) = value.get("researchProvider")
        && (provider["apiKeyEnvironment"] == provider["baseUrlEnvironment"]
            || ["apiKeyEnvironment", "baseUrlEnvironment"]
                .iter()
                .map(|key| s(&provider[*key]))
                .any(|key| !inherited.contains(key) || fixed.contains_key(key)))
    {
        return Err("math_cli_research_provider_binding_invalid".into());
    }
    for name in arr(&value["configurationFiles"]).iter().map(s) {
        let selected = io::absolute(&profile.join(name))?;
        if Path::new(name).is_absolute()
            || selected == profile
            || !selected.starts_with(profile)
            || name.split(['/', '\\']).any(|p| p == "..")
        {
            return Err("math_cli_configuration_path_invalid".into());
        }
        io::canonical(&selected)?;
        if !selected.is_file() {
            return Err("math_cli_configuration_path_invalid".into());
        }
    }
    Ok(value)
}
pub(super) fn runtime(binary: &Path, runtime: &Value) -> Result<Value> {
    let mut exe = binary.to_owned();
    let mut mounts = Vec::<(PathBuf, String)>::new();
    let mut seen = HashSet::new();
    for item in arr(&runtime["resources"]) {
        let path = Path::new(s(&item["source"]));
        if !path.is_absolute() || io::absolute(path)?.as_os_str() != path.as_os_str() {
            return Err("math_path_invalid".into());
        }
        io::canonical(path)?;
        let target = s(&item["target"]);
        if !path.is_file()
            || !target.starts_with("/opt/harness/resources/")
            || target.contains('\0')
            || io::absolute(Path::new(target))?.as_os_str() != target
            || !seen.insert(target)
        {
            return Err("math_sealed_runtime_resource_invalid".into());
        }
        mounts.push((path.to_owned(), target.to_owned()));
    }
    if let Some(interpreter) = runtime["interpreter"].as_str() {
        exe =
            super::harness::executable(interpreter).ok_or("math_sealed_executable_unavailable")?;
        let target = "/opt/harness/resources/entrypoint";
        if seen.contains(target) {
            return Err("math_sealed_runtime_resource_invalid".into());
        }
        mounts.insert(0, (binary.to_owned(), target.into()));
    }
    let digest = |path: &Path| {
        fs::read(path)
            .map(|b| format!("{:x}", Sha256::digest(b)))
            .map_err(|e| e.to_string())
    };
    let resources = mounts
        .into_iter()
        .map(|(file, target)| Ok(json!({"source":file,"target":target,"sha256":digest(&file)?})))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"executable":exe,"executableSha256":digest(&exe)?,"resources":resources}))
}
