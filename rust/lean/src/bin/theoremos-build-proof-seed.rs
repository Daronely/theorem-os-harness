use serde_json::json;
use std::{
    env,
    path::{self, Component, PathBuf},
};
use theoremos_lean::image::seed;

const USAGE: &str = "Usage: theoremos-build-proof-seed --project DIRECTORY --packages DIRECTORY --out DIRECTORY [--sources-only]";

fn resolve(value: PathBuf) -> std::io::Result<PathBuf> {
    let mut resolved = PathBuf::new();
    for component in path::absolute(value)?.components() {
        if component == Component::ParentDir {
            resolved.pop();
        } else {
            resolved.push(component);
        }
    }
    Ok(resolved)
}

fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let (mut project, mut packages, mut output) = (None, None, None);
    let mut sources_only = false;
    while let Some(arg) = args.next() {
        let slot = match arg.to_str() {
            Some("--project") => &mut project,
            Some("--packages") => &mut packages,
            Some("--out") => &mut output,
            Some("--sources-only") if !sources_only => {
                sources_only = true;
                continue;
            }
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(USAGE.into()),
        };
        if slot.is_some() {
            return Err(USAGE.into());
        }
        let value = args
            .next()
            .filter(|value| !value.is_empty() && !value.to_string_lossy().starts_with("--"))
            .ok_or(USAGE)?;
        *slot = Some(resolve(value.into()).map_err(|error| error.to_string())?);
    }
    let (Some(project), Some(packages), Some(output)) = (project, packages, output) else {
        return Err(USAGE.into());
    };
    let seed = seed::build(&project, &packages, &output, sources_only, |phase| {
        eprintln!("[proof-environment-seed] {phase}");
    })?;
    println!(
        "{}",
        json!({
            "manifest": output.join("manifest.json"),
            "imageBytes": seed["imageBytes"],
            "imageSha256": seed["imageSha256"],
            "stats": seed["metadata"]["stats"],
        })
    );
    Ok(())
}
