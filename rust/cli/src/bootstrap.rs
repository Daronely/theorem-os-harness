use crate::report_flags::{flags, required};
use serde_json::json;
use std::path::Path;
use theoremos_library::{author::read_pack, io, lean_task};

const HELP: &str = "theorem-os bootstrap-lean-task --source FILE --task-file FILE --workspace DIR [--environment ID | --lake-project DIR] [--library-pack FILE] [--definition-targets NAME,NAME]

Freeze a Lean source file and its task description in a new Git workspace.
The default environment is standard Lean. An explicit library pack must be frozen.
Use --lake-project to freeze an existing lakefile.toml and Git-pinned lake-manifest.json for the native Rust build.
Use --definition-targets with comma-separated qualified names to mark construction holes.
Print the preparation receipt as JSON.";

pub fn run(args: &[String]) -> Result<(), String> {
    let flags = flags(
        args,
        &[
            "source",
            "task-file",
            "workspace",
            "environment",
            "library-pack",
            "lake-project",
            "definition-targets",
        ],
    )?;
    if flags.contains_key("help") {
        println!("{HELP}");
        return Ok(());
    }

    let workspace = Path::new(required(&flags, "workspace")?);
    let source = io::resolve(Path::new(required(&flags, "source")?))?;
    let task = io::resolve(Path::new(required(&flags, "task-file")?))?;
    let mut input = json!({
        "source": io::text(&source, lean_task::SOURCE_LIMIT)?,
        "task": io::text(&task, 32 * 1024)?,
    });
    if flags.contains_key("environment") {
        input["environment"] = json!(required(&flags, "environment")?);
    }
    if flags.contains_key("lake-project") {
        let project = io::resolve(Path::new(required(&flags, "lake-project")?))?;
        input["lakeProject"] = json!({
            "lakefile": io::text(&project.join("lakefile.toml"), lean_task::SOURCE_LIMIT)?,
            "manifest": io::text(&project.join("lake-manifest.json"), lean_task::SOURCE_LIMIT)?,
        });
    }
    if flags.contains_key("definition-targets") {
        let names: Vec<_> = required(&flags, "definition-targets")?
            .split(',')
            .map(str::trim)
            .collect();
        input["definitionTargets"] = json!(names);
    }
    if flags.contains_key("library-pack") {
        let pack = read_pack(required(&flags, "library-pack")?)?;
        input["libraryPack"] = serde_json::to_value(pack).map_err(|error| error.to_string())?;
    }
    let receipt = lean_task::bootstrap(workspace, &input, &std::env::vars().collect(), None)?;
    println!("{receipt}");
    Ok(())
}
