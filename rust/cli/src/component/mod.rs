//! Create and check a local Rust search-order component.
use crate::build;
use serde_json::json;
use std::error::Error;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const USAGE: &str = "Usage: theorem-os component init|check --name my-search
init creates rust/components/my-search.rs and preserves existing components.
check compiles the component with rustc and checks ordering, dependencies, pauses and route budgets.
Use the pinned historical TheoremOS revision for TypeScript components and scheduling experiments.";
const TEMPLATE: &str = include_str!("template.rs");
const CONTRACT: &str = include_str!("contract.rs");

fn check(file: &Path) -> Result<()> {
    let directory = tempfile::Builder::new()
        .prefix("theoremos-component-")
        .tempdir()?;
    let driver = directory.path().join("check.rs");
    let binary = directory.path().join("check");
    let result = directory.path().join("result");
    let path = file.to_str().ok_or("Invalid component source path")?;
    fs::write(
        &driver,
        format!("#[path = {path:?}] mod component;\n{CONTRACT}"),
    )?;
    let compiled = Command::new("rustc")
        .arg("--edition=2024")
        .arg(&driver)
        .arg("-o")
        .arg(&binary)
        .status()
        .map_err(|e| format!("Cannot run rustc for component check: {e}"))?;
    if !compiled.success() {
        return Err("The Rust component did not compile.".into());
    }
    if !Command::new(binary).arg(&result).status()?.success() {
        return Err("The Rust component failed the local ordering contract.".into());
    }
    let report = fs::read_to_string(result)?;
    let (ordered, id) = report
        .split_once('\n')
        .ok_or("Missing component check result")?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "status": "passed",
            "component": id,
            "readyTasks": ordered.split(',').collect::<Vec<_>>(),
            "checks": ["dependencies", "paused tasks", "stopped routes", "route budgets", "unchanged inputs"],
            "note": "Local ordering contract only; measure effectiveness with real experiments."
        }))?
    );
    Ok(())
}

fn execute(args: &[String]) -> Result<()> {
    let mut options = args.iter().map(String::as_str);
    let mut action = None;
    let mut name = None;
    let mut help = false;
    while let Some(arg) = options.next() {
        match arg {
            "--help" | "-h" => help = true,
            "--name" => {
                name = Some(
                    options
                        .next()
                        .filter(|s| !s.starts_with('-'))
                        .ok_or("--name requires a value")?,
                )
            }
            a if a.starts_with("--name=") => name = Some(&a[7..]),
            "init" | "check" if action.is_none() => action = Some(arg),
            _ => return Err("Use component init|check --name my-search.".into()),
        }
    }
    if help {
        println!("{USAGE}");
        return Ok(());
    }
    let action = action.ok_or("Use component init|check --name my-search.")?;
    let name = name.ok_or("Use component init|check --name my-search.")?;
    if name.len() > 64
        || !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        || !name.split('-').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    {
        return Err("Use a component name such as my-search: lowercase letters, digits and hyphens, up to 64 characters.".into());
    }
    let root = build::root(None)?;
    let relative = format!("rust/components/{name}.rs");
    let source = root.join(&relative);
    build::canonical(&source)?;
    if action == "check" && source.try_exists()? {
        return check(&source);
    }
    for previous in ["src/components", "scripts/components"] {
        let path = root.join(previous).join(format!("{name}.ts"));
        build::canonical(&path)?;
        if path.try_exists()? {
            return Err(format!("A TypeScript component already exists at {}. Use its pinned historical TheoremOS revision or choose a new name.", path.display()).into());
        }
    }
    if action == "check" {
        return Err(format!("Component source not found: {}", source.display()).into());
    }
    if source.try_exists()? {
        return Err(format!(
            "File already exists; choose a new component name: {}",
            source.display()
        )
        .into());
    }
    let parent = source.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut stage = tempfile::NamedTempFile::new_in(parent)?;
    stage.write_all(TEMPLATE.replace("__NAME__", name).as_bytes())?;
    stage.persist_noclobber(&source)?;
    println!(
        "Created {relative}\n\nEdit the ready function, then run:\ntheorem-os component check --name {name}"
    );
    Ok(())
}

pub fn run(args: &[String]) -> std::result::Result<u8, String> {
    execute(args).map(|_| 0).map_err(|err| err.to_string())
}
