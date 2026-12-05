//! Create the public worktree and bind its task, environment and library to one root commit.
use super::{
    ENVIRONMENTS, Env, PROJECT, Result, SOURCE_LIMIT, SUBMISSION, contract, digest, inspect,
    lake_project_environment,
};
use crate::{
    author::pack::{self, Pack},
    host_release, io,
    packing::Git,
    trim,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};
use theoremos_lean::{
    configuration::{canonical, canonical_json},
    declarations::{self, Mode},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Input {
    source: String,
    task: String,
    #[serde(default, deserialize_with = "crate::catalog::optional")]
    environment: Option<String>,
    #[serde(default, deserialize_with = "crate::catalog::optional")]
    definition_targets: Option<Vec<String>>,
    library_pack: Option<Value>,
    lake_project: Option<LakeProject>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LakeProject {
    lakefile: String,
    manifest: String,
}
pub fn bytes_for(env: &Value) -> Result<Map<String, Value>> {
    let id = env["id"].as_str().unwrap();
    let pin = env["toolchain"].as_str().unwrap();
    let mut files = Map::new();
    files.insert("lean-toolchain".into(), json!(format!("{pin}\n")));
    if id == "standard" {
        files.insert("lakefile.toml".into(),json!("name = \"theorem_os_problem\"\nversion = \"0.1.0\"\n\n[[lean_lib]]\nname = \"Submission\"\n"));
        files.insert("lake-manifest.json".into(),json!("{\"version\":\"1.1.0\",\"packagesDir\":\".lake/packages\",\"packages\":[],\"name\":\"theorem_os_problem\",\"lakeDir\":\".lake\"}\n"));
    } else {
        let resource = match id {
            "mathlib" => include_str!("../../../../resources/mathlib/environment.json"),
            "mathlib-4.8" => include_str!("../../../../resources/mathlib/environment-4.8.json"),
            _ => include_str!("../../../../resources/openai-math/environment.json"),
        };
        let data: Value = serde_json::from_str(resource).map_err(|e| e.to_string())?;
        let mut lake = data["lakefile"]
            .as_str()
            .ok_or("lean_task_environment_changed")?
            .to_owned();
        let reviewed = match id {
            "openai-math-cartier-reviewed-v1" => Some((
                include_str!("../../../../resources/openai-cartier-support/environment.json"),
                "\n[[lean_lib]]\nname = \"OAI\"\nroots = [\"OAI.AlgebraicGeometry.CartierSections.FieldTopology\", \"OAI.AlgebraicGeometry.CartierSections.FieldRetraction\"]\nglobs = [\"OAI.+\"]\n",
            )),
            "openai-math-character-reviewed-v1" => Some((
                include_str!("../../../../resources/openai-character-support/environment.json"),
                "\n[[lean_lib]]\nname = \"OAI\"\nroots = [\"OAI.AlgebraicGeometry.CharacterVarieties.Seams.ProducedEquations\"]\nglobs = [\"OAI.+\"]\n",
            )),
            _ => None,
        };
        if let Some((_, suffix)) = reviewed {
            lake.push_str(suffix);
        }
        files.insert("lakefile.toml".into(), json!(lake));
        files.insert(
            "lake-manifest.json".into(),
            json!(format!(
                "{}\n",
                serde_json::to_string_pretty(&data["manifest"]).map_err(|e| e.to_string())?
            )),
        );
        if let Some((raw, _)) = reviewed {
            let data: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
            for row in data["files"]
                .as_array()
                .ok_or("lean_task_environment_changed")?
            {
                files.insert(
                    row["path"]
                        .as_str()
                        .ok_or("lean_task_environment_changed")?
                        .into(),
                    row["source"].clone(),
                );
            }
        }
    }
    let expected = env["files"].as_object().unwrap();
    if files.len() != expected.len()
        || !files.iter().all(|(name, value)| {
            value
                .as_str()
                .is_some_and(|source| expected.get(name) == Some(&json!(digest(source))))
        })
    {
        return Err("lean_task_environment_changed".into());
    }
    Ok(files)
}

fn checked_pack(value: Value, source: &str) -> Result<Pack> {
    let pack: Pack = serde_json::from_value(value).map_err(|_| "math_library_pack_invalid")?;
    pack::validate(&pack)?;
    if pack.requires.as_ref().is_some_and(|r| !r.is_empty()) {
        return Err("lean_task_library_pack_requirement_invalid".into());
    }
    let local: HashSet<_> = pack
        .modules
        .iter()
        .map(|m| pack::import_name(&m.file))
        .collect();
    let mut names = HashSet::new();
    for module in &pack.modules {
        for import in pack::imports(&module.source)? {
            let import = import.replace(['«', '»'], "");
            if !local.contains(&import)
                && matches!(import.split('.').next(), Some("Challenge" | "Submission"))
            {
                return Err(format!(
                    "lean_task_library_pack_import_invalid: {} imports {import}",
                    module.file
                ));
            }
        }
        names.extend(declarations::qualified_names(
            &module.source,
            &declarations::scan(&module.source, Mode::Named),
        ));
    }
    if let Some(name) =
        declarations::qualified_names(source, &declarations::scan(source, Mode::Named))
            .into_iter()
            .find(|n| names.contains(n))
    {
        return Err(format!(
            "lean_task_library_pack_declaration_conflict: {name}"
        ));
    }
    Ok(pack)
}
fn mkdir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|e| e.to_string())
}
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    mkdir(path.parent().unwrap())?;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|e| e.to_string())
}
pub fn bootstrap(
    workspace: &Path,
    input: &Value,
    vars: &Env,
    release: Option<(&host_release::Artifacts, &Value)>,
) -> Result<Value> {
    let explicit_pack = input.get("libraryPack").is_some();
    let input: Input =
        serde_json::from_value(input.clone()).map_err(|_| "lean_task_input_invalid")?;
    let task = trim(&input.task);
    if task.is_empty()
        || task.encode_utf16().count() > 8000
        || input
            .definition_targets
            .as_ref()
            .is_some_and(|v| v.len() > 2048 || v.iter().any(|n| n.is_empty()))
    {
        return Err("lean_task_input_invalid".into());
    }
    let id = input.environment.as_deref().unwrap_or("standard");
    let standard = ENVIRONMENTS
        .iter()
        .find(|e| e["id"] == id)
        .ok_or("lean_task_environment_unavailable")?;
    let config = vars.get("THEOREMOS_LIBRARY_HOST_CONFIG");
    let (env, files, lake_project) = if let Some(lake) = input.lake_project {
        if input.environment.is_some()
            || config.is_some()
            || release.is_some()
            || lake.lakefile.len() > SOURCE_LIMIT
            || lake.manifest.len() > SOURCE_LIMIT
        {
            return Err("lean_task_custom_lake_conflict".into());
        }
        theoremos_solver::statement::validate_pinned_lake(&lake.lakefile, &lake.manifest)?;
        let project = json!({
            "lakefile": digest(&lake.lakefile),
            "manifest": digest(&lake.manifest),
        });
        let mut files = bytes_for(standard)?;
        files["lakefile.toml"] = lake.lakefile.into();
        files["lake-manifest.json"] = lake.manifest.into();
        (lake_project_environment(&project), files, Some(project))
    } else {
        (standard.clone(), bytes_for(standard)?, None)
    };
    let mut seed = json!({"schema":"theorem-os.lean-task-seed.v1","task":task,"sourceHash":digest(&input.source),"environment":id,"environmentDigest":env["dependencyDigest"]});
    if let Some(project) = lake_project {
        seed["lakeProject"] = project;
    }
    if let Some(definitions) = input.definition_targets {
        seed["definitionTargets"] = json!(definitions);
    }
    let (declarations, obligations) = inspect(&input.source, &seed, None)?;
    let contract = contract(&input.source, task);
    if config.is_some_and(|path| !Path::new(path).is_absolute()) {
        return Err("library_host_config_path_invalid".into());
    }
    if config.is_some() && (release.is_some() || explicit_pack) {
        return Err("library_host_sources_conflict".into());
    }
    if release.is_some() && explicit_pack {
        return Err("lean_task_library_sources_conflict".into());
    }
    let workspace = io::absolute(workspace)?;
    let effective = if let Some(path) = config {
        let target = host_release::Target {
            toolchain: env["toolchain"].as_str().unwrap(),
            lake_manifest: files["lake-manifest.json"].as_str().unwrap().as_bytes(),
            runtime_digest: env["dependencyDigest"].as_str().unwrap(),
        };
        Some(host_release::resolve_host(
            Path::new(path),
            &workspace,
            contract["problemId"].as_str().unwrap(),
            None,
            target,
        )?)
    } else if let Some((artifacts, policy)) = release {
        Some(host_release::effective(artifacts, policy)?)
    } else {
        None
    };
    let selected = if let Some(effective) = &effective {
        let binding = &effective["binding"];
        if binding["taskId"] != contract["problemId"]
            || binding["runtimeEnvironmentDigest"] != env["dependencyDigest"]
            || binding["environment"]["toolchain"] != env["toolchain"]
            || binding["environment"]["mathlib"] != env["mathlibRevision"]
        {
            return Err("lean_task_library_binding_mismatch".into());
        }
        seed["libraryBinding"] = binding.clone();
        effective.get("pack").filter(|p| !p.is_null()).cloned()
    } else {
        input.library_pack
    };
    let pack = selected
        .map(|p| checked_pack(p, &input.source))
        .transpose()?;
    canonical(&workspace)?;
    if workspace.try_exists().map_err(|e| e.to_string())? {
        return Err("Lean task workspace already exists; use a new directory.".into());
    }
    mkdir(workspace.parent().unwrap())?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&workspace)
        .map_err(|e| e.to_string())?;
    let project = workspace.join(PROJECT);
    write(&project.join("Challenge.lean"), input.source.as_bytes())?;
    let mut trusted = vec!["Challenge.lean".to_owned()];
    for (name, source) in &files {
        write(&project.join(name), source.as_str().unwrap().as_bytes())?;
        trusted.push(name.clone());
    }
    write(&project.join(SUBMISSION), input.source.as_bytes())?;
    let mut owned = vec![SUBMISSION.to_owned()];
    if let Some(pack) = pack {
        let installed = pack.install(&project, &trusted, &owned)?;
        let mut names = installed
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        names.sort();
        owned.extend(names);
        seed["libraryPack"] = json!({"digest":pack.digest(),"files":installed});
    }
    let git = Git::new(workspace.to_str().ok_or("math_path_invalid")?.into(), vars)?;
    let run = |args: &[&str]| {
        let args: Vec<_> = ["--no-replace-objects"]
            .into_iter()
            .chain(args.iter().copied())
            .collect();
        git.read(&args, 1 << 20, "lean_task_seed_unavailable")
    };
    run(&["init", "--quiet"])?;
    run(&["add", "--", "generated"])?;
    let message = format!("TheoremOS Lean task seed\n\n{}", canonical_json(&seed));
    run(&[
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "user.name=TheoremOS",
        "-c",
        "user.email=theoremos@localhost",
        "commit",
        "--no-gpg-sign",
        "--quiet",
        "--cleanup=verbatim",
        "-m",
        &message,
    ])?;
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(workspace.join(".git/info/exclude"))
        .and_then(|mut f| f.write_all(b"\n/active-problem.json\n**/.lake/\n"))
        .map_err(|e| e.to_string())?;
    let file = workspace.join("active-problem.json");
    let mut receipt = json!({"schema":"theorem-os.lean-task.v1","kind":"lean-task","workspaceRoot":workspace,"projectRoot":project,"activeProblemPath":file,"baseCommit":trim(&run(&["rev-parse","HEAD"])?),"toolchain":env["toolchain"],"environment":id,"environmentDigest":env["dependencyDigest"],"contract":contract,"trustedFiles":trusted,"solverOwnedFiles":owned,"publicObligations":obligations,"declarations":declarations});
    for key in ["libraryPack", "libraryBinding", "lakeProject"] {
        if let Some(v) = seed.get(key) {
            receipt[key] = v.clone();
        }
    }
    let mut temp = tempfile::NamedTempFile::new_in(&workspace).map_err(|e| e.to_string())?;
    temp.write_all(canonical_json(&receipt).as_bytes())
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    temp.persist_noclobber(file)
        .map_err(|e| e.error.to_string())?;
    fs::File::open(workspace)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(receipt)
}
