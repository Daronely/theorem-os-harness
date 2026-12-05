//! Resolve the endpoint and credential together so a saved or server key stays bound to its URL.
use super::{ReadError, Session, Sessions};
use crate::vault;
use serde_json::{Value, json};
use std::path::Path;

pub(super) const NO_KEY: ReadError = ReadError::Http(400, "请填写 API Key。");
const PROVIDER_MISSING: ReadError = ReadError::Http(400, "该模型服务尚未配置。");
const SESSION_EXPIRED: ReadError = ReadError::Http(401, "会话已过期，请刷新页面。");

impl Sessions {
    pub(crate) fn proof_replay_view(
        &mut self,
        root: &Path,
        cookies: &str,
        session: &str,
        submission: &crate::proof_input::Submission,
        provider: &Value,
        mut run: Value,
    ) -> Result<Value, ReadError> {
        if !self.admission_current(
            root,
            cookies,
            session,
            chrono::Utc::now().timestamp_millis(),
        )? {
            return Err(SESSION_EXPIRED);
        }
        let settings = self.settings.as_ref().ok_or(SESSION_EXPIRED)?;
        let session = self.active.get(session).ok_or(SESSION_EXPIRED)?;
        if run["status"] == "queued" {
            let owner = if let Some(account) = &session.account {
                format!("account:{}", account.id)
            } else {
                session.id.clone()
            };
            if let Some(position) = self
                .research
                .positions(&owner)
                .remove(run["id"].as_str().unwrap_or_default())
            {
                run["queue"] = position;
            }
        }
        let mut response = json!({"run":run});
        if settings.context["vault"] == true {
            let keys = match (&session.account, &self.providers) {
                (Some(account), Some(providers)) => {
                    let public = providers.public();
                    let providers = public
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|p| providers.effective(p["id"].as_str()?, Some(&account.id)))
                        .collect::<Vec<_>>();
                    vault::list(root, &account.id, &providers)?
                }
                _ => Vec::new(),
            };
            response["savedKeys"] = json!(keys);
            let typed = submission.input["apiKey"].as_str().unwrap_or_default();
            if submission.save_key
                && !typed.is_empty()
                && session.account.is_some()
                && self
                    .saved_provider_key(
                        root,
                        session,
                        provider["id"].as_str().unwrap_or_default(),
                        provider["baseUrl"].as_str().unwrap_or_default(),
                    )?
                    .as_deref()
                    != Some(typed)
            {
                response["keySaveFailed"] = true.into();
            }
        }
        Ok(response)
    }

    pub(super) fn provider_for(&self, session: &Session, id: &str) -> Option<Value> {
        self.providers.as_ref()?.effective(
            id,
            session.account.as_ref().map(|account| account.id.as_str()),
        )
    }

    pub(super) fn server_provider_key(
        &self,
        session: &Session,
        id: &str,
        url: &str,
    ) -> Option<&str> {
        let account = session.account.as_ref()?;
        let auth = self.settings.as_ref()?.auth.as_ref()?;
        let providers = self.providers.as_ref()?;
        if !auth.admins.contains(account.login()) || providers.find(id)?["baseUrl"] != url {
            return None;
        }
        providers.admin_key(id)
    }

    pub(super) fn saved_provider_key(
        &self,
        root: &Path,
        session: &Session,
        id: &str,
        url: &str,
    ) -> Result<Option<String>, ReadError> {
        let vault_enabled = self
            .settings
            .as_ref()
            .is_some_and(|settings| settings.context["vault"] == true);
        match session.account.as_ref() {
            Some(account) if vault_enabled => vault::get(root, &account.id, id, url),
            _ => Ok(None),
        }
    }

    pub(super) fn resolve_provider_key(
        &self,
        root: &Path,
        session: &Session,
        provider: &Value,
        entered: &str,
    ) -> Result<String, ReadError> {
        if !entered.is_empty() {
            return crate::provider_config::valid_key(entered)
                .then(|| entered.to_owned())
                .ok_or(NO_KEY);
        }
        let id = provider["id"].as_str().ok_or(PROVIDER_MISSING)?;
        let url = provider["baseUrl"].as_str().ok_or(PROVIDER_MISSING)?;
        self.saved_provider_key(root, session, id, url)?
            .or_else(|| {
                self.server_provider_key(session, id, url)
                    .map(str::to_owned)
            })
            .ok_or(NO_KEY)
    }

    pub(crate) fn proof_provider(
        &self,
        session: &str,
        provider: &str,
        entered: Option<&str>,
    ) -> Result<Value, ReadError> {
        let settings = self.settings.as_ref().ok_or(SESSION_EXPIRED)?;
        let session = self.active.get(session).ok_or(SESSION_EXPIRED)?;
        let provider = self
            .provider_for(session, provider)
            .ok_or(PROVIDER_MISSING)?;
        if let Some(entered) = entered {
            let root = settings.context["dataRoot"].as_str().ok_or_else(|| {
                ReadError::Invalid("workbench data directory is unavailable".into())
            })?;
            let key = self.resolve_provider_key(Path::new(root), session, &provider, entered)?;
            return Ok(json!({"apiKey":key}));
        }
        Ok(json!({"provider":provider}))
    }
}
