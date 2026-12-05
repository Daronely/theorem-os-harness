use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::LazyLock};

const MAX_TEXT: usize = 32_768;
static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap());

pub(crate) struct Feed {
    hidden: Regex,
    secrets: Vec<String>,
}

impl Feed {
    pub(crate) fn new<'a>(
        hidden: impl IntoIterator<Item = &'a Path>,
        secrets: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self, regex::Error> {
        let mut paths: Vec<_> = hidden
            .into_iter()
            .filter(|path| path.is_absolute() && path.parent().is_some())
            .filter_map(Path::to_str)
            .collect();
        paths.sort_unstable_by_key(|path| (std::cmp::Reverse(path.len()), *path));
        paths.dedup();
        let paths = paths.into_iter().map(regex::escape).collect::<Vec<_>>();
        Ok(Self {
            hidden: Regex::new(&format!(
                r#"(?:{})(?:/[^\s'"{{}}()<>;|&]*)?"#,
                paths.join("|")
            ))?,
            secrets: secrets
                .into_iter()
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    }

    pub(crate) fn completed(&self, worker: &str, worktree: &Path, params: &Value) {
        if let Some(action) = self.project(worker, worktree, params) {
            // The hosted solver's stdout is private to the Web worker.
            println!("{}", json!({"event":"web_agent_action","action":action}));
        }
    }

    fn project(&self, worker: &str, worktree: &Path, params: &Value) -> Option<Value> {
        let item = &params["item"];
        let kind = match item["type"].as_str()? {
            "agentMessage" => "message",
            "plan" => "plan",
            _ => return None,
        };
        let thread = params["threadId"].as_str()?;
        let turn = params["turnId"].as_str()?;
        let id = item["id"].as_str().filter(|id| !id.is_empty())?;
        let id = Sha256::digest(serde_json::to_vec(&(thread, turn, id)).ok()?);
        let mut text = ANSI.replace_all(item["text"].as_str()?, "").into_owned();
        for key in &self.secrets {
            text = text.replace(key, "[REDACTED]");
        }
        let text = relative_paths(&text, worktree.to_str()?);
        let shown = self.hidden.replace_all(&text, "…");
        let shown = shown.trim();
        if shown.is_empty() {
            return None;
        }
        let mut action = json!({
            "workerId":worker,"itemId":format!("{id:x}"),"phase":"completed","kind":kind,"status":"done"
        });
        if kind == "message" && item["phase"] == "commentary" {
            action["textSource"] = "commentary".into();
        }
        let mut units = 0;
        let mut ellipsis_at = 0;
        for (i, character) in shown.char_indices() {
            units += character.len_utf16();
            if units > MAX_TEXT {
                action["text"] = format!("{}…", &shown[..ellipsis_at]).into();
                action["textClipped"] = true.into();
                return Some(action);
            }
            if units < MAX_TEXT {
                ellipsis_at = i + character.len_utf8();
            }
        }
        action["text"] = shown.into();
        Some(action)
    }
}

fn relative_paths(text: &str, worktree: &str) -> String {
    let mut shown = String::new();
    let mut last = 0;
    for (start, _) in text.match_indices(worktree) {
        let end = start + worktree.len();
        if text
            .as_bytes()
            .get(end)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(byte))
        {
            continue;
        }
        shown.push_str(&text[last..start]);
        shown.push('.');
        last = end;
    }
    shown.push_str(&text[last..]);
    shown
}
