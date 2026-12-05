use super::{MISSING, now, uuid};
use crate::record_file::write_record;
use crate::{
    ReadError, explanation_queue, formalization_reads, identity, proof_explanations, run_reads,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

pub(super) struct Records(pub(super) PathBuf);

pub(super) struct Resources {
    pub(super) run: Option<Value>,
    pub(super) formalization: Option<Value>,
}
type Live = HashMap<String, Value>;
const RESTARTED: &str = "服务重启，回答已中断。可以重新发送这个问题。";

fn collapse(text: &str) -> String {
    text.split(theoremos_lean::declarations::whitespace)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn title(text: &str) -> String {
    String::from_utf16_lossy(&text.encode_utf16().take(80).collect::<Vec<_>>())
}

fn opening(run: &Value) -> (String, String) {
    let source = run["source"].as_str().unwrap_or_default();
    let task = run["task"]
        .as_str()
        .unwrap_or_default()
        .trim_matches(theoremos_lean::declarations::whitespace);
    let n = source
        .split(|ch| ch != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(n.saturating_add(1).max(3));
    let code = format!(
        "{fence}lean\n{}\n{fence}",
        source.trim_end_matches(theoremos_lean::declarations::whitespace)
    );
    let text = if task.is_empty() {
        code
    } else {
        format!("{task}\n\n{code}")
    };
    let original = run["title"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| (!task.is_empty()).then_some(task))
        .unwrap_or(source);
    (title(&collapse(original)), text)
}

fn update_opening(value: &mut Value, resources: &Resources) -> bool {
    let Some(run) = &resources.run else {
        return false;
    };
    if resources.formalization.is_some()
        || !run["formalization"].is_null()
        || value["messages"][0]["role"] != "user"
        || value["messages"][0]["text"] != run["source"]
    {
        return false;
    }
    let source = run["source"].as_str().unwrap_or_default();
    let (new_title, text) = opening(run);
    let whitespace = regex::Regex::new(r"[\s\u{feff}]+").unwrap();
    if value["title"] == title(&whitespace.replace_all(source, " ")) {
        value["title"] = new_title.into();
    }
    value["messages"][0]["text"] = text.into();
    true
}

fn runs(path: &Path, owner: &str, id: &str) -> Result<Option<Value>, ReadError> {
    if !explanation_queue::run_id(id) {
        return Ok(None);
    }
    match proof_explanations::owned_run(path, owner, id) {
        Ok(mut record) => Ok(Some(record["run"].take())),
        Err(ReadError::Http(404, _)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn paths(dir: &Path) -> Result<Vec<PathBuf>, ReadError> {
    match fs::read_dir(dir) {
        Ok(iter) => Ok(iter
            .map(|e| e.map(|entry| entry.path()))
            .collect::<io::Result<Vec<_>>>()?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn messages(value: &Value) -> &[Value] {
    value["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub(super) fn messages_mut(value: &mut Value) -> &mut Vec<Value> {
    value["messages"]
        .as_array_mut()
        .expect("validated conversation record")
}

pub(super) fn interrupted(message: &mut Value, reason: &str) {
    message["status"] = "interrupted".into();
    message["error"] = reason.into();
}

fn reconcile_guidance(root: &Path, owner: &str, value: &mut Value) -> Result<bool, ReadError> {
    let mut changed = false;
    for message in messages_mut(value) {
        let guidance = &message["guidance"];
        if matches!(
            guidance["receipt"]["status"].as_str(),
            Some("delivered" | "failed" | "rejected")
        ) {
            continue;
        }
        let (Some(run_id), Some(id)) =
            (guidance["runId"].as_str(), guidance["input"]["id"].as_str())
        else {
            continue;
        };
        let Some(run) = runs(root, owner, run_id)? else {
            continue;
        };
        let file = root
            .join("owners")
            .join(owner)
            .join("runs")
            .join(run_id)
            .join("commands")
            .join(format!("{}.json", identity::digest(id)));
        let Some(saved) = identity::record(&file)? else {
            continue;
        };
        let receipt = run_reads::receipt(&run, saved, id);
        if receipt["id"] != id {
            return Err(ReadError::Http(409, "指导回执身份不匹配。"));
        }
        let status = receipt["guidance"]
            .get("status")
            .unwrap_or(&receipt["status"]);
        let reason = receipt["guidance"]
            .get("reason")
            .or_else(|| receipt.get("reason"));
        let failed = matches!(status.as_str(), Some("failed" | "rejected"))
            && reason.and_then(Value::as_str) != Some("math_guidance_withdrawn");
        let mut next = json!({"id":id,"status":status});
        if let Some(reason) = reason {
            next["reason"] = reason.clone();
        }
        if let Some(delivered) = receipt["guidance"].get("deliveredTo") {
            next["deliveredTo"] = delivered.clone();
        }
        let status = if failed {
            "error"
        } else if status == "unknown" {
            "pending"
        } else {
            "complete"
        };
        let error = if failed { reason.cloned() } else { None };
        changed |= message["guidance"]["receipt"] != next
            || message["status"] != status
            || message.get("error") != error.as_ref();
        message["status"] = status.into();
        message["guidance"]["receipt"] = next;
        if let Some(error) = error {
            message["error"] = error;
        } else if let Some(message) = message.as_object_mut() {
            message.shift_remove("error");
        }
    }
    Ok(changed)
}

impl Records {
    fn directory(&self, owner: &str) -> PathBuf {
        self.0.join("owners").join(owner).join("conversations")
    }
    fn path(&self, owner: &str, id: &str) -> PathBuf {
        self.directory(owner).join(format!("{id}.json"))
    }

    pub(super) fn raw(&self, owner: &str, id: &str) -> Result<Value, ReadError> {
        if !explanation_queue::run_id(id) {
            return Err(MISSING);
        }
        identity::record(&self.path(owner, id))?
            .filter(|row| row["id"] == id && row["messages"].is_array())
            .ok_or(MISSING)
    }

    pub(super) fn save(&self, owner: &str, value: &Value) -> Result<(), ReadError> {
        let id = value["id"]
            .as_str()
            .filter(|id| explanation_queue::run_id(id))
            .ok_or(MISSING)?;
        write_record(&self.path(owner, id), value)
    }

    pub(super) fn delete(&self, owner: &str, id: &str) -> Result<(), ReadError> {
        fs::remove_file(self.path(owner, id))?;
        Ok(())
    }

    fn stored_ids(&self, owner: &str) -> Result<Vec<String>, ReadError> {
        Ok(paths(&self.directory(owner))?
            .into_iter()
            .filter_map(|path| {
                let id = path.file_name()?.to_str()?.strip_suffix(".json")?;
                explanation_queue::run_id(id).then(|| id.to_owned())
            })
            .collect())
    }

    pub(super) fn recover(&self) -> Result<(), ReadError> {
        for entry in paths(&self.0.join("owners"))? {
            let Some(owner) = entry.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !entry.is_dir() || owner.len() != 64 || !owner.bytes().all(|b| b.is_ascii_hexdigit())
            {
                continue;
            }
            for id in self.stored_ids(owner)? {
                let mut value = self.raw(owner, &id)?;
                let mut changed = false;
                for message in messages_mut(&mut value) {
                    if message["kind"] == "text" && message["status"] == "pending" {
                        interrupted(message, RESTARTED);
                        changed = true;
                    }
                }
                if changed {
                    value["updatedAt"] = now().into();
                    self.save(owner, &value)?;
                }
            }
        }
        Ok(())
    }

    fn resources(
        &self,
        owner: &str,
        value: &Value,
        live: &Live,
        detailed: bool,
    ) -> Result<Resources, ReadError> {
        let formalization = match value["formalizationId"].as_str() {
            Some(id) => {
                formalization_reads::owned_record(&self.0, owner, id, live.get(id), detailed)?
            }
            None => None,
        };
        let current = formalization.as_ref().and_then(|f| f["runId"].as_str());
        let saved = value["runId"].as_str();
        let follow = value["followFormalization"] == true;
        let run_id = if follow {
            current.or(saved)
        } else {
            saved.or(current)
        };
        let run = match run_id {
            Some(id) => runs(&self.0, owner, id)?,
            None => None,
        };
        Ok(Resources {
            run,
            formalization: if follow || run_id.is_none() || run_id == current {
                formalization
            } else {
                None
            },
        })
    }

    pub(super) fn read(
        &self,
        owner: &str,
        id: &str,
        live: &Live,
    ) -> Result<(Value, Resources), ReadError> {
        let mut value = self.raw(owner, id)?;
        let resources = self.resources(owner, &value, live, true)?;
        let mut changed = false;
        if let Some(run) = &resources.run
            && value["runId"] != run["id"]
        {
            value["runId"] = run["id"].clone();
            value["updatedAt"] = now().into();
            changed = true;
        }
        changed |= update_opening(&mut value, &resources);
        if reconcile_guidance(&self.0, owner, &mut value)? {
            value["updatedAt"] = now().into();
            changed = true;
        }
        if changed {
            self.save(owner, &value)?;
        }
        Ok((value, resources))
    }

    pub(super) fn saved_links(&self, owner: &str) -> Result<Vec<Value>, ReadError> {
        let mut links = Vec::new();
        for id in self.stored_ids(owner)? {
            match self.raw(owner, &id) {
                Ok(value) => links.push(json!({
                    "runId": value["runId"],
                    "formalizationId": value["formalizationId"],
                    "updatedAt": value["updatedAt"],
                })),
                Err(ReadError::Http(404, _)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(links)
    }

    pub(super) fn saved_conversations(&self, owner: &str) -> Result<Vec<Value>, ReadError> {
        let mut conversations = Vec::new();
        for id in self.stored_ids(owner)? {
            match self.raw(owner, &id) {
                Ok(value) => conversations.push(value),
                Err(ReadError::Http(404, _)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(conversations)
    }

    pub(super) fn list(&self, owner: &str) -> Result<Vec<Value>, ReadError> {
        let mut views = Vec::new();
        for id in self.stored_ids(owner)? {
            let mut value = match self.raw(owner, &id) {
                Ok(value) => value,
                Err(ReadError::Http(404, _)) => continue,
                Err(error) => return Err(error),
            };
            let resources = self.resources(owner, &value, &Live::new(), false)?;
            if let Some(run) = &resources.run {
                value["runId"] = run["id"].clone();
            }
            update_opening(&mut value, &resources);
            value["answering"] = messages(&value)
                .iter()
                .any(|message| message["kind"] == "text" && message["status"] == "pending")
                .into();
            value.as_object_mut().unwrap().shift_remove("messages");
            views.push(value);
        }
        views.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
        Ok(views)
    }

    pub(super) fn create(
        &self,
        owner: &str,
        run_id: Option<&str>,
        formalization_id: Option<&str>,
        live: &Live,
    ) -> Result<Value, ReadError> {
        const MISSING_ASSOCIATION: ReadError = ReadError::Http(404, "关联的题目或研究不存在。");
        let run = match run_id {
            Some(id) => Some(runs(&self.0, owner, id)?.ok_or(MISSING_ASSOCIATION)?),
            None => None,
        };
        let task =
            formalization_id.or_else(|| run.as_ref().and_then(|r| r["formalizationId"].as_str()));
        let formalization = match task {
            Some(id) => Some(
                formalization_reads::owned_record(&self.0, owner, id, live.get(id), true)?
                    .ok_or(MISSING_ASSOCIATION)?,
            ),
            None => None,
        };
        if let (Some(run), Some(formalization)) = (&run, &formalization)
            && run["formalizationId"] != formalization["id"]
        {
            return Err(ReadError::Http(400, "题目与研究不属于同一任务。"));
        }
        let associated_run =
            run_id.or_else(|| formalization.as_ref().and_then(|f| f["runId"].as_str()));
        let historical = run
            .as_ref()
            .zip(formalization.as_ref())
            .is_some_and(|(r, f)| f["runId"] != r["id"]);
        let linked = task.filter(|_| !historical);
        let existing = self.list(owner)?;
        let fixed = || {
            existing
                .iter()
                .find(|c| c["followFormalization"] != true && c["runId"].as_str() == associated_run)
        };
        let found = match linked {
            Some(id) => existing
                .iter()
                .find(|c| c["followFormalization"] == true && c["formalizationId"] == id)
                .or_else(|| run_id.and_then(|_| fixed())),
            None => fixed(),
        };
        if let Some(existing) = found {
            return self
                .read(owner, existing["id"].as_str().ok_or(MISSING)?, live)
                .map(|(row, _)| row);
        }
        let run_problem = run
            .as_ref()
            .and_then(|r| r["formalization"]["original"].as_str());
        let natural = if historical {
            run_problem
        } else {
            formalization
                .as_ref()
                .and_then(|f| f["original"].as_str())
                .or(run_problem)
        };
        let (title, original) = match natural {
            Some(natural) => (title(&collapse(natural)), natural.to_owned()),
            None => opening(run.as_ref().ok_or(MISSING_ASSOCIATION)?),
        };
        let at = now();
        let mut value = json!({"id":uuid()?,"title":title,"createdAt":at,"updatedAt":at,"messages":[
            {"id":uuid()?,"role":"user","kind":"text","text":original,"createdAt":at,"status":"complete"},
            {"id":uuid()?,"role":"assistant","kind":"task","text":"","createdAt":at,"status":"complete"},
        ]});
        if let Some(id) = linked {
            value["formalizationId"] = id.into();
            value["followFormalization"] = true.into();
        }
        if let Some(id) = associated_run {
            value["runId"] = id.into();
        }
        self.save(owner, &value)?;
        Ok(value)
    }

    pub(super) fn rename(
        &self,
        owner: &str,
        id: &str,
        value: &str,
        live: &Live,
    ) -> Result<Value, ReadError> {
        let title = collapse(value);
        if title.is_empty() || title.encode_utf16().count() > 80 {
            return Err(ReadError::Http(400, "请输入不超过 80 字的对话标题。"));
        }
        let (mut row, _) = self.read(owner, id, live)?;
        row["title"] = title.into();
        row["updatedAt"] = now().into();
        self.save(owner, &row)?;
        Ok(row)
    }
}
