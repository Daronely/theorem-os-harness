use crate::{
    ReadError,
    identity::{Sessions, digest},
    record_file::{read_record, write_record},
    research_asset_material,
    research_asset_verify::Checker,
    research_assets::{
        mutations::{expected_revision, now, operation, owned, request_id, revision, touch},
        publication_content,
        reads::{names, rows, stored, stored_release, view},
        segment,
    },
    research_projects::researcher_id,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use theoremos_lean::configuration::canonical_json;
use tokio::{
    sync::{Notify, watch},
    task::JoinHandle,
};

type Result<T> = std::result::Result<T, ReadError>;
const MISSING: ReadError = ReadError::Http(404, "发布请求不存在或不属于当前账号。");
const CONFLICT: ReadError = ReadError::Http(409, "请求 ID 已用于另一份资产内容。");
const VERSION: ReadError = ReadError::Http(409, "此发布版本已经存在或正在发布。");
const CLOSED: ReadError = ReadError::Http(503, "资产发布正在关闭，请稍后重试。");

fn owner(record: &Value) -> Result<&str> {
    record["owner"].as_str().ok_or(MISSING)
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .ok_or_else(|| ReadError::Invalid(format!("research publication field missing: {key}")))
}

fn pending(record: &Value) -> bool {
    matches!(
        record["view"]["status"].as_str(),
        Some("queued" | "validating")
    )
}

pub(super) fn preview(data: &Path, viewer: &str, asset_id: &str) -> Result<Value> {
    let asset = stored(data, asset_id)?;
    if asset["owner"] != viewer {
        view(data, &asset, viewer)?;
        return Err(ReadError::Http(403, "只有作者可以预览发布草稿。"));
    }
    publication_content::preview(&asset, material(data, viewer, &asset)?)
}

fn material(data: &Path, owner: &str, asset: &Value) -> Result<Option<Value>> {
    if asset["type"] == "mathematics" {
        research_asset_material::resolve(data, owner, asset).map(Some)
    } else {
        Ok(None)
    }
}

#[derive(Default)]
struct QueueState {
    waiting: VecDeque<String>,
    running: HashMap<String, watch::Sender<bool>>,
    closed: bool,
}

pub(super) struct Queue {
    data: PathBuf,
    sessions: Arc<Mutex<Sessions>>,
    checker: Checker,
    wake: Notify,
    state: Mutex<QueueState>,
}

impl Queue {
    pub(super) fn open(
        data: PathBuf,
        sessions: Arc<Mutex<Sessions>>,
        checker: Checker,
    ) -> Result<Arc<Self>> {
        let queue = Arc::new(Self {
            data,
            sessions,
            checker,
            wake: Notify::new(),
            state: Mutex::default(),
        });
        for id in queue.ids()? {
            if queue.read(&id)?.as_ref().is_some_and(pending) {
                queue.schedule(&id)?;
            }
        }
        Ok(queue)
    }

    pub(super) fn workers(self: &Arc<Self>) -> [JoinHandle<()>; 2] {
        std::array::from_fn(|_| tokio::spawn(self.clone().drive()))
    }

    pub(super) fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        for cancel in state.running.values() {
            let _ = cancel.send(true);
        }
        self.wake.notify_waiters();
    }

    fn ids(&self) -> Result<Vec<String>> {
        Ok(names(&self.data.join("research/publications"))?
            .into_iter()
            .filter_map(|file| {
                file.strip_suffix(".json")
                    .filter(|id| request_id(&Value::from(*id)).is_ok())
                    .map(str::to_owned)
            })
            .collect())
    }

    fn path(&self, id: &str) -> PathBuf {
        self.data
            .join("research/publications")
            .join(format!("{id}.json"))
    }

    fn read(&self, id: &str) -> Result<Option<Value>> {
        request_id(&Value::from(id))?;
        Ok(read_record(&self.path(id))?.filter(|record| record["view"]["id"] == id))
    }

    pub(super) fn status(&self, viewer: &str, id: &str) -> Result<Value> {
        self.read(id)?
            .filter(|record| record["owner"] == viewer)
            .map(|record| record["view"].clone())
            .ok_or(MISSING)
    }

    fn schedule(&self, id: &str) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return Err(CLOSED);
        }
        if !state.running.contains_key(id) && !state.waiting.iter().any(|item| item == id) {
            state.waiting.push_back(id.to_owned());
            self.wake.notify_one();
        }
        Ok(())
    }

    // The route holds the same session lock used by completion and withdrawal.
    pub(super) fn publish(&self, viewer: &str, asset_id: &str, body: Value) -> Result<Value> {
        let input = publication_content::parse_request(body)?;
        let mut asset = owned(&self.data, viewer, asset_id)?;
        let request = request_id(&input["requestId"])?;
        let id = format!(
            "publication_{}",
            &digest(&format!("{viewer}\0{asset_id}\0{request}"))[..32]
        );
        let action = json!({"action":"publish","value":input});
        let operation_digest = digest(&canonical_json(&action));
        let replay = operation(&asset, request, &action)?;
        if let Some(record) = self.read(&id)? {
            if record["owner"] != viewer || record["operationDigest"] != operation_digest {
                return Err(CONFLICT);
            }
            if pending(&record) {
                self.remember(&mut asset, &record)?;
                self.schedule(&id)?;
            }
            return Ok(record["view"].clone());
        }
        if replay.is_some() {
            return Err(MISSING);
        }
        if self.state.lock().unwrap().closed {
            return Err(CLOSED);
        }
        revision(&asset, expected_revision(&input["expectedRevision"])?)?;
        if asset["operations"]
            .as_object()
            .is_some_and(|ops| ops.len() >= 1024)
        {
            return Err(ReadError::Http(
                409,
                "此资产的修改记录已达上限，请派生新资产。",
            ));
        }
        let mathematics = if let Some(pin) = input.get("previewDigest") {
            let resolved = material(&self.data, viewer, &asset)?;
            if publication_content::preview(&asset, resolved.clone())?["previewDigest"] != *pin {
                return Err(ReadError::Http(
                    409,
                    "发布内容已改变，请重新预览并审阅后发布。",
                ));
            }
            resolved
        } else {
            None
        };
        let versions = rows(&asset["versions"]);
        let version = input["version"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("v{}", versions.len() + 1));
        if versions.iter().any(|saved| saved == &version) {
            return Err(VERSION);
        }
        for other in self.ids()? {
            if self.read(&other)?.is_some_and(|record| {
                let view = &record["view"];
                view["assetId"] == asset_id
                    && view["version"] == version
                    && view["status"] != "failed"
            }) {
                return Err(VERSION);
            }
        }
        let time = now();
        let reply = json!({"id":id,"assetId":asset_id,"version":version,"status":"queued","createdAt":time,"updatedAt":time});
        let mut record = json!({
            "owner":viewer, "view":reply, "snapshot":asset, "license":input["license"],
            "visibility":input["visibility"], "requestId":request,"operationDigest":operation_digest,
        });
        if input["releaseNotes"]
            .as_str()
            .is_some_and(|notes| !notes.is_empty())
        {
            record["releaseNotes"] = input["releaseNotes"].clone();
        }
        if let Some(mathematics) = mathematics {
            record["mathematics"] = mathematics;
        }
        write_record(&self.path(&id), &record)?;
        self.remember(&mut asset, &record)?;
        self.schedule(&id)?;
        Ok(reply)
    }

    fn remember(&self, asset: &mut Value, record: &Value) -> Result<()> {
        let request = field(record, "requestId")?;
        if let Some(prior) = asset["operations"].get(request) {
            return if prior["digest"] == record["operationDigest"] {
                Ok(())
            } else {
                Err(CONFLICT)
            };
        }
        asset["visibility"] = record["visibility"].clone();
        touch(asset)?;
        // Older queue entries contain only the operation digest, so replay must not recompute it.
        let operations = asset["operations"].as_object_mut().ok_or(CONFLICT)?;
        operations.insert(
            request.to_owned(),
            json!({"digest":record["operationDigest"], "result":record["view"]}),
        );
        write_record(
            &self
                .data
                .join("research/assets")
                .join(field(asset, "id")?)
                .join("asset.json"),
            asset,
        )
    }

    pub(super) fn cancel_withdrawn(&self) {
        let state = self.state.lock().unwrap();
        for (id, cancel) in &state.running {
            if self
                .read(id)
                .is_ok_and(|record| record.is_none_or(|record| !pending(&record)))
            {
                let _ = cancel.send(true);
            }
        }
    }

    // The caller holds the session lock, so no completion can recreate these records.
    pub(super) fn delete_owner(&self, owner: &str) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        for id in self.ids()? {
            if self
                .read(&id)?
                .is_some_and(|record| record["owner"] == owner)
            {
                if let Some(cancel) = state.running.get(&id) {
                    cancel.send_replace(true);
                }
                state.waiting.retain(|waiting| waiting != &id);
                let path = self.path(&id);
                fs::remove_file(&path)?;
                fs::File::open(path.parent().unwrap())?.sync_all()?;
            }
        }
        drop(state);
        let assets = self.data.join("research/assets");
        for id in names(&assets)?.into_iter().filter(|id| segment(id, false)) {
            let dir = assets.join(&id);
            if read_record(&dir.join("asset.json"))?
                .is_some_and(|asset| asset["id"] == id && asset["owner"] == owner)
            {
                fs::remove_dir_all(dir)?;
                fs::File::open(&assets)?.sync_all()?;
            }
        }
        Ok(())
    }

    async fn drive(self: Arc<Self>) {
        loop {
            let ready = self.wake.notified();
            tokio::pin!(ready);
            ready.as_mut().enable();
            let next = {
                let mut state = self.state.lock().unwrap();
                if state.closed {
                    return;
                }
                state.waiting.pop_front().map(|id| {
                    let (send, receive) = watch::channel(false);
                    state.running.insert(id.clone(), send);
                    (id, receive)
                })
            };
            let Some((id, mut cancel)) = next else {
                ready.await;
                continue;
            };
            if let Err(error) = self.process(&id, &mut cancel).await {
                eprintln!("Cannot process research publication {id}: {error:?}");
            }
            self.state.lock().unwrap().running.remove(&id);
        }
    }

    fn start(&self, id: &str) -> Result<Option<Value>> {
        let _guard = self.sessions.lock().unwrap();
        let Some(mut record) = self.read(id)?.filter(pending) else {
            return Ok(None);
        };
        let asset_id = field(&record["view"], "assetId")?;
        let mut asset = owned(&self.data, owner(&record)?, asset_id)?;
        self.remember(&mut asset, &record)?;
        let version = field(&record["view"], "version")?;
        if rows(&asset["withdrawn"])
            .iter()
            .any(|saved| saved == version)
        {
            return Ok(None);
        }
        match stored_release(&self.data, asset_id, version) {
            Ok(release) => {
                self.complete(&mut asset, &mut record, release)?;
                return Ok(None);
            }
            Err(ReadError::Http(404, _)) => {}
            Err(error) => return Err(error),
        }
        record["view"]["status"] = "validating".into();
        record["view"]["updatedAt"] = now().into();
        write_record(&self.path(id), &record)?;
        Ok(Some(record))
    }

    async fn process(&self, id: &str, cancel: &mut watch::Receiver<bool>) -> Result<()> {
        let Some(record) = self.start(id)? else {
            return Ok(());
        };
        let verified = if record["snapshot"]["type"] == "mathematics" {
            match record
                .get("mathematics")
                .cloned()
                .map(Ok)
                .unwrap_or_else(|| {
                    research_asset_material::resolve(
                        &self.data,
                        owner(&record)?,
                        &record["snapshot"],
                    )
                }) {
                Ok(material) => self
                    .checker
                    .verify(&self.data, &record["snapshot"], material, cancel)
                    .await
                    .map(Some),
                Err(error) => Err(error),
            }
        } else {
            Ok(None)
        };
        let _guard = self.sessions.lock().unwrap();
        let Some(mut current) = self.read(id)?.filter(pending) else {
            return Ok(());
        };
        let release = if *cancel.borrow() {
            Err(CLOSED)
        } else {
            verified.and_then(|mathematics| {
                publication_content::release(&self.data, &record, mathematics)
            })
        };
        match release {
            Ok(release) => {
                let mut asset = owned(
                    &self.data,
                    owner(&current)?,
                    field(&current["view"], "assetId")?,
                )?;
                let version = field(&release, "version")?;
                if rows(&asset["withdrawn"])
                    .iter()
                    .any(|saved| saved == version)
                {
                    return Ok(());
                }
                let path = self
                    .data
                    .join("research/assets")
                    .join(field(&asset, "id")?)
                    .join("releases")
                    .join(format!("{version}.json"));
                write_record(&path, &release)?;
                self.complete(&mut asset, &mut current, release)
            }
            Err(error) => {
                let interrupted = *cancel.borrow();
                let reason = if interrupted {
                    "服务中断，恢复后继续发布。"
                } else {
                    match &error {
                        ReadError::Http(_, message) => *message,
                        ReadError::Invalid(message) => message.as_str(),
                    }
                };
                current["view"]["status"] = json!(if interrupted { "queued" } else { "failed" });
                current["view"]["updatedAt"] = now().into();
                current["view"]["reason"] = reason.chars().take(2000).collect::<String>().into();
                write_record(&self.path(id), &current)
            }
        }
    }

    fn complete(&self, asset: &mut Value, record: &mut Value, release: Value) -> Result<()> {
        let versions = asset["versions"].as_array_mut().ok_or(VERSION)?;
        let registered = versions
            .iter()
            .position(|version| version == &release["version"]);
        contribution(
            &self.data,
            owner(record)?,
            &release,
            registered.unwrap_or(versions.len()) + 1,
        )?;
        if registered.is_none() {
            versions.push(release["version"].clone());
            touch(asset)?;
            write_record(
                &self
                    .data
                    .join("research/assets")
                    .join(field(asset, "id")?)
                    .join("asset.json"),
                asset,
            )?;
        }
        let id = field(&record["view"], "id")?.to_owned();
        record["view"]
            .as_object_mut()
            .unwrap()
            .shift_remove("reason");
        record["view"]["status"] = "completed".into();
        record["view"]["release"] = json!({"assetId":release["assetId"],"version":release["version"],"digest":release["digest"]});
        record["view"]["updatedAt"] = now().into();
        write_record(&self.path(&id), record)
    }
}

fn contribution(data: &Path, owner: &str, release: &Value, sequence: usize) -> Result<()> {
    let asset_id = field(release, "assetId")?;
    let version = field(release, "version")?;
    let path = data
        .join("research/assets")
        .join(asset_id)
        .join("contributions")
        .join(format!("{version}.json"));
    if read_record(&path)?.is_some() {
        return Ok(());
    }
    let researcher = researcher_id(owner);
    let person = read_record(
        &data
            .join("research/people")
            .join(format!("{researcher}.json")),
    )?
    .filter(|record| record["owner"] == owner)
    .unwrap_or_default();
    let display_name = person["profile"]["displayName"]
        .as_str()
        .unwrap_or("Researcher");
    let actor = json!({"id":researcher,"displayName":display_name});
    let uuid = || fs::read_to_string("/proc/sys/kernel/random/uuid").map(|id| id.trim().to_owned());
    let time = now();
    let digest = field(release, "digest")?;
    write_record(
        &path,
        &json!({
            "assetId":asset_id,"version":version,"visibility":release["visibility"],
            "contribution":{"assetId":asset_id,"assetVersion":version,"createdAt":time,
                "id":uuid()?,"author":actor,"kind":format!("published-{}",field(release,"type")?),"summary":release["name"],
                "evidenceRefs":[format!("release:{asset_id}:{version}:{digest}")]},
            "activity":{"assetId":asset_id,"assetVersion":version,"createdAt":time,
                "id":uuid()?,"sequence":sequence,"actor":actor,"type":"asset-published","summary":release["name"]},
        }),
    )
}
