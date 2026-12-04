use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
use theoremos_lean::configuration::canonical;
use theoremos_library::io::text;
use theoremos_solver::plan::{exception, failure, validate};

const LIMIT: usize = 1_000_000;
const DESCRIPTION: &str = "Read a complete plan or revision from --file or stdin. Use the Lead workspace with COOPERATION.json, or a prepared workspace with active-problem.json. Report validation issues.";
#[derive(Default)]
struct Request {
    file: Option<String>,
    workspace: Option<String>,
    worktree: Option<String>,
    help: bool,
}
impl Request {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = args.iter().map(String::as_str);
        let mut positional = false;
        while let Some(arg) = args.next() {
            if arg == "--" && !positional {
                positional = true;
                continue;
            }
            if positional || !arg.starts_with('-') || arg == "-" {
                return Err(format!(
                    "Unexpected argument '{arg}'. This command does not take positional arguments"
                ));
            }
            if !arg.starts_with("--") {
                for key in arg[1..].chars() {
                    if key != 'h' {
                        let name = if arg.len() == 2 {
                            arg.to_owned()
                        } else {
                            key.to_string()
                        };
                        return Err(format!("Unknown option '{name}'"));
                    }
                    options.help = true
                }
                continue;
            }
            let (key, inline) = arg
                .split_once('=')
                .map_or((arg, None), |(k, v)| (k, Some(v)));
            if key == "--help" {
                if inline.is_some() {
                    return Err("Option '-h, --help' does not take an argument".into());
                }
                options.help = true;
                continue;
            }
            let field = match key {
                "--file" => &mut options.file,
                "--worktree" => &mut options.worktree,
                "--workspace" => &mut options.workspace,
                _ => return Err(format!("Unknown option '{key}'")),
            };
            let value = if let Some(v) = inline {
                v
            } else {
                let v = args
                    .next()
                    .ok_or_else(|| format!("Option '{key} <value>' argument missing"))?;
                if v.starts_with('-') && v != "-" {
                    return Err(format!(
                        "Option '{key}' argument is ambiguous.\nDid you forget to specify the option argument for '{key}'?\nTo specify an option argument starting with a dash use '{key}=-XYZ'."
                    ));
                }
                v
            };
            *field = Some(value.to_owned());
        }
        Ok(options)
    }
}
fn stdin() -> Result<String, Value> {
    let reject = |msg: &str| failure("math_plan_cli_input_invalid", "stdin", msg);
    let mut bytes = Vec::new();
    io::stdin()
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| reject(&e.to_string()))?;
    if bytes.len() > LIMIT {
        return Err(reject("Keep the plan JSON at or below 1 MB."));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| reject("The encoded data was not valid for encoding utf-8"))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
}
fn candidate(file: Option<&str>) -> Result<Value, Value> {
    let input = match file {
        None | Some("-") | Some("") => stdin()?,
        Some(file) => text(Path::new(file), LIMIT).map_err(|_| {
            failure(
                "math_plan_file_unreadable",
                "--file",
                "Use a readable regular JSON file of at most 1 MB.",
            )
        })?,
    };
    serde_json::from_str(&input).map_err(|e| {
        failure(
            "math_plan_json_invalid",
            "$",
            format!("Supply JSON without Markdown fences. {e}"),
        )
    })
}
fn workspace_context(workspace: &Path) -> Result<Value, Value> {
    let root = fs::canonicalize(workspace).map_err(|e| exception(e.to_string()))?;
    let snapshot = root.join("COOPERATION.json");
    canonical(&snapshot).map_err(exception)?;
    if snapshot.exists() {
        let data: Value = serde_json::from_str(&text(&snapshot, 32_000_000).map_err(exception)?)
            .map_err(|e| exception(e.to_string()))?;
        return data.get("planTool").filter(|x|x.is_object()).cloned().ok_or_else(||failure("math_plan_workspace_context_missing","--workspace","Run this command in the cooperative Lead worktree with its current COOPERATION.json."));
    }
    let receipt = root.join("active-problem.json");
    canonical(&receipt).map_err(exception)?;
    if !receipt.exists() {
        return Err(failure(
            "math_plan_workspace_context_missing",
            "--workspace",
            "Use the cooperative Lead worktree or a prepared workspace containing active-problem.json.",
        ));
    }
    let env: HashMap<_, _> = env::vars().collect();
    let problem = theoremos_library::problem::read(&root, &receipt, &env).map_err(exception)?;
    Ok(json!({"problem":problem}))
}
fn check(args: &[String]) -> Result<Value, Value> {
    let req =
        Request::parse(args).map_err(|m| failure("math_plan_cli_input_invalid", "arguments", m))?;
    if req.help {
        return Ok(
            json!({"usage":"theorem-os plan-validate [--file FILE] [--workspace DIR]","description":DESCRIPTION}),
        );
    }
    if req.workspace.as_ref().is_some_and(|s| !s.is_empty())
        && req.worktree.as_ref().is_some_and(|s| !s.is_empty())
    {
        return Err(failure(
            "math_plan_cli_input_invalid",
            "arguments",
            "Choose --workspace or --worktree.",
        ));
    }
    let data = candidate(req.file.as_deref())?;
    let workspace = req
        .workspace
        .or(req.worktree)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(validate(data, &workspace_context(&workspace)?))
}
pub fn run(args: &[String]) -> Result<u8, String> {
    let result = check(args).unwrap_or_else(|e| e);
    println!("{result}");
    Ok(u8::from(result["ok"] == false))
}
