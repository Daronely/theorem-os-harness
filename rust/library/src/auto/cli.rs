//! Offline phases of the Auto library command.
use super::{
    Result, inspect,
    pack::{self, Host},
    read_pool, usage,
};
use crate::{author, catalog, io};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use theoremos_lean::configuration::canonical_json;

const HELP: &str = "Usage: theorem-os auto-library --phase pack --pool DIR --challenge-file FILE --output NEW_FILE [--base-pack FILE] [--environment ID]
       theorem-os auto-library --phase prepare --directory DIR --challenge-id ID --challenge-file FILE --pool DIR --build-manifest FILE
         [--prover-agent-team N] Use a Codex proof team of 2 to 8 agents including the Lead, with a Rust-only build manifest.
       theorem-os auto-library --phase demand --run RESULT.json|state.json --delivery ID --output NEW_FILE
       theorem-os auto-library --phase run|replay|inspect --directory DIR
       theorem-os auto-library --phase usage --pool DIR --run RESULT.json|state.json [--live true|false]
With a host configuration, pack requires --challenge-id ID --workspace NEW_DIR.";
pub(super) type Flags<'a> = HashMap<&'a str, &'a str>;

fn flags(args: &[String]) -> Result<Flags<'_>> {
    let mut flags = HashMap::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(token) = args.next() {
        if token == "--" && args.len() == 0 {
            break;
        }
        let option = token
            .strip_prefix("--")
            .ok_or_else(|| format!("Unexpected argument: {token}"))?;
        let (name, value) = option
            .split_once('=')
            .map_or((option, None), |(k, v)| (k, Some(v)));
        if flags.contains_key(name) {
            return Err(format!("Duplicate argument: --{name}"));
        }
        let value = match value {
            Some(v) => v,
            None => args
                .next()
                .filter(|v| !v.starts_with('-') || *v == "-")
                .ok_or_else(|| format!("Option '--{name}' needs a value"))?,
        };
        flags.insert(name, value);
    }
    let phase = required(&flags, "phase")?;
    let allowed: &[&str] = match phase {
        "pack" => &[
            "phase",
            "pool",
            "challenge-file",
            "base-pack",
            "environment",
            "output",
            "challenge-id",
            "workspace",
        ],
        "usage" => &["phase", "pool", "run", "live"],
        "inspect" | "run" | "replay" => &["phase", "directory"],
        "prepare" => super::prepare::FLAGS,
        "demand" => &["phase", "run", "delivery", "output"],
        _ => {
            return Err(format!(
                "Use the package entry for auto-library --phase {phase}."
            ));
        }
    };
    for name in flags.keys() {
        if !allowed.contains(name) {
            return Err(format!("--{name} is not valid for --phase {phase}"));
        }
    }
    Ok(flags)
}
pub fn needs_session_host(args: &[String]) -> bool {
    flags(args).is_ok_and(|f| matches!(f.get("phase"), Some(&"run" | &"replay")))
}
pub fn replay_directory(args: &[String], root: &Path) -> Result<Option<PathBuf>> {
    let flags = flags(args)?;
    if required(&flags, "phase")? != "replay" {
        return Ok(None);
    }
    Ok(Some(external(root, required(&flags, "directory")?)?))
}
pub fn session_directory(args: &[String], root: &Path) -> Result<Option<PathBuf>> {
    let flags = flags(args)?;
    if required(&flags, "phase")? != "run" {
        return Ok(None);
    }
    Ok(Some(external(root, required(&flags, "directory")?)?))
}
pub fn supports(args: &[String]) -> bool {
    flags(args).is_ok()
}
pub(super) fn required<'a>(flags: &Flags<'a>, name: &str) -> Result<&'a str> {
    flags
        .get(name)
        .copied()
        .map(crate::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("--{name} is required"))
}
pub(super) fn external(root: &Path, value: &str) -> Result<PathBuf> {
    let path = io::resolve(Path::new(value))?;
    if root.starts_with(&path) || path.starts_with(root) {
        return Err("Keep auto-library directories outside the source repository.".into());
    }
    Ok(path)
}
pub(super) fn write(file: &Path, value: &Value) -> Result<()> {
    write_mode(file, value, 0o400)
}
pub(super) fn write_mode(file: &Path, value: &Value, mode: u32) -> Result<()> {
    let parent = file.parent().ok_or("math_path_invalid")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    tmp.write_all(canonical_json(value).as_bytes())
        .map_err(|e| e.to_string())?;
    tmp.as_file()
        .set_permissions(std::fs::Permissions::from_mode(mode))
        .map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist_noclobber(file).map_err(|e| e.to_string())?;
    author::sync(parent)
}

fn pack_report(root: &Path, flags: &Flags<'_>) -> Result<Value> {
    let environment = flags.get("environment").copied().unwrap_or("mathlib");
    let (_, version, digest) = catalog::ENVS
        .iter()
        .find(|(id, _, _)| *id == environment)
        .ok_or("lean_task_environment_unavailable")?;
    let output = io::resolve(Path::new(required(flags, "output")?))?;
    if output.exists() {
        return Err("--output exists; choose a new file".into());
    }
    let workspace = if flags.contains_key("workspace") {
        external(root, required(flags, "workspace")?)?
    } else {
        output.parent().ok_or("math_path_invalid")?.to_owned()
    };
    let config = std::env::var_os("THEOREMOS_LIBRARY_HOST_CONFIG").map(PathBuf::from);
    let host = if let Some(config) = config.as_deref() {
        if !config.is_absolute() {
            return Err("library_host_config_path_invalid".into());
        }
        if flags.contains_key("base-pack") {
            return Err("library_host_sources_conflict".into());
        }
        if !flags.contains_key("workspace") {
            return Err("--workspace is required for host-authorized Auto packs".into());
        }
        if workspace.exists() {
            return Err("--workspace exists; choose a new workspace".into());
        }
        Some(Host {
            config,
            workspace: &workspace,
            challenge_id: required(flags, "challenge-id")?,
            version,
            environment,
        })
    } else {
        None
    };
    let base = flags
        .get("base-pack")
        .map(|_| required(flags, "base-pack").and_then(author::read_pack))
        .transpose()?;
    let challenge = io::resolve(Path::new(required(flags, "challenge-file")?))?;
    let source = io::text(&challenge, 2 << 20)?;
    let records = read_pool(&external(root, required(flags, "pool")?)?)?;
    let result = pack::select(&records, base, &source, digest, host)?;
    let mut report = json!({"output":null,"included":result.included,"skipped":result.skipped});
    if let Some(binding) = result.binding {
        write(
            &output,
            &json!({"schema":"theorem-os.auto-library-selection.v1","libraryBinding":binding,"pack":result.pack}),
        )?;
        report["libraryBinding"] = binding;
        report["workspace"] = json!(workspace);
        report["output"] = json!(output);
    } else if let Some(pack) = &result.pack {
        write(&output, &json!(pack))?;
        report["output"] = json!(output);
    }
    if let Some(pack) = result.pack {
        report["pack"] = author::pack::summary(&pack)?;
    }
    Ok(report)
}

fn state_file(flags: &Flags<'_>) -> Result<PathBuf> {
    let run = io::absolute(Path::new(required(flags, "run")?))?;
    Ok(
        if run.as_os_str().as_encoded_bytes().ends_with(b"state.json") {
            run
        } else {
            PathBuf::from(format!("{}.runtime/state.json", run.display()))
        },
    )
}

pub fn run(
    args: &[String],
    root: &Path,
    verify: &impl Fn(&Path, &Path) -> Result<Vec<u8>>,
) -> Result<()> {
    if args.iter().any(|s| s == "--help" || s == "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let flags = flags(args)?;
    let phase = required(&flags, "phase")?;
    if phase == "inspect" {
        let directory = external(root, required(&flags, "directory")?)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&inspect::report(&directory)?).unwrap()
        );
        return Ok(());
    }
    let payload = if phase == "prepare" {
        super::prepare::report(root, &flags, verify)?
    } else if phase == "pack" {
        pack_report(root, &flags)?
    } else if phase == "demand" {
        use std::os::unix::fs::DirBuilderExt;
        let demand =
            crate::knowledge::capture_demand(&state_file(&flags)?, required(&flags, "delivery")?)?;
        let output = external(root, required(&flags, "output")?)?;
        if output.exists() {
            return Err("auto_library_demand_output_exists".into());
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(output.parent().ok_or("math_path_invalid")?)
            .map_err(|e| e.to_string())?;
        write(&output, &demand)?;
        json!({"output":output,"demand":demand})
    } else {
        let live = match flags.get("live").copied() {
            None | Some("false") => false,
            Some("true") => true,
            _ => return Err("--live must be true or false".into()),
        };
        let state_file = state_file(&flags)?;
        let records = read_pool(&external(root, required(&flags, "pool")?)?)?;
        usage::report(&records, &state_file, live)?
    };
    let mut report =
        json!({"schema":"theorem-os.auto-library-cli.v1","phase":phase,"modelInvoked":false});
    report
        .as_object_mut()
        .unwrap()
        .extend(payload.as_object().unwrap().clone());
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    Ok(())
}
