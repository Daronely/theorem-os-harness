//! Fixed per-account work allowances and the retained window for deleted accounts.
use crate::{
    ReadError,
    identity::{digest, record},
    record_file::write_record,
    session_http::millis,
};
use hmac::{Hmac, Mac};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::Sha256;
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, ReadError>;
const SCHEMA: &str = "theorem-os.web-usage.v1";
const KINDS: [Kind; 3] = [Kind::Runs, Kind::Formalizations, Kind::Explanations];

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Runs,
    Formalizations,
    Explanations,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Self::Runs => "runs",
            Self::Formalizations => "formalizations",
            Self::Explanations => "explanations",
        }
    }

    fn limit(self, limits: &Value) -> i64 {
        limits[self.key()].as_i64().unwrap_or(match self {
            Self::Runs => 30,
            Self::Formalizations => 8,
            Self::Explanations => 4,
        })
    }
}

fn hours(limits: &Value) -> i64 {
    limits["windowHours"].as_i64().unwrap_or(24)
}

fn end(start: i64, limits: &Value) -> i64 {
    start.saturating_add(hours(limits).saturating_mul(3_600_000))
}

fn usage(root: &Path, id: &str) -> PathBuf {
    root.join("usage").join(format!("{}.json", digest(id)))
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => File::open(path.parent().unwrap())?.sync_all()?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

struct Window {
    start: i64,
    end: i64,
    counts: Map<String, Value>,
}

impl Window {
    fn active(path: &Path, limits: &Value, now: i64) -> Result<Option<Self>> {
        let Some(record) = record(path)? else {
            return Ok(None);
        };
        if record["schema"] != SCHEMA {
            return Ok(None);
        }
        let Some(start) = record["windowStart"].as_i64() else {
            return Ok(None);
        };
        let end = record["windowEnd"]
            .as_i64()
            .unwrap_or_else(|| end(start, limits));
        Ok((now < end).then(|| Self {
            start,
            end,
            counts: record["counts"].as_object().cloned().unwrap_or_default(),
        }))
    }

    fn read(path: &Path, limits: &Value, now: i64) -> Result<Self> {
        let mut window = Self::active(path, limits, now)?.unwrap_or_else(|| Self {
            start: now,
            end: end(now, limits),
            counts: Map::new(),
        });
        // Historical ledgers may predate explanations or another allowance kind.
        for kind in KINDS {
            window.counts.entry(kind.key()).or_insert(json!(0));
        }
        Ok(window)
    }

    fn count(&self, kind: Kind) -> i64 {
        self.counts[kind.key()].as_i64().unwrap_or(0)
    }

    fn save(&self, path: &Path, id: &str) -> Result<()> {
        write_record(
            path,
            &json!({
                "schema": SCHEMA,
                "accountId": id,
                "windowStart": self.start,
                "windowEnd": self.end,
                "counts": self.counts,
            }),
        )
    }
}

fn valid_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn retained(root: &Path, login: &str) -> Result<PathBuf> {
    let policy = root.join("usage-policy/identity.json");
    let key = match record(&policy)? {
        Some(policy) => {
            let secret = policy["secret"]
                .as_str()
                .filter(|secret| valid_hex(secret))
                .ok_or_else(|| ReadError::Invalid("web_quota_identity_invalid".into()))?;
            let mut key = [0; 32];
            for (index, byte) in key.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&secret[index * 2..index * 2 + 2], 16)
                    .expect("the quota secret was checked as lowercase hexadecimal");
            }
            key
        }
        None => {
            let mut key = [0; 32];
            OsRng.fill_bytes(&mut key);
            let secret: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
            write_record(&policy, &json!({ "secret": secret }))?;
            key
        }
    };
    let login = login
        .trim_matches(theoremos_lean::declarations::whitespace)
        .to_lowercase();
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).expect("HMAC accepts keys of any length");
    mac.update(b"theorem-os.quota.v1\n");
    mac.update(login.as_bytes());
    let identity = mac.finalize().into_bytes();
    Ok(root
        .join("usage-retained")
        .join(format!("{identity:x}.json")))
}

pub fn take(root: &Path, id: &str, limits: &Value, kind: Kind, now: i64) -> Result<bool> {
    let limit = kind.limit(limits);
    if limit <= 0 {
        return Ok(false);
    }
    let path = usage(root, id);
    let mut window = Window::read(&path, limits, now)?;
    let count = window.count(kind);
    if count >= limit {
        return Ok(false);
    }
    window.counts.insert(kind.key().into(), json!(count + 1));
    window.save(&path, id)?;
    Ok(true)
}

pub fn refund(root: &Path, id: &str, limits: &Value, kind: Kind, now: i64) -> Result<()> {
    let path = usage(root, id);
    let mut window = Window::read(&path, limits, now)?;
    let count = window.count(kind);
    if count > 0 {
        window.counts.insert(kind.key().into(), json!(count - 1));
        window.save(&path, id)?;
    }
    Ok(())
}

pub fn view(root: &Path, id: &str, limits: &Value, now: i64) -> Result<Value> {
    let window = Window::read(&usage(root, id), limits, now)?;
    let mut view = json!({ "windowHours": hours(limits), "windowEndsAt": millis(window.end) });
    for kind in KINDS {
        view[kind.key()] = json!({ "used": window.count(kind), "limit": kind.limit(limits) });
    }
    Ok(view)
}

pub fn restore(root: &Path, id: &str, login: &str, limits: &Value, now: i64) -> Result<()> {
    let path = usage(root, id);
    if Window::active(&path, limits, now)?.is_some() {
        return Ok(());
    }
    let retained = retained(root, login)?;
    let Some(old) = record(&retained)? else {
        return Ok(());
    };
    if old["expiresAt"].as_i64().is_some_and(|end| now < end) {
        write_record(
            &path,
            &json!({
                "schema": SCHEMA,
                "accountId": id,
                "windowStart": old["windowStart"],
                "windowEnd": old["expiresAt"],
                "counts": old["counts"],
            }),
        )?;
    }
    remove(&retained)
}

pub fn forget(root: &Path, id: &str, login: Option<&str>, limits: &Value, now: i64) -> Result<()> {
    let path = usage(root, id);
    let window = Window::read(&path, limits, now)?;
    if let Some(login) = login.filter(|value| !value.is_empty())
        && window
            .counts
            .values()
            .any(|count| count.as_i64().is_some_and(|count| count > 0))
    {
        write_record(
            &retained(root, login)?,
            &json!({ "expiresAt": window.end, "windowStart": window.start, "counts": window.counts }),
        )?;
    }
    remove(&path)
}

pub fn prune(root: &Path, now: i64) -> Result<()> {
    let entries = match fs::read_dir(root.join("usage-retained")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let path = entry?.path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".json"))
            .is_some_and(valid_hex)
            && record(&path)?
                .is_some_and(|record| record["expiresAt"].as_i64().is_some_and(|end| now >= end))
        {
            remove(&path)?;
        }
    }
    Ok(())
}

pub fn refusal(limits: &Value, kind: Kind) -> String {
    let hours = hours(limits);
    let limit = kind.limit(limits);
    match kind {
        Kind::Runs => format!(
            "已达到每 {hours} 小时 {limit} 次研究的额度。已开始的运行不受影响；额度会在窗口结束后恢复。"
        ),
        Kind::Formalizations => format!(
            "已达到每 {hours} 小时 {limit} 次形式化的额度。已开始的形式化不受影响；额度会在窗口结束后恢复。"
        ),
        Kind::Explanations => format!(
            "已达到每 {hours} 小时 {limit} 份证明讲解的额度。已开始的不受影响；额度会在窗口结束后恢复。"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 0;
    const HOUR: i64 = 3_600_000;

    #[test]
    fn continues_a_legacy_usage_window_and_rotates_at_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let id = "existing";
        let limits = json!({ "windowHours": 2, "runs": 2, "formalizations": 0, "explanations": 1 });
        write_record(
            &usage(root, id),
            &json!({ "schema": SCHEMA, "accountId": id, "windowStart": NOW, "counts": { "runs": 1 } }),
        )
        .unwrap();
        restore(root, id, "alice@example.org", &limits, HOUR).unwrap();
        assert!(!root.join("usage-policy/identity.json").exists());
        assert_eq!(
            view(root, id, &limits, HOUR).unwrap()["explanations"]["used"],
            0
        );
        assert!(take(root, id, &limits, Kind::Runs, HOUR).unwrap());
        assert!(!take(root, id, &limits, Kind::Runs, HOUR).unwrap());
        assert!(!take(root, id, &limits, Kind::Formalizations, HOUR).unwrap());

        let narrowed =
            json!({ "windowHours": 1, "runs": 2, "formalizations": 0, "explanations": 1 });
        refund(root, id, &narrowed, Kind::Runs, HOUR).unwrap();
        assert_eq!(view(root, id, &narrowed, HOUR).unwrap()["runs"]["used"], 1);
        assert_eq!(
            view(root, id, &narrowed, 2 * HOUR).unwrap()["runs"]["used"],
            0
        );
        assert!(take(root, id, &narrowed, Kind::Explanations, 2 * HOUR).unwrap());
        assert_eq!(
            view(root, id, &narrowed, 2 * HOUR).unwrap()["windowEndsAt"],
            "1970-01-01T03:00:00.000Z"
        );
    }

    #[test]
    fn keeps_only_the_shared_hmac_identity_and_consumes_retained_usage() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let limits = json!({ "windowHours": 2, "runs": 2, "formalizations": 0, "explanations": 1 });
        write_record(
            &root.join("usage-policy/identity.json"),
            &json!({ "secret": "01".repeat(32) }),
        )
        .unwrap();
        let retained = root.join(
            "usage-retained/7c64a0515bd13ef99c82c0fc56fdade07760d6cbea090a2771b58c6593431949.json",
        );
        assert!(take(root, "old", &limits, Kind::Runs, NOW).unwrap());
        forget(
            root,
            "old",
            Some(" \u{feff}Alice@Example.ORG\r\n"),
            &limits,
            HOUR,
        )
        .unwrap();
        assert!(!usage(root, "old").exists());
        assert_eq!(
            record(&retained).unwrap().unwrap(),
            json!({
                "windowStart": NOW, "expiresAt": 2 * HOUR, "counts": { "runs": 1, "formalizations": 0, "explanations": 0 }
            })
        );

        restore(root, "new", "alice@example.org", &limits, HOUR).unwrap();
        assert!(!retained.exists());
        assert_eq!(view(root, "new", &limits, HOUR).unwrap()["runs"]["used"], 1);
        forget(root, "new", Some("alice@example.org"), &limits, HOUR).unwrap();
        prune(root, HOUR).unwrap();
        assert!(retained.exists());
        prune(root, 2 * HOUR).unwrap();
        assert!(!retained.exists());
    }
}
