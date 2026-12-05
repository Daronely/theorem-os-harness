//! Owner-scoped trajectory pages and exact historical version reads.
use super::{
    ReadError,
    identity::record,
    run_observations::{hydrate, items},
    run_reads::{number, page},
    trajectory_index::{Index, checked_at, key, time},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    sync::{Arc, Mutex},
};
use url::Url;

type Result<T> = std::result::Result<T, ReadError>;
type Cached = (String, Arc<Mutex<Index>>);
#[derive(Default)]
pub struct Trajectories(Mutex<VecDeque<Cached>>);
impl Trajectories {
    pub(super) fn forget(&self, dir: &Path) {
        self.0
            .lock()
            .unwrap()
            .retain(|(name, _)| name != &dir.to_string_lossy());
    }

    pub(super) fn forget_owner(&self, dir: &Path) {
        self.0
            .lock()
            .unwrap()
            .retain(|(name, _)| !Path::new(name).starts_with(dir));
    }

    fn index(&self, name: String) -> Result<Arc<Mutex<Index>>> {
        let mut cache = self.0.lock().unwrap();
        let entry = if let Some(n) = cache.iter().position(|(key, _)| key == &name) {
            cache.remove(n).unwrap()
        } else {
            (name, Arc::new(Mutex::new(Index::new()?)))
        };
        let index = entry.1.clone();
        cache.push_back(entry);
        if cache.len() > 32 {
            cache.pop_front();
        }
        Ok(index)
    }

    pub(super) fn explanation(&self, dir: &Path, selection: &Selection) -> Result<Value> {
        let cache = self.index(dir.to_string_lossy().into_owned())?;
        let mut index = cache.lock().unwrap();
        let mut behind = extend(&mut index, dir, None)?;
        for _ in 0..50 {
            if !behind || (selection.at.is_some() && selection.matches(&index).is_some()) {
                break;
            }
            behind = extend(&mut index, dir, None)?;
        }
        let (version, checks) = selection
            .matches(&index)
            .ok_or(ReadError::Http(404, "这个检查没有记录或已超出保留范围。"))?;
        let failed: Vec<_> = checks
            .iter()
            .copied()
            .filter(|check| check["passed"] != true)
            .collect();
        if (selection.receipt.is_some() && checks.len() > 1) || failed.len() > 1 {
            return Err(ReadError::Http(
                409,
                "这个版本有多次检查，请选择要解释的一次。",
            ));
        }
        if failed.is_empty() {
            return Err(ReadError::Http(409, "没有未通过的 Lean 检查可以解释。"));
        }
        selection.detail(&index, version, &failed, dir, None)
    }

    fn version(&self, dir: &Path, sample: Option<&Value>, selection: &Selection) -> Result<Value> {
        let cache = self.index(match sample {
            Some(_) => "sample".into(),
            None => dir.to_string_lossy().into_owned(),
        })?;
        let mut index = cache.lock().unwrap();
        let mut behind = extend(&mut index, dir, sample)?;
        for _ in 0..50 {
            if !behind || selection.matches(&index).is_some() {
                break;
            }
            behind = extend(&mut index, dir, sample)?;
        }
        let (version, checks) = selection
            .matches(&index)
            .ok_or(ReadError::Http(404, "这个版本没有记录或已超出保留范围。"))?;
        selection.detail(&index, version, &checks, dir, sample)
    }

    pub(super) fn checked_source(
        &self,
        dir: &Path,
        task: &str,
        commit: &str,
    ) -> Result<Option<Value>> {
        let selection = Selection {
            task: task.into(),
            commit: commit.into(),
            version: None,
            receipt: None,
            at: None,
        };
        match self.version(dir, None, &selection) {
            Ok(value) => Ok(value.get("source").cloned()),
            Err(ReadError::Http(404, _)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn read(
        &self,
        dir: &Path,
        sample: Option<&Value>,
        url: &Url,
        version: bool,
    ) -> Result<Value> {
        let query = |k: &str| {
            url.query_pairs()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.into_owned())
        };
        if version {
            return Ok(json!({"version":self.version(dir, sample, &Selection::new(&query)?)?}));
        }
        let invalid = ReadError::Http(400, "轨迹游标无效。");
        let after = number(&query("after").unwrap_or_default());
        let since = number(&query("since").unwrap_or_default());
        let instance = query("instance");
        if after.is_none()
            || since.is_none()
            || instance.as_ref().is_some_and(|s| {
                s.is_empty()
                    || s.len() > 64
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
        {
            return Err(invalid);
        }
        let cache = self.index(if sample.is_some() {
            "sample".into()
        } else {
            dir.to_string_lossy().into_owned()
        })?;
        let mut index = cache.lock().unwrap();
        let behind = extend(&mut index, dir, sample)?;
        let fresh = instance.as_deref() != Some(&index.instance);
        let (after, since) = if fresh {
            (0, 0)
        } else {
            (after.unwrap(), since.unwrap())
        };
        let events = index
            .events
            .iter()
            .filter(|v| v["sequence"].as_u64().unwrap_or_default() > after)
            .take(5001)
            .collect::<Vec<_>>();
        let more = events.len() > 5000;
        let events = &events[..events.len().min(5000)];
        let cursor = if more {
            events.last().unwrap()["sequence"].as_u64().unwrap()
        } else {
            after.max(index.event_cursor)
        };
        let changed = |v: &&Value| v["revision"].as_u64().unwrap_or(0) > since;
        let mut versions = index
            .versions
            .values()
            .filter(changed)
            .cloned()
            .collect::<Vec<_>>();
        for version in &mut versions {
            for check in version["checks"].as_array_mut().unwrap() {
                check.as_object_mut().unwrap().shift_remove("_frames");
            }
        }
        let mut output = json!({"schema":"theorem-os.web-trajectory.v1","instance":index.instance,"revision":index.revision,"cursor":cursor,"more":more||behind,
            "events":events,"versions":versions,"plans":index.plans.iter().filter(changed).collect::<Vec<_>>(),
            "deliveries":index.deliveries.values().filter(changed).collect::<Vec<_>>(),
            "guidance":index.guidance.values().filter(changed).collect::<Vec<_>>(),"edits":index.edits.values().filter(changed).collect::<Vec<_>>(),"dropped":index.dropped});
        if fresh || index.context_revision > since {
            output["context"] = json!({"workers":index.workers.iter().map(|(id,role)|json!({"id":id,"role":role})).collect::<Vec<_>>(),"targets":index.targets});
        }
        Ok(json!({"trajectory":output}))
    }
}
fn extend(index: &mut Index, dir: &Path, sample: Option<&Value>) -> Result<bool> {
    if let Some(sample) = sample {
        if index.observation_cursor == 0 && index.event_cursor == 0 {
            let mut obs = items(sample, "observations").to_vec();
            obs.sort_by_key(|f| f["sequence"].as_u64());
            index.extend(items(sample, "events"), &obs);
        }
        return Ok(false);
    }
    let events = page(&dir.join("events"), index.event_cursor, 5000)?.0;
    let frames = hydrate(
        dir,
        page(&dir.join("observations"), index.observation_cursor, 40)?.0,
    )?;
    index.extend(&events, &frames);
    Ok(events.len() >= 5000 || frames.len() >= 40)
}
pub(super) struct Selection {
    pub(super) task: String,
    pub(super) commit: String,
    pub(super) version: Option<String>,
    pub(super) receipt: Option<String>,
    pub(super) at: Option<u64>,
}
impl Selection {
    fn new(query: &impl Fn(&str) -> Option<String>) -> Result<Self> {
        let task = query("task").unwrap_or_default();
        let commit = query("commit").unwrap_or_default();
        let version = query("taskVersion");
        let receipt = query("receiptId");
        let checked = query("checkAt");
        let at = checked.as_deref().and_then(number);
        if [&Some(task.clone()), &version, &receipt].iter().any(|o| {
            o.as_ref()
                .is_some_and(|s| s.is_empty() || s.encode_utf16().count() > 200)
        }) || commit.is_empty()
            || commit.len() > 128
            || !commit.bytes().all(|b| b.is_ascii_alphanumeric())
            || checked.is_some_and(|v| v.is_empty() || at.is_none())
        {
            return Err(ReadError::Http(400, "版本参数无效。"));
        }
        Ok(Self {
            task,
            commit,
            version,
            receipt,
            at,
        })
    }
    fn matches<'a>(&self, index: &'a Index) -> Option<(&'a Value, Vec<&'a Value>)> {
        let version = index.versions.get(&key(&self.task, &self.commit))?;
        let checks = items(version, "checks")
            .iter()
            .filter(|c| {
                self.version.as_ref().is_none_or(|v| c["taskVersion"] == *v)
                    && self.at.is_none_or(|v| c["at"] == v)
                    && self
                        .receipt
                        .as_ref()
                        .is_none_or(|v| items(c, "receiptIds").iter().any(|id| id == v))
            })
            .collect::<Vec<_>>();
        (!checks.is_empty()).then_some((version, checks))
    }
    fn detail(
        &self,
        index: &Index,
        version: &Value,
        selected: &[&Value],
        dir: &Path,
        sample: Option<&Value>,
    ) -> Result<Value> {
        let exact = (selected.len() == 1).then(|| selected[0]);
        let revision = self
            .version
            .as_deref()
            .or_else(|| exact.and_then(|c| c["taskVersion"].as_str()));
        let source_frame = match revision {
            Some(v) => index
                .revisions
                .get(&key(version["key"].as_str().unwrap(), v))
                .and_then(Value::as_u64),
            None => version["source"].as_u64(),
        };
        let mut frames = Vec::new();
        if let Some(n) = exact.and_then(|v| v["observation"].as_u64()) {
            frames.push(n);
        }
        if let Some(n) = source_frame
            && !frames.contains(&n)
        {
            frames.push(n);
        }
        let mut wanted = HashMap::<u64, Vec<(&Value, &Value)>>::new();
        for &group in selected {
            for (frame, id) in items(group, "_frames")
                .iter()
                .zip(items(group, "receiptIds"))
            {
                if let Some(seq) = frame.as_u64() {
                    if !frames.contains(&seq) {
                        frames.push(seq);
                    }
                    wanted.entry(seq).or_default().push((group, id));
                }
            }
        }
        let mut result = json!({"taskId":self.task,"commit":self.commit,"checks":[]});
        let mut seen = HashSet::new();
        let matches = |v: &Value| v["taskId"] == self.task && v["commit"] == self.commit;
        for n in frames {
            let obs = if let Some(data) = sample {
                items(data, "observations")
                    .iter()
                    .find(|v| v["sequence"] == n)
                    .cloned()
            } else {
                let recorded = record(&dir.join("observations").join(format!("{n}.json")))?;
                recorded
                    .map(|v| hydrate(dir, vec![v]))
                    .transpose()?
                    .and_then(|mut v| v.pop())
            };
            let Some(obs) = obs else {
                continue;
            };
            if result.get("source").is_none()
                && let Some(source) = items(&obs, "sources")
                    .iter()
                    .find(|v| matches(v) && revision.is_none_or(|s| v["taskVersion"] == s))
            {
                result["source"] = source.clone();
            }
            if result.get("objective").is_none()
                && exact.is_some()
                && let Some(rev) = revision
                && let Some(text) = items(&obs["inspection"], "tasks")
                    .iter()
                    .chain(items(&obs, "history"))
                    .find(|t| t["id"] == self.task && t["version"] == rev)
                    .and_then(|t| t["objective"].as_str())
                    .filter(|s| !s.is_empty())
            {
                result["objective"] = text.into();
            }
            let Some(groups) = wanted.get(&n) else {
                continue;
            };
            for check in items(&obs, "checks").iter().filter(|c| matches(c)) {
                let at = checked_at(&check["record"]).or_else(|| time(&obs["observedAt"]));
                let verdict = check["record"]["originalProblemPassed"].as_bool();
                if let Some((group, _)) = groups.iter().find(|(g, id)| {
                    **id == check["id"]
                        && g["taskVersion"] == check["taskVersion"]
                        && g["originalProblemPassed"].as_bool() == verdict
                        && at.is_none_or(|t| g["at"] == t)
                }) {
                    let identity = json!([check["taskVersion"], check["id"], group["at"], verdict])
                        .to_string();
                    if seen.insert(identity) {
                        result["checks"].as_array_mut().unwrap().push(check.clone());
                    }
                }
            }
        }
        Ok(result)
    }
}
