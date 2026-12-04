//! Incremental, bounded index over recorded mathematical events, plans and proof receipts.
use super::{ReadError, run_observations::items};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashSet, VecDeque},
    fs,
    sync::LazyLock,
};
pub(super) type Object = Map<String, Value>;
pub(super) static CONFIG: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../trajectory.json")).unwrap());
fn limit(kind: &str) -> usize {
    CONFIG["limits"][kind].as_u64().unwrap() as usize
}
pub(super) fn time(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| {
        chrono::DateTime::parse_from_rfc3339(v.as_str()?)
            .ok()
            .map(|d| d.timestamp_millis())
    })
}
pub(super) fn checked_at(record: &Value) -> Option<i64> {
    time(&record["verification"]["checkedAt"]).or_else(|| time(&record["checkedAt"]))
}
pub(super) fn key(task: &str, commit: &str) -> String {
    format!("{task}\0{commit}")
}
fn clip(s: &str, n: usize) -> String {
    if s.encode_utf16().count() <= n {
        return s.into();
    }
    format!(
        "{}…",
        String::from_utf16_lossy(&s.encode_utf16().take(n - 1).collect::<Vec<_>>())
    )
}
fn headline(record: &Value) -> Option<String> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^(?:[^\n]*?:[0-9]+:[0-9]+:\s*)?error(?:\([^\n)]*\))?:\s*([^\n]+)").unwrap()
    });
    static SENTENCE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(.+?[.!?])\s+[^.!?]*:$").unwrap());
    for k in ["stdoutPreview", "stderrPreview"] {
        if let Some(c) = record[k].as_str().and_then(|s| LINE.captures(s)) {
            let first = c[1].trim();
            if !first.is_empty() {
                return Some(clip(
                    SENTENCE
                        .captures(first)
                        .and_then(|v| v.get(1))
                        .map_or(first, |v| v.as_str()),
                    160,
                ));
            }
        }
    }
    record["error"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .and_then(|v| v.lines().next())
        .map(|s| clip(s, 160))
}
fn select(v: &Value, keys: &[&str]) -> Value {
    let mut out = json!({});
    for &k in keys {
        if let Some(val) = v.get(k) {
            out[k] = val.clone();
        }
    }
    out
}
fn truncate(v: &mut Value, k: &str, n: usize) {
    if let Some(a) = v.get_mut(k).and_then(Value::as_array_mut) {
        a.truncate(n);
    }
}
fn pop_first(map: &mut Object) -> Option<String> {
    let key = map.keys().next()?.clone();
    map.shift_remove(&key);
    Some(key)
}
pub(super) struct Index {
    pub instance: String,
    pub revision: u64,
    pub event_cursor: u64,
    pub observation_cursor: u64,
    pub events: VecDeque<Value>,
    pub versions: Object,
    pub revisions: Object,
    pending: Object,
    pub plans: Vec<Value>,
    plan: Option<Object>,
    plan_version: Option<String>,
    last_at: Option<i64>,
    pub deliveries: Object,
    pub edits: Object,
    pub guidance: Object,
    pub workers: Object,
    pub targets: Vec<Value>,
    pub context_revision: u64,
    pub dropped: Value,
    retired: HashSet<String>,
}
impl Index {
    pub fn new() -> Result<Self, ReadError> {
        Ok(Self {
            instance: fs::read_to_string("/proc/sys/kernel/random/uuid")?
                .trim()
                .into(),
            revision: 0,
            event_cursor: 0,
            observation_cursor: 0,
            events: VecDeque::new(),
            versions: Object::new(),
            revisions: Object::new(),
            pending: Object::new(),
            plans: vec![],
            plan: None,
            plan_version: None,
            last_at: None,
            deliveries: Object::new(),
            edits: Object::new(),
            guidance: Object::new(),
            workers: Object::new(),
            targets: vec![],
            context_revision: 0,
            dropped: json!({"events":0,"versions":0,"plans":0,"deliveries":0,"guidance":0,"edits":0}),
            retired: HashSet::new(),
        })
    }
    fn drop_count(&mut self, k: &str) {
        self.dropped[k] = (self.dropped[k].as_u64().unwrap() + 1).into();
    }
    fn insert(&mut self, k: &str, id: String, value: Value) {
        if self.retired.contains(&format!("{k}:{id}")) {
            return;
        }
        let map = match k {
            "versions" => &mut self.versions,
            "deliveries" => &mut self.deliveries,
            "guidance" => &mut self.guidance,
            "edits" => &mut self.edits,
            _ => unreachable!(),
        };
        map.insert(id, value);
        if map.len() > limit(k) {
            let removed = pop_first(map).unwrap();
            self.retired.insert(format!("{k}:{removed}"));
            self.drop_count(k);
        }
    }
    fn source(&mut self, s: &Value, sequence: u64) {
        let k = key(
            s["taskId"].as_str().unwrap_or(""),
            s["commit"].as_str().unwrap_or(""),
        );
        if self.retired.contains(&format!("versions:{k}")) {
            return;
        }
        let specific = key(&k, s["taskVersion"].as_str().unwrap_or(""));
        if !self.revisions.contains_key(&specific) {
            self.revisions.insert(specific, sequence.into());
            if self.revisions.len() > limit("versions") {
                pop_first(&mut self.revisions);
            }
            if let Some(v) = self.versions.get_mut(&k) {
                v["revision"] = self.revision.into();
            }
        }
        if let Some(v) = self.versions.get_mut(&k) {
            if v.get("source").is_none() {
                v["source"] = sequence.into();
                if let Some(file) = s.get("file") {
                    v["file"] = file.clone();
                }
                v["revision"] = self.revision.into();
            }
        } else if !self.pending.contains_key(&k) {
            let mut data = select(s, &["file"]);
            data["source"] = sequence.into();
            self.pending.insert(k, data);
            if self.pending.len() > limit("versions") {
                pop_first(&mut self.pending);
            }
        }
    }
    fn check(&mut self, receipt: &Value, sequence: u64, observed: i64) {
        let k = key(
            receipt["taskId"].as_str().unwrap_or(""),
            receipt["commit"].as_str().unwrap_or(""),
        );
        if self.retired.contains(&format!("versions:{k}")) {
            return;
        }
        let record = &receipt["record"];
        let at = checked_at(record).unwrap_or(observed);
        if !self.versions.contains_key(&k) {
            let mut version = self.pending.shift_remove(&k).unwrap_or_else(|| json!({}));
            version["key"] = k.clone().into();
            version["taskId"] = receipt["taskId"].clone();
            version["commit"] = receipt["commit"].clone();
            version["firstAt"] = at.into();
            version["checks"] = json!([]);
            version["revision"] = self.revision.into();
            self.insert("versions", k.clone(), version);
        }
        let version = self.versions.get_mut(&k).unwrap();
        let verdict = record["originalProblemPassed"].as_bool();
        let checks = version["checks"].as_array_mut().unwrap();
        let position = checks.iter().position(|check| {
            check["at"] == at
                && check["originalProblemPassed"].as_bool() == verdict
                && check["taskVersion"] == receipt["taskVersion"]
        });
        let idx = if let Some(i) = position {
            i
        } else {
            if checks.len() >= limit("checks") {
                checks.remove(1);
            }
            let mut check = json!({"at":at,"passed":true,"status":"kernel_verified","receiptIds":[],"theorems":[],"observation":sequence,"_frames":[]});
            if let Some(value) = receipt.get("taskVersion") {
                check["taskVersion"] = value.clone();
            }
            if let Some(value) = record["proofPath"].as_str() {
                check["file"] = value.into();
            }
            if let Some(value) = verdict {
                check["originalProblemPassed"] = value.into();
            }
            checks.push(check);
            checks.len() - 1
        };
        let check = &mut checks[idx];
        let ids = check["receiptIds"].as_array_mut().unwrap();
        if ids.len() >= limit("receipts") || ids.contains(&receipt["id"]) {
            return;
        }
        ids.push(receipt["id"].clone());
        check["_frames"]
            .as_array_mut()
            .unwrap()
            .push(sequence.into());
        let names = check["theorems"].as_array_mut().unwrap();
        if let Some(name) = record["theoremName"].as_str().filter(|s| !s.is_empty())
            && !names.iter().any(|v| v == name)
        {
            names.push(name.into());
        }
        if record["passed"] != true && check["passed"] == true {
            check["passed"] = false.into();
            check["status"] = record["status"].as_str().unwrap_or("failed").into();
            if let Some(text) = headline(record) {
                check["headline"] = text.into();
            }
        }
        checks.sort_by_key(|v| v["at"].as_i64());
        version["firstAt"] = at.min(version["firstAt"].as_i64().unwrap()).into();
        version["revision"] = self.revision.into();
    }
    fn plan(&mut self, frame: &Value, at: i64) {
        let Some(tasks) = frame["plan"]["tasks"].as_array() else {
            return;
        };
        let inspection = &frame["inspection"];
        let plan_version = inspection["planVersion"].as_str().map(str::to_owned);
        if plan_version.as_ref().is_some_and(|s| !s.is_empty())
            && self.plan_version == plan_version
            && self.plan.is_some()
        {
            return;
        }
        let mut next = Object::new();
        for task in tasks {
            let Some(id) = task["id"].as_str() else {
                continue;
            };
            let mut item = select(
                task,
                &[
                    "id",
                    "kind",
                    "objective",
                    "dependsOn",
                    "revision",
                    "proofPath",
                    "type",
                    "premises",
                    "informalStatement",
                    "informalProof",
                    "citations",
                    "consumerGoalIds",
                    "groupId",
                ],
            );
            if let Some(name) = task["theoremName"].as_str().filter(|s| !s.is_empty()) {
                item["name"] = name.into();
            }
            if let Some(status) = task["status"].as_str().filter(|s| !s.is_empty()) {
                item["status"] = status.into();
            }
            if let Some(v) = items(inspection, "tasks")
                .iter()
                .rfind(|v| v["id"] == id)
                .and_then(|v| v["version"].as_str())
                .filter(|s| !s.is_empty())
            {
                item["taskDigest"] = v.into();
            }
            next.insert(id.into(), item);
        }
        let previous = self.plan.replace(next).unwrap_or_default();
        self.plan_version = plan_version;
        let current = self.plan.as_ref().unwrap();
        let mut added = vec![];
        let mut changed = vec![];
        let mut removed = vec![];
        let mut omitted = 0;
        let mut keep = |list: &mut Vec<Value>, item: Value| {
            if list.len() < limit("planItems") {
                list.push(item);
            } else {
                omitted += 1;
            }
        };
        for (id, item) in current {
            if let Some(before) = previous.get(id) {
                let different = item
                    .as_object()
                    .unwrap()
                    .iter()
                    .chain(before.as_object().unwrap())
                    .any(|(k, _)| {
                        k != "revision" && k != "taskDigest" && item.get(k) != before.get(k)
                    });
                if different {
                    keep(&mut changed, json!({"before":before,"after":item}));
                }
            } else {
                keep(&mut added, item.clone());
            }
        }
        for (id, item) in previous {
            if !current.contains_key(&id) {
                keep(&mut removed, item);
            }
        }
        let routes = items(&frame["plan"], "proofRoutes");
        if added.is_empty()
            && changed.is_empty()
            && removed.is_empty()
            && self
                .plans
                .last()
                .map(|v| items(v, "proofRoutes"))
                .unwrap_or_default()
                == routes
        {
            return;
        }
        let mut summary = json!({"observation":frame["sequence"],"at":at,"added":added,"changed":changed,"removed":removed,"omitted":omitted,"revision":self.revision});
        if let Some(t) = self.last_at {
            summary["previousAt"] = t.into();
        }
        if !routes.is_empty() {
            summary["proofRoutes"] = routes.to_vec().into();
        }
        self.plans.push(summary);
        if self.plans.len() > limit("plans") {
            self.plans.remove(1);
            self.drop_count("plans");
        }
    }
    fn object(&mut self, kind: &str, item: &Value) {
        let id = item["id"].as_str().unwrap_or("");
        let mut value = match kind {
            "deliveries" => select(
                item,
                &[
                    "id",
                    "kind",
                    "status",
                    "producer",
                    "taskId",
                    "commit",
                    "createdAt",
                    "summary",
                    "finding",
                    "taskDigest",
                    "sourceDigest",
                    "statement",
                    "premises",
                    "dependencies",
                    "remainingObligations",
                    "evidenceRefs",
                    "evidence",
                    "actualReferences",
                ],
            ),
            "guidance" => {
                if self.guidance.get(id).is_some_and(|old| {
                    old["status"] == item["status"] && old["updatedAt"] == item["updatedAt"]
                }) {
                    return;
                }
                let mut data = select(
                    item,
                    &[
                        "id",
                        "recipient",
                        "taskRef",
                        "status",
                        "createdAt",
                        "updatedAt",
                        "deliveredTo",
                    ],
                );
                data["text"] = clip(item["text"].as_str().unwrap_or_default(), 2000).into();
                truncate(&mut data, "deliveredTo", 16);
                data
            }
            "edits" => {
                let mut data = select(
                    item,
                    &["id", "status", "receivedAt", "appliedAt", "affectedTasks"],
                );
                truncate(&mut data, "affectedTasks", 64);
                data
            }
            _ => unreachable!(),
        };
        let old = match kind {
            "deliveries" => self.deliveries.get(id),
            "edits" => self.edits.get(id),
            _ => None,
        };
        if let Some(old) = old {
            value["revision"] = old["revision"].clone();
            if *old == value {
                return;
            }
        }
        value["revision"] = self.revision.into();
        self.insert(kind, id.into(), value);
    }
    pub fn extend(&mut self, events: &[Value], frames: &[Value]) {
        for event in events {
            let seq = event["sequence"].as_u64().unwrap_or(0);
            if seq <= self.event_cursor {
                continue;
            }
            self.event_cursor = seq;
            if items(&CONFIG, "events").contains(&event["type"]) {
                self.events.push_back(event.clone());
                if self.events.len() > limit("events") {
                    self.events.pop_front();
                    self.drop_count("events");
                }
            }
        }
        for frame in frames {
            let sequence = frame["sequence"].as_u64().unwrap_or(0);
            if sequence <= self.observation_cursor {
                continue;
            }
            self.observation_cursor = sequence;
            self.revision += 1;
            let at = time(&frame["observedAt"]).or(self.last_at).unwrap_or(0);
            for s in items(frame, "sources") {
                self.source(s, sequence);
            }
            for c in items(frame, "checks") {
                self.check(c, sequence, at);
            }
            self.plan(frame, at);
            for k in ["deliveries", "guidance"] {
                for v in items(frame, k) {
                    self.object(k, v);
                }
            }
            let inspect = &frame["inspection"];
            for v in items(inspect, "edits") {
                self.object("edits", v);
            }
            for worker in items(inspect, "workers") {
                let Some(id) = worker["id"].as_str() else {
                    continue;
                };
                if self.workers.get(id) != worker.get("role")
                    && (self.workers.len() < limit("workers") || self.workers.contains_key(id))
                {
                    self.workers.insert(id.into(), worker["role"].clone());
                    self.context_revision = self.revision;
                }
            }
            let targets = items(&inspect["problem"], "targets")
                .iter()
                .take(limit("targets"))
                .map(|v| v["theoremName"].clone())
                .collect::<Vec<_>>();
            if !targets.is_empty() && targets != self.targets {
                self.targets = targets;
                self.context_revision = self.revision;
            }
            self.last_at = Some(at);
        }
    }
}
