use crate::browser_translate::translated;
use js_sys::{Function, JsString};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(super) const CATEGORIES: [(&str, &str); 7] = [
    ("baseline", "观察基线"),
    ("obligations", "证明义务"),
    ("frontiers", "原始目标前沿"),
    ("blockers", "数学阻塞"),
    ("routes", "OR 路线"),
    ("advisory", "提示性研究"),
    ("environment", "环境变化"),
];

pub(super) const OBLIGATION_LABELS: [(&str, &str); 5] = [
    ("new", "新增义务"),
    ("closed", "局部闭合"),
    ("reopened", "义务重开"),
    ("removed", "移除义务"),
    ("changed", "义务记录变化"),
];

pub(super) const BLOCKER_LABELS: [(&str, &str); 6] = [
    ("new", "新增阻塞"),
    ("parked", "阻塞停放"),
    ("reopened", "阻塞重开"),
    ("superseded", "阻塞被替代"),
    ("removed", "移除阻塞"),
    ("changed", "阻塞记录变化"),
];

pub(super) const ADVISORY_LABELS: [(&str, &str); 5] = [
    ("proposed", "新增研究记录"),
    ("completed", "研究记录完成"),
    ("reopened", "研究记录重开"),
    ("removed", "移除研究记录"),
    ("changed", "研究记录变化"),
];

pub(super) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

pub(super) fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

pub(super) fn flag(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or_default()
}

pub(super) fn pairs(value: &Value) -> impl Iterator<Item = (&str, &Value, &Value)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(key, items)| {
            array(items).iter().map(move |item| {
                if let (Some(before), Some(after)) = (item.get("before"), item.get("after")) {
                    (key.as_str(), before, after)
                } else if key == "removed" {
                    (key.as_str(), item, &Value::Null)
                } else {
                    (key.as_str(), &Value::Null, item)
                }
            })
        })
}

pub(super) fn named_pairs<'a>(
    value: &'a Value,
    name: &'a str,
) -> impl Iterator<Item = (&'a str, &'a Value, &'a Value)> {
    array(value)
        .iter()
        .map(move |item| (text(item, name), &item["before"], &item["after"]))
}

fn bag_len(value: &Value) -> usize {
    value
        .as_object()
        .into_iter()
        .flat_map(|bag| bag.values())
        .map(|items| array(items).len())
        .sum()
}

pub(super) fn label<'a>(key: &'a str, labels: &[(&str, &'a str)]) -> Option<&'a str> {
    labels
        .iter()
        .find_map(|(name, label)| (*name == key).then_some(*label))
}

fn receipt_tasks(receipt: &Value) -> Vec<String> {
    fn add(tasks: &mut Vec<String>, id: &str) {
        if !id.is_empty() && !tasks.iter().any(|task| task == id) {
            tasks.push(id.to_owned());
        }
    }

    let mut tasks = Vec::new();
    for (_, before, after) in pairs(&receipt["obligations"]) {
        for item in [before, after] {
            add(&mut tasks, text(item, "taskId"));
            for condition in array(&item["conditions"]) {
                add(&mut tasks, text(condition, "taskId"));
            }
        }
    }
    for (_, before, after) in pairs(&receipt["blockers"]).chain(pairs(&receipt["advisory"])) {
        for item in [before, after] {
            add(&mut tasks, text(item, "taskId"));
        }
    }
    for (_, before, after) in named_pairs(&receipt["goalFrontiers"], "goalId") {
        for item in [before, after] {
            add(&mut tasks, text(item, "taskId"));
            for frontier in array(&item["frontier"]).iter().chain(
                array(&item["alternatives"])
                    .iter()
                    .flat_map(|route| array(&route["frontier"])),
            ) {
                add(&mut tasks, text(frontier, "taskId"));
            }
        }
    }
    for (_, before, after) in named_pairs(&receipt["routes"], "routeId") {
        for item in [before, after] {
            add(&mut tasks, text(item, "targetTaskId"));
            add(&mut tasks, text(item, "closingTaskId"));
            for id in array(&item["prerequisiteTaskIds"])
                .iter()
                .filter_map(Value::as_str)
            {
                add(&mut tasks, id);
            }
        }
    }
    tasks
}

fn summary(raw: &Value, translate: &Function) -> String {
    if raw["kind"] == "baseline" {
        return translated(translate, "建立观察基线", &[]);
    }
    let counts = [
        ("新增义务 {0}", array(&raw["obligations"]["new"]).len()),
        ("局部闭合 {0}", array(&raw["obligations"]["closed"]).len()),
        ("义务重开 {0}", array(&raw["obligations"]["reopened"]).len()),
        ("移除义务 {0}", array(&raw["obligations"]["removed"]).len()),
        (
            "义务记录变化 {0}",
            array(&raw["obligations"]["changed"]).len(),
        ),
        ("前沿变化 {0}", array(&raw["goalFrontiers"]).len()),
        ("阻塞变化 {0}", bag_len(&raw["blockers"])),
        ("路线变化 {0}", array(&raw["routes"]).len()),
        ("研究记录变化 {0}", bag_len(&raw["advisory"])),
    ];
    let mut parts: Vec<_> = counts
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(key, count)| translated(translate, key, &[&count.to_string()]))
        .collect();
    if flag(raw, "environmentChanged") {
        parts.push(translated(translate, "环境变化", &[]));
    }
    if parts.is_empty() {
        translated(translate, "数学快照变化", &[])
    } else {
        parts.join(" · ")
    }
}

pub(super) struct Receipt {
    pub raw: Value,
    pub at: i64,
    pub key: String,
    pub summary: String,
    pub tasks: Vec<String>,
    search: String,
}

impl Receipt {
    fn new(raw: Value, translate: &Function) -> Self {
        let at = raw["at"].as_i64().unwrap_or_default();
        let key = json!([raw["kind"], at, raw["beforeDigest"], raw["afterDigest"]]).to_string();
        let summary = summary(&raw, translate);
        let search = local_lower(&format!("{summary}\n{raw}"));
        let tasks = receipt_tasks(&raw);
        Self {
            raw,
            at,
            key,
            summary,
            tasks,
            search,
        }
    }

    pub fn baseline(&self) -> bool {
        self.raw["kind"] == "baseline"
    }

    fn category(&self, category: &str) -> bool {
        if self.baseline() {
            return category == "baseline";
        }
        match category {
            "obligations" | "blockers" | "advisory" => bag_len(&self.raw[category]) > 0,
            "frontiers" => !array(&self.raw["goalFrontiers"]).is_empty(),
            "routes" => !array(&self.raw["routes"]).is_empty(),
            "environment" => flag(&self.raw, "environmentChanged"),
            _ => false,
        }
    }
}

fn local_lower(value: &str) -> String {
    String::from(JsString::from(value).to_locale_lower_case(None))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    web_run_id: String,
    solver_run_id: String,
    sequence: u64,
    observed_at: String,
    state_digest: String,
    retained_change_limit: usize,
    records: Vec<Value>,
    tasks: Vec<Contract>,
    history: Vec<Contract>,
}

#[derive(Deserialize)]
struct Contract {
    id: String,
    version: String,
}

pub(super) struct Observation {
    pub web_run_id: String,
    pub solver_run_id: String,
    pub sequence: u64,
    pub observed_at: String,
    pub state_digest: String,
    pub retained_change_limit: usize,
    pub records: Vec<Receipt>,
    tasks: Vec<Contract>,
    history: Vec<Contract>,
}

impl Observation {
    pub fn decode(json: &str, translate: &Function) -> Result<Self, serde_json::Error> {
        let Input {
            web_run_id,
            solver_run_id,
            sequence,
            observed_at,
            state_digest,
            retained_change_limit,
            records,
            tasks,
            history,
        } = serde_json::from_str(json)?;
        let mut records: Vec<_> = records
            .into_iter()
            .map(|raw| Receipt::new(raw, translate))
            .collect();
        records.sort_by(|left, right| {
            right
                .at
                .cmp(&left.at)
                .then_with(|| left.key.cmp(&right.key))
        });
        Ok(Self {
            web_run_id,
            solver_run_id,
            sequence,
            observed_at,
            state_digest,
            retained_change_limit,
            records,
            tasks,
            history,
        })
    }

    pub fn matches(&self, task: &str, version: &str) -> Option<bool> {
        let same = |contract: &Contract| contract.id == task && contract.version == version;
        if self.tasks.iter().any(same) {
            Some(false)
        } else {
            self.history.iter().any(same).then_some(true)
        }
    }

    pub fn task_ids(&self) -> impl Iterator<Item = &str> {
        self.tasks.iter().map(|task| task.id.as_str()).chain(
            self.records
                .iter()
                .flat_map(|receipt| receipt.tasks.iter().map(String::as_str)),
        )
    }

    pub fn times(&self) -> (Option<i64>, Option<i64>) {
        (
            self.records.last().map(|record| record.at),
            self.records.first().map(|record| record.at),
        )
    }

    pub fn evidence(&self, receipt: &Receipt) -> Value {
        let (oldest, newest) = self.times();
        json!({
            "schema": "theoremos.web-mathematical-change-export.v1",
            "webRunId": self.web_run_id,
            "solverRunId": self.solver_run_id,
            "observation": {
                "sequence": self.sequence,
                "stateDigest": self.state_digest,
                "observedAt": self.observed_at,
            },
            "coverage": {
                "scope": "current-observation",
                "retainedChangeLimit": self.retained_change_limit,
                "retainedRecords": self.records.len(),
                "oldestAt": oldest,
                "newestAt": newest,
            },
            "receipt": receipt.raw,
        })
    }
}

#[derive(Default)]
pub(super) struct State {
    pub observation: Option<Observation>,
    pub selected: String,
    pub category: String,
    pub task: String,
    pub query: String,
}

impl State {
    pub fn task_ids(&self) -> BTreeSet<&str> {
        self.observation
            .iter()
            .flat_map(Observation::task_ids)
            .chain((!self.task.is_empty()).then_some(self.task.as_str()))
            .collect()
    }

    pub fn filtered(&self) -> impl Iterator<Item = &Receipt> {
        let query = local_lower(self.query.trim());
        self.observation
            .iter()
            .flat_map(|observation| &observation.records)
            .filter(move |receipt| {
                (self.category.is_empty() || receipt.category(&self.category))
                    && (self.task.is_empty() || receipt.tasks.contains(&self.task))
                    && (query.is_empty() || receipt.search.contains(&query))
            })
    }

    pub fn selected(&self) -> Option<&Receipt> {
        self.observation
            .as_ref()?
            .records
            .iter()
            .find(|receipt| receipt.key == self.selected)
    }

    pub fn select_filtered(&mut self) {
        let next = {
            let mut items = self.filtered();
            let first = items.next();
            if first.is_some_and(|receipt| receipt.key == self.selected)
                || items.any(|receipt| receipt.key == self.selected)
            {
                return;
            }
            first.map_or_else(String::new, |receipt| receipt.key.clone())
        };
        self.selected = next;
    }
}
