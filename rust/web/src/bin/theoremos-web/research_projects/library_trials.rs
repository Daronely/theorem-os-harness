//! Private trial drafts and their frozen Lean evidence.
mod attempt;
mod history;
mod targets;

use super::{
    ReadError, Value,
    candidate_check::{Checks, compile_target},
    candidate_scope::{research_candidate_scope_reason, with_research_library_imports},
    candidate_submit::installed_pack,
    digest, id, json, record, rows,
    view::{Viewer, query_param},
    write::{bounded, now},
};
use crate::{App, prechecks::diagnostics, record_file::write_record, research_assets};
use std::{collections::HashSet, path::PathBuf};
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{Mode, scan, scoped_names, whitespace},
    header::header,
};
use theoremos_library::author::{LibraryPack, validate_pack};
use url::Url;

pub(crate) enum Route {
    Targets(String, String),
    Prepare(String, String),
    List,
    Trial(String),
    History(String),
    ProposalTargets(String),
    Attempt(String),
    Check(String),
}

impl Route {
    pub fn writes(&self) -> bool {
        matches!(self, Self::Prepare(..) | Self::Check(_))
    }
}

pub(super) fn route(method: &str, parts: &[&str]) -> Option<Route> {
    Some(match (method, parts) {
        ("GET", ["library", asset, "releases", version, "trial-targets"]) => {
            Route::Targets((*asset).into(), (*version).into())
        }
        ("POST", ["library", asset, "releases", version, "trials"]) => {
            Route::Prepare((*asset).into(), (*version).into())
        }
        ("GET", ["library-trials"]) => Route::List,
        ("GET", ["library-trials", id]) => Route::Trial((*id).into()),
        ("GET", ["library-trials", id, "history"]) => Route::History((*id).into()),
        ("GET", ["library-trials", id, "proposal-targets"]) => Route::ProposalTargets((*id).into()),
        ("GET", ["library-trials", id, "prepare-attempt"]) => Route::Attempt((*id).into()),
        ("POST", ["library-trials", id, "check"]) => Route::Check((*id).into()),
        _ => return None,
    })
}

const INVALID: ReadError = ReadError::Http(400, "成果试用请求格式无效。");
const UNAUTHENTICATED: ReadError = ReadError::Http(401, "请先登录后试用数学成果。");
const MISSING: ReadError = ReadError::Http(404, "试用候选不存在或不属于当前账号。");
const REPREPARE: ReadError = ReadError::Http(409, "确认的候选与已准备内容不一致，请重新审阅。");

fn key(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|v| id(v) && v.as_bytes()[0].is_ascii_alphanumeric())
}

fn hex(value: &Value, lengths: &[usize]) -> bool {
    value.as_str().is_some_and(|v| {
        lengths.contains(&v.len())
            && v.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn path(viewer: &Viewer, id: &str) -> Result<PathBuf, ReadError> {
    if viewer.owner == "public" {
        return Err(UNAUTHENTICATED);
    }
    if !key(&json!(id)) {
        return Err(INVALID);
    }
    Ok(directory(viewer).join(format!("{id}.json")))
}

fn directory(viewer: &Viewer) -> PathBuf {
    viewer
        .root
        .join("owners")
        .join(digest(viewer.owner))
        .join("library-trials")
}

fn fingerprint(value: &Value) -> String {
    digest(&canonical_json(value))
}

fn load(viewer: &Viewer, id: &str) -> Result<Value, ReadError> {
    record(&path(viewer, id)?)?.ok_or(MISSING)
}

fn current_trial(viewer: &Viewer, stored: &Value) -> Result<Value, ReadError> {
    let draft = &stored["draft"];
    let reference = &draft["release"];
    let release = targets::release(
        viewer,
        reference["assetId"].as_str().ok_or(MISSING)?,
        reference["version"].as_str().ok_or(MISSING)?,
        Some(reference["digest"].as_str().ok_or(MISSING)?),
    )?;
    targets::exact(viewer, &draft["target"]["ref"], &release)?;
    Ok(draft.clone())
}

fn valid_target(target: &Value) -> bool {
    key(&target["runId"])
        && target.get("projectId").is_none_or(key)
        && ["taskId", "taskVersion"].iter().all(|field| {
            target[*field]
                .as_str()
                .is_some_and(|value| !value.is_empty() && value.encode_utf16().count() <= 200)
        })
        && hex(&target["commit"], &[40, 64])
        && ["sourceDigest", "environmentDigest"]
            .iter()
            .all(|field| hex(&target[*field], &[64]))
        && bounded(&target["file"], 512, false)
        && target["file"] != ""
        && target.as_object().is_some_and(|fields| {
            fields.len() == 7 + usize::from(target.get("projectId").is_some())
        })
}

fn input(value: &mut Value) -> Result<(), ReadError> {
    if !value.as_object().is_some_and(|fields| {
        fields.keys().all(|field| {
            matches!(
                field.as_str(),
                "requestId"
                    | "releaseDigest"
                    | "target"
                    | "declaration"
                    | "proof"
                    | "argumentNotes"
                    | "missingPremises"
            )
        })
    }) || !key(&value["requestId"])
        || !hex(&value["releaseDigest"], &[64])
        || !valid_target(&value["target"])
    {
        return Err(INVALID);
    }
    for (field, limit, optional) in [
        ("declaration", 1000, false),
        ("proof", 24_000, false),
        ("argumentNotes", 4000, true),
        ("missingPremises", 4000, true),
    ] {
        if optional && value.get(field).is_none() {
            value[field] = "".into();
        }
        if !bounded(&value[field], limit, false) || (!optional && value[field] == "") {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn combined_pack(run: &Value, release: &Value, selected: &Value) -> Result<Value, ReadError> {
    let base = installed_pack(run)?;
    if !rows(&base["requires"]).is_empty()
        || !rows(&release["mathematics"]["pack"]["requires"]).is_empty()
    {
        return Err(ReadError::Http(
            409,
            "这个成果需要当前独立检查环境尚未提供的外部源码。",
        ));
    }
    let mut modules: serde_json::Map<String, Value> = serde_json::Map::new();
    for module in rows(&base["modules"])
        .iter()
        .chain(rows(&selected["modules"]))
    {
        let file = module["file"].as_str().ok_or(INVALID)?;
        if modules
            .get(file)
            .is_some_and(|previous| previous["source"] != module["source"])
        {
            return Err(ReadError::Http(409, "成果与任务的固定库存在模块冲突。"));
        }
        modules.insert(file.to_owned(), module.clone());
    }
    const INVALID_PACK: ReadError =
        ReadError::Http(409, "成果与现有数学库无法组成一致的检查环境。");
    let value = json!({"schema":"theorem-os.library-pack.v1","modules":modules.into_values().collect::<Vec<_>>()});
    let pack: LibraryPack = serde_json::from_value(value.clone()).map_err(|_| INVALID_PACK)?;
    validate_pack(&pack).map_err(|_| INVALID_PACK)?;
    Ok(value)
}

fn declarations(source: &str) -> Vec<(&'static str, String, String)> {
    let regions = scan(source, Mode::Named);
    let names = scoped_names(source, &regions);
    regions
        .into_iter()
        .zip(names)
        .map(|(region, (_, name))| (region.kind, name, region.declaration_type))
        .collect()
}

fn prepare(
    viewer: &Viewer,
    asset: &str,
    version: &str,
    mut request: Value,
) -> Result<Value, ReadError> {
    input(&mut request)?;
    let id = format!(
        "trial_{}",
        &digest(&format!(
            "{}\0{}",
            viewer.owner,
            request["requestId"].as_str().unwrap()
        ))[..32]
    );
    let path = path(viewer, &id)?;
    let intent = fingerprint(&json!({"assetId":asset,"releaseVersion":version,"input":request}));
    if let Some(previous) = record(&path)? {
        if previous["intent"] != intent {
            return Err(ReadError::Http(409, "请求 ID 已用于另一份试用候选。"));
        }
        return current_trial(viewer, &previous);
    }
    let release = targets::release(viewer, asset, version, request["releaseDigest"].as_str())?;
    let resolved = targets::exact(viewer, &request["target"], &release)?;
    let declaration = rows(&release["mathematics"]["declarations"])
        .iter()
        .find(|item| item["name"] == request["declaration"])
        .ok_or(ReadError::Http(400, "所选声明不在这个固定成果版本中。"))?;
    let selection = json!({"assetId":asset,"version":version,"digest":release["digest"]});
    let environment = resolved.run["environment"].as_str().ok_or(INVALID)?;
    let configuration = research_assets::freeze(
        viewer.root,
        viewer.owner,
        &json!({"libraries":[selection]}),
        environment,
        false,
    )?;
    let pack = combined_pack(&resolved.run, &release, &configuration["libraryPack"])?;
    let baseline = resolved.source["source"].as_str().ok_or(INVALID)?;
    let regions = scan(baseline, Mode::Named);
    let target_name = resolved.target["declaration"].as_str().ok_or(INVALID)?;
    let (region, _) = regions
        .iter()
        .zip(scoped_names(baseline, &regions))
        .find(|(_, (_, name))| name == target_name)
        .ok_or(INVALID)?;
    if region
        .body
        .checked_sub(2)
        .and_then(|offset| baseline.get(offset..region.body))
        != Some(":=")
    {
        return Err(ReadError::Http(
            409,
            "这个目标使用方程式声明，请从完整源码候选入口检查。",
        ));
    }
    const INVALID_SOURCE: ReadError =
        ReadError::Http(400, "请只填写目标的证明体，不要添加、删除或重写其他声明。");
    let existing = header(baseline)
        .map_err(|_| INVALID_SOURCE)?
        .imports
        .into_iter()
        .map(|import| import.name)
        .collect::<HashSet<_>>();
    let mut seen = HashSet::new();
    let imports = rows(&release["mathematics"]["pack"]["modules"])
        .iter()
        .filter_map(|module| module["file"].as_str()?.strip_suffix(".lean"))
        .map(|file| file.replace('/', "."))
        .filter(|module| !existing.contains(module) && seen.insert(module.clone()))
        .collect::<Vec<_>>();
    let proof = request["proof"].as_str().unwrap().trim_matches(whitespace);
    let line_start = baseline[..region.start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let indent = baseline[line_start..region.start]
        .chars()
        .take_while(|c| whitespace(*c))
        .collect::<String>();
    let mut candidate = format!("{} ", &baseline[..region.body]);
    for (index, line) in proof.split('\n').enumerate() {
        if index != 0 {
            candidate.push('\n');
            candidate.push_str(&indent);
        }
        candidate.push_str(line);
    }
    candidate.push('\n');
    candidate.push_str(&baseline[region.end..]);
    let apply_imports =
        |source| with_research_library_imports(source, &imports).map_err(|_| INVALID_SOURCE);
    let source = apply_imports(&candidate)?;
    let imported_baseline = apply_imports(baseline)?;
    if declarations(&imported_baseline) != declarations(&source) {
        return Err(INVALID_SOURCE);
    }
    let original = apply_imports(resolved.run["source"].as_str().ok_or(INVALID)?)?;
    if research_candidate_scope_reason(&original, &imported_baseline, &source, target_name)
        .is_some()
    {
        return Err(INVALID_SOURCE);
    }
    let mut candidate_target = json!({"name":target_name});
    if resolved.task["kind"] == "lemma" {
        let planned = rows(&resolved.run["observation"]["plan"]["tasks"])
            .iter()
            .find(|row| row["id"] == resolved.task["id"]);
        let expected = resolved.task["type"]
            .as_str()
            .or_else(|| planned.and_then(|task| task["type"].as_str()))
            .filter(|value| !value.is_empty())
            .ok_or(ReadError::Http(
                409,
                "当前引理任务缺少固定的完整类型，请刷新后重新选择。",
            ))?;
        candidate_target["expectedType"] = expected.into();
    }
    let mut draft = json!({
        "id":id,"release":selection,"target":resolved.target,"declaration":declaration,"proof":proof,
        "argumentNotes":request["argumentNotes"],"missingPremises":request["missingPremises"],
        "source":source,"sourceDigest":digest(&source),"imports":imports,
        "libraryPackDigest":fingerprint(&pack),"createdAt":now(),
    });
    draft["digest"] = fingerprint(&draft).into();
    draft["status"] = "prepared".into();
    let dependencies = rows(&resolved.source["dependencySources"]);
    write_record(
        &path,
        &json!({"intent":intent,"draft":draft,"libraryPack":pack,
        "dependencySources":dependencies,"candidateTarget":candidate_target}),
    )?;
    Ok(draft)
}

pub(super) fn handle(
    viewer: &Viewer,
    url: &Url,
    route: Route,
    input: Value,
    checks: &Checks,
) -> Result<(u16, Value), ReadError> {
    let item = |value| Ok((200, json!({"item":value})));
    match route {
        Route::Targets(asset, version) => Ok((200, targets::targets(viewer, &asset, &version)?)),
        Route::Prepare(asset, version) => Ok((
            201,
            json!({"item":prepare(viewer, &asset, &version, input)?}),
        )),
        Route::List => Ok((200, history::list(viewer, url, checks)?)),
        Route::Trial(id) => {
            let mut draft = current_trial(viewer, &load(viewer, &id)?)?;
            if draft["status"] == "prepared" && checks.busy(viewer.owner, &id) {
                draft["status"] = "checking".into();
            }
            item(draft)
        }
        Route::History(id) => item(history::history(viewer, &id, checks)?),
        Route::ProposalTargets(id) => Ok((200, history::proposal_targets(viewer, &id)?)),
        Route::Attempt(id) => item(attempt::prepare(
            viewer,
            &id,
            query_param(url, "digest").as_deref().unwrap_or_default(),
        )?),
        Route::Check(_) => unreachable!("trial checks run outside the session lock"),
    }
}

pub(super) async fn check<Guard>(
    app: &App,
    owner: &str,
    id: &str,
    input: Value,
    authorize: impl Fn() -> Result<Guard, ReadError>,
) -> Result<Value, ReadError> {
    if !key(&input["requestId"])
        || !hex(&input["expectedDigest"], &[64])
        || input["confirmed"] != true
        || !input.as_object().is_some_and(|fields| fields.len() == 3)
    {
        return Err(INVALID);
    }
    // Check locks are keyed by two components. Project and trial IDs have distinct prefixes.
    let lock = app.candidate_checks.lock(owner, id);
    let _active = lock.lock().await;
    let viewer = Viewer::new(&app.data, owner)?;
    let stored = {
        let _transaction = authorize()?;
        load(&viewer, id)?
    };
    let draft = current_trial(&viewer, &stored)?;
    if input["expectedDigest"] != draft["digest"] {
        return Err(REPREPARE);
    }
    if draft["check"].is_object() {
        return Ok(draft);
    }
    let text = |key| draft[key].as_str().ok_or(MISSING);
    let file = draft["target"]["ref"]["file"].as_str().ok_or(MISSING)?;
    let environment = draft["target"]["environment"].as_str().ok_or(MISSING)?;
    let dependencies = rows(&stored["dependencySources"]);
    let target = &stored["candidateTarget"];
    let source = text("source")?;
    if draft["sourceDigest"] != digest(source)
        || draft["libraryPackDigest"] != fingerprint(&stored["libraryPack"])
    {
        return Err(REPREPARE);
    }
    let (output, checked) = compile_target(
        app,
        environment,
        source,
        file,
        stored["libraryPack"].clone(),
        dependencies,
        target,
    )
    .await
    .map_err(|error| match error {
        ReadError::Http(503, _) => {
            ReadError::Http(503, "独立检查未完成，候选已保留；可以重新确认后重试。")
        }
        error => error,
    })?;
    let (messages, sorries, errors) = diagnostics(&output.output);
    let passed = output.exit_code == Some(0) && !output.timed_out && errors == 0 && checked;
    let mut receipt = json!({
        "schema":"theorem-os.research-library-trial-check.v1","trialId":id,"draftDigest":draft["digest"],
        "release":draft["release"],"target":draft["target"]["ref"],"declaration":draft["declaration"],
        "checkedDeclaration":target["name"],"environment":environment,"sourceDigest":draft["sourceDigest"],
        "libraryPackDigest":draft["libraryPackDigest"],"dependencies":dependencies.iter().map(|item| {
            json!({"file":item["file"],"digest":digest(item["source"].as_str().unwrap_or_default())})
        }).collect::<Vec<_>>(),"passed":passed,"exitCode":output.exit_code,"timedOut":output.timed_out,
        "diagnostics":messages,"remainingOriginalSorries":sorries,"scope":"isolated-task-trial",
        "acceptance":"not-assessed","checkedAt":now(),
    });
    if !passed {
        let reason = if output.timed_out {
            "本次试用检查超时。"
        } else {
            messages
                .iter()
                .find(|message| message["severity"] == "error")
                .and_then(|message| message["message"].as_str())
                .unwrap_or("候选未通过目标声明及其证明依赖的独立检查。")
        };
        receipt["reason"] = reason.into();
    }
    let _transaction = authorize()?;
    let mut latest = load(&viewer, id)?;
    let current = current_trial(&viewer, &latest)?;
    if current["digest"] != draft["digest"] {
        return Err(REPREPARE);
    }
    if current["check"].is_object() {
        return Ok(current);
    }
    let receipt_id = fingerprint(&receipt);
    let receipt_path = directory(&viewer)
        .with_file_name("library-trial-checks")
        .join(format!("{receipt_id}.json"));
    write_record(&receipt_path, &receipt)?;
    latest["draft"]["check"] = json!({"receiptId":receipt_id,"receipt":receipt});
    latest["draft"]["status"] = if passed { "passed" } else { "failed" }.into();
    write_record(&path(&viewer, id)?, &latest)?;
    Ok(latest["draft"].clone())
}
