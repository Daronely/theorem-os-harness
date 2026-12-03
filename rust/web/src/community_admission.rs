//! Durable community publication and checker admission. The host holds CommunityWriteLock
//! from recovery through commit, and releases it before waiting for the sandbox.
use crate::{
    community::{Community, ReadError, date, str_field, task_number, valid_submission},
    record_file::write_record,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
    sync::LazyLock,
};

type Result<T> = std::result::Result<T, ReadError>;
const JOURNAL: &str = "admission.json";
static LIMITS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../community-limits.json")).unwrap());

pub(crate) fn store(root: &Path, now: i64) -> Result<Community<'_>> {
    Community::new(root, now, true, "en", LIMITS.clone())
}
fn iso(now: i64) -> Result<String> {
    DateTime::<Utc>::from_timestamp_millis(now)
        .map(|d| d.to_rfc3339_opts(SecondsFormat::Millis, true))
        .ok_or_else(|| ReadError::Invalid("invalid admission timestamp".into()))
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Admission {
    Publish {
        task: Value,
    },
    Submit {
        submission: Value,
        count: u64,
    },
    Verdict {
        submission: Value,
        awarded_task: Option<Value>,
        event: Value,
    },
}

#[derive(Serialize, Deserialize)]
struct Transaction {
    activity_file: String,
    admission: Admission,
}
impl Transaction {
    fn apply(&self, db: &Community) -> Result<Option<String>> {
        let (activity, queued) = match &self.admission {
            Admission::Publish { task } => {
                let id = str_field(task, "id")?;
                let file = ["tasks", id, "task.json"];
                if db.record(&file)?.is_none() {
                    write_record(&db.path(&file)?, task)?;
                }
                (
                    json!({"at":task["openedAt"], "kind":"published", "taskId":id}),
                    None,
                )
            }
            Admission::Verdict {
                submission,
                awarded_task,
                event,
            } => {
                if let Some(task) = awarded_task {
                    let task_id = str_field(task, "id")?;
                    write_record(&db.path(&["tasks", task_id, "task.json"])?, task)?;
                    let claims = ["tasks", task_id, "claims"];
                    for name in db.list(&claims)? {
                        fs::remove_file(db.path(&["tasks", task_id, "claims", &name])?)?;
                    }
                    let dir = db.path(&claims)?;
                    if dir.exists() {
                        File::open(dir)?.sync_all()?;
                    }
                }
                let id = str_field(submission, "id")?;
                write_record(
                    &db.path(&["submissions", &format!("{id}.json")])?,
                    submission,
                )?;
                (event.clone(), None)
            }
            Admission::Submit { submission, count } => {
                let id = str_field(submission, "id")?;
                let task_id = str_field(submission, "taskId")?;
                let owner = str_field(submission, "owner")?;
                let name = format!("{id}.json");
                let file = ["submissions", &name];
                // A checker may already have advanced the receipt when replaying a commit.
                if db.record(&file)?.is_none() {
                    write_record(&db.path(&file)?, submission)?;
                }
                let index = json!({"id":id});
                for (scope, key) in [("tasks", task_id), ("people", owner)] {
                    write_record(&db.path(&[scope, key, "submissions", &name])?, &index)?;
                }
                let file = ["tasks", task_id, "task.json"];
                let mut task = db
                    .record(&file)?
                    .ok_or(ReadError::Http(404, "社区题目不存在。"))?;
                task["submissions"] = json!(count);
                write_record(&db.path(&file)?, &task)?;
                let mut event = json!({"at":submission["submittedAt"], "kind":"submitted",
                    "owner":owner, "taskId":task_id, "submissionId":id});
                for field in ["model", "harness"] {
                    if submission[field].as_str().is_some_and(|s| !s.is_empty()) {
                        event[field] = submission[field].clone();
                    }
                }
                (event, Some(id.to_owned()))
            }
        };
        let directory = db.path(&["activity"])?;
        write_record(&db.path(&["activity", &self.activity_file])?, &activity)?;
        let events = db.list(&["activity"])?;
        let kept = LIMITS["activityKept"].as_u64().unwrap() as usize;
        if events.len() > kept {
            for name in events.iter().take(events.len() - kept) {
                fs::remove_file(db.path(&["activity", name])?)?;
            }
            File::open(directory)?.sync_all()?;
        }
        let journal = db.path(&[JOURNAL])?;
        fs::remove_file(&journal)?;
        File::open(journal.parent().unwrap())?.sync_all()?;
        Ok(queued)
    }
    fn commit(self, db: &Community) -> Result<()> {
        write_record(&db.path(&[JOURNAL])?, &self)?;
        self.apply(db)?;
        Ok(())
    }
}

pub(crate) fn recover(db: &Community) -> Result<Option<String>> {
    let Some(pending) = db.record(&[JOURNAL])? else {
        return Ok(None);
    };
    serde_json::from_value::<Transaction>(pending)?.apply(db)
}
pub(crate) fn next_task(db: &Community) -> Result<String> {
    let next = db
        .list(&["tasks"])?
        .iter()
        .filter_map(|id| task_number(id))
        .max()
        .unwrap_or(0)
        + 1;
    if next > 999_999 {
        return Err(ReadError::Invalid(
            "Community task numbers exhausted".into(),
        ));
    }
    Ok(format!("T{next}"))
}

pub(crate) fn publish(
    db: &Community,
    admin: bool,
    task: Value,
    activity_file: String,
) -> Result<Value> {
    if !admin {
        return Ok(json!({"status":403, "error":"只有管理员可以发布社区题目。"}));
    }
    let id = str_field(&task, "id")?;
    if task_number(id).is_none() {
        return Err(ReadError::Invalid("invalid community task id".into()));
    }
    if db.record(&["tasks", id, "task.json"])?.is_some() {
        return Ok(json!({"status":409, "error":"题目编号冲突，请重试。"}));
    }
    Transaction {
        activity_file,
        admission: Admission::Publish { task },
    }
    .commit(db)?;
    Ok(json!({"status":201}))
}

fn submission_id(now: i64) -> Result<String> {
    let mut stamp = now as u64;
    let mut digits = Vec::new();
    while stamp != 0 {
        digits.push(char::from_digit((stamp % 36) as u32, 36).unwrap());
        stamp /= 36;
    }
    let time = digits.iter().rev().collect::<String>();
    let mut bytes = [0; 6];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let suffix = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    Ok(format!("s{time:0>9}{suffix}"))
}

fn refused(status: u16, error: impl Into<String>) -> Value {
    json!({"status":status, "error":error.into()})
}

/// A refusal is already formatted for the legacy addon and HTTP handlers.
pub(crate) fn eligible_task(
    db: &Community,
    owner: &str,
    id: &str,
    now: i64,
) -> Result<std::result::Result<Value, Value>> {
    if db.profile(owner)?.is_none() {
        return Ok(Err(refused(
            409,
            "请先设置社区公开名称，排行榜和动态只显示公开名称。",
        )));
    }
    let Some(task) = db.record(&["tasks", id, "task.json"])? else {
        return Ok(Err(refused(404, "社区题目不存在。")));
    };
    if task["status"] != "open" {
        let reason = if task["status"] == "solved" {
            "这道题已经有人先解出。"
        } else {
            "这道题已经关闭。"
        };
        return Ok(Err(refused(409, reason)));
    }
    let mine = db.submissions("people", owner)?;
    let pending = LIMITS["pendingPerPerson"].as_u64().unwrap() as usize;
    let waiting = mine
        .iter()
        .filter(|s| matches!(s["status"].as_str(), Some("queued" | "checking")))
        .count();
    if waiting >= pending {
        return Ok(Err(refused(
            429,
            format!("你已有 {pending} 份提交在等待校验，请等它们出结果。"),
        )));
    }
    let hourly = LIMITS["submissionsPerHour"].as_u64().unwrap() as usize;
    let recent = mine
        .iter()
        .filter(|s| date(s, "submittedAt").is_some_and(|t| t > now - 3_600_000))
        .count();
    if recent >= hourly {
        return Ok(Err(refused(429, format!("每小时最多提交 {hourly} 次。"))));
    }
    Ok(Ok(task))
}

pub(crate) fn enqueue(
    db: &Community,
    owner: &str,
    input: Value,
    now: i64,
    activity_file: String,
    check_source: impl FnOnce() -> Result<String>,
) -> Result<Value> {
    let id = str_field(&input, "taskId")?;
    let task = match eligible_task(db, owner, id, now)? {
        Ok(task) => task,
        Err(refusal) => return Ok(refusal),
    };
    let reason = check_source()?;
    if !reason.is_empty() {
        return Ok(refused(400, reason));
    }
    let receipt = loop {
        let candidate = submission_id(now)?;
        if db
            .record(&["submissions", &format!("{candidate}.json")])?
            .is_none()
        {
            break candidate;
        }
    };
    let points = db.public_task(&task, 0)?["currentPoints"].clone();
    let count = task["submissions"]
        .as_u64()
        .ok_or_else(|| ReadError::Invalid("invalid task submission count".into()))?
        + 1;
    let submission = json!({
        "id":receipt, "taskId":id, "owner":owner, "model":input["model"], "harness":input["harness"],
        "source":input["source"], "submittedAt":iso(now)?, "points":points, "status":"queued"
    });
    Transaction {
        activity_file,
        admission: Admission::Submit { submission, count },
    }
    .commit(db)?;
    Ok(json!({"status":202,"id":receipt}))
}

pub(crate) fn pending_submissions(db: &Community) -> Result<Vec<String>> {
    let mut pending = vec![];
    for file in db.list(&["submissions"])? {
        if let Some(id) = file.strip_suffix(".json").filter(|id| valid_submission(id))
            && db
                .record(&["submissions", &file])?
                .is_some_and(|s| matches!(s["status"].as_str(), Some("queued" | "checking")))
        {
            pending.push(id.to_owned());
        }
    }
    Ok(pending)
}
pub(crate) fn verdict(
    db: &Community,
    id: &str,
    passed: bool,
    reason: Option<String>,
    checked_at: &str,
    activity_file: String,
) -> Result<()> {
    if !valid_submission(id) {
        return Err(ReadError::Invalid("invalid submission id".into()));
    }
    let mut submission = db
        .record(&["submissions", &format!("{id}.json")])?
        .ok_or(ReadError::Http(404, "提交不存在。"))?;
    if !matches!(submission["status"].as_str(), Some("queued" | "checking")) {
        return Ok(());
    }
    let task_id = str_field(&submission, "taskId")?.to_owned();
    let mut task = db
        .record(&["tasks", &task_id, "task.json"])?
        .ok_or(ReadError::Http(404, "社区题目不存在。"))?;
    let already_awarded = task["status"] == "solved" && task["solution"] == id;
    let mut event = json!({"owner":submission["owner"],"taskId":task_id,"submissionId":id});
    let status = if already_awarded || (passed && task["status"] == "open") {
        if !already_awarded {
            task["status"] = "solved".into();
            task["solvedBy"] = submission["owner"].clone();
            task["solvedAt"] = checked_at.into();
            task["solution"] = id.into();
            task["points"] = submission["points"].clone();
            for label in ["model", "harness"] {
                if submission[label].as_str().is_some_and(|s| !s.is_empty()) {
                    task[label] = submission[label].clone();
                }
            }
        }
        for label in ["points", "model", "harness"] {
            if let Some(value) = task.get(label) {
                event[label] = value.clone();
            }
        }
        "accepted"
    } else if passed || reason.is_none() {
        submission["reason"] = if passed {
            "证明通过，但这道题已被先解出。"
        } else {
            "校验前这道题已被先解出或关闭。"
        }
        .into();
        "late"
    } else {
        submission["reason"] = reason.unwrap().into();
        "rejected"
    };
    submission["status"] = status.into();
    submission["checkedAt"] = if already_awarded {
        task["solvedAt"].clone()
    } else {
        checked_at.into()
    };
    event["kind"] = status.into();
    event["at"] = submission["checkedAt"].clone();
    let awarded_task = (status == "accepted").then_some(task);
    Transaction {
        activity_file,
        admission: Admission::Verdict {
            submission,
            awarded_task,
            event,
        },
    }
    .commit(db)
}
