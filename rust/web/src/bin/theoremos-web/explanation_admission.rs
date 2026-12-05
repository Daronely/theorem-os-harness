//! Resolve an authenticated browser's explanation request before it reaches the queue.
use super::{ReadError, Sessions};
use crate::{proof_explanations, quota};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExplanationInput {
    target: String,
    language: String,
    #[serde(default)]
    api_key: String,
}

const BAD_BODY: ReadError = ReadError::Http(400, "请检查讲解的目标定理、语言与 API Key。");
const UNAVAILABLE: ReadError = ReadError::Http(503, "服务暂时不可用。");

impl ExplanationInput {
    pub fn parse(value: Value) -> Result<Self, ReadError> {
        let input: Self = serde_json::from_value(value).map_err(|_| BAD_BODY)?;
        if !(1..=512).contains(&input.target.encode_utf16().count())
            || !matches!(input.language.as_str(), "zh" | "en")
            || (!input.api_key.is_empty()
                && (!(8..=4096).contains(&input.api_key.len())
                    || !input.api_key.bytes().all(|c| (0x21..=0x7e).contains(&c))))
        {
            return Err(BAD_BODY);
        }
        Ok(input)
    }
}

impl Sessions {
    pub(crate) fn automatic_proof_explanations(
        &self,
        owner: &str,
        run: &Value,
        provider: &Value,
        api_key: &str,
    ) -> bool {
        if run["autoExplain"] == false
            || run["model"] != "deepseek-flash"
            || !proof_explanations::gateway(provider)
        {
            return true;
        }
        let Some(settings) = self.settings.as_ref() else {
            return false;
        };
        let Some(queue) = &self.explanations else {
            return false;
        };
        let proof = run["result"]["proof"].as_str().unwrap_or_default();
        let (targets, _) =
            proof_explanations::targets(run["source"].as_str().unwrap_or_default(), proof);
        if targets.is_empty() {
            return true;
        }
        let effort = match run["effort"].as_str() {
            Some("low") => "low",
            Some("medium" | "high") => "high",
            _ => "max",
        };
        let request = json!({
            "action":"automatic", "owner":owner, "runId":run["id"],
            "request": {
                "targets":targets, "language":run["explanationLanguage"].as_str().unwrap_or("zh"),
                "provider":provider, "apiKey":api_key, "model":run["model"], "effort":effort,
            }
        });
        let Ok(request) = serde_json::from_value(request) else {
            return false;
        };
        queue.dispatch(request, &settings.context["explanation"])["error"].is_null()
    }

    pub fn charge_automatic_explanation(
        &self,
        root: &Path,
        owner: &str,
    ) -> std::result::Result<(), &'static str> {
        let settings = self.settings.as_ref().ok_or("explanation_failed")?;
        let limits = &settings.context["quota"];
        let (Some(auth), Some(account_id)) = (
            settings.auth.as_ref().filter(|_| limits.is_object()),
            owner.strip_prefix("account:"),
        ) else {
            return Ok(());
        };
        let accounts = super::admin_accounts::accounts(root).map_err(|_| "explanation_failed")?;
        let account = accounts
            .iter()
            .find(|account| account["id"] == account_id)
            .ok_or("explanation_account_unavailable")?;
        if auth.admins.contains(super::admin_accounts::login(account)) {
            return Ok(());
        }
        if quota::take(
            root,
            account_id,
            limits,
            quota::Kind::Explanations,
            chrono::Utc::now().timestamp_millis(),
        )
        .map_err(|_| "explanation_failed")?
        {
            Ok(())
        } else {
            Err("explanation_quota_exhausted")
        }
    }

    pub fn explanation_image(&self) -> Result<String, ReadError> {
        self.settings
            .as_ref()
            .and_then(|settings| settings.context["workerImage"].as_str())
            .map(str::to_owned)
            .ok_or(UNAVAILABLE)
    }

    pub fn admit_explanation(
        &self,
        root: &Path,
        session_id: &str,
        owner: &str,
        run_id: &str,
        input: &ExplanationInput,
        enqueue: bool,
    ) -> Result<(u16, Value), ReadError> {
        let session = self.active.get(session_id).ok_or(UNAVAILABLE)?;
        let settings = self.settings.as_ref().ok_or(UNAVAILABLE)?;
        let queue = self.explanations.as_ref().ok_or(UNAVAILABLE)?;
        let sample = (run_id == crate::run_reads::SAMPLE)
            .then(|| self.sample())
            .flatten();
        let saved = if let Some(sample) = sample {
            sample.clone()
        } else {
            proof_explanations::owned_run(root, owner, run_id)?
        };
        let run = &saved["run"];
        let proof = proof_explanations::proof(run)?;
        let provider = self
            .explanation_provider(session_id, run, sample.is_some())
            .map_err(|reason| {
                ReadError::Http(
                    409,
                    match reason {
                        "sample" => "示例运行只读，不能生成讲解。",
                        "not_accepted" => "只有通过独立验收的运行可以生成讲解。",
                        "provider" => "证明讲解目前只支持 Sub2API 模型服务。",
                        "model" => "证明讲解目前只支持 deepseek-flash 模型。",
                        _ => "当前服务不提供证明讲解。",
                    },
                )
            })?;
        let (targets, _) =
            proof_explanations::targets(run["source"].as_str().unwrap_or_default(), proof);
        if !targets.contains(&input.target) {
            return Err(ReadError::Http(400, "目标定理不在原题中。"));
        }
        let admin = session.account.as_ref().is_some_and(|account| {
            settings
                .auth
                .as_ref()
                .is_some_and(|auth| auth.admins.contains(account.login()))
        });
        let api_key = self.resolve_provider_key(root, session, &provider, &input.api_key)?;
        if !enqueue {
            return Ok((200, Value::Null));
        }
        let limits = &settings.context["quota"];
        let billed = session
            .account
            .as_ref()
            .filter(|_| !admin && limits.is_object());
        let now = chrono::Utc::now().timestamp_millis();
        let kind = quota::Kind::Explanations;
        if let Some(account) = billed
            && !quota::take(root, &account.id, limits, kind, now)?
        {
            return Ok((429, json!({"error":quota::refusal(limits,kind)})));
        }
        let reply = queue.create(
            saved["owner"].as_str().unwrap().to_owned(),
            run_id.to_owned(),
            crate::explanation_queue::Input {
                target: input.target.clone(),
                targets: Vec::new(),
                language: input.language.clone(),
                api_key,
                provider,
                model: "deepseek-flash".into(),
                effort: proof_explanations::effort(&run["effort"]).into(),
            },
            &settings.context["explanation"],
        );
        if reply.0 != 201
            && let Some(account) = billed
        {
            quota::refund(root, &account.id, limits, kind, now)?;
        }
        Ok(reply)
    }
}
