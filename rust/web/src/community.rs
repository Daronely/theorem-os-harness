//! Read the community board and account views from the shared record directory.
//! The HTTP service authenticates the actor before it supplies a server-owned account key.
use chrono::DateTime;
use icu_collator::{Collator, CollatorBorrowed};
use icu_locale_core::Locale;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, ReadError>;
#[derive(Debug)]
pub enum ReadError {
    Http(u32, &'static str),
    Invalid(String),
}
impl From<io::Error> for ReadError {
    fn from(err: io::Error) -> Self {
        Self::Invalid(err.to_string())
    }
}
impl From<serde_json::Error> for ReadError {
    fn from(err: serde_json::Error) -> Self {
        Self::Invalid(err.to_string())
    }
}
const TASK_MISSING: ReadError = ReadError::Http(404, "社区题目不存在。");
const SUB_MISSING: ReadError = ReadError::Http(404, "提交不存在。");

pub(crate) fn task_number(id: &str) -> Option<u32> {
    let n = id.strip_prefix('T')?;
    if !(1..=6).contains(&n.len()) || n.starts_with('0') || !n.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}
pub(crate) fn valid_submission(id: &str) -> bool {
    id.strip_prefix('s').is_some_and(|s| {
        (8..=40).contains(&s.len())
            && s.bytes()
                .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
    })
}
pub(crate) fn str_field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .ok_or_else(|| ReadError::Invalid(format!("invalid community record field {key}")))
}
fn project(value: &Value, keys: &[&str]) -> Value {
    let mut output = json!({});
    for key in keys {
        if let Some(field) = value.get(key) {
            output[*key] = field.clone()
        }
    }
    output
}
fn text(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
fn number(value: &Value, key: &str) -> i64 {
    value[key].as_i64().unwrap_or(0)
}
pub(crate) fn date(value: &Value, key: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(value[key].as_str()?)
        .ok()
        .map(|d| d.timestamp_millis())
}

const TASK_FIELDS: &[&str] = &[
    "id",
    "title",
    "description",
    "environment",
    "prelude",
    "statement",
    "module",
    "file",
    "source",
    "basePoints",
    "openedAt",
    "status",
    "tags",
    "submissions",
    "solvedAt",
    "points",
    "model",
    "harness",
];
const SUB_FIELDS: &[&str] = &[
    "id",
    "taskId",
    "model",
    "harness",
    "submittedAt",
    "points",
    "status",
    "reason",
    "checkedAt",
];
const ACTIVITY_FIELDS: &[&str] = &[
    "at",
    "kind",
    "taskId",
    "submissionId",
    "points",
    "model",
    "harness",
];

pub struct Community<'a> {
    root: &'a Path,
    now: i64,
    checker: bool,
    collator: CollatorBorrowed<'static>,
    limits: Value,
}
impl<'a> Community<'a> {
    pub fn new(
        root: &'a Path,
        now: i64,
        checker: bool,
        locale: &str,
        limits: Value,
    ) -> Result<Self> {
        let locale: Locale = locale
            .parse()
            .map_err(|_| ReadError::Invalid("invalid community collation locale".into()))?;
        let collator = Collator::try_new(locale.into(), Default::default())
            .map_err(|e| ReadError::Invalid(e.to_string()))?;
        Ok(Self {
            root,
            now,
            checker,
            collator,
            limits,
        })
    }
    pub(crate) fn path(&self, parts: &[&str]) -> Result<PathBuf> {
        let mut path = self.root.join("community");
        for part in parts {
            if part.is_empty()
                || matches!(*part, "." | "..")
                || !part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
            {
                return Err(ReadError::Invalid("web_storage_invalid_key".into()));
            }
            path.push(part);
        }
        Ok(path)
    }
    pub(crate) fn record(&self, parts: &[&str]) -> Result<Option<Value>> {
        match fs::read(self.path(parts)?) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    pub(crate) fn list(&self, parts: &[&str]) -> Result<Vec<String>> {
        let entries = match fs::read_dir(self.path(parts)?) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.into()),
        };
        let mut names = entries
            .map(|e| Ok(e?.file_name().to_string_lossy().into_owned()))
            .collect::<Result<Vec<_>>>()?;
        names.sort();
        Ok(names)
    }
    pub(crate) fn profile(&self, key: &str) -> Result<Option<Value>> {
        self.record(&["profiles", &format!("{key}.json")])
    }
    fn who(&self, key: &str) -> Result<String> {
        Ok(self
            .profile(key)?
            .and_then(|p| text(&p, "handle"))
            .unwrap_or_else(|| "匿名".into()))
    }
    fn tasks(&self) -> Result<Vec<Value>> {
        let mut ids = self.list(&["tasks"])?;
        ids.retain(|id| task_number(id).is_some());
        ids.sort_by_key(|id| task_number(id));
        let mut tasks = vec![];
        for id in ids {
            if let Some(task) = self.record(&["tasks", &id, "task.json"])? {
                tasks.push(task)
            }
        }
        Ok(tasks)
    }
    fn claims(&self, id: &str) -> Result<Vec<Value>> {
        let mut claims = vec![];
        for file in self.list(&["tasks", id, "claims"])? {
            if let Some(claim) = self.record(&["tasks", id, "claims", &file])?
                && date(&claim, "expiresAt").is_some_and(|t| t > self.now)
            {
                claims.push(claim)
            }
        }
        Ok(claims)
    }
    pub(crate) fn public_task(&self, task: &Value, claims: usize) -> Result<Value> {
        let mut value = project(task, TASK_FIELDS);
        let points = if task["status"] == "open" {
            let opened = date(task, "openedAt")
                .ok_or_else(|| ReadError::Invalid("invalid community task date".into()))?;
            number(task, "basePoints")
                + (self.now - opened).max(0)
                    / 1000
                    / number(&self.limits, "pointsIntervalSeconds").max(1)
        } else {
            number(task, "points")
        };
        value["currentPoints"] = points.into();
        value["claims"] = claims.into();
        if let Some(owner) = text(task, "solvedBy") {
            value["solver"] = self.who(&owner)?.into();
        }
        if let Some(id) = text(task, "solution") {
            value["solutionId"] = id.into();
        }
        Ok(value)
    }
    pub(crate) fn submissions(&self, scope: &str, id: &str) -> Result<Vec<Value>> {
        let mut records = vec![];
        for file in self.list(&[scope, id, "submissions"])? {
            if let Some(s) = self.record(&["submissions", &file])? {
                records.push(s)
            }
        }
        records.sort_by(|a, b| b["id"].as_str().cmp(&a["id"].as_str()));
        Ok(records)
    }
    fn task(&self, id: &str) -> Result<Value> {
        if task_number(id).is_none() {
            return Err(ReadError::Http(400, "题目编号无效。"));
        }
        let task = self
            .record(&["tasks", id, "task.json"])?
            .ok_or(TASK_MISSING)?;
        if task["status"] == "withdrawn" {
            return Err(TASK_MISSING);
        }
        let claims = self.claims(id)?;
        let claimants = claims
            .iter()
            .map(|claim| {
                let mut value = project(claim, &["claimedAt", "expiresAt"]);
                value["who"] = self.who(str_field(claim, "owner")?)?.into();
                Ok(value)
            })
            .collect::<Result<Vec<_>>>()?;
        let items = self
            .submissions("tasks", id)?
            .into_iter()
            .take(100)
            .map(|s| {
                let mut value = project(&s, SUB_FIELDS);
                value["who"] = self.who(str_field(&s, "owner")?)?.into();
                Ok(value)
            })
            .collect::<Result<Vec<_>>>()?;
        let mut out = json!({"task":self.public_task(&task,claims.len())?,"claimants":claimants,"submissions":items});
        if let Some(id) = text(&task, "solution") {
            let item = self
                .record(&["submissions", &format!("{id}.json")])?
                .ok_or(SUB_MISSING)?;
            if item["status"] == "accepted" {
                let mut solution = project(&item, &["id", "source", "model", "harness"]);
                solution["who"] = self.who(str_field(&item, "owner")?)?.into();
                out["solution"] = solution;
            }
        }
        Ok(out)
    }
    fn submission(&self, id: &str, actor: Option<&str>) -> Result<Value> {
        if !valid_submission(id) {
            return Err(ReadError::Http(400, "提交编号无效。"));
        }
        let record = self
            .record(&["submissions", &format!("{id}.json")])?
            .ok_or(SUB_MISSING)?;
        let owner = str_field(&record, "owner")?;
        let mine = actor == Some(owner);
        if !mine && record["status"] != "accepted" {
            return Err(SUB_MISSING);
        }
        let mut item = project(&record, SUB_FIELDS);
        item["source"] = record["source"].clone();
        item["who"] = self.who(owner)?.into();
        item["mine"] = mine.into();
        Ok(json!({"submission":item}))
    }
    fn me(&self, actor: &str, admin: bool) -> Result<Value> {
        let profile = self.profile(actor)?.map(|p| {
            let mut value = project(&p, &["handle", "tokenCreatedAt"]);
            value["token"] = text(&p, "tokenDigest").is_some().into();
            value
        });
        let mut claims = vec![];
        for task in self.tasks()? {
            for item in self.claims(str_field(&task, "id")?)? {
                if item["owner"] == actor {
                    claims.push(json!({"taskId":task["id"],"title":task["title"],"claimedAt":item["claimedAt"],"expiresAt":item["expiresAt"]}));
                }
            }
        }
        let records = self.submissions("people", actor)?;
        let recent = records
            .iter()
            .filter(|s| date(s, "submittedAt").is_some_and(|t| t > self.now - 3_600_000))
            .count() as i64;
        let submissions = records
            .into_iter()
            .take(50)
            .map(|r| {
                let mut s = project(&r, SUB_FIELDS);
                s["source"] = r["source"].clone();
                s
            })
            .collect::<Vec<_>>();
        let mut limits = self.limits.clone();
        limits["submissionsLeft"] = (number(&limits, "submissionsPerHour") - recent)
            .max(0)
            .into();
        Ok(
            json!({"profile":profile,"admin":admin,"claims":claims,"submissions":submissions,"limits":limits}),
        )
    }
    fn board(&self, tasks: &[&Value], key: &str) -> Result<Value> {
        // A tied row with a collation-equivalent label keeps its first task's order.
        let mut rows: Vec<(String, i64, u32)> = Vec::new();
        let mut positions: HashMap<String, usize> = HashMap::new();
        for task in tasks {
            let mut name = text(task, key).unwrap_or_default();
            if key == "solvedBy" && !name.is_empty() {
                name = self.who(&name)?;
            }
            let position = *positions.entry(name.clone()).or_insert_with(|| {
                rows.push((name, 0, 0));
                rows.len() - 1
            });
            rows[position].1 += number(task, "points");
            rows[position].2 += 1;
        }
        fn display(name: &str) -> &str {
            if name.is_empty() { "未填写" } else { name }
        }
        rows.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| self.collator.compare(display(&a.0), display(&b.0)))
        });
        Ok(rows
            .into_iter()
            .take(50)
            .map(|(name, points, solved)| {
                if name.is_empty() {
                    json!({"name":"未填写","points":points,"solved":solved,"unnamed":true})
                } else {
                    json!({"name":name,"points":points,"solved":solved})
                }
            })
            .collect())
    }
    fn overview(&self) -> Result<Value> {
        let tasks = self.tasks()?;
        let solved: Vec<_> = tasks.iter().filter(|t| t["status"] == "solved").collect();
        let week: Vec<_> = solved
            .iter()
            .copied()
            .filter(|t| date(t, "solvedAt").is_some_and(|d| d > self.now - 7 * 86_400_000))
            .collect();
        let mut working = HashSet::new();
        let mut visible = vec![];
        for task in &tasks {
            if task["status"] != "withdrawn" {
                let claims = self.claims(str_field(task, "id")?)?;
                visible.push(self.public_task(task, claims.len())?);
                if task["status"] == "open" {
                    working.extend(claims.iter().filter_map(|c| text(c, "owner")))
                }
            }
        }
        let mut activity = vec![];
        for file in self
            .list(&["activity"])?
            .iter()
            .rev()
            .take(number(&self.limits, "activityShown") as usize)
        {
            if let Some(item) = self.record(&["activity", file])? {
                let mut out = project(&item, ACTIVITY_FIELDS);
                if let Some(owner) = text(&item, "owner") {
                    out["who"] = self.who(&owner)?.into()
                }
                activity.push(out)
            }
        }
        let boards = |items: &[&Value]| -> Result<Value> {
            Ok(
                json!({"people":self.board(items,"solvedBy")?,"models":self.board(items,"model")?,"harnesses":self.board(items,"harness")?}),
            )
        };
        let mut out = boards(&solved)?;
        out["week"] = boards(&week)?;
        out["activity"] = activity.into();
        out["totals"] = json!({"tasks":visible.len(),"open":tasks.iter().filter(|t|t["status"]=="open").count(),"solved":solved.len(),"submissions":tasks.iter().map(|t|number(t,"submissions")).sum::<i64>(),"people":solved.iter().map(|t|t["solvedBy"].as_str()).collect::<HashSet<_>>().len(),"working":working.len()});
        out["tasks"] = visible.into();
        out["checker"] = self.checker.into();
        Ok(out)
    }
    pub fn read(&self, route: &str, actor: Option<&str>, admin: bool) -> Result<Value> {
        match route.strip_prefix("/api/community/") {
            Some("overview") => self.overview(),
            Some("me") => self.me(actor.ok_or(ReadError::Http(401, "请先登录。"))?, admin),
            Some(s) if s.strip_prefix("tasks/").is_some_and(segment) => self.task(&s[6..]),
            Some(s) if s.strip_prefix("submissions/").is_some_and(segment) => {
                self.submission(&s[12..], actor)
            }
            _ => Err(ReadError::Http(404, "社区接口不存在。")),
        }
    }
}

fn segment(s: &str) -> bool {
    !s.is_empty() && !s.contains('/')
}
