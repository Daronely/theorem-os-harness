//! Project a schema-validated, authenticated bootstrap receipt into the solver archive.
//! The receipt readers establish provenance. For ordinary Lean tasks the declarations and
//! context always come from the root commit, even when a candidate occupies the worktree.
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    time::Duration,
};
use theoremos_lean::{
    configuration::{canonical, canonical_json},
    constraints,
    declarations::{self, Mode, Region, whitespace},
    header,
};

type Result<T> = std::result::Result<T, String>;
const INVALID: &str = "math_problem_receipt_invalid";

/// Publish the frozen source constraints and the project locator before starting a writer.
pub fn prepare_worker_project(worktree: &Path, problem: &Value) -> Result<PathBuf> {
    let io_error = |e: std::io::Error| e.to_string();
    let worktree = fs::canonicalize(worktree).map_err(io_error)?;
    let relative = problem["projectRelative"]
        .as_str()
        .ok_or("math_worker_project_missing")?;
    let path = Path::new(relative);
    if relative != "." && !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err("math_worker_project_outside_worktree".into());
    }
    let project = if matches!(relative, "" | ".") {
        worktree.clone()
    } else {
        worktree.join(path)
    };
    canonical(&project)?;
    if !project.is_dir() {
        return Err("math_worker_project_missing".into());
    }
    let constraints = [
        "trustedFiles",
        "declarations",
        "sourceStructure",
        "sourceImports",
        "sourceContexts",
        "frozenFiles",
    ]
    .into_iter()
    .filter_map(|key| {
        problem
            .get(key)
            .filter(|value| !value.is_null())
            .map(|value| (key.to_owned(), value.clone()))
    })
    .collect::<Map<_, _>>();
    for (file, content) in [
        (
            project.join(".lake/source-constraints.json"),
            Value::Object(constraints),
        ),
        (
            worktree.join(".scratch/worker-project.json"),
            json!({"schema":"theorem-os.worker-project.v1","projectRelative":relative}),
        ),
    ] {
        canonical(&file)?;
        let parent = file.parent().ok_or("math_path_invalid")?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(io_error)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(io_error)?;
        temporary
            .write_all(canonical_json(&content).as_bytes())
            .and_then(|()| {
                temporary
                    .as_file()
                    .set_permissions(fs::Permissions::from_mode(0o400))
            })
            .and_then(|()| temporary.as_file().sync_all())
            .map_err(io_error)?;
        temporary
            .persist(&file)
            .map_err(|error| io_error(error.error))?;
        fs::File::open(parent)
            .and_then(|dir| dir.sync_all())
            .map_err(io_error)?;
    }
    Ok(project)
}

fn text(value: &Value) -> Result<&str> {
    value.as_str().ok_or_else(|| INVALID.into())
}
fn strings(value: &Value) -> Result<Vec<&str>> {
    value.as_array().ok_or(INVALID)?.iter().map(text).collect()
}
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn basename(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}
fn file(project: &Path, relative: &str) -> Result<PathBuf> {
    let path = Path::new(relative);
    if relative.is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err("math_problem_trusted_path".into());
    }
    let path = project.join(path);
    canonical(&path)?;
    if !path.is_file() {
        return Err("math_problem_trusted_path".into());
    }
    Ok(path)
}
async fn git(
    workspace: &Path,
    args: &[&str],
    env: &HashMap<String, String>,
    error: &str,
) -> Result<String> {
    let args: Vec<_> = args.iter().map(|s| s.to_string()).collect();
    let out = crate::git::run(
        workspace.to_str().ok_or(INVALID)?,
        &args,
        env,
        &[],
        16 << 20,
        Duration::from_secs(30),
    )
    .await;
    if out.error.is_some() || !out.status.is_some_and(|s| s.success()) {
        return Err(error.into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
fn index(source: &str, regions: &[Region<'_>]) -> Vec<Value> {
    regions.iter().zip(declarations::qualified_names(source, regions))
        .map(|(r, name)| json!({"name":name, "kind":r.kind,"declarationHash":digest(&r.declaration_type)})).collect()
}
fn obligations(
    receipt: &Value,
    regions: &[Region<'_>],
    source: &str,
) -> Result<Vec<(String, String)>> {
    if let Some(items) = receipt.get("publicObligations") {
        return items
            .as_array()
            .ok_or(INVALID)?
            .iter()
            .map(|v| {
                Ok((
                    text(&v["name"])?.into(),
                    text(&v["declarationHash"])?.into(),
                ))
            })
            .collect();
    }
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for (r, name) in regions
        .iter()
        .zip(declarations::qualified_names(source, regions))
    {
        if r.kind == "theorem" && seen.insert(name.clone()) {
            let header = regions
                .iter()
                .find(|r| basename(r.name) == basename(&name))
                .ok_or("math_problem_declaration_missing")?;
            result.push((name, digest(&header.declaration_type)));
        }
    }
    Ok(result)
}
struct OwnedSource {
    path: String,
    current: String,
    original: Option<String>,
}
fn targets(
    files: &[OwnedSource],
    obligations: &[(String, String)],
    submission_names: bool,
) -> Result<Vec<Value>> {
    if obligations.is_empty() {
        return Err("math_problem_targets_missing".into());
    }
    let mut matches = vec![Vec::new(); obligations.len()];
    for file in files {
        // The old reader uses the first named header, then permits any exact historical header.
        let mut first = HashMap::new();
        for r in declarations::scan(&file.current, Mode::Named) {
            first
                .entry(basename(r.name))
                .or_insert_with(|| digest(r.declaration_type));
        }
        let legacy: HashSet<_> = declarations::scan(&file.current, Mode::LegacyWhere)
            .into_iter()
            .map(|r| (basename(r.name), digest(r.declaration_type)))
            .collect();
        for (i, (name, hash)) in obligations.iter().enumerate() {
            let local = basename(name);
            if first.get(local) == Some(hash) || legacy.contains(&(local, hash.clone())) {
                matches[i].push(file);
            }
        }
    }
    let mut qualified = HashMap::new();
    let mut out = Vec::new();
    for ((name, hash), files) in obligations.iter().zip(matches) {
        let [file] = files.as_slice() else {
            return Err("math_problem_target_file_ambiguous".into());
        };
        let name = if submission_names {
            let names = qualified.entry(file.path.as_str()).or_insert_with(|| {
                let masked = declarations::masked(&file.current);
                declarations::qualified_names(&masked, &declarations::scan(&masked, Mode::Named))
            });
            let qualified = format!(
                "Submission.{}",
                name.strip_prefix("LeanEval.")
                    .or_else(|| name.strip_prefix("Submission."))
                    .unwrap_or(name)
            );
            let resolved = if names.contains(&qualified) {
                qualified
            } else {
                format!("Submission.{}", basename(name))
            };
            if names.iter().filter(|s| **s == resolved).count() != 1 {
                return Err(format!(
                    "LeanEval submission declaration is missing or ambiguous: {name}"
                ));
            }
            resolved
        } else {
            name.to_owned()
        };
        out.push(json!({"theoremName":name,"declarationHash":hash,"proofPath":file.path}));
    }
    Ok(out)
}
fn source_fields(
    files: &[OwnedSource],
    targets: &[Value],
    mode: Mode,
    frozen: Option<&Map<String, Value>>,
) -> Result<Value> {
    let target_names: HashSet<_> = targets
        .iter()
        .map(|t| basename(t["theoremName"].as_str().unwrap()))
        .collect();
    let mut out =
        json!({"declarations":{},"sourceStructure":{},"sourceContexts":{},"sourceImports":{}});
    for file in files {
        let source = file.original.as_deref().unwrap_or(&file.current);
        let regions = declarations::scan(source, mode);
        let mut counts = HashMap::new();
        if !frozen.is_some_and(|m| m.contains_key(&file.path)) {
            for r in &regions {
                *counts.entry(r.name).or_insert(0) += 1;
            }
        }
        let qualified: HashMap<_, _> = if counts.values().any(|&n| n > 1) {
            let current = declarations::scan(source, Mode::Named);
            current
                .iter()
                .map(|r| r.start)
                .zip(declarations::qualified_names(source, &current))
                .collect()
        } else {
            HashMap::new()
        };
        let originals: Vec<_> = regions
            .iter()
            .map(|r| {
                let mut original = json!({"name":r.name,"header":r.declaration_type});
                if counts.get(r.name).is_some_and(|&n| n > 1)
                    && let Some(name) = qualified.get(&r.start)
                {
                    original["qualifiedName"] = json!(name);
                }
                if r.kind != "theorem" && !target_names.contains(basename(r.name)) {
                    original["body"] =
                        json!(digest(source[r.body..r.end].trim_matches(whitespace)));
                }
                original
            })
            .collect();
        let context = constraints::original_context(source, &regions);
        let imports: Vec<_> = header::header(source)?
            .imports
            .into_iter()
            .map(|i| i.name)
            .collect();
        out["declarations"][&file.path] = json!(originals);
        out["sourceStructure"][&file.path] = json!(digest(&context));
        out["sourceContexts"][&file.path] = json!(context);
        out["sourceImports"][&file.path] = json!(imports);
    }
    Ok(out)
}

pub async fn from_authenticated_receipt(
    workspace: &Path,
    receipt: &Value,
    env: &HashMap<String, String>,
) -> Result<Value> {
    let kind = match text(&receipt["schema"])? {
        "theorem-os.lean-task.v1" => "lean-task",
        "theorem-os.local-example.v1" => "example",
        "deepscientist.mathematics.imo2026-bootstrap-receipt.v1" => "imo2026",
        "deepscientist.mathematics.lean-eval-bootstrap-receipt.v1" => "lean-eval",
        _ => return Err(INVALID.into()),
    };
    canonical(workspace)?;
    if fs::canonicalize(text(&receipt["workspaceRoot"])?).map_err(|e| e.to_string())? != workspace {
        return Err("math_problem_workspace_mismatch".into());
    }
    let project = Path::new(text(&receipt["projectRoot"])?);
    canonical(project)?;
    let relative = project
        .strip_prefix(workspace)
        .ok()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("math_problem_project_outside_workspace")?;
    let read = |p: &Path| fs::read(p).map_err(|e| e.to_string());
    let base = if kind == "lean-task" {
        text(&receipt["baseCommit"])?.into()
    } else if kind == "lean-eval" {
        git(
            workspace,
            &["rev-list", "--max-parents=0", "HEAD"],
            env,
            "math_git_failed:rev-list",
        )
        .await?
        .trim_end()
        .to_owned()
    } else {
        git(
            workspace,
            &["rev-parse", "HEAD"],
            env,
            "math_git_failed:rev-parse",
        )
        .await?
        .trim_end()
        .to_owned()
    };
    let mut trusted = Map::new();
    for name in strings(&receipt["trustedFiles"])? {
        let bytes = if kind == "lean-eval" {
            let object = format!("{base}:{}/{}", relative.display(), name);
            git(
                workspace,
                &["--no-replace-objects", "cat-file", "blob", &object],
                env,
                INVALID,
            )
            .await?
            .into_bytes()
        } else {
            read(&file(project, name)?)?
        };
        trusted.insert(name.into(), json!(digest(bytes)));
    }
    let statement = text(&receipt["contract"]["formalStatement"])?;
    let regions = declarations::scan(statement, Mode::Named);
    let mode = if kind == "lean-task"
        && receipt["declarations"] != Value::Array(index(statement, &regions))
    {
        Mode::LegacyWhere
    } else {
        Mode::Named
    };
    let obligations = obligations(receipt, &regions, statement)?;
    let owned = strings(&receipt["solverOwnedFiles"])?;
    let mut files = Vec::new();
    for &name in owned.iter().filter(|s| s.ends_with(".lean")) {
        let path = file(project, name)?;
        let current = String::from_utf8_lossy(&read(&path)?).into_owned();
        let original = if matches!(kind, "lean-task" | "lean-eval") {
            let object = format!("{base}:{}/{}", relative.display(), name);
            Some(
                git(
                    workspace,
                    &["--no-replace-objects", "cat-file", "blob", &object],
                    env,
                    "math_task_source_unavailable",
                )
                .await?,
            )
        } else {
            None
        };
        let current = if kind == "lean-eval" {
            original.clone().ok_or(INVALID)?
        } else {
            current
        };
        files.push(OwnedSource {
            path: name.into(),
            current,
            original,
        });
    }
    let targets = targets(
        &files,
        &obligations,
        receipt.get("publicObligations").is_some() && matches!(kind, "lean-eval" | "imo2026"),
    )?;
    let frozen = receipt["libraryPack"]["files"].as_object();
    let mut problem = source_fields(&files, &targets, mode, frozen)?;
    if let Some(frozen) = frozen {
        for (name, expected) in frozen {
            if !owned.contains(&name.as_str()) || expected != &digest(read(&file(project, name)?)?)
            {
                return Err("math_library_pack_changed".into());
            }
        }
        problem["frozenFiles"] = json!(frozen);
    }
    problem.as_object_mut().unwrap().extend(json!({
        "kind":kind,"workspace":workspace,"projectRelative":relative,"baseCommit":base,
        "receiptDigest":digest(canonical_json(receipt)),"contract":receipt["contract"],"targets":targets,
        "trustedFiles":trusted,"ownedFiles":owned,"activeProblemPath":receipt["activeProblemPath"],
    }).as_object().unwrap().clone());
    if kind == "lean-task" {
        problem["leanTaskEnvironment"] =
            receipt["environment"].as_str().unwrap_or("standard").into();
        if let Some(lake) = receipt.get("lakeProject") {
            problem["lakeProject"] = lake.clone();
        }
    }
    if let Some(binding) = receipt.get("libraryBinding") {
        problem["libraryBinding"] = binding.clone();
        problem["libraryHostTask"] = json!({"taskId":binding["taskId"]});
        if let Some(pin) = receipt.get("benchmarkCommit") {
            problem["libraryHostTask"]["benchmarkCommit"] = pin.clone();
        }
    }
    if let Some(root) = receipt.get("sourceProjectRoot") {
        problem["sourceRepository"] = root.clone();
    }
    Ok(problem)
}
