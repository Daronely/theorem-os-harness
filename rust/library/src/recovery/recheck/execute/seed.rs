//! Recheck a continuation's historical declarations against the new canonical checkout.
use super::*;
use crate::{
    continuation::seed_checkout,
    io,
    knowledge::{self, schema},
};
use std::os::unix::fs::MetadataExt;
use theoremos_lean::configuration::{canonical_json, configuration};
use theoremos_solver::projection::{assignment::type_contract_error, lookup::snapshot::Snapshot};

mod publish;
const CHANGED: &str = "math_declaration_artifact_source_changed";
const MISSING: &str = "math_knowledge_declaration_missing_or_ambiguous";
const THEOREM: &str = "math_declaration_artifact_requires_theorem";
const NO_PACKAGES: &str = "math_lake_packages_unavailable";
fn digest(value: &Value) -> String {
    crate::recovery::digest(canonical_json(value))
}
fn name(s: &str) -> &str {
    s.strip_prefix("_root_.").unwrap_or(s)
}

struct Input {
    declaration: Value,
    header: String,
    digest: String,
    task: Value,
}
fn locate(source: &str, requested: &str) -> Result<String> {
    let regions = declarations::scan(source, declarations::Mode::Named);
    let names = declarations::qualified_names(source, &regions);
    let mut matches = regions
        .iter()
        .zip(names)
        .filter(|(_, n)| n == name(requested));
    let (found, _) = matches.next().ok_or(MISSING)?;
    if matches.next().is_some() {
        return Err(MISSING.into());
    }
    if found.kind != "theorem" {
        return Err(THEOREM.into());
    }
    Ok(crate::recovery::digest(&found.declaration_type))
}

struct Session<'a> {
    state: &'a Value,
    worktree: &'a Path,
    commit: &'a str,
    runner: Runner,
    git: Git,
    snapshot: Snapshot,
    source_digest: String,
    originals: HashMap<String, String>,
    fingerprints: fingerprints::Snapshot,
    config: Value,
    env_file: &'a Path,
    env_bytes: String,
}
impl Session<'_> {
    fn source_current(&self) -> Result<()> {
        self.runner.cancellation()?;
        let project = self
            .worktree
            .join(required(&self.state["problem"], "projectRelative")?);
        if configuration(&project)? != self.config
            || io::text(self.env_file, usize::MAX)? != self.env_bytes
            || fs::symlink_metadata(self.env_file)?.mode() & 0o777 != 0o400
        {
            return Err("math_declaration_artifact_environment_changed".into());
        }
        seed_checkout::check(self.state, Some(self.commit), true)?;
        self.git
            .check_sources(self.worktree, &self.state["problem"], true)?;
        if self.git.run(self.worktree, &["rev-parse", "HEAD"])? != self.commit {
            return Err(CHANGED.into());
        }
        for (file, bytes) in &self.originals {
            let actual = project.join(file);
            io::canonical(&actual)?;
            if fs::read(actual)? != bytes.as_bytes() {
                return Err(CHANGED.into());
            }
        }
        Ok(())
    }
    fn input(&self, row: &Value) -> Result<Input> {
        let mut raw = row.clone();
        raw.as_object_mut()
            .ok_or("math_declaration_artifact_submission_invalid")?
            .shift_remove("id");
        let declaration = schema::artifact_declaration(&raw)
            .ok_or("math_declaration_artifact_submission_invalid")?;
        if declaration.get("kind").is_some() {
            return Err(THEOREM.into());
        }
        let file = required(&declaration, "file")?;
        let n = required(&declaration, "name")?;
        let header = locate(
            self.originals
                .get(file)
                .ok_or("math_declaration_artifact_outside_ownership")?,
            n,
        )?;
        let digest = digest(
            &json!({"file":file,"name":n,"type":declaration["type"],"declarationHash":header}),
        );
        let original = self.state["problem"]["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| {
                t["proofPath"] == file
                    && t["theoremName"]
                        .as_str()
                        .is_some_and(|x| name(x) == name(n))
            });
        let task = json!({"id":format!("declaration-{digest}"),"kind":if original.is_some(){"goal"}else{"lemma"},
            "objective":declaration["description"].as_str().unwrap_or(n),"proofPath":file,
            "theoremName":original.map_or_else(||Value::from(name(n)),|t|t["theoremName"].clone()),
            "type":declaration["type"],"revision":0,"dependsOn":[]});
        if let Some(detail) = type_contract_error(&task) {
            return Err(format!("math_task_type_invalid\n{detail}").into());
        }
        Ok(Input {
            declaration,
            header,
            digest,
            task,
        })
    }
    fn project(&self, item: &Input) -> Result<Value> {
        let problem = &self.state["problem"];
        let task = &item.task;
        let original = if self.snapshot.needs_base(task)? {
            Some(self.git.source(
                self.worktree,
                required(problem, "baseCommit")?,
                &format!(
                    "{}/{}",
                    required(problem, "projectRelative")?,
                    required(task, "proofPath")?
                ),
            )?)
        } else {
            None
        };
        Ok(self.snapshot.project(
            &json!({"task":task,"retained":[],"conditions":[]}),
            original.as_deref(),
        )?)
    }

    fn batch(&self, rows: &[Value]) -> Result<Vec<Value>> {
        self.source_current()?;
        let inputs = rows
            .iter()
            .map(|row| self.input(row))
            .collect::<Result<Vec<_>>>()?;
        let problem = &self.state["problem"];
        let mut projected = self.project(&inputs[0])?;
        let mut names = HashSet::new();
        for other in &inputs {
            if !names.insert(name(required(&other.declaration, "name")?))
                || self.project(other)? != projected
            {
                return Err("math_task_batch_projection_mismatch".into());
            }
        }
        if inputs.len() == 1 {
            projected = projection::compact(
                &problem["declarations"],
                projected.as_object().ok_or(CHANGED)?,
                &inputs[0].task,
                &[],
                &[],
            )?
            .into();
        }
        let expected = inputs
            .iter()
            .map(|input| {
                Ok((
                    required(&input.declaration, "name")?.to_owned(),
                    input.declaration["type"].clone(),
                ))
            })
            .collect::<Result<serde_json::Map<_, _>>>()?;
        let CheckedProjection {
            targets,
            results,
            batch,
            attributions,
        } = self.runner.projection(
            &self.git,
            self.worktree,
            self.commit,
            problem,
            &projected,
            expected.into(),
            "Check declarations",
            true,
            |project| {
                inputs
                    .iter()
                    .map(|input| {
                        let d = &input.declaration;
                        let file = required(d, "file")?;
                        let n = required(d, "name")?;
                        let source = fs::read_to_string(project.join(file))?;
                        if locate(&source, n)? != input.header {
                            return Err(CHANGED.into());
                        }
                        Ok(Target {
                            task: input.task.clone(),
                            file: file.to_owned(),
                            name: n.to_owned(),
                            digest: input.digest.clone(),
                            header: input.header.clone(),
                            source,
                            index: random()?,
                        })
                    })
                    .collect()
            },
        )?;
        self.source_current()?;
        let mut records = Vec::new();
        for (((input, target), result), attribute) in inputs
            .into_iter()
            .zip(targets)
            .zip(results)
            .zip(attributions)
        {
            let mut verification = batch.clone();
            verification["status"] = attribute["status"].clone();
            verification["results"] = json!([&result]);
            if attribute["passed"] != true {
                if attribute["bound"] != true {
                    return Err("math_task_check_identity_changed".into());
                }
                let detail = ["error", "stdoutPreview", "stderrPreview"]
                    .into_iter()
                    .filter_map(|k| result[k].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(format!(
                    "math_declaration_artifact_check_failed:{}:{}",
                    target.name,
                    if detail.is_empty() {
                        required(&verification, "status")?
                    } else {
                        &detail[..detail.floor_char_boundary(detail.len().min(24000))]
                    }
                )
                .into());
            }
            let mut record = json!({"schema":"theorem-os.declaration-artifact.v1","runId":self.state["runId"],"problemReceiptDigest":problem["receiptDigest"],
                "environmentDigest":self.state["environmentDigest"],"declaration":input.declaration,"declarationHash":input.header,
                "declarationDigest":input.digest,"proof":{"commit":self.commit,"sourceDigest":self.source_digest,"passed":true,"verification":verification}});
            if let Some(references) = proof_references(
                &target,
                &result,
                &self.fingerprints,
                self.commit,
                &self.state["environmentDigest"],
            )? {
                record["references"] = references;
            }
            record["id"] = digest(&record).into();
            records.push(knowledge::checked_artifact(&record, self.state)?);
        }
        Ok(records)
    }
}
fn candidate_error(s: &str) -> bool {
    s.starts_with("math_declaration_artifact_check_failed:")
        || matches!(s, MISSING | THEOREM | "math_task_missing_declaration")
}

fn package_cache(project: &Path, trusted_roots: &str) -> Result<Option<PathBuf>> {
    let manifest = project.join("lake-manifest.json");
    io::canonical(&manifest)?;
    if !manifest.try_exists()? {
        return if project.join(".lake/packages").try_exists()? {
            Err(NO_PACKAGES.into())
        } else {
            Ok(None)
        };
    }
    let value: Value = serde_json::from_str(&io::text(&manifest, 16 << 20)?)?;
    let Some(pins) = value["packages"].as_array() else {
        return Err(NO_PACKAGES.into());
    };
    if pins.is_empty() {
        return Ok(None);
    }
    if theoremos_lean::configuration::lakefile(project).is_none() {
        return Err(NO_PACKAGES.into());
    }
    packages::verified_cache(project, project, trusted_roots)
        .map(Some)
        .ok_or_else(|| NO_PACKAGES.into())
}

/// Check cache availability before the CLI installs any continuation state.
pub fn supported_packages(project: &Path, env_file: &Path) -> Result<bool> {
    let local = package_cache(project, "");
    match local {
        Ok(_) => return Ok(true),
        Err(err) if err.to_string() != NO_PACKAGES => return Err(err),
        Err(_) => {}
    }
    io::canonical(env_file)?;
    if !fs::symlink_metadata(env_file).is_ok_and(|stat| stat.mode() & 0o777 == 0o400) {
        return Ok(false);
    }
    let env: Value = serde_json::from_str(&io::text(env_file, usize::MAX)?)?;
    if env["DEEPSCIENTIST_MATH_ENV_FILE"] != json!(env_file) {
        return Ok(false);
    }
    let roots = env["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"]
        .as_str()
        .unwrap_or_default();
    match package_cache(project, roots) {
        Ok(_) => Ok(true),
        Err(err) if err.to_string() == NO_PACKAGES => Ok(false),
        Err(err) => Err(err),
    }
}

pub fn recheck(
    state: &Value,
    directory: &Path,
    commit: &str,
    declarations: &[Value],
    timeout: Option<Duration>,
    held: impl Fn() -> Result<()>,
    mut checkpoint: impl FnMut(&[(Value, Option<String>)]) -> Result<()>,
) -> Result<()> {
    let env_file = directory.join("environment-solver.json");
    io::canonical(&env_file)?;
    if fs::symlink_metadata(&env_file)?.mode() & 0o777 != 0o400 {
        return Err("math_continuation_seed_environment_not_frozen".into());
    }
    let env_bytes = io::text(&env_file, usize::MAX)?;
    let mut env = environment::resolve(
        serde_json::Map::from_iter([("DEEPSCIENTIST_MATH_ENV_FILE".into(), json!(env_file))]),
        env_file.to_str().ok_or("math_path_invalid")?,
        &[std::env::home_dir()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()],
    )?;
    env.remove("DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT");
    env.remove("DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SANDBOX");
    let runtime = Builder::new_current_thread().enable_all().build()?;
    let cancel = execution(&runtime)?;
    let problem = &state["problem"];
    let relative = required(problem, "projectRelative")?;
    let worktree = Path::new(required(state, "worktree")?);
    let project = worktree.join(relative);
    let roots = env
        .get("DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let cache = package_cache(&project, roots)?;
    let _packages = if let Some(cache) = cache.as_ref() {
        held()?;
        let cache_root = format!("/var/tmp/theoremos-proof-environments-{}", unsafe {
            libc::getuid()
        });
        let image = runtime.block_on(theoremos_lean::image::open_bounded(
            project.clone(),
            cache.clone(),
            cache_root.into(),
            json!(env),
            timeout,
            cancel.clone(),
        ))?;
        if package_cache(&project, roots)?.as_ref() != Some(cache) {
            return Err(NO_PACKAGES.into());
        }
        env.insert(
            "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT".into(),
            image.descriptor.to_string().into(),
        );
        held()?;
        Some(image)
    } else {
        None
    };
    // Each compiler reopens this JSON. The archived holder may have exited, so only
    // the descriptor for a mount opened by this import belongs in the projection.
    let projection = tempfile::Builder::new()
        .prefix("theoremos-seed-environment-")
        .suffix(".json")
        .tempfile()?;
    env.insert(
        "DEEPSCIENTIST_MATH_ENV_FILE".into(),
        json!(projection.path()),
    );
    serde_json::to_writer(projection.as_file(), &environment::projected(&env))?;
    let runner = Runner {
        runtime,
        env,
        cache: None,
        cancel,
        timeout,
    };
    let git = Git::new(&std::env::vars().collect())?;
    let originals = super::super::super::checkout::owned(problem)?
        .into_iter()
        .zip(problem["ownedFiles"].as_array().ok_or(CHANGED)?)
        .map(|(path, file)| {
            Ok((
                file.as_str().ok_or(CHANGED)?.to_owned(),
                git.source(worktree, commit, &path)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let source_digest = digest(&json!(
        originals
            .iter()
            .map(|(f, s)| json!([f, crate::recovery::digest(s)]))
            .collect::<Vec<_>>()
    ));
    let mut files = originals
        .iter()
        .filter(|(f, _)| f.ends_with(".lean"))
        .cloned()
        .collect::<Vec<_>>();
    for key in problem["trustedFiles"]
        .as_object()
        .ok_or(CHANGED)?
        .keys()
        .filter(|k| k.ends_with(".lean"))
    {
        if !files.iter().any(|(f, _)| f == key) {
            files.push((
                key.clone(),
                git.source(worktree, commit, &format!("{relative}/{key}"))?,
            ));
        }
    }
    let session = Session {
        state,
        worktree,
        commit,
        runner,
        git,
        snapshot: Snapshot::new(problem.clone(), commit.into(), originals.clone())?,
        source_digest,
        originals: originals.into_iter().collect(),
        fingerprints: fingerprints::Snapshot::new(files),
        config: configuration(&worktree.join(relative))?,
        env_file: &env_file,
        env_bytes,
    };
    let publish = |records: Vec<Value>| -> Result<()> {
        held()?;
        session.source_current()?;
        publish::records(directory, state, records)
    };
    let mut offset = 0;
    while offset < declarations.len() {
        held()?;
        let file = &declarations[offset]["file"];
        let batch = &declarations[offset
            ..offset
                + declarations[offset..]
                    .iter()
                    .take(32)
                    .take_while(|d| &d["file"] == file)
                    .count()];
        if batch.len() > 1 {
            match session.batch(batch) {
                Ok(records) => {
                    publish(records)?;
                    checkpoint(&batch.iter().map(|d| (d.clone(), None)).collect::<Vec<_>>())?;
                    offset += batch.len();
                    continue;
                }
                Err(e)
                    if candidate_error(&e.to_string())
                        || e.to_string() == "math_task_batch_projection_mismatch" => {}
                Err(e) => return Err(e),
            }
        }
        for item in batch {
            held()?;
            let error = match session.batch(std::slice::from_ref(item)) {
                Ok(records) => {
                    publish(records)?;
                    None
                }
                Err(e) if candidate_error(&e.to_string()) => Some(e.to_string()),
                Err(e) => return Err(e),
            };
            held()?;
            session.source_current()?;
            checkpoint(&[(item.clone(), error)])?;
        }
        offset += batch.len();
    }
    Ok(())
}
