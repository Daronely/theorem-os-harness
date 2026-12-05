//! Start proof research from the evidence of the confirmed formalization.
use super::*;
use crate::{proof_formalization, proof_submit, provider_config, run_share_lock, session_http};

const UNAVAILABLE: ReadError = ReadError::Http(503, "自动证明运行环境尚未就绪。");
const EXPIRED: ReadError = ReadError::Http(401, "会话已过期，请刷新页面。");

pub(super) struct RetrySession {
    pub cookies: String,
    pub id: String,
}

fn candidate_digest(evidence: &Value) -> String {
    value_digest(&json!({
        "requestDigest":evidence["requestDigest"],
        "inputDigest":evidence["inputDigest"],
        "sourceSha256":evidence["sourceSha256"],
        "snapshotDigest":evidence["snapshotDigest"],
        "targets":evidence["targets"],
    }))
}

fn budget(research: &Value, key: &str, min: u64, max: u64) -> Result<u64> {
    let Some(value) = research.get(key) else {
        return Ok(0);
    };
    // Older Rust records serialize these validated integers as JSON floats.
    value
        .as_f64()
        .filter(|value| {
            *value == 0.0 || (value.fract() == 0.0 && (min as f64..=max as f64).contains(value))
        })
        .map(|value| value as u64)
        .ok_or(ReadError::Http(409, "保存的证明研究预算无效。"))
}

fn prior_run(
    directory: &Path,
    owner: &str,
    task: &str,
    evidence: &Value,
    candidate: &str,
) -> Result<Option<String>> {
    let mut latest: Option<(String, String)> = None;
    for entry in entries(&directory.join("runs"))? {
        let Some(id) = entry
            .file_name()
            .to_str()
            .filter(|id| formalization_reads::id(id))
            .map(str::to_owned)
        else {
            continue;
        };
        let Some(saved) = record(&entry.path().join("run.json"))? else {
            continue;
        };
        let run = &saved["run"];
        if saved["owner"] != owner
            || run["id"] != id
            || run["formalizationId"] != task
            || !run["continueFrom"].is_null()
            || run["source"] != evidence["candidate"]["source"]
            || run["environment"] != evidence["request"]["environment"]
            || matches!(
                run["formalization"]["confirmation"].as_str(),
                Some("rejected" | "interrupted" | "superseded")
            )
            || run["formalization"]["candidateDigest"]
                .as_str()
                .is_some_and(|saved| saved != candidate)
        {
            continue;
        }
        let candidate = (run["createdAt"].as_str().unwrap_or_default().to_owned(), id);
        if latest.as_ref().is_none_or(|previous| &candidate > previous) {
            latest = Some(candidate);
        }
    }
    Ok(latest.map(|(_, id)| id))
}

impl Queue {
    pub(super) async fn handoff(
        self: &Arc<Self>,
        task: Task,
        retry: Option<RetrySession>,
        key: String,
    ) -> (u16, Value) {
        let Some(app) = self.service.get().and_then(Weak::upgrade) else {
            return (503, json!({"error":"自动证明运行环境尚未就绪。"}));
        };
        let readiness = session_http::probe_worker(&self.image).await;
        let queue = self.clone();
        let result = tokio::task::spawn_blocking(move || {
            queue.handoff_run(&app, &task, retry.as_ref(), key, &readiness)
        })
        .await;
        match result {
            Ok(Ok(reply)) => reply,
            Ok(Err(ReadError::Http(code, error))) => (code as u16, json!({"error":error})),
            _ => (503, json!({"error":"自动证明运行环境尚未就绪。"})),
        }
    }

    fn handoff_run(
        &self,
        app: &App,
        task: &Task,
        retry: Option<&RetrySession>,
        key: String,
        readiness: &Value,
    ) -> Result<(u16, Value)> {
        let mut sessions = app.sessions.lock().unwrap();
        let state = self.state.lock().unwrap();
        let live = if retry.is_some() {
            state.handoffs.get(task) == Some(&true)
        } else {
            state
                .running
                .get(&Key {
                    task: task.clone(),
                    audit: false,
                })
                .is_some_and(|entry| entry.cancel.is_some())
        };
        if !live {
            return Err(MISSING);
        }
        if state.closing {
            return Err(UNAVAILABLE);
        }
        let saved = self.load(task)?;
        let item = &saved["formalization"];
        if item["workflow"] != "solve" || item["confirmedAt"].as_str().is_none_or(str::is_empty) {
            return Err(ReadError::Http(409, "这份形式化不能用于新的证明。"));
        }
        let owner = saved["owner"].as_str().ok_or(MISSING)?;
        let provider = sessions.formalization_handoff_provider(
            &self.root,
            owner,
            &saved,
            retry.map(|actor| (actor.cookies.as_str(), actor.id.as_str())),
        )?;
        let evidence = proof_formalization::confirmed_evidence(&self.dir(task), &saved)?;
        let candidate = candidate_digest(&evidence);
        let directory = self.owners(&task.owner);
        let _run_lock = run_share_lock::lock(&self.root)?;
        if let Some(id) = item["runId"].as_str().map(str::to_owned).or(prior_run(
            &directory, owner, &task.id, &evidence, &candidate,
        )?) {
            return Ok((200, json!({"runId":id})));
        }
        let key = match retry {
            Some(retry) => sessions.proof_provider(
                &retry.id,
                provider["id"].as_str().ok_or(EXPIRED)?,
                Some(&key),
            )?["apiKey"]
                .as_str()
                .ok_or(EXPIRED)?
                .to_owned(),
            None if provider_config::valid_key(&key) => key,
            None => return Err(ReadError::Http(409, "这份形式化不能用于新的证明。")),
        };
        if readiness["ready"] != true {
            return Err(UNAVAILABLE);
        }
        if readiness["nativeTeam"] != true {
            return Err(ReadError::Http(503, "当前运行镜像未安装原生团队后端。"));
        }
        if retry.is_some() {
            if record(&self.root.join("operations/maintenance.json"))?
                .is_some_and(|v| v["enabled"] == true)
            {
                return Err(ReadError::Http(
                    503,
                    "服务正在维护，暂不接收新任务；已有任务会继续，历史与下载仍可使用。",
                ));
            }
            if !crate::community_account::writable(&self.root)? {
                return Err(ReadError::Http(503, "存储空间暂时不足，请稍后重试。"));
            }
        }
        if let Some(error) = proof_submit::queue_rejection(app, &mut sessions, &task.owner)? {
            return Ok((429, json!({"error":error})));
        }
        let provider = ["id", "name", "baseUrl", "harness", "execution"]
            .into_iter()
            .filter_map(|field| Some((field.to_owned(), provider.get(field)?.clone())))
            .collect::<serde_json::Map<_, _>>();
        let mut input = json!({
            "providerId":provider["id"], "model":item["model"],
            "effort":item.get("researchEffort").unwrap_or(&item["effort"]),
            "source":evidence["candidate"]["source"], "environment":evidence["request"]["environment"],
            "task":"依据自然语言原题及其 Lean 陈述，证明全部目标，保留所有定义、假设与声明。",
            "maxRunSeconds":budget(&item["research"], "maxRunSeconds", 30, 900)?,
            "maxTurns":budget(&item["research"], "maxTurns", 1, 20)?,
            "maxTotalTokens":budget(&item["research"], "maxTotalTokens", 10_000, 100_000_000)?,
            "workers":1, "coordination":"independent", "researchMode":"skill", "skillLoading":"native",
            "nativeTeamCapacity":4, "formalizationId":task.id,
            "autoExplain":item["autoExplain"].as_bool().unwrap_or(true),
            "explanationLanguage":item["explanationLanguage"].as_str().unwrap_or("zh"),
        });
        if item["humanReview"] == true {
            input["planApproval"] = true.into();
        }
        let mut formalization = proof_formalization::binding(&saved, evidence);
        formalization["provenance"]["candidateDigest"] = candidate.into();
        if item.get("confirmation").is_none() {
            formalization["provenance"]["confirmation"] = "automatic".into();
        }
        if let Some(mode) = item.get("reviewMode") {
            formalization["provenance"]["reviewMode"] = mode.clone();
        }
        let work = proof_submit::Work {
            input,
            formalization,
            continuation: Value::Null,
            configuration: None,
        };
        let prepared = work.prepare(&directory, &Value::Object(provider), &key, now())?;
        // The proof is part of the already admitted formalization. Do not charge a second allowance.
        let run = proof_submit::publish(app, &mut sessions, owner, prepared, None)?;
        sessions.proof_milestone(owner, "firstRunAt");
        Ok((200, json!({"runId":run["id"]})))
    }
}
