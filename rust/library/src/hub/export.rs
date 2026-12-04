//! Export a finished run using the S1 receipt, independent evaluator result, and Git object trees.
use super::{
    Files, Result, archive, check, manifest, path_name,
    sources::{self, Sources, declaration_hash, items, oid, sha, string, truthy},
    text,
};
use crate::{catalog, io};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{DirBuilder, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};
use theoremos_lean::{
    configuration::{FILES, canonical_json},
    header::header,
};

fn validate_metadata(v: &mut Value) -> Result<()> {
    let object = v
        .as_object_mut()
        .ok_or("huggingmath_bundle_invalid_metadata")?;
    check(
        object.keys().all(|k| {
            [
                "attribution",
                "title",
                "language",
                "provider",
                "external_id",
                "sources",
                "rights",
            ]
            .contains(&k.as_str())
        }),
        "invalid_metadata",
    )?;
    for key in ["attribution", "title", "sources"] {
        if key == "attribution" || object.contains_key(key) {
            let value = object
                .get(key)
                .and_then(Value::as_str)
                .map(crate::trim)
                .filter(|s| !s.is_empty())
                .ok_or("huggingmath_bundle_invalid_metadata")?;
            object.insert(key.into(), value.into());
        }
    }
    check(
        object.get("language").is_none_or(Value::is_string)
            && object
                .get("provider")
                .is_none_or(|v| manifest::PROVIDER.is_match(string(v)))
            && object
                .get("external_id")
                .is_none_or(|v| manifest::EXTERNAL.is_match(string(v))),
        "invalid_metadata",
    )?;
    if let Some(rights) = object.get("rights") {
        let rights = rights
            .as_object()
            .ok_or("huggingmath_bundle_invalid_rights")?;
        for right in rights.values() {
            check(
                right.as_object().is_some_and(|m| m.len() == 3)
                    && matches!(
                        string(&right["status"]),
                        "declared" | "restricted" | "unknown"
                    )
                    && right["license"].is_string()
                    && right["notice"].is_string()
                    && (right["status"] != "declared"
                        || !crate::trim(string(&right["license"])).is_empty()),
                "invalid_rights",
            )?
        }
    }
    Ok(())
}
fn ready(state: &Value, result: &Value, state_file: &Path) -> Result<()> {
    check(
        state["phase"] == "finished"
            && [
                "writerStopUnconfirmed",
                "pendingResearchFreeze",
                "pendingProofCheck",
                "pendingDeclarationCheck",
            ]
            .iter()
            .all(|k| !truthy(&state[k]))
            && items(&state["workers"])
                .iter()
                .all(|w| !truthy(&w["writerStopUnconfirmed"])),
        "run_not_finished",
    )?;
    let bound = result["stateFile"]
        .as_str()
        .and_then(|s| io::absolute(Path::new(s)).ok());
    check(
        result["schema"] == "deepscientist.math.run.v2"
            && result["status"] == "evaluated_passed"
            && (!truthy(&result["run_outcome"]) || result["run_outcome"] == "evaluated_passed")
            && result["runId"] == state["runId"]
            && result["problemId"] == state["problem"]["contract"]["problemId"]
            && bound.as_deref() == Some(state_file)
            && result["solver_ready_receipt_valid"] == true
            && result["completion_signal_valid"] == true
            && oid(&result["solution_commit"]),
        "result_identity_or_acceptance",
    )
}
fn evaluate(state: &Value, result: &Value, sources: &Sources) -> Result<()> {
    let p = &state["problem"];
    let commit = &result["solution_commit"];
    sources::verify(&state["check"], p, commit, sources)?;
    let ev = &result["evaluator"];
    check(ev["status"] == "passed", "s3_not_passed")?;
    match string(&ev["method"]) {
        "host-lean-kernel-all-targets" => sources::verify(&ev["verification"], p, commit, sources),
        "official-comparator" => check(
            ev["official"] == true && ev["comparison"]["status"] == "official_verified",
            "s3_comparator_mismatch",
        ),
        "external-command" => {
            let cmd = &ev["result"];
            check(
                cmd["started"] == true
                    && cmd["exitCode"] == 0
                    && ["signal", "timedOut", "aborted"]
                        .iter()
                        .all(|k| !truthy(&cmd[k])),
                "s3_command_mismatch",
            )
        }
        _ => Err("huggingmath_bundle_unsupported_evaluator".into()),
    }
}
struct Bundle {
    files: Files,
    entries: Vec<Value>,
}
impl Bundle {
    fn add(&mut self, name: impl Into<String>, bytes: &[u8], role: &str) -> Result<String> {
        let name = name.into();
        path_name(&name)?;
        check(
            !self.files.contains_key(&name) && bytes.len() <= 4 << 20,
            "duplicate_or_large_file",
        )?;
        text(bytes)?;
        self.entries
            .push(json!({"path":name,"sha256":sha(bytes),"bytes":bytes.len(),"role":role}));
        self.files.insert(name.clone(), bytes.to_vec());
        Ok(name)
    }
    fn json(&mut self, name: impl Into<String>, v: &Value, role: &str) -> Result<()> {
        self.add(name, canonical_json(v).as_bytes(), role).map(drop)
    }
}
const WARN_ENV: &str = "Environment dependency closure and replay have not been independently established; environment.complete is false.";
const WARN_HUB: &str = "External acceptance is historical source evidence. Hub imports the proof as not_run; fresh consumer checks are required.";
fn warnings(sources: &Sources) -> Result<Vec<String>> {
    let mut warnings = vec![WARN_ENV.to_owned(), WARN_HUB.to_owned()];
    let modules = sources
        .names
        .iter()
        .filter_map(|f| f.strip_suffix(".lean").map(|name| name.replace('/', ".")))
        .collect::<HashSet<_>>();
    for file in &sources.names {
        if !file.ends_with(".lean") {
            continue;
        }
        for import in header(text(&sources.proof[file])?)?.imports {
            let name = import.name;
            if !modules.contains(&name)
                && !matches!(
                    name.split('.').next(),
                    Some(
                        "Init"
                            | "Lean"
                            | "Lake"
                            | "Std"
                            | "Mathlib"
                            | "Batteries"
                            | "Aesop"
                            | "Qq"
                            | "ProofWidgets"
                            | "Plausible"
                            | "ImportGraph"
                    )
                )
            {
                warnings.push(format!("Import {name} in {file} is outside the exported local source set; no complete environment claim is made."))
            }
        }
    }
    Ok(warnings)
}
fn artifacts(bundle: &mut Bundle, state: &Value, path: &Path, ids: &[String]) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    check(
        ids.iter().collect::<HashSet<_>>().len() == ids.len(),
        "duplicate_declaration_selection",
    )?;
    let records = crate::knowledge::selected_records(
        path.parent().ok_or("state file has no parent")?,
        state,
    )?;
    let index = records
        .iter()
        .map(|v| (string(&v["id"]), v))
        .collect::<HashMap<_, _>>();
    for id in ids {
        let record = index
            .get(id.as_str())
            .ok_or_else(|| format!("huggingmath_bundle_declaration_not_found:{id}"))?;
        bundle.json(
            format!("provenance/declarations/{id}.json"),
            record,
            "provenance",
        )?
    }
    Ok(())
}
fn create_bundle(
    state: &Value,
    result: &Value,
    raw: &[u8],
    metadata: &Value,
    sources: &Sources,
    state_file: &Path,
    ids: &[String],
) -> Result<Bundle> {
    let p = &state["problem"];
    let contract = &p["contract"];
    let commit = &result["solution_commit"];
    let id = &contract["problemId"];
    let mut groups: Vec<(&str, Vec<&str>)> = vec![];
    for target in items(&p["targets"]) {
        check(
            declaration_hash(&sources.base, target).is_some_and(|h| target["declarationHash"] == h),
            "original_target_changed",
        )?;
        let file = string(&target["proofPath"]);
        let name = string(&target["theoremName"]);
        if let Some((_, names)) = groups.iter_mut().find(|(f, _)| *f == file) {
            names.push(name)
        } else {
            groups.push((file, vec![name]))
        }
    }
    check((1..=8).contains(&groups.len()), "object_limit")?;
    let mut bundle = Bundle {
        files: Files::new(),
        entries: vec![],
    };
    bundle.add(
        "statement/original.md",
        string(&contract["informalStatement"]).as_bytes(),
        "statement",
    )?;
    let mut base_support = Vec::new();
    let mut proof_support = Vec::new();
    let mut mappings = Vec::new();
    for name in &sources.names {
        if FILES.contains(&name.as_str()) {
            continue;
        }
        let original = bundle.add(
            format!("support/original/{name}"),
            &sources.base[name],
            "support",
        )?;
        let proof = bundle.add(
            format!("support/proof/{name}"),
            &sources.proof[name],
            "support",
        )?;
        mappings.push(json!({"source":name,"original":original,"proof":proof}));
        base_support.push(original);
        proof_support.push(proof)
    }
    let mut configs = Vec::new();
    for (name, data) in &sources.configuration {
        configs.push(bundle.add(
            format!(
                    "environment/{}",
                    name.strip_prefix(".lake/")
                        .map(|rest| format!("_lake/{rest}"))
                        .unwrap_or_else(|| name.clone())
                ),
            data,
            "environment",
        )?)
    }
    check(
        configs.iter().any(|n| n.ends_with("/lean-toolchain"))
            && configs
                .iter()
                .any(|n| n.ends_with("/lakefile.toml") || n.ends_with("/lakefile.lean")),
        "environment_configuration_missing",
    )?;
    bundle.add("evidence/run-result.json", raw, "external_verification")?;
    bundle.json(
        "evidence/source-check.json",
        &state["check"],
        "external_verification",
    )?;
    artifacts(&mut bundle, state, state_file, ids)?;
    bundle.json("provenance/run.json",&json!({"schema":"theorem-os.huggingmath-export.v1","runId":state["runId"],"problem":contract,"problemReceiptDigest":p["receiptDigest"],"environmentDigest":state["environmentDigest"],"taskDigest":state["taskDigest"],"buildDigest":state["buildDigest"],"evaluatorDigest":state["evaluatorDigest"],"baseCommit":p["baseCommit"],"sourceCommit":commit,"sourceDigest":sources.digest,"checkedCommit":state["check"]["verification"]["targetCommit"],"targets":p["targets"],"ownedFiles":p["ownedFiles"],"trustedFiles":p["trustedFiles"],"frozenFiles":p.get("frozenFiles").cloned().unwrap_or(json!({})),"libraryBinding":p["libraryBinding"],"sourceFiles":mappings,"selectedDeclarationIds":ids,"historicalConsumerCheckRequired":true,"hubVerificationState":"not_run"}),"provenance")?;
    let mut formalizations = Vec::new();
    let mut proofs = Vec::new();
    let mut evidence = Vec::new();
    for (i, (file, targets)) in groups.into_iter().enumerate() {
        let key = format!("target-{}", i + 1);
        let original = bundle.add(
            format!("formalizations/{file}"),
            &sources.base[file],
            "formalization",
        )?;
        let proof = bundle.add(format!("proofs/{file}"), &sources.proof[file], "proof")?;
        formalizations.push(json!({"key":key,"entry":original,"targets":targets,"context":base_support,"note":"Original source at the frozen base commit; every original target in this file is retained."}));
        proofs.push(json!({"key":key,"formalization":key,"entry":proof,"support":proof_support,"summary":"TheoremOS independently evaluated original targets; the retained receipt is external source evidence.","attribution":metadata["attribution"]}));
        evidence.push(json!({"file":"evidence/run-result.json","proof":key,"reported_status":"evaluated_passed","binds":{"proof_sha256":sha(&sources.proof[file]),"targets":targets},"note":"Historical S3 evaluation and source receipt; Hub verification remains not_run."}));
    }
    let overrides = metadata["rights"].as_object();
    check(
        overrides.is_none_or(|m| m.keys().all(|name| bundle.files.contains_key(name))),
        "rights_override_unknown_file",
    )?;
    let rights=bundle.entries.iter().map(|e|{let mut r=overrides.and_then(|m|m.get(string(&e["path"]))).cloned().unwrap_or(json!({"status":"unknown","license":"","notice":"No publication rights are asserted by this exporter."}));r["files"]=json!([e["path"]]);r}).collect::<Vec<_>>();
    let manifest = json!({"schema":"hm-problem-bundle/0","provider":metadata.get("provider").cloned().unwrap_or(json!("theoremos")),"external_id":metadata.get("external_id").unwrap_or(id),"export":{"revision":commit,"adapter":"theorem-os.huggingmath-export.v1","run_id":state["runId"],"environment_digest":state["environmentDigest"]},"historical":true,"problem":{"title":metadata.get("title").unwrap_or(id),"statement":"statement/original.md","language":metadata.get("language").cloned().unwrap_or(json!("en")),"statement_review":"unreviewed_draft","sources":metadata.get("sources").cloned().unwrap_or_else(||json!(format!("TheoremOS frozen problem {}, receipt {}.",string(id),string(&p["receiptDigest"]))))},"formalizations":formalizations,"proofs":proofs,"environment":{"files":configs,"complete":false},"external_verification":evidence,"rights":rights,"files":bundle.entries});
    let bytes = catalog::canonical(manifest).into_bytes();
    check(bytes.len() <= 1 << 20, "manifest_too_large")?;
    bundle.files.insert("manifest.json".into(), bytes);
    Ok(bundle)
}
fn write(file: &Path, data: &[u8]) -> Result<()> {
    let mut handle = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)
        .map_err(|e| e.to_string())?;
    handle.write_all(data).map_err(|e| e.to_string())
}
pub(super) fn run(
    state_file: &Path,
    result_file: &Path,
    metadata_file: &Path,
    output: &Path,
    ids: &[String],
) -> Result<Value> {
    let state_file = io::resolve(state_file)?;
    let result_file = io::resolve(result_file)?;
    let output = io::resolve(output)?;
    let state: Value =
        serde_json::from_str(&io::text(&state_file, usize::MAX - 1)?).map_err(|e| e.to_string())?;
    let state = theoremos_solver::archive::parse(&state)?;
    let raw = io::bytes(&result_file, 4 << 20)?;
    let result = crate::host_release::json::parse(&raw)?;
    let mut metadata = manifest::json_document(&io::bytes(metadata_file, 1 << 20)?)?;
    validate_metadata(&mut metadata)?;
    ready(&state, &result, &state_file)?;
    let sources = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(Sources::read(&state["problem"], &result["solution_commit"]))?;
    evaluate(&state, &result, &sources)?;
    let notes = warnings(&sources)?;
    let bundle = create_bundle(&state, &result, &raw, &metadata, &sources, &state_file, ids)?;
    let digest = manifest::validate(&bundle.files)?;
    let archive = archive::write(&bundle.files)?;
    let dir = output.join("bundle");
    let zip = output.join("bundle.zip");
    DirBuilder::new()
        .mode(0o700)
        .create(&output)
        .map_err(|e| e.to_string())?;
    let make = |dir: &Path| {
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(dir)
            .map_err(|e| e.to_string())
    };
    make(&dir)?;
    for (name, data) in &bundle.files {
        let dest = dir.join(name);
        make(dest.parent().unwrap())?;
        write(&dest, data)?
    }
    write(&zip, &archive)?;
    Ok(json!({"directory":dir,"zipFile":zip,"bundleDigest":digest,"warnings":notes}))
}
