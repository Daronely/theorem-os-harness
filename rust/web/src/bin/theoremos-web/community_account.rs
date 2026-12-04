//! Mutations of a browser account's public handle and personal community token.
use super::{
    community::{Community, ReadError},
    identity::{digest, record},
    session_http::{millis, random_token, write_record},
};
use icu_normalizer::ComposingNormalizer;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub const PROFILE: &str = "/api/community/profile";
pub const TOKEN: &str = "/api/community/token";
pub const REVOKE: &str = "/api/community/token/revoke";
const INVALID_NAME: ReadError =
    ReadError::Http(400, "名称需为 2–24 个字母、数字、下划线或连字符。");
const NEED_PROFILE: ReadError =
    ReadError::Http(409, "请先设置社区公开名称，排行榜和动态只显示公开名称。");
static HANDLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_-]{2,24}$").unwrap());

pub fn writable(root: &Path) -> Result<bool, ReadError> {
    if record(&root.join("operations/maintenance.json"))?.is_some_and(|v| v["enabled"] == true) {
        return Ok(false);
    }
    let path = std::ffi::CString::new(root.as_os_str().as_bytes()).map_err(io::Error::other)?;
    let mut disk = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // POSIX fills the supplied struct on success. The deployment runs on Linux.
    if unsafe {
        libc::access(path.as_ptr(), libc::W_OK) != 0
            || libc::statvfs(path.as_ptr(), disk.as_mut_ptr()) != 0
    } {
        return Ok(false);
    }
    let disk = unsafe { disk.assume_init() };
    Ok(disk.f_bavail.saturating_mul(disk.f_frsize) >= 1024u64.pow(3))
}
fn remove(path: &Path) -> Result<(), ReadError> {
    match fs::remove_file(path) {
        Ok(()) => File::open(path.parent().unwrap())?.sync_all()?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}
fn handle_slot(base: &Path, name: &str) -> PathBuf {
    let case = ComposingNormalizer::new_nfkc()
        .normalize(name)
        .to_lowercase();
    base.join("handles").join(format!("{}.json", digest(&case)))
}
fn store_profile(
    base: &Path,
    who: &str,
    profile_file: &Path,
    previous: &mut Value,
    raw: &Value,
    now: i64,
) -> Result<(), ReadError> {
    let obj = raw
        .as_object()
        .filter(|obj| obj.len() == 1)
        .ok_or(INVALID_NAME)?;
    // JavaScript's trim includes BOM and excludes the Unicode NEXT LINE character.
    let name = obj
        .get("handle")
        .and_then(Value::as_str)
        .ok_or(INVALID_NAME)?
        .trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');

    if !HANDLE.is_match(name) {
        return Err(INVALID_NAME);
    }
    let slot = handle_slot(base, name);
    let prior_name = previous["handle"].as_str().map(str::to_owned);
    let slot_owner = record(&slot)?;
    if let Some(owner) = slot_owner.as_ref().and_then(|s| s["owner"].as_str())
        && owner != who
    {
        return Err(ReadError::Http(409, "这个名称已被使用。"));
    }
    if prior_name.as_deref() == Some(name) && slot_owner.is_some() {
        return Ok(());
    }
    if slot_owner.is_none() {
        write_record(&slot, &json!({"owner":who}))?;
    }
    previous["handle"] = name.into();
    if previous.get("createdAt").is_none() {
        previous["createdAt"] = millis(now).into();
    }
    if let Err(e) = write_record(profile_file, previous) {
        if slot_owner.is_none() {
            remove(&slot)?;
        }
        return Err(e);
    }
    if let Some(old) = prior_name {
        let old_slot = handle_slot(base, &old);
        if old_slot != slot && record(&old_slot)?.is_some_and(|s| s["owner"] == who) {
            remove(&old_slot)?;
        }
    }
    Ok(())
}
pub struct AccountWrite<'a> {
    pub root: &'a Path,
    pub route: &'a str,
    pub key: &'a str,
    pub admin: bool,
    pub now: i64,
    pub locale: &'a str,
    pub limits: Value,
    pub body: &'a Value,
    pub worker: &'a crate::community_worker::Worker,
}
pub fn write(request: AccountWrite) -> Result<Value, ReadError> {
    let AccountWrite {
        root,
        route,
        key,
        admin,
        now,
        locale,
        limits,
        body,
        worker,
    } = request;
    let base = root.join("community");
    let _guard = crate::community_lock::lock(root)?;
    let db = crate::community_admission::store(root, now)?;
    if let Some(id) = crate::community_admission::recover(&db)? {
        worker.wake(id);
    }
    if let Some((task, action)) = task_action(route) {
        return task_write(root, task, action, key, admin, now, locale, limits);
    }
    let file = base.join("profiles").join(format!("{key}.json"));
    let mut profile = record(&file)?.unwrap_or(Value::Null);
    match route {
        PROFILE => store_profile(&base, key, &file, &mut profile, body, now)?,
        TOKEN | REVOKE => {
            let obj = profile.as_object_mut().ok_or(NEED_PROFILE)?;
            let old = obj
                .remove("tokenDigest")
                .and_then(|v| v.as_str().map(str::to_owned));
            obj.remove("tokenCreatedAt");
            let mut issued = None;
            if route == TOKEN {
                let token = format!("tosc_{}", random_token()?);
                let hash = digest(&token);
                write_record(
                    &base.join("tokens").join(format!("{hash}.json")),
                    &json!({"owner":key}),
                )?;
                obj.insert("tokenDigest".into(), hash.into());
                obj.insert("tokenCreatedAt".into(), millis(now).into());
                issued = Some(token);
            }
            write_record(&file, &profile)?;
            if let Some(hash) = old
                && hash.len() == 64
                && hash.bytes().all(|c| c.is_ascii_hexdigit())
            {
                remove(&base.join("tokens").join(format!("{hash}.json")))?;
            }
            if let Some(token) = issued {
                return Ok(json!({"token":token}));
            }
        }
        _ => unreachable!(),
    }
    Community::new(root, now, true, locale, limits)?.read("/api/community/me", Some(key), admin)
}

pub fn task_action(route: &str) -> Option<(&str, &str)> {
    let (id, action) = route
        .strip_prefix("/api/community/tasks/")?
        .split_once('/')?;
    (!id.is_empty() && matches!(action, "claim" | "release" | "withdraw")).then_some((id, action))
}
fn valid_task(id: &str) -> bool {
    id.strip_prefix('T').is_some_and(|n| {
        (1..=6).contains(&n.len()) && !n.starts_with('0') && n.bytes().all(|c| c.is_ascii_digit())
    })
}
fn live(claim: &Value, now: i64) -> bool {
    claim["expiresAt"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .is_some_and(|t| t.timestamp_millis() > now)
}
pub fn activity_file(now: i64) -> Result<String, ReadError> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEQUENCE: AtomicU32 = AtomicU32::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let suffix = random_token()?;
    Ok(format!("{now:015}-{sequence:08}-{}.json", &suffix[..8]))
}
fn activity(
    base: &Path,
    now: i64,
    kind: &str,
    id: &str,
    key: &str,
    kept: usize,
) -> Result<(), ReadError> {
    let directory = base.join("activity");
    let name = activity_file(now)?;
    write_record(
        &directory.join(name),
        &json!({"at":millis(now),"kind":kind,"owner":key,"taskId":id}),
    )?;
    let mut records = fs::read_dir(directory)?
        .map(|r| r.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()?;
    records.sort();
    for path in records.iter().take(records.len().saturating_sub(kept)) {
        remove(path)?
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn task_write(
    root: &Path,
    id: &str,
    action: &str,
    key: &str,
    admin: bool,
    now: i64,
    locale: &str,
    limits: Value,
) -> Result<Value, ReadError> {
    let base = root.join("community");
    if action == "withdraw" && !admin {
        return Err(ReadError::Http(403, "只有管理员可以撤下社区题目。"));
    }
    if action == "claim" && record(&base.join("profiles").join(format!("{key}.json")))?.is_none() {
        return Err(NEED_PROFILE);
    }
    if !valid_task(id) {
        return Err(ReadError::Http(400, "题目编号无效。"));
    }
    let tasks = base.join("tasks");
    let file = tasks.join(id).join("task.json");
    let mut task = record(&file)?.ok_or(ReadError::Http(404, "社区题目不存在。"))?;
    let claim_file = |id: &str| tasks.join(id).join("claims").join(format!("{key}.json"));
    let claim = claim_file(id);
    let kept = limits["activityKept"].as_u64().unwrap() as usize;
    match action {
        "withdraw" => {
            if task["status"] != "open" {
                return Err(ReadError::Http(409, "只能撤下仍在开放的题目。"));
            }
            task["status"] = "withdrawn".into();
            write_record(&file, &task)?;
            return Ok(json!({"ok":true}));
        }
        "claim" => {
            if task["status"] != "open" {
                return Err(ReadError::Http(409, "这道题已经关闭。"));
            }
            let mut held = 0;
            for entry in fs::read_dir(&tasks)? {
                let entry = entry?;
                let other = entry.file_name();
                let Some(other) = other.to_str() else {
                    continue;
                };
                if other != id
                    && valid_task(other)
                    && tasks.join(other).join("task.json").is_file()
                    && record(&claim_file(other))?
                        .is_some_and(|c| c["owner"] == key && live(&c, now))
                {
                    held += 1;
                }
            }
            if held >= limits["claimsPerPerson"].as_u64().unwrap() {
                return Err(ReadError::Http(
                    429,
                    "最多同时认领 3 道题，请先放弃或完成一道。",
                ));
            }
            let prior = record(&claim)?.filter(|c| live(c, now));
            let start = prior
                .as_ref()
                .map(|c| c["claimedAt"].clone())
                .unwrap_or_else(|| millis(now).into());
            let end = millis(now + limits["claimHours"].as_i64().unwrap() * 3_600_000);
            write_record(
                &claim,
                &json!({"owner":key,"claimedAt":start,"expiresAt":end}),
            )?;
            if prior.is_none() {
                activity(&base, now, "claimed", id, key, kept)?;
            }
        }
        "release" => {
            if record(&claim)?.is_some() {
                remove(&claim)?;
                activity(&base, now, "released", id, key, kept)?;
            }
        }
        _ => unreachable!(),
    }
    Community::new(root, now, true, locale, limits)?.read(
        &format!("/api/community/tasks/{id}"),
        Some(key),
        admin,
    )
}
