use super::{ReadError, Sessions};
use crate::papers::Choice;
use std::path::Path;

impl Sessions {
    pub(crate) fn provider_choices(
        &self,
        root: &Path,
        session: &str,
        only_codex: bool,
    ) -> Result<Vec<Choice>, ReadError> {
        const UNAVAILABLE: ReadError = ReadError::Http(503, "服务暂时不可用。");
        let settings = self.settings.as_ref().ok_or(UNAVAILABLE)?;
        let session = self.active.get(session).ok_or(UNAVAILABLE)?;
        let account = session.account.as_ref();
        let context = &settings.context;
        let mut choices = Vec::new();

        for provider in context["base"]["providers"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if only_codex
                && provider
                    .get("harness")
                    .is_some_and(|harness| harness != "codex")
            {
                continue;
            }
            let id = provider["id"].as_str().ok_or(UNAVAILABLE)?;
            let name = provider["name"].as_str().ok_or(UNAVAILABLE)?;
            let default_url = provider["baseUrl"].as_str().ok_or(UNAVAILABLE)?;
            let url = account
                .and_then(|account| context["accountUrls"][&account.id][id].as_str())
                .unwrap_or(default_url);
            let saved = self.saved_provider_key(root, session, id, url)?;
            let server = self
                .server_provider_key(session, id, url)
                .map(str::to_owned);
            choices.push(Choice {
                id: id.into(),
                name: name.into(),
                base_url: url.into(),
                saved,
                server,
            });
        }
        Ok(choices)
    }
}
