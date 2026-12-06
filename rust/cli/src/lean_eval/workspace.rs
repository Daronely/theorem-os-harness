use super::{Result, git, mkdir, new_file, repo_relative};
use serde_json::{Value, json};
use std::{fs, path::Path};
use theoremos_lean::{configuration::canonical_json, lean_eval::history, packages};

pub(super) struct View {
    pub trusted: Vec<String>,
    pub owned: Vec<String>,
}

fn blob(root: &Path, pin: &str, file: &str) -> Result<Vec<u8>> {
    git(root, &["show", &format!("{pin}:{file}")])
}
fn text(root: &Path, pin: &str, file: &str) -> Result<String> {
    String::from_utf8(blob(root, pin, file)?).map_err(|e| e.to_string())
}

fn pinned_manifest(
    source: &Path,
    pin: &str,
    generated: &str,
    nested: bool,
    historical: bool,
    id: &str,
) -> Result<Vec<u8>> {
    if historical {
        if nested || source.join(generated).join("lakefile.lean").exists() {
            return Err("lean_eval_historical_project_configuration_changed".into());
        }
        let inputs = history::manifest(
            &text(source, pin, "lake-manifest.json")?,
            &text(source, pin, &format!("{generated}/lakefile.toml"))?,
            &text(source, pin, &format!("{generated}/lean-toolchain"))?,
        )?;
        let value: Value = serde_json::from_str(&inputs).map_err(|e| e.to_string())?;
        if generated != format!("generated/{id}") || value["name"] != id {
            return Err("lean_eval_historical_project_identity_changed".into());
        }
        Ok(inputs.into_bytes())
    } else if nested {
        blob(source, pin, &format!("{generated}/lake-manifest.json"))
    } else {
        blob(source, pin, "lake-manifest.json")
    }
}
pub(super) fn host_library(
    config: &Path,
    source: &Path,
    workspace: &Path,
    pin: &str,
    problem: &Value,
) -> Result<Value> {
    use theoremos_library::host_release::{Target, lock_digest, resolve_mapped};
    let generated = problem["generatedPath"].as_str().unwrap();
    let id = problem["id"].as_str().unwrap();
    let manifest = pinned_manifest(
        source,
        pin,
        generated,
        source.join(generated).join("lake-manifest.json").exists(),
        pin == history::COMMIT,
        id,
    )?;
    let toolchain = text(source, pin, &format!("{generated}/lean-toolchain"))?;
    let toolchain = toolchain.trim();
    let runtime_digest = super::digest(canonical_json(
        &json!({"toolchain":toolchain,"dependencyLockSha256":lock_digest(&manifest)?}),
    ));
    resolve_mapped(
        config,
        workspace,
        id,
        Some(pin),
        Target {
            toolchain,
            lake_manifest: &manifest,
            runtime_digest: &runtime_digest,
        },
    )
}

fn lake_manifest(
    source: &Path,
    pin: &str,
    generated: &str,
    nested: bool,
    historical: bool,
    id: &str,
) -> Result<Value> {
    let input: Value = serde_json::from_slice(&pinned_manifest(
        source, pin, generated, nested, historical, id,
    )?)
    .map_err(|e| e.to_string())?;
    if !input.is_object() {
        return Err("LeanEval Lake manifest must be a JSON object".into());
    }
    let mut output = input;
    if output["version"].is_null() {
        output["version"] = output
            .get("schemaVersion")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| "1.2.0".into());
    }
    output["name"] = id.into();
    output["lakeDir"] = ".lake".into();
    output["packagesDir"] = ".lake/packages".into();
    Ok(output)
}

pub(super) fn write_overrides(project: &Path, lake: &Value, trusted: &str) -> Result<()> {
    let Some(cache) = packages::verified_cache(project, project, trusted) else {
        return Ok(());
    };
    let mut overrides = Vec::new();
    for package in lake["packages"].as_array().into_iter().flatten() {
        let Some(name) = package["name"].as_str() else {
            return Ok(());
        };
        let plain = name
            .strip_prefix('«')
            .and_then(|s| s.strip_suffix('»'))
            .unwrap_or(name);
        let Some(dir) = [name, plain]
            .into_iter()
            .map(|n| cache.join(n))
            .find(|p| p.exists())
        else {
            return Ok(());
        };
        let mut row = json!({"name":name,"type":"path","dir":dir,"inherited":package["inherited"].as_bool().unwrap_or(false)});
        for k in ["scope", "configFile", "manifestFile"] {
            if package[k].is_string() {
                row[k] = package[k].clone();
            }
        }
        overrides.push(row);
    }
    let file = project.join(".lake/package-overrides.json");
    let contents = canonical_json(&json!({"schemaVersion":"1.2.0","packages":overrides}));
    if fs::read(&file).is_ok_and(|bytes| bytes == contents.as_bytes()) {
        return Ok(());
    }
    new_file(&file, contents.as_bytes(), 0o600)
}

pub(super) fn materialize(
    source: &Path,
    project: &Path,
    problem: &Value,
    pin: &str,
    slots: usize,
    theories: usize,
    trusted_cache: &str,
) -> Result<View> {
    let generated = problem["generatedPath"].as_str().unwrap();
    let id = problem["id"].as_str().unwrap();
    let prefix = format!("{generated}/");
    mkdir(project)?;
    let tree = git(source, &["ls-tree", "-rz", pin, "--", generated])?;
    let tree = std::str::from_utf8(&tree).map_err(|e| e.to_string())?;
    let (mut owned, mut trusted) = (Vec::new(), Vec::new());
    for line in tree.split_terminator('\0') {
        let (meta, file) = line.split_once('\t').ok_or("Invalid Git tree")?;
        let relative = file
            .strip_prefix(&prefix)
            .filter(|s| repo_relative(s))
            .ok_or("Invalid pinned input path")?;
        let basename = relative.rsplit('/').next().unwrap();
        if matches!(
            basename,
            "Solution.lean" | "WorkspaceTest.lean" | "README.md"
        ) {
            continue;
        }
        if !relative.ends_with(".lean")
            && !matches!(
                relative,
                "config.json"
                    | "holes.json"
                    | "lakefile.toml"
                    | "lake-manifest.json"
                    | "lean-toolchain"
            )
        {
            continue;
        }
        let fields = meta.split_whitespace().collect::<Vec<_>>();
        let ["100644" | "100755", "blob", object] = fields.as_slice() else {
            return Err(format!("Invalid Git mode for {file}"));
        };
        if relative != "lake-manifest.json" {
            let bytes = git(source, &["cat-file", "blob", object])?;
            if bytes.len() > 16 * 1024 * 1024 {
                return Err(format!("LeanEval file too large: {file}"));
            }
            new_file(&project.join(relative), &bytes, 0o600)?;
        }
        if relative == "Submission.lean" || relative.starts_with("Submission/") {
            owned.push(relative.to_string())
        } else {
            trusted.push(relative.to_string())
        }
    }
    if !owned.iter().any(|s| s == "Submission.lean") {
        return Err(format!("LeanEval {id} has no Submission.lean"));
    }
    let nested = trusted.iter().any(|s| s == "lake-manifest.json");
    if nested || source.join("lake-manifest.json").is_file() {
        let manifest = lake_manifest(source, pin, generated, nested, pin == history::COMMIT, id)?;
        new_file(
            &project.join("lake-manifest.json"),
            canonical_json(&manifest).as_bytes(),
            0o600,
        )?;
        write_overrides(project, &manifest, trusted_cache)?;
        if !nested {
            trusted.push("lake-manifest.json".into())
        }
    }
    let mut slot = |file: String, contents: &str| -> Result<()> {
        if owned.contains(&file) || trusted.contains(&file) {
            return Err(
                "LeanEval certificate or theory slots collide with pinned benchmark files".into(),
            );
        }
        new_file(&project.join(&file), contents.as_bytes(), 0o600)?;
        owned.push(file);
        Ok(())
    };
    if slots > 0 {
        slot(
            "Submission/Certificates/Kernel.lean".into(),
            &(include_str!("../../../../resources/lean/KernelCompute.lean")
                .trim()
                .to_owned()
                + "\n"),
        )?;
        for i in 1..=slots {
            slot(format!("Submission/Certificates/Part{i:02}.lean"), "")?;
        }
    }
    for i in 1..=theories {
        slot(
            format!("Submission/Theory/T{i:02}.lean"),
            "namespace Submission.Theory\n\nend Submission.Theory\n",
        )?;
    }
    owned.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    trusted.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    Ok(View { trusted, owned })
}

pub(super) fn commit(root: &Path, generated: &str, receipt: &Value, view: &View) -> Result<()> {
    git(root, &["init", "--quiet"])?;
    let files = view
        .trusted
        .iter()
        .chain(&view.owned)
        .map(|file| format!("{generated}/{file}"))
        .collect::<Vec<_>>();
    let mut add = vec!["add", "-f", "--"];
    add.extend(files.iter().map(String::as_str));
    git(root, &add)?;
    let mut seed = json!({"problemId":receipt["problemId"],"benchmarkCommit":receipt["benchmarkCommit"],"libraryPack":receipt["libraryPack"],"libraryBinding":receipt["libraryBinding"]});
    if let Some(profile) = receipt.get("benchmarkProfile") {
        seed["benchmarkProfile"] = profile.clone();
    }
    let message = format!(
        "Public Lean-Eval solver baseline\n\n{}",
        canonical_json(&seed)
    );
    git(
        root,
        &[
            "-c",
            "user.name=DeepScientist Math",
            "-c",
            "user.email=math@localhost",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "--no-gpg-sign",
            "--quiet",
            "-m",
            &message,
        ],
    )?;
    use std::io::Write;
    fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(root.join(".git/info/exclude"))
        .and_then(|mut f| {
            f.write_all(
                b"\n/active-problem.json\n/bootstrap-result.json\n/.deepscientist/\n**/.lake/\n",
            )
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}
