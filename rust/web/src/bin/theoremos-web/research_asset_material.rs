//! Resolve library drafts from the owner's persisted Lean evidence and source files.
use super::{ReadError, identity, knowledge_reads, proof_explanations, run_observations};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};
use theoremos_lean::{configuration::canonical_json, header};
use theoremos_library::{
    author::{LibraryPack, validate_pack},
    auto::build::{PACK_SCHEMA, import_name},
    lean_task::current_environment,
};

mod selection;
type Result<T> = std::result::Result<T, ReadError>;
const MISSING_RUN: ReadError = ReadError::Http(404, "运行不存在或不属于你。");
const MISSING_SOURCE: ReadError = ReadError::Http(
    404,
    "这个精确版本的源码没有保存，请选择已记录的任务和提交。",
);
const MISSING_CATALOG: ReadError = ReadError::Http(404, "知识目录不存在。");
const BAD_ENVIRONMENT: ReadError =
    ReadError::Http(409, "无法确认该知识来源的固定证明环境，请从原运行发布。");
const SOURCE_CONFLICT: ReadError = ReadError::Http(409, "目录与运行观测的精确源码不一致。");
const NEED_DECLARATION: ReadError = ReadError::Http(400, "发布物需要至少一个具名数学声明。");
const BAD_PACK: ReadError = ReadError::Http(400, "数学库无法完整打包。");

fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    run_observations::items(value, key)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn hex(value: &Value, lengths: &[usize]) -> bool {
    let value = text(value);
    lengths.contains(&value.len())
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn run_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn env_digest(environment: &str) -> Result<&'static str> {
    current_environment(environment)
        .and_then(|value| value["dependencyDigest"].as_str())
        .ok_or(BAD_ENVIRONMENT)
}

fn catalog(dir: &Path, reference: &Value) -> Result<Value> {
    if !hex(reference, &[64]) {
        return Err(MISSING_CATALOG);
    }
    match knowledge_reads::proof_catalog(dir, Some(reference), None) {
        Ok((_, Some(catalog))) => Ok(catalog),
        Ok((_, None)) | Err(ReadError::Http(404, _)) => Err(MISSING_CATALOG),
        Err(error) => Err(error),
    }
}

fn owned_runs(dir: &Path, owner: &str) -> Result<Vec<Value>> {
    let runs = match fs::read_dir(dir.join("runs")) {
        Ok(runs) => runs,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut saved_runs = Vec::new();
    for entry in runs {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name.to_str().filter(|id| run_id(id)) else {
            continue;
        };
        if let Some(saved) = identity::record(&entry.path().join("run.json"))?
            && saved["owner"] == owner
            && saved["run"]["id"] == id
        {
            let mut run = saved["run"].clone();
            if let Some(sequence) = saved["observationSequence"].as_u64()
                && let Some(observation) = identity::record(
                    &entry
                        .path()
                        .join("observations")
                        .join(format!("{sequence}.json")),
                )?
            {
                // Environment lookup needs only the persisted solver run identity.
                run["observation"]["solverRunId"] = observation["solverRunId"].clone();
            }
            saved_runs.push(run);
        }
    }
    saved_runs.sort_by(|a, b| {
        text(&b["createdAt"])
            .cmp(text(&a["createdAt"]))
            .then_with(|| text(&b["id"]).cmp(text(&a["id"])))
    });
    Ok(saved_runs)
}

#[derive(Default)]
struct Material {
    environment: String,
    files: BTreeMap<String, String>,
    roots: Vec<String>,
    origins: HashMap<String, Value>,
    declarations: Vec<Value>,
    run: Option<String>,
    commit: Option<String>,
    source_environment: Option<String>,
    receipts: Vec<Value>,
}

impl Material {
    fn add(&mut self, file: &str, source: &str) -> Result<()> {
        if self.files.get(file).is_some_and(|saved| saved != source) {
            return Err(SOURCE_CONFLICT);
        }
        self.files.insert(file.to_owned(), source.to_owned());
        Ok(())
    }

    fn add_library(&mut self, run: &Value) -> Result<()> {
        for module in items(&run["researchConfiguration"]["libraryPack"], "modules") {
            let file = text(&module["file"]);
            self.add(file, text(&module["source"]))?;
            self.origins
                .insert(file.to_owned(), module["origin"].clone());
        }
        Ok(())
    }

    fn visit<'a>(
        &'a self,
        file: &'a str,
        modules: &HashMap<String, &'a str>,
        closure: &mut HashSet<&'a str>,
    ) -> Result<()> {
        if closure.contains(file) {
            return Ok(());
        }
        let source = self
            .files
            .get(file)
            .ok_or(ReadError::Http(409, "数学成果的源码不完整。"))?;
        closure.insert(file);
        if closure.len() > 256 {
            return Err(BAD_PACK);
        }
        for import in header::header(source).map_err(|_| BAD_PACK)?.imports {
            if let Some(file) = modules.get(&import.name) {
                self.visit(file, modules, closure)?;
            } else if import.name == "Submission" || import.name.starts_with("Submission.") {
                return Err(ReadError::Http(409, "缺少本地依赖。"));
            }
        }
        Ok(())
    }

    fn preview(mut self, scoped: bool) -> Result<Value> {
        if self.roots.is_empty() || self.declarations.is_empty() {
            return Err(NEED_DECLARATION);
        }
        let mut declarations = std::mem::take(&mut self.declarations);
        let dependency = env_digest(&self.environment)?;
        let by_module: HashMap<_, _> = self
            .files
            .keys()
            .map(|file| (import_name(file), file.as_str()))
            .collect();
        let mut closure = HashSet::new();
        for root in &self.roots {
            self.visit(root, &by_module, &mut closure)?;
        }
        let mut closure = closure.into_iter().collect::<Vec<_>>();
        closure.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let sources = Value::Array(
            closure
                .iter()
                .map(|file| json!([file, self.files[*file]]))
                .collect(),
        );
        let identity = identity::digest(&canonical_json(&sources));
        let mapping: HashMap<_, _> = closure
            .iter()
            .enumerate()
            .map(|(index, &file)| {
                let renamed = if file.starts_with("Submission/Library/") {
                    file.to_owned()
                } else {
                    format!(
                        "Submission/Library/Shared_{}/Part{index}.lean",
                        &identity[..20]
                    )
                };
                (file, renamed)
            })
            .collect();
        let source_environment = self
            .source_environment
            .as_deref()
            .or((!scoped).then_some(dependency));
        let fallback_run = format!("knowledge-{}", &identity[..24]);
        let mut modules = Vec::new();
        for file in closure {
            let mut source = self.files[file].clone();
            for import in header::header(&source)
                .map_err(|_| BAD_PACK)?
                .imports
                .into_iter()
                .rev()
            {
                if let Some(renamed) = by_module
                    .get(&import.name)
                    .and_then(|local| mapping.get(local))
                {
                    let span = utf16_span(&source, import.start, import.end).ok_or(BAD_PACK)?;
                    source.replace_range(span, &import_name(renamed));
                }
            }
            let origin = self.origins.get(file).cloned().unwrap_or_else(|| {
                let mut origin = json!({"kind":"run","runId":self.run.as_deref().unwrap_or(&fallback_run),
                    "commit":self.commit.as_deref().unwrap_or(&identity),"file":file});
                if let Some(environment) = source_environment {
                    origin["environmentDigest"] = environment.into();
                }
                origin
            });
            modules.push(json!({"file":mapping[file],"source":source,"origin":origin}));
        }
        for declaration in &mut declarations {
            declaration["file"] = mapping
                .get(text(&declaration["file"]))
                .ok_or(BAD_PACK)?
                .as_str()
                .into();
        }
        let pack = json!({"schema":PACK_SCHEMA,"modules":modules});
        validate(&pack)?;
        let mut result = json!({"pack":pack,"environment":self.environment,"environmentDigest":dependency,"declarations":declarations});
        if !self.receipts.is_empty() {
            result["sourceReceiptRefs"] = self.receipts.into();
        }
        Ok(result)
    }
}

fn utf16_span(text: &str, start: usize, end: usize) -> Option<std::ops::Range<usize>> {
    let mut offset = 0;
    let mut byte_start = None;
    for (byte, character) in text
        .char_indices()
        .chain(std::iter::once((text.len(), '\0')))
    {
        if offset == start {
            byte_start = Some(byte);
        }
        if offset == end {
            return Some(byte_start?..byte);
        }
        offset += character.len_utf16();
    }
    None
}

fn validate(pack: &Value) -> Result<()> {
    let parsed: LibraryPack = serde_json::from_value(pack.clone()).map_err(|_| BAD_PACK)?;
    validate_pack(&parsed).map_err(|_| BAD_PACK)
}

fn context(
    material: &mut Material,
    catalog: &Value,
    entry: &Value,
    strict: bool,
    origin: Option<&Value>,
) -> Result<()> {
    if let Some(files) = catalog["contexts"][text(&entry["contextDigest"])].as_object() {
        for (file, digest) in files {
            if !file.ends_with(".lean") {
                continue;
            }
            let source = catalog["sources"][text(digest)].as_str();
            if let Some(source) = source {
                material.add(file, source)?;
                if let Some(origin) = origin {
                    let mut value = origin.clone();
                    value["file"] = file.as_str().into();
                    material.origins.entry(file.clone()).or_insert(value);
                }
            } else if strict {
                return Err(ReadError::Http(409, "知识源码依赖缺失。"));
            }
        }
    }
    Ok(())
}

fn knowledge(dir: &Path, owner: &str, reference: &Value) -> Result<Material> {
    let catalog = catalog(dir, &reference["catalogDigest"])?;
    let runs = owned_runs(dir, owner)?;
    let mut material = Material::default();
    for id in items(reference, "entryIds") {
        let entry = items(&catalog, "entries")
            .iter()
            .find(|entry| entry["id"] == *id)
            .ok_or(ReadError::Http(404, "所选声明不在此知识目录。"))?;
        let provenance = items(entry, "provenance");
        let ids: HashSet<_> = provenance
            .iter()
            .filter_map(|origin| origin["runId"].as_str())
            .collect();
        let matching = runs.iter().find(|run| {
            [
                &run["id"],
                &run["observation"]["solverRunId"],
                &run["solverAttempt"]["solverRunId"],
            ]
            .iter()
            .filter_map(|value| value.as_str())
            .any(|id| ids.contains(id))
        });
        let environment = matching
            .and_then(|run| run["environment"].as_str())
            .or_else(|| {
                ["standard", "mathlib"].into_iter().find(|id| {
                    env_digest(id).is_ok_and(|digest| entry["environmentDigest"] == digest)
                })
            })
            .ok_or(BAD_ENVIRONMENT)?;
        if !material.environment.is_empty() && material.environment != environment {
            return Err(ReadError::Http(409, "不能合并不同环境的数学成果。"));
        }
        material.environment = environment.to_owned();
        let origin = provenance
            .iter()
            .find(|origin| origin.get("sourceCommit").is_some())
            .or(provenance.first())
            .filter(|origin| hex(&origin["sourceCommit"], &[40, 64]))
            .ok_or(ReadError::Http(
                409,
                "知识来源缺少精确源码提交，请从完整运行快照发布。",
            ))?;
        let context_digest = text(&entry["contextDigest"]);
        let fallback_run = format!("knowledge-{}", context_digest.get(..24).ok_or(BAD_PACK)?);
        let file = text(&entry["file"]);
        let origin = json!({"kind":"run","runId":origin["runId"].as_str().unwrap_or(&fallback_run),
            "commit":origin["sourceCommit"],"file":file,"environmentDigest":env_digest(environment)?});
        context(&mut material, &catalog, entry, true, Some(&origin))?;
        material.origins.insert(file.to_owned(), origin);
        material.roots.push(file.to_owned());
        material
            .declarations
            .push(json!({"name":entry["name"],"type":entry["type"],"file":file}));
    }
    Ok(material)
}

fn short_name(value: &str) -> String {
    value
        .chars()
        .scan(0, |units, c| {
            *units += c.len_utf16();
            (*units <= 120).then_some(c)
        })
        .collect()
}

fn observation(dir: &Path, saved: &Value) -> Result<Option<Value>> {
    if let Some(sequence) = saved["observationSequence"].as_u64()
        && let Some(frame) =
            identity::record(&dir.join("observations").join(format!("{sequence}.json")))?
    {
        return Ok(Some(frame));
    }
    Ok(saved["run"]
        .get("observation")
        .cloned()
        .filter(Value::is_object))
}

fn full_evidence(run: &Value, observed: Option<&Value>) -> Result<Value> {
    let result = &run["result"];
    let report = &result["report"];
    if run["status"] != "completed"
        || result["status"] != "evaluated_passed"
        || report["status"] != "evaluated_passed"
    {
        return Err(ReadError::Http(
            409,
            "此运行尚未通过完整原题验收，不能保存为完整证明。",
        ));
    }
    let commit = &report["solution_commit"];
    let proof = text(&result["proof"]);
    if !hex(commit, &[40, 64]) || proof.trim().is_empty() {
        return Err(ReadError::Http(
            409,
            "最终证明或精确源码提交没有完整保存，无法确定成果来源。",
        ));
    }
    let evaluator = &report["evaluator"];
    let check = &evaluator["verification"];
    let batch = &check["verification"];
    let rows = items(batch, "results");
    if evaluator["status"] != "passed"
        || evaluator["method"] != "host-lean-kernel-all-targets"
        || check["passed"] != true
        || check["commit"] != *commit
        || !hex(&check["sourceDigest"], &[64])
        || batch["schema"] != "deepscientist.mathematics.verification-batch/v1"
        || batch["status"] != "kernel_verified"
        || batch["targetCommit"] != *commit
        || rows.is_empty()
        || rows.iter().any(|row| {
            row["status"] != "kernel_verified"
                || row["targetCommit"] != *commit
                || row["claim"] != "statement"
                || !row["theoremName"].is_string()
                || !row["proofPath"].is_string()
                || text(&row["receiptId"]).is_empty()
        })
    {
        return Err(ReadError::Http(
            409,
            "完整原题的验收回执不完整或与源码提交不一致，无法固定这个成果。",
        ));
    }
    if let Some(observed) = observed {
        let problem = &observed["inspection"]["problem"];
        let targets = items(problem, "targets");
        if report["runId"] != observed["solverRunId"]
            || report["problemId"] != problem["id"]
            || (!targets.is_empty()
                && (rows.len() != targets.len()
                    || targets.iter().zip(rows).any(|(target, row)| {
                        row["theoremName"] != target["theoremName"]
                            || row["proofPath"] != target["proofPath"]
                            || (!text(&target["declarationHash"]).is_empty()
                                && row["sourceDeclarationHash"] != target["declarationHash"])
                    })))
        {
            return Err(ReadError::Http(
                409,
                "验收回执对应的原题与当前运行记录不一致。",
            ));
        }
    }
    let declarations = selection::theorems(proof, "Submission.lean");
    if declarations.is_empty()
        || rows
            .iter()
            .any(|row| !declarations.iter().any(|d| d["name"] == row["theoremName"]))
    {
        return Err(ReadError::Http(
            409,
            "最终证明中没有保存验收回执所指向的全部定理。",
        ));
    }
    let mut evidence = json!({"scope":"original-proof","commit":commit,"file":"Submission.lean",
        "sourceDigest":check["sourceDigest"],"proofDigest":identity::digest(proof), "declarations":declarations,
        "checkRefs":rows.iter().map(|row| &row["receiptId"]).collect::<Vec<_>>()});
    if let Some(observation) = observed {
        let digest = &observation["inspection"]["configuration"]["environmentDigest"];
        if hex(digest, &[64]) {
            evidence["environmentDigest"] = digest.clone();
        }
    }
    if hex(&report["environment"]["dependencyDigest"], &[64]) {
        evidence["dependencyDigest"] = report["environment"]["dependencyDigest"].clone();
    }
    Ok(evidence)
}

fn run_directory(data: &Path, owner: &str, id: &str) -> Result<(Value, PathBuf)> {
    if !run_id(id) {
        return Err(MISSING_RUN);
    }
    let owner = identity::digest(owner);
    let saved = match proof_explanations::owned_run(data, &owner, id) {
        Err(ReadError::Http(404, _)) => return Err(MISSING_RUN),
        result => result?,
    };
    Ok((saved, data.join("owners").join(owner).join("runs").join(id)))
}

fn frames(dir: &Path) -> Result<Vec<Value>> {
    let mut frames = run_observations::observations(dir, None)?;
    frames.reverse();
    Ok(frames)
}

fn sources(frames: &[Value]) -> impl Iterator<Item = &Value> {
    frames.iter().flat_map(|frame| items(frame, "sources"))
}

fn task_in<'a>(frame: &'a Value, saved: &Value) -> Option<&'a Value> {
    items(&frame["inspection"], "tasks")
        .iter()
        .chain(items(frame, "history"))
        .find(|task| task["id"] == saved["taskId"] && task["version"] == saved["taskVersion"])
}

fn exact_source(source: &Value, saved: &Value) -> bool {
    ["taskId", "taskVersion", "commit"]
        .iter()
        .all(|key| source[key] == saved[key])
}

fn evidence_task<'a>(frames: &'a [Value], saved: &Value) -> Option<&'a Value> {
    frames.iter().find_map(|frame| {
        if items(frame, "sources").iter().any(|source| {
            exact_source(source, saved)
                && source["sourceDigest"] == saved["sourceDigest"]
                && source["environmentDigest"] == saved["environmentDigest"]
        }) {
            task_in(frame, saved)
        } else {
            None
        }
    })
}

fn task_evidence(run: &Value, frames: &[Value], saved: &Value) -> Result<Value> {
    if !hex(&saved["environmentDigest"], &[64]) || !hex(&saved["sourceDigest"], &[64]) {
        return Err(ReadError::Http(
            409,
            "任务源码的证明环境记录不完整或不一致。",
        ));
    }
    let theorem = evidence_task(frames, saved)
        .and_then(|task| task["theorem"].as_str())
        .ok_or(ReadError::Http(409, "这个任务版本缺少精确的数学声明记录。"))?;
    let mut seen = HashSet::new();
    let check_refs: Vec<_> = frames
        .iter()
        .flat_map(|frame| items(frame, "checks"))
        .filter_map(|receipt| {
            let record = &receipt["record"];
            let verification = &record["verification"];
            let references = &record["references"];
            let checked_commit = &verification["targetCommit"];
            let bound = if references.is_object() {
                references["sourceCommit"] == saved["commit"]
                    && references["environmentDigest"] == saved["environmentDigest"]
                    && references["root"]["file"] == saved["file"]
                    && references["root"]["name"] == theorem
                    && references["scope"] != "statement"
            } else {
                *checked_commit == saved["commit"]
            };
            let id = receipt["id"].as_str()?;
            (exact_source(receipt, saved)
                && receipt["sourceDigest"] == saved["sourceDigest"]
                && receipt["environmentDigest"] == saved["environmentDigest"]
                && record["passed"] == true
                && record["status"] == "kernel_verified"
                && record["theoremName"] == theorem
                && record["proofPath"] == saved["file"]
                && record
                    .get("conditions")
                    .is_none_or(|conditions| conditions.as_array().is_some_and(Vec::is_empty))
                && verification["schema"] == "deepscientist.mathematics.verification-batch/v1"
                && verification["status"] == "kernel_verified"
                && hex(checked_commit, &[40, 64])
                && record["targetCommit"] == *checked_commit
                && ["statementHash", "leanStatementHash"].iter().all(|key| {
                    record
                        .get(key)
                        .is_none_or(|hash| *hash == saved["taskVersion"])
                })
                && bound
                && seen.insert(id))
            .then_some(id)
        })
        .collect();
    if check_refs.is_empty() {
        return Err(ReadError::Http(
            409,
            "这个精确任务版本没有无条件通过的 Lean 检查回执。",
        ));
    }
    let selected = selection::select(text(&saved["source"]), theorem).ok_or(ReadError::Http(
        409,
        "无法从该任务源码中确定可保存的数学声明。",
    ))?;
    let mut evidence = json!({"scope":"task","commit":saved["commit"],"taskVersion":saved["taskVersion"],"file":saved["file"],
        "sourceDigest":saved["sourceDigest"],"environmentDigest":saved["environmentDigest"],"checkRefs":check_refs,
        "declarations":selection::theorems(&selected, text(&saved["file"]))});
    let dependency = &run["result"]["report"]["environment"]["dependencyDigest"];
    if hex(dependency, &[64]) {
        evidence["dependencyDigest"] = dependency.clone();
    }
    Ok(evidence)
}

struct RunSelection<'a> {
    id: &'a str,
    task: Option<&'a str>,
    version: Option<&'a str>,
    commit: Option<&'a str>,
}

impl RunSelection<'_> {
    fn matches(&self, source: &Value) -> bool {
        self.task.is_none_or(|task| source["taskId"] == task)
            && self
                .version
                .is_none_or(|version| source["taskVersion"] == version)
            && self.commit.is_none_or(|commit| source["commit"] == commit)
    }
}

pub(super) fn from_run(
    data: &Path,
    owner: &str,
    id: &str,
    task: Option<&str>,
    version: Option<&str>,
    commit: Option<&str>,
) -> Result<Value> {
    let (saved, dir) = run_directory(data, owner, id)?;
    let run = &saved["run"];
    let (name, description, source, evidence) = if let Some(task) = task {
        if !commit.is_some_and(|commit| hex(&Value::from(commit), &[40, 64])) {
            return Err(ReadError::Http(400, "保存任务成果需要精确的完整源码提交。"));
        }
        let frames = frames(&dir)?;
        let selection = RunSelection {
            id,
            task: Some(task),
            version,
            commit,
        };
        let mut matches = sources(&frames).filter(|source| selection.matches(source));
        let selected = matches.next().ok_or(ReadError::Http(
            404,
            "这个任务版本的源码没有保存，不能从其他版本替代。",
        ))?;
        if version.is_none()
            && matches.any(|source| source["taskVersion"] != selected["taskVersion"])
        {
            return Err(ReadError::Http(
                409,
                "同一提交包含多个任务版本，请明确选择要保存的任务版本。",
            ));
        }
        let evidence = task_evidence(run, &frames, selected)?;
        let name = evidence_task(&frames, selected)
            .and_then(|task| task["theorem"].as_str())
            .unwrap_or(task);
        (
            short_name(name),
            "已通过 Lean 检查的任务成果；不代表完整原题已经验收。",
            json!({"kind":"run","runId":id,"taskId":selected["taskId"],"taskVersion":selected["taskVersion"],"commit":selected["commit"],"scope":"checked-task"}),
            evidence,
        )
    } else {
        if version.is_some() {
            return Err(ReadError::Http(400, "任务版本需要对应的任务 ID。"));
        }
        let evidence = full_evidence(run, observation(&dir, &saved)?.as_ref())?;
        if commit.is_some_and(|commit| evidence["commit"] != commit) {
            return Err(ReadError::Http(409, "所选提交与完整原题的验收提交不一致。"));
        }
        (
            short_name(text(&run["title"])),
            "完整原题已通过独立 Lean 验收。来源与验收回执随成果保留。",
            json!({"kind":"run","runId":id,"scope":"original-proof","commit":evidence["commit"],"proofDigest":evidence["proofDigest"]}),
            evidence,
        )
    };
    Ok(
        json!({"name":name,"description":description,"source":source,"environment":run["environment"],"evidence":evidence}),
    )
}

fn run(data: &Path, owner: &str, reference: &Value) -> Result<Material> {
    let request = RunSelection {
        id: text(&reference["runId"]),
        task: reference["taskId"].as_str(),
        version: reference["taskVersion"].as_str(),
        commit: reference["commit"].as_str(),
    };
    let (saved, dir) = run_directory(data, owner, request.id)?;
    let run = &saved["run"];
    let mut material = Material {
        environment: text(&run["environment"]).to_owned(),
        run: Some(request.id.to_owned()),
        ..Material::default()
    };
    if reference["scope"] == "original-proof" {
        let evidence = full_evidence(run, observation(&dir, &saved)?.as_ref())?;
        if request.task.is_some()
            || request.version.is_some()
            || reference["commit"] != evidence["commit"]
            || reference["proofDigest"] != evidence["proofDigest"]
        {
            return Err(ReadError::Http(
                409,
                "保存的完整证明身份与最终验收结果不一致，请重新从结果页保存。",
            ));
        }
        material.commit = evidence["commit"].as_str().map(str::to_owned);
        material.source_environment = evidence["environmentDigest"].as_str().map(str::to_owned);
        material.receipts = items(&evidence, "checkRefs").to_vec();
        material.declarations = items(&evidence, "declarations").to_vec();
        material.add("Submission.lean", text(&run["result"]["proof"]))?;
        material.roots.push("Submission.lean".to_owned());
        material.add_library(run)?;
        return Ok(material);
    }
    let frames = frames(&dir)?;
    let selected = sources(&frames)
        .find(|source| request.matches(source))
        .ok_or(MISSING_SOURCE)?;
    if reference["scope"] == "checked-task" {
        if request.task.is_none()
            || request.version.is_none()
            || !hex(&reference["commit"], &[40, 64])
        {
            return Err(ReadError::Http(400, "任务成果需要固定任务版本与源码提交。"));
        }
        material.receipts = items(&task_evidence(run, &frames, selected)?, "checkRefs").to_vec();
    }
    let commit = &selected["commit"];
    let file = text(&selected["file"]);
    material.commit = hex(commit, &[40, 64]).then(|| text(commit).to_owned());
    material.source_environment = selected["environmentDigest"].as_str().map(str::to_owned);
    if let Some(catalog_digest) = run.get("knowledgeCatalogDigest") {
        let owner_dir = data.join("owners").join(identity::digest(owner));
        match catalog(&owner_dir, catalog_digest) {
            Ok(catalog) => {
                if let Some(entry) = items(&catalog, "entries").iter().find(|entry| {
                    entry["file"] == file
                        && items(entry, "provenance").iter().any(|origin| {
                            origin["sourceCommit"] == *commit
                                && request.task.is_none_or(|task| origin["taskId"] == task)
                        })
                }) {
                    context(&mut material, &catalog, entry, false, None)?;
                }
            }
            Err(ReadError::Http(404, _)) => (),
            Err(error) => return Err(error),
        }
    }
    for source in sources(&frames).filter(|source| source["commit"] == *commit) {
        material.add(text(&source["file"]), text(&source["source"]))?;
        for dependency in items(source, "dependencySources") {
            material.add(text(&dependency["file"]), text(&dependency["source"]))?;
        }
    }
    material.add_library(run)?;
    let source = material.files.get_mut(file).ok_or(MISSING_SOURCE)?;
    if request.task.is_some() {
        let snapshot = frames.iter().find_map(|frame| {
            items(frame, "sources")
                .iter()
                .any(|source| exact_source(source, selected) && source["file"] == selected["file"])
                .then(|| task_in(frame, selected).map(|task| (frame, task)))
                .flatten()
        });
        let planned = snapshot.and_then(|(frame, task)| {
            items(&frame["inspection"], "tasks")
                .iter()
                .any(|active| {
                    active["id"] == task["id"] && active["version"] == selected["taskVersion"]
                })
                .then(|| {
                    items(&frame["plan"], "tasks")
                        .iter()
                        .find(|planned| planned["id"] == task["id"])
                })
                .flatten()
        });
        let unresolved = ReadError::Http(
            409,
            "无法确认这个任务版本的精确数学声明，请选择有完整任务记录的来源。",
        );
        if planned
            .and_then(|task| task["proofPath"].as_str())
            .is_some_and(|path| path != file)
        {
            return Err(unresolved);
        }
        let available = selection::theorems(source, file);
        let name = snapshot
            .and_then(|(_, task)| task["theorem"].as_str())
            .or_else(|| planned.and_then(|task| task["theoremName"].as_str()))
            .or_else(|| (available.len() == 1).then(|| text(&available[0]["name"])))
            .ok_or(unresolved)?;
        *source = selection::select(source, name).ok_or(ReadError::Http(
            409,
            "无法唯一确定所选任务的数学声明，请核对任务版本与 Lean 名称。",
        ))?;
    }
    material.declarations = selection::theorems(source, file);
    material.roots.push(file.to_owned());
    Ok(material)
}

pub(super) fn resolve(data: &Path, owner: &str, snapshot: &Value) -> Result<Value> {
    let reference = &snapshot["draft"]["source"];
    let inherited = &snapshot["forkMathematics"];
    if inherited.is_object() && canonical_json(&inherited["source"]) == canonical_json(reference) {
        validate(&inherited["pack"])?;
        let mut result = json!({"pack":inherited["pack"],"environment":inherited["environment"],
            "environmentDigest":inherited["environmentDigest"],"declarations":inherited["declarations"]});
        if !items(inherited, "sourceReceiptRefs").is_empty() {
            result["sourceReceiptRefs"] = inherited["sourceReceiptRefs"].clone();
        }
        return Ok(result);
    }
    match reference["kind"].as_str() {
        Some("run") => run(data, owner, reference)?.preview(reference.get("scope").is_some()),
        Some("knowledge") => knowledge(
            &data.join("owners").join(identity::digest(owner)),
            owner,
            reference,
        )?
        .preview(false),
        _ => Err(ReadError::Http(400, "资产请求格式无效。")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_file::write_record;

    #[test]
    fn accepted_run_material_keeps_only_the_bound_proof_and_its_imports() {
        let data = tempfile::tempdir().unwrap();
        let owner = "account:asset-owner";
        let id = "fixture-proof";
        let dir = data
            .path()
            .join("owners")
            .join(identity::digest(owner))
            .join("runs")
            .join(id);
        let commit = "a".repeat(40);
        let source_digest = "b".repeat(64);
        let proof = "/- 数学 -/\nimport Submission.Library.Shared.Helper\n\ntheorem fixture : True := helper\n";
        let library = |file, source| json!({"file":file,"source":source,"origin":{"kind":"upstream","repository":"fixture","commit":commit,"file":file}});
        let run = json!({"id":id,"title":"Proof fixture","status":"completed","environment":"standard",
        "result":{"status":"evaluated_passed","proof":proof,"report":{
            "status":"evaluated_passed","solution_commit":commit,
            "evaluator":{"status":"passed","method":"host-lean-kernel-all-targets","verification":{
                "passed":true,"commit":commit,"sourceDigest":source_digest,
                "verification":{"schema":"deepscientist.mathematics.verification-batch/v1",
                    "status":"kernel_verified","targetCommit":commit,
                    "results":[{"status":"kernel_verified","targetCommit":commit,"claim":"statement",
                        "theoremName":"fixture","proofPath":"Submission.lean","receiptId":"receipt"}]}
            }}
        }},
        "researchConfiguration":{"libraryPack":{"schema":PACK_SCHEMA,"modules":[
            library("Submission/Library/Shared/Helper.lean","theorem helper : True := by trivial\n"),
            library("Submission/Library/Shared/Private.lean","theorem unrelated : True := by trivial\n")
        ]}}});
        write_record(&dir.join("run.json"), &json!({"owner":owner,"run":run})).unwrap();

        let prefill = from_run(data.path(), owner, id, None, None, None).unwrap();
        let draft = |reference: &Value| json!({"draft":{"source":reference}});
        let snapshot = draft(&prefill["source"]);
        let result = resolve(data.path(), owner, &snapshot).unwrap();
        let modules = items(&result["pack"], "modules");
        assert_eq!(modules.len(), 2);
        assert_eq!(modules[0]["source"], proof);
        assert_eq!(modules[0]["origin"]["commit"], commit);
        assert_eq!(modules[1]["file"], "Submission/Library/Shared/Helper.lean");
        assert_eq!(result["declarations"][0]["file"], modules[0]["file"]);
        assert_eq!(result["sourceReceiptRefs"], json!(["receipt"]));
        assert!(matches!(
            resolve(data.path(), "account:another", &snapshot),
            Err(ReadError::Http(404, _))
        ));
        let mut replaced = snapshot;
        replaced["draft"]["source"]["proofDigest"] = "f".repeat(64).into();
        assert!(matches!(
            resolve(data.path(), owner, &replaced),
            Err(ReadError::Http(409, _))
        ));
    }
}
