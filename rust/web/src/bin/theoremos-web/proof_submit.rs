//! Admit an ordinary proof request and freeze the worker input in the Rust listener.
use super::{
    App, ReadError, Sessions,
    identity::digest,
    proof_input::Submission,
    proof_policy::Policy,
    proof_replay, quota, research_configuration, run_lifecycle,
    run_queue::{Action, Job},
    session_http::millis,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{fs, io, path::Path};
use theoremos_lean::configuration::canonical_json;

type Result<T> = std::result::Result<T, ReadError>;
const EXPIRED: ReadError = ReadError::Http(401, "会话已过期，请刷新页面。");

pub(super) fn supported(provider: &Value) -> bool {
    provider["harness"].as_str().unwrap_or("codex") == "codex"
}

fn decode<T: DeserializeOwned>(value: Value) -> Result<T> {
    Ok(serde_json::from_value(value)?)
}

pub(super) struct Work {
    pub input: Value,
    pub continuation: Value,
    pub formalization: Value,
    pub configuration: Option<Value>,
}

pub(super) struct Prepared {
    run: Value,
    request: Value,
}

impl Work {
    pub(super) fn prepare(
        mut self,
        directory: &Path,
        provider: &Value,
        key: &str,
        at: String,
    ) -> Result<Prepared> {
        let input = &mut self.input;
        let (knowledge_digest, knowledge_catalog) = super::knowledge_reads::proof_catalog(
            directory,
            input.get("knowledgeDigest"),
            self.continuation["runId"].as_str(),
        )?;
        input
            .as_object_mut()
            .unwrap()
            .shift_remove("knowledgeDigest");
        input.as_object_mut().unwrap().shift_remove("apiKey");
        if let Some(digest) = knowledge_digest.as_ref().filter(|digest| !digest.is_null()) {
            input["knowledgeDigest"] = digest.clone();
        }
        let mut visible = input.clone();
        if let Some(digest) = knowledge_digest {
            visible["knowledgeDigest"] = digest;
        }
        if let Some(binding) = self.formalization.get("provenance") {
            visible["formalization"] = binding.clone();
        }
        if let Some(execution) = proof_replay::execution_digest(provider) {
            visible["harness"] = provider["harness"].as_str().unwrap_or("codex").into();
            visible["harnessConfigurationDigest"] = execution.into();
        }
        let encoded_key = serde_json::to_string(key)?;
        let redacted = serde_json::to_string(&visible)?
            .replace(&encoded_key[1..encoded_key.len() - 1], "[REDACTED]");
        let mut run = run_lifecycle::initial_run(serde_json::from_str(&redacted)?, at)?;
        if let Some(plan) = run.get("modulePlan") {
            run["moduleConfiguration"] = super::module_plans::configuration(plan, true);
        }

        input["apiKey"] = key.into();
        let fields = input.as_object_mut().unwrap();
        fields.shift_remove("budgetOrigin");
        fields.shift_remove("libraryProposalOrigin");
        let mut request = json!({"id":run["id"],"input":input,"provider":provider});
        if let Some(configuration) = self.configuration {
            run["researchConfiguration"] = configuration.clone();
            request["researchConfiguration"] = configuration;
        }
        if !self.continuation.is_null() {
            request["continuation"] = self.continuation;
        }
        if let Some(evidence) = self
            .formalization
            .as_object_mut()
            .and_then(|fields| fields.shift_remove("evidence"))
        {
            request["formalization"] = evidence;
        }
        if let Some(catalog) = knowledge_catalog {
            request["knowledgeCatalog"] = catalog;
        }
        Ok(Prepared { run, request })
    }
}

// Callers hold the session registry and run write lock across admission and publication.
pub(super) fn queue_rejection(
    app: &App,
    sessions: &mut Sessions,
    owner: &str,
) -> Result<Option<String>> {
    let path = app.data.join("owners").join(owner).join("runs");
    let owner_count = match fs::read_dir(path) {
        Ok(entries) => entries
            .filter_map(std::result::Result::ok)
            .filter(|entry| entry.path().join("run.json").is_file())
            .count() as u32,
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    Ok(sessions.proof_queue(Action::Admit { owner_count })["error"]
        .as_str()
        .map(str::to_owned))
}

pub(super) fn publish(
    app: &App,
    sessions: &mut Sessions,
    owner: &str,
    prepared: Prepared,
    creation: Option<Value>,
) -> Result<Value> {
    let Prepared { mut run, request } = prepared;
    run_lifecycle::persist_native_run(&app.data, owner, run.clone(), creation)?;
    let id = run["id"].as_str().unwrap();
    app.proof_scheduler.register(id, digest(owner), request);
    let queued = sessions.proof_queue(Action::Enqueue(Job {
        id: id.into(),
        owner: owner.into(),
        created_at: run["createdAt"].as_str().unwrap().into(),
        native: true,
    }));
    run["queue"] = queued["position"].clone();
    Ok(run)
}

pub(super) struct Admission<'a> {
    pub app: &'a App,
    pub owner: &'a str,
    pub cookies: &'a str,
    pub session: &'a str,
    pub submission: &'a Submission,
    pub provider: &'a Value,
    pub policy: &'a Policy,
    pub readiness: &'a Value,
}

pub(super) fn native(admission: Admission<'_>) -> Result<Option<(u16, Value)>> {
    let Admission {
        app,
        owner,
        cookies,
        session,
        submission,
        provider,
        policy,
        readiness,
    } = admission;
    if !supported(provider) {
        return Ok(None);
    }
    let mut input = submission.input.clone();
    let from = input["continueFrom"].clone();
    let Some(identity) = proof_replay::identity(submission, provider)? else {
        return Ok(None);
    };
    if let Some(error) = &policy.error {
        let mut body = json!({"error":error.message});
        if let Some(code) = error.code {
            body["code"] = code.into();
        }
        return Ok(Some((400, body)));
    }

    let typed = input["apiKey"].as_str().unwrap_or_default().to_owned();
    let key = app.sessions.lock().unwrap().proof_provider(
        session,
        provider["id"].as_str().unwrap_or_default(),
        Some(&typed),
    )?["apiKey"]
        .as_str()
        .ok_or(ReadError::Http(400, "请填写 API Key。"))?
        .to_owned();
    if readiness["ready"] != true {
        return Err(ReadError::Http(
            503,
            "运行环境尚未就绪，请先构建 worker 镜像。",
        ));
    }
    let team_ready = readiness["nativeTeam"] == true;
    if !team_ready && (!input["nativeTeamCapacity"].is_null() || input["planApproval"] == true) {
        return Err(ReadError::Http(503, "当前运行镜像未安装原生团队后端。"));
    }
    if let Some(capacity) = policy.team_capacity.filter(|_| team_ready) {
        input["nativeTeamCapacity"] = capacity.into();
        input["researchMode"] = "skill".into();
        input["workers"] = 1.into();
    } else if let Some(mode) = policy.solo_research_mode {
        input["researchMode"] = mode.into();
    }
    if let Some(preferences) = identity["input"].get("nativeTeamPreferredProfiles") {
        if readiness["nativeTeamPreferences"] != true {
            return Err(ReadError::Http(
                503,
                "当前运行镜像不支持角色偏好。清空偏好后仍可使用原生团队。",
            ));
        }
        input["nativeTeamPreferredProfiles"] = preferences.clone();
    } else {
        input
            .as_object_mut()
            .unwrap()
            .shift_remove("nativeTeamPreferredProfiles");
    }
    if input["researchMode"] == "skill" && input["skillLoading"].is_null() {
        input["skillLoading"] = if provider["harness"].as_str().unwrap_or("codex") == "codex" {
            "native"
        } else {
            "file"
        }
        .into();
    }
    input["coordination"] = "independent".into();
    let classic_plan = input["nativeTeamCapacity"].is_null()
        && (!input["modulePlan"].is_null()
            || research_configuration::selects_experts(&input["researchSelection"]));
    if classic_plan && readiness["rustProofModulePlans"] != true {
        return if app.upstream.is_some() {
            Ok(None)
        } else {
            Err(ReadError::Http(
                503,
                "当前运行镜像不支持 Rust 模块方案，请更新运行镜像。",
            ))
        };
    }
    if input["autoExplain"].is_null() {
        input["autoExplain"] = true.into();
    }
    if input["explanationLanguage"].is_null() {
        input["explanationLanguage"] = "zh".into();
    }
    let configuration = if let Some(selection) = input.get("researchSelection") {
        let raw_owner = app
            .sessions
            .lock()
            .unwrap()
            .proof_owner(session)
            .filter(|raw| digest(raw) == owner)
            .ok_or(EXPIRED)?;
        let environment = input["environment"].as_str().unwrap();
        let source = input["source"].as_str().unwrap();
        let task = input["task"].as_str().unwrap();
        let frozen = if classic_plan {
            let agent = !selection["agent"].is_null();
            let plan = input.get("modulePlan");
            let configuration = super::research_assets::freeze_with_plan(
                &app.data,
                &raw_owner,
                selection,
                environment,
                false,
                plan.filter(|_| !agent),
            )?;
            if agent && plan.is_some_and(|plan| *plan != configuration["modulePlan"]) {
                return Err(ReadError::Http(
                    409,
                    "所选 Agent 的方案与当前自定义方案不同，请清除自定义方案后重新提交。",
                ));
            }
            research_configuration::with_source(configuration, environment, source, task)?
        } else {
            research_configuration::for_source(
                &app.data,
                &raw_owner,
                selection,
                environment,
                input["nativeTeamCapacity"].is_number(),
                source,
                task,
            )?
        };
        if input["nativeTeamCapacity"].is_number()
            && research_configuration::selects_experts(selection)
            && readiness["nativeTeamExpertCards"] != true
        {
            return Err(ReadError::Http(
                503,
                "当前运行镜像不支持个人专家资料。请移除专家资产或更新运行镜像。",
            ));
        }
        Some(frozen)
    } else {
        None
    };
    if classic_plan && let Some(frozen) = &configuration {
        input["modulePlan"] = frozen["modulePlan"].clone();
    }
    if let Some(mut origin) = input.get("budgetOrigin").cloned() {
        origin["source"] = input["source"].clone();
        origin["environment"] = input["environment"].clone();
        let viewer = app
            .sessions
            .lock()
            .unwrap()
            .proof_owner(session)
            .ok_or(EXPIRED)?;
        super::proof_budget_origin::check(&app.data, &viewer, decode(origin)?)?;
    }
    if let Some(origin) = input.get("libraryProposalOrigin") {
        let viewer = app
            .sessions
            .lock()
            .unwrap()
            .proof_owner(session)
            .ok_or(EXPIRED)?;
        super::research_projects::validate_library_proposal_origin(&app.data, &viewer, origin)?;
    }
    let continuation = if from.is_null() {
        Value::Null
    } else {
        let prior =
            super::proof_continuation::freeze(&app.data, owner, &app.trajectories, decode(from)?)?;
        if prior["formalizationId"] != input["formalizationId"] {
            return Err(ReadError::Http(409, "继续研究必须保留原运行的形式化来源。"));
        }
        let mut pinned = prior["continuation"].clone();
        pinned.as_object_mut().unwrap().shift_remove("source");
        input["continueFrom"] = pinned;
        prior["continuation"].clone()
    };
    let formalization = if let Some(id) = input["formalizationId"].as_str() {
        super::proof_formalization::freeze(
            &app.data,
            owner,
            decode(json!({
                "id":id,"source":input["source"],"environment":input["environment"]
            }))?,
        )?
    } else {
        Value::Null
    };
    let now = chrono::Utc::now().timestamp_millis();
    let at = millis(now);
    let work = Work {
        input,
        continuation,
        formalization,
        configuration,
    };
    let prepared = work.prepare(
        &app.data.join("owners").join(owner),
        provider,
        &key,
        at.clone(),
    )?;
    let creation = submission.request_id.as_ref().map(|request_id| {
        json!({
            "schema":"theorem-os.web-creation.v1", "requestId":request_id,
            "digest":digest(&canonical_json(&identity)),
        })
    });

    let mut sessions = app.sessions.lock().unwrap();
    if !sessions.admission_current(&app.data, cookies, session, now)? {
        return Err(EXPIRED);
    }
    let raw_owner = sessions
        .proof_owner(session)
        .filter(|raw| digest(raw) == owner)
        .ok_or(EXPIRED)?;
    let _lock = super::run_share_lock::lock(&app.data)?;
    // A disconnected HTTP client can release its request guard before this writer returns.
    // Check the durable identity again while holding the lock that protects publication.
    if let Some(run) = proof_replay::saved(&app.data, owner, submission, provider)? {
        let body =
            sessions.proof_replay_view(&app.data, cookies, session, submission, provider, run)?;
        return Ok(Some((200, body)));
    }
    if let Some(error) = queue_rejection(app, &mut sessions, owner)? {
        return Ok(Some((429, json!({"error":error}))));
    }
    let allowance = sessions.proof_allowance(session);
    if let Some((account, limits)) = &allowance
        && !quota::take(&app.data, account, limits, quota::Kind::Runs, now)?
    {
        return Ok(Some((
            429,
            json!({"error":quota::refusal(limits, quota::Kind::Runs)}),
        )));
    }
    let run = match publish(app, &mut sessions, &raw_owner, prepared, creation) {
        Ok(run) => run,
        Err(error) => {
            if let Some((account, limits)) = allowance {
                let _ = quota::refund(&app.data, &account, &limits, quota::Kind::Runs, now);
            }
            return Err(error);
        }
    };
    let _ = sessions.submission_milestone(session, &at);
    if submission.save_key && !typed.is_empty() {
        sessions.save_proof_key(&app.data, session, provider, &typed);
    }
    // The job is already committed even if a subsequent vault read fails.
    let body = sessions
        .proof_replay_view(
            &app.data,
            cookies,
            session,
            submission,
            provider,
            run.clone(),
        )
        .unwrap_or_else(|_| json!({"run":run,"keySaveFailed":true}));
    Ok(Some((201, body)))
}
