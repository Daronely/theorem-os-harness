//! Run explicitly requested advisory queries in a disposable project using the shared Lean verifier.
use super::{discovery, identity, operation, query, reports, source::Snapshot};
use crate::{
    author::frozen,
    catalog::hash,
    io,
    knowledge::{
        self, Result,
        archive::{Locations, arr},
    },
    trim,
};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{OpenOptionsExt, symlink},
    path::Path,
};
use theoremos_lean::{
    configuration::canonical_json,
    environment::Env,
    health::verified_packages,
    sources,
    worker::{self, Cancellation},
};
const CURRENT: &str = "complete-proof-knowledge-collector-v3";

fn write_source(path: &Path, bytes: &[u8]) -> Result<()> {
    io::canonical(path)?;
    knowledge::mkdir(path.parent().ok_or("math_path_invalid")?, true)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|e| e.to_string())
}
fn initial_roots(roots: &[Value], snapshot: &Snapshot) -> Result<Vec<Value>> {
    let mut output = Vec::new();
    for root in roots {
        let mut data = root.clone();
        let entry = snapshot.files.get(
            root["file"]
                .as_str()
                .ok_or("math_knowledge_enrichment_input_invalid")?,
        );
        let declaration = entry.and_then(|s| {
            let source = std::str::from_utf8(&s.bytes).ok()?;
            let locations = Locations::new(source);
            let mut matching = locations
                .entries
                .iter()
                .filter(|e| Some(e.qualified_name.as_str()) == root["name"].as_str());
            let start = matching.next()?;
            matching
                .next()
                .is_none()
                .then(|| hash(&source[start.start..start.end]))
        });
        if let Some(entry) = entry {
            data["sourceDigest"] = entry.digest.clone().into();
        }
        if let Some(digest) = declaration {
            data["declarationDigest"] = digest.into();
            data["status"] = "unavailable".into();
            data["reason"] = "pinned-toolchain-unavailable".into()
        } else {
            data["status"] = "failed".into();
            data["reason"] = "root-declaration-missing-or-ambiguous".into()
        }
        data["artifacts"] = json!([]);
        data["omissions"] = json!([]);
        output.push(data);
    }
    Ok(output)
}
fn mark(roots: &mut [Value], reason: &str) {
    for root in roots.iter_mut().filter(|r| r["status"] != "failed") {
        root["reason"] = reason.into();
    }
}
fn prepare_overrides(project: &Path, manifest: Option<&Value>) -> Result<()> {
    let Some(manifest) = manifest else {
        return Ok(());
    };
    let packages = manifest["packages"]
        .as_array()
        .ok_or("invalid package manifest")?;
    let mut overrides = Vec::new();
    for package in packages {
        let named = package["name"]
            .as_str()
            .ok_or("math_invalid_package_name")?;
        let name = named
            .strip_prefix('«')
            .and_then(|n| n.strip_suffix('»'))
            .filter(|n| !n.is_empty())
            .unwrap_or(named);
        if matches!(name, "" | "." | "..") || name.contains(['/', '\\', '\0']) {
            return Err("math_invalid_package_name".into());
        }
        let mut entry = package.clone();
        entry["type"] = "path".into();
        entry["dir"] = json!(project.join(".lake/packages").join(name));
        overrides.push(entry);
    }
    let path = project.join(".lake/package-overrides.json");
    io::canonical(&path)?;
    knowledge::mkdir(path.parent().unwrap(), true)?;
    OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| {
            writeln!(
                f,
                "{}",
                json!({"schemaVersion":"1.2.0","packages":overrides})
            )
        })
        .map_err(|e| e.to_string())
}
struct Run<'a> {
    source: &'a Snapshot,
    project: &'a Path,
    clone: &'a Path,
    output: &'a Path,
    runtime: &'a Env,
    cancel: Cancellation,
}
impl Run<'_> {
    fn retain(&self, kind: &str, name: &str, content: &str) -> Result<Value> {
        let path = self.output.join(name);
        io::canonical(&path)?;
        frozen(&path, content)?;
        Ok(
            json!({"kind":kind,"path":path.strip_prefix(self.project).unwrap(),"digest":hash(content),"bytes":content.len()}),
        )
    }
    async fn root(&self, root: &mut Value, i: usize, index: usize) -> Result<()> {
        if self.cancel.stopped() {
            root["reason"] = "collection-aborted".into();
            return Ok(());
        }
        let clone = self.clone.to_str().ok_or("math_path_invalid")?;
        let file = root["file"].as_str().unwrap().to_owned();
        sources::validate(clone, std::slice::from_ref(&file))?;
        let modules = sources::graph(clone, &[file])?
            .into_iter()
            .map(|m| json!({"module":m.module,"file":m.file}))
            .collect::<Vec<_>>();
        let query = query(root, &modules, index, CURRENT)?;
        let query_file = query["queryFile"].as_str().unwrap();
        if self.source.files.contains_key(query_file) {
            root["reason"] = "query-source-name-collision".into();
            return Ok(());
        }
        let filename = self.clone.join(query_file);
        let commands = query["source"].as_str().unwrap();
        write_source(&filename, commands.as_bytes())?;
        let result = async {
            let query_artifact = self.retain("query", &format!("{i}-query.lean"), commands)?;
            root["queryDigest"] = query_artifact["digest"].clone();
            root["artifacts"]
                .as_array_mut()
                .unwrap()
                .push(query_artifact);
            let diagnostics = worker::files_with_output_limit(
                self.clone,
                &[query_file.to_owned()],
                self.runtime.clone(),
                None,
                self.cancel.clone(),
                |_| {},
                4_000_000,
            )
            .await?;
            root["artifacts"].as_array_mut().unwrap().push(self.retain(
                "diagnostics",
                &format!("{i}-diagnostics.json"),
                &canonical_json(&diagnostics),
            )?);
            self.source.unchanged(self.project)?;
            for (file, source) in &self.source.files {
                if file != ".lake/package-overrides.json"
                    && io::bytes(&self.clone.join(file), 16 << 20)? != source.bytes
                {
                    return Err("math_knowledge_enrichment_projection_changed".to_owned());
                }
            }
            if diagnostics["exitCode"] != 0
                || diagnostics["timedOut"] == true
                || diagnostics["aborted"] == true
            {
                let unavailable = diagnostics["timedOut"] == true || diagnostics["aborted"] == true;
                root["status"] = if unavailable { "unavailable" } else { "failed" }.into();
                root["reason"] = if diagnostics["timedOut"] == true {
                    "collection-budget-exhausted"
                } else if diagnostics["aborted"] == true {
                    "collection-aborted"
                } else {
                    "lean-collection-failed"
                }
                .into();
                return Ok(());
            }
            let read = |key: &str| -> Result<String> {
                let path = self.clone.join(query[key].as_str().unwrap());
                io::canonical(&path)?;
                String::from_utf8(io::bytes(&path, 16 << 20)?)
                    .map_err(|_| "The encoded data was not valid for encoding utf-8".into())
            };
            let type_text = read("typeOutput")?;
            let full: Value = serde_json::from_str(&type_text).map_err(|e| e.to_string())?;
            if full["name"] != root["name"]
                || full["typeComplete"] != true
                || full["fullType"]
                    .as_str()
                    .is_none_or(|s| trim(s).is_empty() || s.len() > 2_000_000)
                || full["universes"].as_array().is_none_or(|v| {
                    v.len() > 256
                        || v.iter().any(|v| {
                            v.as_str()
                                .is_none_or(|s| s.is_empty() || s.encode_utf16().count() > 1000)
                        })
                })
            {
                return Err("math_knowledge_enrichment_type_export_invalid".into());
            }
            let context_text = read("contextOutput")?;
            let exported: Value = serde_json::from_str(&context_text).map_err(|e| e.to_string())?;
            let context = &exported[0]["context"];
            // The validator cross-checks these declarations against the retained files.
            let mut parsed = root.clone();
            if context.is_object() && context.get("unavailable").is_none() {
                let mut projected = json!({});
                for key in [
                    "type",
                    "constants",
                    "omitted",
                    "references",
                    "bindings",
                    "semantic",
                    "structures",
                ] {
                    if let Some(value) = context.get(key) {
                        projected[key] = value.clone()
                    }
                }
                parsed["statementContext"] = projected;
            }
            let mut omissions = reports::context(&context_text, &parsed, CURRENT)
                .map_err(|_| "math_statement_elaboration_invalid")?;
            let declared = json!({"name":root["name"],"modules":modules});
            let refs = reports::references(
                diagnostics["stdout"].as_str().unwrap_or(""),
                query["referenceMarker"].as_str().unwrap(),
                &declared,
                CURRENT,
            );
            if let Err(reason) = refs {
                omissions.push(json!("proof-and-statement-references-unavailable"));
                omissions.push(json!(format!("proof-and-statement-references:{reason}")));
            }
            let artifacts = [
                self.retain("full-type", &format!("{i}-type.json"), &type_text)?,
                self.retain(
                    "statement-context",
                    &format!("{i}-context.json"),
                    &context_text,
                )?,
            ];
            root["artifacts"].as_array_mut().unwrap().extend(artifacts);
            root["status"] = "collected".into();
            root.as_object_mut().unwrap().shift_remove("reason");
            if let Some(context) = parsed.get("statementContext") {
                root["statementContext"] = context.clone()
            }
            root["fullType"] = full["fullType"].clone();
            root["universes"] = full["universes"].clone();
            if let Ok(refs) = refs {
                root["references"] = refs
            }
            root["omissions"] = Value::Array(omissions);
            Ok(())
        }
        .await;
        let removed = fs::remove_file(&filename);
        if let Err(error) = removed
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error.to_string());
        }
        result
    }
}

async fn collect(request: &Value, host: Env, cancel: Cancellation) -> Result<Value> {
    let project = Path::new(request["projectRoot"].as_str().ok_or("math_path_invalid")?);
    let source = Snapshot::read(project)?;
    let toolchain = source
        .files
        .get("lean-toolchain")
        .and_then(|f| std::str::from_utf8(&f.bytes).ok())
        .map(trim)
        .filter(|s| !s.is_empty());
    let runtime = discovery::resolve(host)?;
    let mut collection = json!({"schema":"theorem-os.lean-knowledge-enrichment.v1","authority":"advisory-lean-process","proofAcceptance":"not-assessed",
        "identity":{"sourceDigest":source.digest,"sources":source.sources,"configuration":source.configuration,"toolchain":toolchain,"tools":[],"collector":identity(CURRENT)?},
        "roots":initial_roots(arr(&request["roots"]),&source)?});
    let Some((runtime, tools)) =
        discovery::tools(project, &collection["identity"]["toolchain"], &runtime).await?
    else {
        return Ok(collection);
    };
    collection["identity"]["tools"] = tools;
    let temporary = tempfile::Builder::new()
        .prefix("lean-knowledge-enrichment-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let clone = fs::canonicalize(temporary.path())
        .map_err(|e| e.to_string())?
        .join("project");
    knowledge::mkdir(&clone, false)?;
    let uuid = fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e| e.to_string())?;
    let output = project.join(".lake/knowledge-enrichment").join(uuid.trim());
    io::canonical(&output)?;
    knowledge::mkdir(&output, true)?;
    for (file, entry) in &source.files {
        write_source(&clone.join(file), &entry.bytes)?;
    }
    source.unchanged(project)?;
    let sealed = verified_packages(project, &runtime)?;
    let packages = sealed
        .as_ref()
        .map_or_else(|| project.join(".lake/packages"), |(root, _)| root.clone());
    let manifest = source
        .files
        .get("lake-manifest.json")
        .map(|f| serde_json::from_slice::<Value>(&f.bytes))
        .transpose()
        .map_err(|e| e.to_string())?;
    // An implicit usable package cache requires a nonempty frozen package list.
    if sealed.is_none()
        && (manifest
            .as_ref()
            .is_some_and(|m| !arr(&m["packages"]).is_empty())
            || packages.exists()
            || ["LEAN_PATH", "LEAN_SYSROOT"].iter().any(|k| {
                runtime
                    .get(*k)
                    .and_then(Value::as_str)
                    .is_some_and(|s| !trim(s).is_empty())
            }))
    {
        mark(
            collection["roots"].as_array_mut().unwrap(),
            "unsealed-dependencies-unavailable",
        );
        return Ok(collection);
    }
    if packages.exists() {
        let linked = fs::canonicalize(packages).map_err(|e| e.to_string())?;
        if !linked.is_dir() {
            return Err("math_lean_packages_not_directory".into());
        }
        knowledge::mkdir(&clone.join(".lake"), true)?;
        symlink(linked, clone.join(".lake/packages")).map_err(|e| e.to_string())?;
    }
    prepare_overrides(&clone, manifest.as_ref())?;
    if let Some((_, identity)) = &sealed {
        if verified_packages(project, &runtime)?
            .as_ref()
            .map(|(_, s)| s)
            != Some(identity)
            || verified_packages(&clone, &runtime)?
                .as_ref()
                .map(|(_, s)| s)
                != Some(identity)
        {
            return Err("math_knowledge_enrichment_environment_changed".into());
        }
        collection["identity"]["sealedEnvironmentIdentity"] = json!(identity);
    }
    let (environment, tool) = worker::diagnostic_identity(&clone, &runtime).await?;
    collection["identity"]["environmentDigest"] = environment.into();
    let projected = Snapshot::read(&clone)?;
    collection["identity"]["executionConfiguration"] = projected.configuration;
    collection["identity"]["executionSourceDigest"] = projected.digest.into();
    let Some(tool) = tool else {
        mark(
            collection["roots"].as_array_mut().unwrap(),
            "actual-tool-identity-unavailable",
        );
        return Ok(collection);
    };
    collection["identity"]["toolIdentity"] = json!(tool);
    let run = Run {
        source: &source,
        project,
        clone: &clone,
        output: &output,
        runtime: &runtime,
        cancel,
    };
    for (i, root) in collection["roots"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        if root["status"] == "failed" {
            continue;
        }
        if let Err(reason) = run
            .root(root, i, request["indices"][i].as_u64().unwrap() as usize)
            .await
        {
            root["status"] = if run.cancel.stopped() {
                "unavailable"
            } else {
                "failed"
            }
            .into();
            root["reason"] = if run.cancel.stopped() {
                "collection-aborted".into()
            } else {
                reason.into()
            };
        }
    }
    source.unchanged(project)?;
    if sealed.is_some() {
        verified_packages(project, &runtime)?;
    }
    if worker::diagnostic_identity(&clone, &runtime)
        .await?
        .1
        .as_deref()
        != Some(&tool)
    {
        return Err("math_knowledge_enrichment_tools_changed".into());
    }
    frozen(
        &output.join("manifest.json"),
        &(canonical_json(&collection) + "\n"),
    )?;
    Ok(collection)
}

pub fn run(options: &Value) -> Result<Value> {
    let accepted = options["acceptedManifest"]
        .as_str()
        .filter(|s| !s.is_empty());
    let submitted = options["submittedManifest"]
        .as_str()
        .filter(|s| !s.is_empty());
    if accepted.is_some() == submitted.is_some() {
        return Err(
            "enrich requires exactly one --accepted-manifest or --submitted-manifest".into(),
        );
    }
    let output = io::resolve(Path::new(
        options["output"]
            .as_str()
            .filter(|s| !trim(s).is_empty())
            .ok_or("--output is required")?,
    ))?;
    if knowledge::exists(&output)? {
        return Err("math_knowledge_output_exists".into());
    }
    let problem = options["problemId"]
        .as_str()
        .filter(|s| !trim(s).is_empty())
        .ok_or("--problem is required")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let mut interrupt =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
                .map_err(|e| e.to_string())?;
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .map_err(|e| e.to_string())?;
        let (stop, rx) = tokio::sync::watch::channel(false);
        let cancel = Cancellation::new(rx);
        let cancel_signal = cancel.clone();
        let signal = async move {
            tokio::select! {_=interrupt.recv()=>(),_=terminate.recv()=>()};
            let _ = stop.send(true);
        };
        let handle = tokio::spawn(signal);
        let request = operation::prepare(
            accepted.or(submitted).unwrap(),
            problem,
            options["retryEnrichment"].as_str(),
        )?;
        let env = std::env::vars()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        let collection = collect(&request, env, cancel).await?;
        tokio::task::yield_now().await;
        if cancel_signal.stopped() {
            return Err("This operation was aborted".into());
        }
        let validated = operation::finish(&request, &collection)?;
        let written = operation::write(output.to_str().ok_or("math_path_invalid")?, &validated)?;
        handle.abort();
        Ok(written)
    })
}
