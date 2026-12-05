//! Durable draft state, with one active generation per owner.
use super::{generation, proof};
use crate::record_file::write_record;
use crate::{ReadError, identity, proof_explanations};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;

struct Active {
    run: String,
    file: PathBuf,
    record: Value,
    cancel: oneshot::Sender<()>,
}

#[derive(Default)]
struct State {
    active: HashMap<String, Active>,
    deleting: HashSet<String>,
    closed: bool,
}

pub(crate) struct Queue {
    data: PathBuf,
    state: Mutex<State>,
}

fn is_active(record: &Value) -> bool {
    matches!(
        record["status"].as_str(),
        Some("writing" | "reviewing" | "revising")
    )
}

fn interrupt(record: &mut Value) {
    record["status"] = "error".into();
    record["error"] = "interrupted".into();
}

fn entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    match fs::read_dir(dir) {
        Ok(iter) => iter.map(|entry| entry.map(|entry| entry.path())).collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

impl Queue {
    pub(crate) fn new(data: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            data,
            state: Mutex::default(),
        })
    }

    pub(crate) fn recover(&self) -> Result<(), ReadError> {
        for owner in entries(&self.data.join("owners"))?
            .into_iter()
            .filter(|p| p.is_dir())
        {
            for run in entries(&owner.join("runs"))?
                .into_iter()
                .filter(|p| p.is_dir())
            {
                for file in entries(&run.join("papers"))? {
                    if !file.file_name().and_then(|s| s.to_str()).is_some_and(|s| {
                        s.strip_suffix(".json").is_some_and(|stem| {
                            stem.len() == 64 && stem.bytes().all(|c| c.is_ascii_hexdigit())
                        })
                    }) {
                        continue;
                    }
                    if let Some(mut record) = identity::record(&file)?
                        && is_active(&record)
                    {
                        interrupt(&mut record);
                        write_record(&file, &record)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn path(&self, owner: &str, run: &str, target: &str, language: &str) -> PathBuf {
        let key = identity::digest(&json!([target, language]).to_string());
        self.data
            .join("owners")
            .join(owner)
            .join("runs")
            .join(run)
            .join("papers")
            .join(format!("{key}.json"))
    }

    fn read(
        &self,
        state: &State,
        owner: &str,
        location: &Path,
        digest: &str,
    ) -> Result<Option<Value>, ReadError> {
        let Some(mut record) =
            identity::record(location)?.filter(|row| row["leanSha256"] == digest)
        else {
            return Ok(None);
        };
        if is_active(&record)
            && !state
                .active
                .get(owner)
                .is_some_and(|job| job.record["id"] == record["id"])
        {
            interrupt(&mut record);
        }
        Ok(Some(record))
    }

    pub(super) fn get(
        &self,
        owner: &str,
        run: &str,
        target: &str,
        language: &str,
        proof: &str,
    ) -> Result<Option<Value>, ReadError> {
        self.read(
            &self.state.lock().unwrap(),
            owner,
            &self.path(owner, run, target, language),
            &identity::digest(proof),
        )
    }

    pub(super) fn start(
        self: &Arc<Self>,
        owner: String,
        run: &str,
        provider_id: &str,
        source: generation::Source,
        provider: generation::Provider,
    ) -> Result<Value, ReadError> {
        let mut state = self.state.lock().unwrap();
        if state.closed || state.deleting.contains(&owner) {
            return Err(ReadError::Http(409, "运行或账号正在删除，请稍后重试。"));
        }
        let saved = proof_explanations::owned_run(&self.data, &owner, run)?;
        if proof(&saved["run"])? != source.proof {
            return Err(ReadError::Http(409, "这次运行的证明已变更，请刷新后重试。"));
        }
        let file = self.path(&owner, run, &source.target, &source.language);
        let digest = identity::digest(&source.proof);
        let previous = self.read(&state, &owner, &file, &digest)?;
        if let Some(active) = state.active.get(&owner) {
            return match previous {
                Some(record) if record["id"] == active.record["id"] => Ok(record),
                _ => Err(ReadError::Http(429, "已有论文初稿正在生成。")),
            };
        }
        let id = fs::read_to_string("/proc/sys/kernel/random/uuid")?
            .trim()
            .to_owned();
        let mut record = json!({
            "id":id, "runId":run, "target":source.target, "language":source.language,
            "leanSha256":digest, "templateVersion":generation::TEMPLATE_VERSION,
            "createdAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "status":"writing", "providerId":provider_id, "model":provider.model,
        });
        if let Some(draft) = previous.and_then(|mut job| job.as_object_mut()?.remove("draft")) {
            record["draft"] = draft;
        }
        write_record(&file, &record)?;
        let (cancel, cancelled) = oneshot::channel();
        state.active.insert(
            owner.clone(),
            Active {
                run: run.into(),
                file,
                record: record.clone(),
                cancel,
            },
        );
        drop(state);
        let queue = self.clone();
        tokio::spawn(async move {
            let answer = tokio::select! {
                biased;
                _ = cancelled => return,
                answer = generation::generate(source, provider, |phase, draft| {
                    queue.update(&owner, &id, phase, draft, None)
                }) => answer,
            };
            match answer {
                Ok(draft) => {
                    queue.update(&owner, &id, "done", Some(draft), None);
                }
                Err(error) => {
                    queue.update(&owner, &id, "error", None, Some(&error));
                }
            }
            let mut state = queue.state.lock().unwrap();
            if state
                .active
                .get(&owner)
                .is_some_and(|job| job.record["id"] == id)
            {
                state.active.remove(&owner);
            }
        });
        Ok(record)
    }

    fn update(
        &self,
        owner: &str,
        id: &str,
        phase: &str,
        draft: Option<Value>,
        error: Option<&str>,
    ) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(job) = state
            .active
            .get_mut(owner)
            .filter(|job| job.record["id"] == id)
        else {
            return false;
        };
        let current = proof_explanations::owned_run(&self.data, owner, &job.run)
            .ok()
            .and_then(|saved| proof(&saved["run"]).ok().map(identity::digest));
        if current.as_deref() != job.record["leanSha256"].as_str() {
            return false;
        }
        job.record["status"] = phase.into();
        if let Some(draft) = draft {
            job.record["draft"] = draft;
        }
        if let Some(error) = error {
            job.record["error"] = error.into();
        }
        write_record(&job.file, &job.record).is_ok()
    }

    fn cancel(state: &mut State, owner: &str) {
        if let Some(mut job) = state.active.remove(owner) {
            let _ = job.cancel.send(());
            interrupt(&mut job.record);
            let _ = write_record(&job.file, &job.record);
        }
    }

    pub(crate) fn begin_delete(&self, owner: &str, run: Option<&str>) -> bool {
        let mut state = self.state.lock().unwrap();
        if run.is_some_and(|id| state.active.get(owner).is_some_and(|job| job.run == id))
            || !state.deleting.insert(owner.into())
        {
            return false;
        }
        if run.is_none() {
            Self::cancel(&mut state, owner);
        }
        true
    }

    pub(crate) fn end_delete(&self, owner: &str) {
        self.state.lock().unwrap().deleting.remove(owner);
    }

    pub(crate) fn stop(&self, owner: &str) {
        Self::cancel(&mut self.state.lock().unwrap(), owner);
    }

    pub(crate) fn counts(&self) -> Value {
        json!({"running":self.state.lock().unwrap().active.len(),"queued":0})
    }

    pub(crate) fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        let owners: Vec<_> = state.active.keys().cloned().collect();
        for owner in owners {
            Self::cancel(&mut state, &owner);
        }
    }
}
