use super::*;
use crate::{
    formalization_binding::value_digest,
    formalization_reads,
    formalization_write::{Admission, Input},
    quota,
};

const UNAVAILABLE: ReadError = ReadError::Http(503, "服务暂时不可用。");

impl Sessions {
    pub(in crate::identity) fn formalization_provider_choices(
        &self,
        session: &Session,
    ) -> Result<Vec<Value>, ReadError> {
        let context = &self.settings.as_ref().ok_or(UNAVAILABLE)?.context;
        let mut choices = Vec::new();
        for configured in context["base"]["providers"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let mut provider = configured.clone();
            if let Some(account) = &session.account
                && let Some(id) = provider["id"].as_str()
                && let Some(url) = context["accountUrls"][&account.id][id].as_str()
            {
                provider["baseUrl"] = url.into();
            }
            if formalization_reads::provider(&provider).is_some() {
                choices.push(provider);
            }
        }
        Ok(choices)
    }

    pub(crate) fn admit_formalization(
        &self,
        admission: Admission<'_>,
    ) -> Result<(u16, Value), ReadError> {
        let Admission {
            root,
            queue,
            owner,
            session,
            readiness,
            input,
        } = admission;
        let session = self.active.get(session).ok_or(UNAVAILABLE)?;
        let settings = self.settings.as_ref().ok_or(UNAVAILABLE)?;
        let providers = self.formalization_provider_choices(session)?;
        let provider = if let Some(id) = input.provider_id.as_deref() {
            providers.into_iter().find(|provider| provider["id"] == id)
        } else {
            providers.into_iter().next()
        }
        .ok_or(ReadError::Http(
            409,
            "当前服务没有配置这个题目使用的模型服务。",
        ))?;
        let provider_id = provider["id"].as_str().ok_or(UNAVAILABLE)?;
        let model = input
            .model
            .as_deref()
            .unwrap_or(if provider_id == "sub2api" {
                "deepseek-flash"
            } else {
                "gpt-6.1-sol"
            });
        if provider_id == "sub2api" && model != "deepseek-flash" {
            return Err(ReadError::Http(
                400,
                "Sub2API 形式化目前支持 deepseek-flash 模型。",
            ));
        }
        let effort = input.effort.as_deref().unwrap_or("high");
        let research_effort = input
            .research_effort
            .as_deref()
            .or(input.effort.as_deref())
            .or(settings.context["base"]["defaults"]["effort"].as_str())
            .unwrap_or("high");
        let environment = input
            .environment
            .as_deref()
            .or(settings.context["base"]["defaults"]["environment"].as_str())
            .unwrap_or("mathlib");
        let creation = creation(
            &input,
            environment,
            effort,
            research_effort,
            model,
            &provider,
        );
        if let Some(previous) = queue.replay(owner, &creation)? {
            return Ok((200, json!({"formalization":previous})));
        }
        if readiness["ready"] != true || settings.context["formalization"]["enabled"] != true {
            return Err(ReadError::Http(503, "形式化运行环境尚未就绪。"));
        }
        if input.solve && readiness["nativeTeam"] != true {
            return Err(ReadError::Http(503, "当前运行镜像未安装原生团队后端。"));
        }
        let admin = session.account.as_ref().is_some_and(|account| {
            settings
                .auth
                .as_ref()
                .is_some_and(|auth| auth.admins.contains(account.login()))
        });
        let api_key = self.resolve_provider_key(root, session, &provider, &input.api_key)?;
        if record(&root.join("operations/maintenance.json"))?.is_some_and(|v| v["enabled"] == true)
        {
            return Err(ReadError::Http(
                503,
                "服务正在维护，暂不接收新任务；已有任务会继续，历史与下载仍可使用。",
            ));
        }
        if !crate::community_account::writable(root)? {
            return Err(ReadError::Http(503, "存储空间暂时不足，请稍后重试。"));
        }
        let secretless_provider = ["id", "name", "baseUrl", "harness", "execution"]
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), provider.get(name)?.clone())))
            .collect::<serde_json::Map<_, _>>();
        let worker_provider = json!(secretless_provider);
        let created = crate::session_http::millis(chrono::Utc::now().timestamp_millis());
        let id = fs::read_to_string("/proc/sys/kernel/random/uuid")?
            .trim()
            .to_owned();
        let seconds = input.max_run_seconds.unwrap_or(0.0) as u64;
        let tokens = input.max_total_tokens.unwrap_or(0.0) as u64;
        let mut item = json!({
            "id":id,"original":input.original,"environment":environment,"model":model,"providerId":provider_id,
            "contextProtocol":"kernel-v3","reviewMode":"direct","maxRunSeconds":seconds,"maxTotalTokens":tokens,
            "maxRounds":0,"maxPlanningRounds":0,"research":input.research,"researchEffort":research_effort,
            "autoExplain":input.auto_explain.unwrap_or(true),"explanationLanguage":input.explanation_language.as_deref().unwrap_or("zh"),
            "effort":effort,"status":"queued","createdAt":created,"updatedAt":created,
            "progress":{"phase":"queued","updatedAt":created},
        });
        if input.solve {
            item["workflow"] = "solve".into();
        }
        if input.human_review {
            item["humanReview"] = true.into();
        }
        let raw_owner = session.account.as_ref().map_or_else(
            || session.id.clone(),
            |account| format!("account:{}", account.id),
        );
        let mut saved = json!({"owner":raw_owner,"formalization":item,"provider":worker_provider});
        if !creation.is_null() {
            saved["creation"] = creation;
        }
        let work = json!({
            "id":id,"original":input.original,"environment":environment,"model":model,
            "effort":effort,"provider":worker_provider,"apiKey":api_key,
            "contextProtocol":"kernel-v3","reviewMode":"direct","maxRunSeconds":seconds,
            "maxTotalTokens":tokens,"maxRounds":0,"maxPlanningRounds":0,"reviewers":2,
        });
        let limits = &settings.context["quota"];
        let billed = session
            .account
            .as_ref()
            .filter(|_| !admin && limits.is_object());
        let now = chrono::Utc::now().timestamp_millis();
        let kind = quota::Kind::Formalizations;
        if let Some(account) = billed
            && !quota::take(root, &account.id, limits, kind, now)?
        {
            return Ok((429, json!({"error":quota::refusal(limits, kind)})));
        }
        let result = queue.create(owner, saved, work);
        if let Some(account) = billed
            && !matches!(result, Ok((201, _)))
        {
            quota::refund(root, &account.id, limits, kind, now)?;
        }
        result.map(|(status, value)| (status, json!({"formalization":value})))
    }
}

fn creation(
    input: &Input,
    environment: &str,
    effort: &str,
    research_effort: &str,
    model: &str,
    provider: &Value,
) -> Value {
    let Some(id) = &input.request_id else {
        return Value::Null;
    };
    let mut frozen = json!({
        "original":input.original,"environment":environment,"effort":effort,"model":model,
        "provider":{"id":provider["id"],"baseUrl":provider["baseUrl"]},"solve":input.solve,"humanReview":input.human_review,
        "maxRunSeconds":input.max_run_seconds.unwrap_or(0.0),"maxTotalTokens":input.max_total_tokens.unwrap_or(0.0),
        "research":input.research,
    });
    if research_effort != effort {
        frozen["researchEffort"] = research_effort.into();
    }
    if let Some(auto) = input.auto_explain {
        frozen["autoExplain"] = auto.into();
    }
    if let Some(language) = &input.explanation_language {
        frozen["explanationLanguage"] = language.clone().into();
    }
    json!({"schema":"theorem-os.web-creation.v1","requestId":id,"digest":value_digest(&frozen)})
}
