//! Check a frozen candidate in the existing networkless Lean worker and retain its evidence.
use super::{
    ReadError, Value,
    annotations::bump,
    candidate_scope::{research_candidate_scope_reason, with_research_library_imports},
    candidate_submit::{
        MISSING, baseline, bound, current_task, installed_pack, validate_target, visible_feedback,
    },
    digest, json, project_file, rows,
    view::{Project, Viewer},
    write::{add_contribution, add_event, now},
};
use crate::{
    App,
    prechecks::{check_lean, diagnostics},
    record_file::write_record,
};
use rand::{RngCore, rngs::OsRng};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
};
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{Mode, scan, scoped_names},
    header::header,
    type_query,
};

type CheckLock = tokio::sync::Mutex<()>;

#[derive(Default)]
pub(crate) struct Checks(std::sync::Mutex<HashMap<(String, String), Weak<CheckLock>>>);

impl Checks {
    pub(super) fn busy(&self, owner: &str, id: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .get(&(owner.into(), id.into()))
            .and_then(Weak::upgrade)
            .is_some_and(|lock| lock.try_lock().is_err())
    }

    pub(super) fn lock(&self, project: &str, feedback: &str) -> Arc<CheckLock> {
        let mut locks = self.0.lock().unwrap();
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = locks.entry((project.into(), feedback.into())).or_default();
        if let Some(active) = lock.upgrade() {
            return active;
        }
        let active = Arc::new(CheckLock::new(()));
        *lock = Arc::downgrade(&active);
        active
    }
}

const CHECK_UNAVAILABLE: ReadError = ReadError::Http(503, "当前服务不提供候选证明检查。");
const TARGET_CHANGED: &str = "候选任务的精确声明或文件已改变，请刷新后重新选择。";

struct Evidence {
    feedback: Value,
    run: Value,
    baseline: Value,
}

fn evidence(
    viewer: &Viewer,
    project_id: &str,
    feedback_id: &str,
) -> Result<Result<Evidence, Value>, ReadError> {
    let project = Project::read(viewer, project_id)?;
    let feedback = visible_feedback(&project, viewer, &json!(feedback_id))?;
    if feedback["proofCheck"].is_object() {
        return Ok(Err(feedback));
    }
    let target = &feedback["target"];
    let (binding, run) = bound(viewer, &project, target)?;
    let payload = &feedback["payload"];
    validate_target(
        viewer,
        binding,
        &run,
        target,
        payload["libraryTrial"]["requiresNewAttempt"] == true,
    )?;
    let baseline = baseline(viewer, binding, target, &payload["base"])?
        .ok_or(ReadError::Http(409, "候选证明的基础源码身份已失效。"))?;
    if baseline["source"]
        .as_str()
        .is_none_or(|source| baseline["sourceDigest"] != digest(source))
    {
        return Err(ReadError::Http(409, "候选证明的基础源码身份已失效。"));
    }
    Ok(Ok(Evidence {
        feedback,
        run,
        baseline,
    }))
}

fn declaration(source: &str, target: &str) -> Option<(String, &'static str)> {
    let regions = scan(source, Mode::Named);
    let mut matches =
        regions
            .iter()
            .zip(scoped_names(source, &regions))
            .filter(|(region, (_, qualified))| {
                qualified == target || (!target.contains('.') && region.name == target)
            });
    let (region, (_, name)) = matches.next()?;
    matches.next().is_none().then_some((name, region.kind))
}

fn preflight(evidence: &Evidence) -> (Option<Value>, Option<String>) {
    let feedback = &evidence.feedback;
    let payload = &feedback["payload"];
    let observation = &evidence.run["observation"];
    let task_ref = &feedback["target"]["taskRef"];
    let task = rows(&observation["inspection"]["tasks"])
        .iter()
        .find(|row| row["id"] == task_ref["id"] && row["version"] == task_ref["version"])
        .unwrap_or(&Value::Null);
    let planned = rows(&observation["plan"]["tasks"])
        .iter()
        .find(|row| row["id"] == task["id"])
        .unwrap_or(&Value::Null);
    let source = payload["source"].as_str().unwrap_or_default();
    let name = task["theorem"]
        .as_str()
        .or_else(|| planned["theoremName"].as_str());
    let found =
        name.and_then(|name| declaration(source, name.strip_prefix("_root_.").unwrap_or(name)));
    let lemma = task["kind"] == "lemma";
    let inferred = found.as_ref().map(|(name, _)| {
        let mut target = json!({"name":name});
        if lemma && let Some(expected) = task["type"].as_str().or_else(|| planned["type"].as_str())
        {
            target["expectedType"] = expected.into();
        }
        target
    });
    let attachment = &payload["libraryTrial"];
    let target = attachment
        .get("candidateTarget")
        .cloned()
        .or_else(|| inferred.clone());
    let Some((name, kind)) = found else {
        return (target, Some(TARGET_CHANGED.into()));
    };
    if target != inferred
        || (!lemma && task["kind"] != "goal")
        || planned["proofPath"]
            .as_str()
            .is_some_and(|path| payload["base"]["file"] != path)
    {
        return (target, Some(TARGET_CHANGED.into()));
    }
    let original = evidence.run["source"].as_str().unwrap_or_default();
    let expected_kind = if lemma {
        if planned["declaration"] == "definition" {
            "definition"
        } else {
            "theorem"
        }
    } else {
        declaration(original, &name).map_or("theorem", |(_, kind)| kind)
    };
    if kind != expected_kind {
        return (
            target,
            Some(
                if expected_kind == "definition" {
                    "此任务要求定义，请保留计划指定的声明种类。"
                } else {
                    "此任务要求定理或引理，请勿用定义替代证明。"
                }
                .into(),
            ),
        );
    }
    if lemma
        && target
            .as_ref()
            .is_none_or(|target| !target["expectedType"].is_string())
    {
        return (
            target,
            Some("候选辅助声明的计划类型不可用，请刷新后重新选择。".into()),
        );
    }
    let imports: Vec<String> = rows(&attachment["imports"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let baseline = evidence.baseline["source"].as_str().unwrap_or_default();
    let reason = match (
        with_research_library_imports(original, &imports),
        with_research_library_imports(baseline, &imports),
    ) {
        (Ok(original), Ok(baseline)) => {
            research_candidate_scope_reason(&original, &baseline, source, &name)
        }
        _ => Some(TARGET_CHANGED.into()),
    };
    (target, reason)
}

fn module_name(file: &str) -> Option<String> {
    let path = file.strip_suffix(".lean")?;
    (file.encode_utf16().count() <= 512
        && path != "lakefile"
        && path.split('/').all(|part| {
            let mut chars = part.bytes();
            chars
                .next()
                .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                && chars.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'\''))
        }))
    .then(|| path.replace('/', "."))
}

fn modules(
    pack: Value,
    dependencies: &[Value],
    root: &str,
    source: &str,
) -> Result<Vec<Value>, ReadError> {
    const INVALID: ReadError = ReadError::Http(409, "候选证明的依赖记录无效。");
    let packed = if pack.is_null() {
        Value::Null
    } else {
        crate::prechecks::modules(pack).map_err(|_| INVALID)?
    };
    let mut files = HashMap::new();
    let mut bytes = 0usize;
    for row in rows(&packed).iter().chain(dependencies) {
        let file = row["file"].as_str().ok_or(INVALID)?;
        let source = row["source"].as_str().ok_or(INVALID)?;
        let name = module_name(file)
            .filter(|name| name != root)
            .ok_or(INVALID)?;
        if let Some(previous) = files.get(&name) {
            if *previous != source {
                return Err(INVALID);
            }
            continue;
        }
        bytes += source.len();
        if files.len() >= 256
            || source.len() > 4 * 1024 * 1024
            || bytes > 16 * 1024 * 1024
            || source.contains('\0')
        {
            return Err(INVALID);
        }
        files.insert(name, source);
    }
    fn visit(
        files: &HashMap<String, &str>,
        ordered: &mut Vec<Value>,
        done: &mut HashSet<String>,
        stack: &mut HashSet<String>,
        root: &str,
        name: &str,
    ) -> Result<(), ReadError> {
        if done.contains(name) {
            return Ok(());
        }
        if name == root || stack.contains(name) {
            return Err(INVALID);
        }
        if let Some(source) = files.get(name) {
            stack.insert(name.into());
            for import in header(source).map_err(|_| INVALID)?.imports {
                visit(files, ordered, done, stack, root, &import.name)?;
            }
            stack.remove(name);
            done.insert(name.into());
            ordered
                .push(json!({"file":format!("{}.lean", name.replace('.', "/")),"source":source}));
        }
        Ok(())
    }
    let mut ordered = Vec::new();
    let mut done = HashSet::new();
    let mut stack = HashSet::new();
    for row in rows(&packed) {
        let name = module_name(row["file"].as_str().ok_or(INVALID)?).ok_or(INVALID)?;
        visit(&files, &mut ordered, &mut done, &mut stack, root, &name)?;
    }
    for import in header(source).map_err(|_| INVALID)?.imports {
        visit(
            &files,
            &mut ordered,
            &mut done,
            &mut stack,
            root,
            &import.name,
        )?;
    }
    Ok(ordered)
}

fn query(root: &str, source: &str, target: &Value, marker: &str) -> Result<String, ReadError> {
    let name = target["name"].as_str().ok_or(CHECK_UNAVAILABLE)?;
    let mut query = format!("import Lean\nimport {root}\n");
    if let Some(expected) = target["expectedType"].as_str() {
        let (before, after) = type_query::context(source, name).map_err(|_| CHECK_UNAVAILABLE)?;
        for command in before {
            query.push_str(&command);
            query.push('\n');
        }
        query.push_str(
            &include_str!("candidate_type.lean")
                .replace("\"THEOREMOS_NAME\"", &json!(name).to_string())
                .replace("\"THEOREMOS_TYPE\"", &json!(expected).to_string()),
        );
        for command in after {
            query.push_str(&command);
            query.push('\n');
        }
    }
    query.push_str(
        &include_str!("candidate_target.lean")
            .replace("\"THEOREMOS_NAME\"", &json!(name).to_string())
            .replace("\"THEOREMOS_MARKER\"", &json!(marker).to_string()),
    );
    Ok(query)
}

pub(super) async fn compile_target(
    app: &App,
    environment: &str,
    source: &str,
    file: &str,
    pack: Value,
    dependencies: &[Value],
    target: &Value,
) -> Result<(crate::prechecks::Output, bool), ReadError> {
    let root = module_name(file).ok_or(ReadError::Http(409, "候选证明的文件路径无效。"))?;
    let modules = modules(pack, dependencies, &root, source)?;
    let mut nonce = [0u8; 16];
    OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| CHECK_UNAVAILABLE)?;
    let nonce: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
    let marker = format!("THEOREMOS_CANDIDATE_TARGET_{nonce}");
    let query = query(&root, source, target, &marker)?;
    let input = json!({"source":source,"sourceFile":file,"modules":modules,"query":query,
        "queryFile":format!("TheoremOSCandidateCheck{nonce}.lean")});
    let (_keep_open, mut cancel) = tokio::sync::watch::channel(false);
    let output = check_lean(
        &app.proof_helper,
        &app.worker_image,
        environment,
        input.to_string(),
        true,
        &mut cancel,
    )
    .await
    .ok_or(CHECK_UNAVAILABLE)?;
    let checked = output.output.lines().any(|line| {
        serde_json::from_str::<Value>(line)
            .is_ok_and(|row| row["severity"] == "information" && row["data"] == marker)
    });
    Ok((output, checked))
}

async fn compile(app: &App, evidence: &Evidence) -> Result<Value, ReadError> {
    let feedback = &evidence.feedback;
    let payload = &feedback["payload"];
    let base = &payload["base"];
    let source = payload["source"].as_str().ok_or(MISSING)?;
    let environment = evidence.run["environment"]
        .as_str()
        .ok_or(CHECK_UNAVAILABLE)?;
    let attachment = &payload["libraryTrial"];
    let dependencies = rows(
        attachment
            .get("dependencySources")
            .unwrap_or(&evidence.baseline["dependencySources"]),
    );
    let (target, mut reason) = preflight(evidence);
    let mut messages = Vec::new();
    let mut sorries = 0;
    let mut passed = false;
    if reason.is_none()
        && let Some(target) = &target
    {
        let file = base["file"].as_str().ok_or(MISSING)?;
        let pack = match attachment.get("libraryPack") {
            Some(pack) => pack.clone(),
            None => installed_pack(&evidence.run)?,
        };
        let (output, checked) =
            compile_target(app, environment, source, file, pack, dependencies, target).await?;
        let errors;
        (messages, sorries, errors) = diagnostics(&output.output);
        passed = output.exit_code == Some(0) && !output.timed_out && errors == 0 && checked;
        if !passed {
            reason = Some(if output.timed_out {
                "候选检查超时。".into()
            } else {
                messages
                    .iter()
                    .find(|row| row["severity"] == "error")
                    .and_then(|row| row["message"].as_str())
                    .unwrap_or("候选证明未通过独立编译。")
                    .to_owned()
            });
        }
    }
    let mut receipt = json!({
        "schema":"theorem-os.research-candidate-check.v1","sourceDigest":digest(source),
        "base":base,"target":feedback["target"],"environment":environment,"passed":passed,
        "diagnostics":messages,"scope":"task-declaration","remainingOriginalSorries":sorries,
        "dependencies":dependencies.iter().map(|row| {
            json!({"file":row["file"],"digest":digest(row["source"].as_str().unwrap_or_default())})
        }).collect::<Vec<_>>(),"checkedAt":now(),
    });
    if let Some(target) = target {
        receipt["declaration"] = target;
    }
    if let Some(reason) = reason {
        receipt["reason"] = reason.into();
    }
    Ok(receipt)
}

fn publish(
    viewer: &Viewer,
    project_id: &str,
    feedback_id: &str,
    receipt: Value,
) -> Result<Value, ReadError> {
    let mut project = Project::read(viewer, project_id)?;
    let feedback = visible_feedback(&project, viewer, &json!(feedback_id))?;
    let target = &feedback["target"];
    let (_, run) = bound(viewer, &project, target)?;
    if feedback["proofCheck"].is_object() {
        return Ok(feedback);
    }
    if receipt["target"] != *target
        || receipt["base"] != feedback["payload"]["base"]
        || feedback["payload"]["source"]
            .as_str()
            .is_none_or(|source| receipt["sourceDigest"] != digest(source))
    {
        return Err(ReadError::Http(409, "检查结果与候选源码或环境不一致。"));
    }
    let receipt_id = digest(&canonical_json(&receipt));
    write_record(
        &viewer
            .root
            .join("research/checks")
            .join(format!("{receipt_id}.json")),
        &receipt,
    )?;
    let (status, reason) = if receipt["passed"] == true {
        if current_task(&run, target) {
            ("checked", None)
        } else {
            ("superseded", Some("候选检查期间任务版本已改变。"))
        }
    } else {
        ("failed", receipt["reason"].as_str())
    };
    let record = project.0["feedback"]
        .as_array_mut()
        .and_then(|rows| rows.iter_mut().find(|row| row["id"] == feedback_id))
        .ok_or(MISSING)?;
    record["proofCheck"] = json!({"status":status,"sourceDigest":receipt["sourceDigest"],
        "environmentDigest":receipt["base"]["environmentDigest"],"receiptId":receipt_id});
    record["delivery"] = json!({"status":if status == "checked" { "not-sent" } else { "failed" },
        "commandId":feedback_id});
    if let Some(reason) = reason {
        record["proofCheck"]["reason"] = reason.into();
        record["delivery"]["reason"] = reason.into();
    }
    if record["candidateDelivery"].is_object()
        && record["candidateDelivery"]["status"] != "withdrawn"
    {
        let policy = &record["candidateDelivery"]["policy"];
        record["candidateDelivery"]["status"] = match status {
            "checked" if policy == "reviewed" => "awaiting-review",
            "checked" => "approved",
            _ => "checking",
        }
        .into();
    }
    let reference = format!("candidate-check:{receipt_id}");
    record["execution"] = json!({"status":if status == "checked" { "not-started" } else { status },
        "taskRefs":[target["taskRef"]],"resultRefs":[reference]});
    let at = now();
    bump(record, &at)?;
    let feedback = record.clone();
    add_event(
        &mut project.0,
        viewer,
        ("feedback-updated", "记录候选证明检查结果；尚未集成或验收"),
        None,
        &json!({"feedbackId":feedback_id}),
    )?;
    if status == "checked" {
        add_contribution(
            &mut project.0,
            viewer,
            "candidate-checked",
            "候选源码通过独立检查",
            &json!({"feedbackId":feedback_id,"runId":target["runId"],"statementVersionId":target["statementVersionId"],
                "evidenceRefs":[reference]}),
        )?;
    }
    bump(&mut project.0["project"], &at)?;
    write_record(&project_file(viewer.root, project_id)?, &project.0)?;
    Ok(feedback)
}

pub(super) async fn finish(
    app: Arc<App>,
    owner: String,
    project: String,
    feedback_id: String,
) -> Result<Value, ReadError> {
    let lock = app.candidate_checks.lock(&project, &feedback_id);
    let _active = lock.lock().await;
    let evidence = {
        let state = app.clone();
        let (owner, project, feedback_id) = (owner.clone(), project.clone(), feedback_id.clone());
        tokio::task::spawn_blocking(move || {
            let viewer = Viewer::new(&state.data, &owner)?;
            evidence(&viewer, &project, &feedback_id)
        })
        .await
        .map_err(|error| ReadError::Invalid(error.to_string()))??
    };
    let evidence = match evidence {
        Ok(evidence) => evidence,
        Err(feedback) => return Ok(feedback),
    };
    let receipt = compile(&app, &evidence).await?;
    tokio::task::spawn_blocking(move || {
        let _transaction = app.sessions.lock().unwrap();
        let viewer = Viewer::new(&app.data, &owner)?;
        publish(&viewer, &project, &feedback_id, receipt)
    })
    .await
    .map_err(|error| ReadError::Invalid(error.to_string()))?
}
