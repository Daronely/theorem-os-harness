//! Read an owner's current run and its immutable pages. The job host publishes its in-memory
//! snapshots to the session registry, including hydrated observations that predate source blobs.
use crate::{
    ErrBox, ReadError, Resp, api_json, community_json,
    identity::{digest, record, run_list::Access},
    run_archive, run_observations,
};
use serde_json::{Value, json};
use std::{fs, io, path::Path};
use url::Url;

pub const SAMPLE: &str = "00000000-0000-4000-8000-00000000a001";
const MISSING: ReadError = ReadError::Http(404, "运行不存在或不属于当前会话。");

pub fn route(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("/api/runs/")?;
    let (id, op) = rest.split_once('/').unwrap_or((rest, ""));
    if id.len() != 36 || !id.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'|b'-')) {
        return None;
    }
    if matches!(
        op,
        "" | "events"
            | "actions"
            | "outline"
            | "verification-kit"
            | "snapshot"
            | "download"
            | "observation"
            | "share"
            | "trajectory"
            | "trajectory/version"
    ) {
        return Some((id, op));
    }
    if let Some(item) = op
        .strip_prefix("tasks/")
        .and_then(|s| s.strip_suffix("/source"))
        && !item.is_empty()
        && !item.contains('/')
    {
        return Some((id, op));
    }
    let (kind, item) = op.split_once('/')?;
    if kind == "checks" && !item.is_empty() && !item.contains('/') {
        return Some((id, op));
    }
    if kind == "archives"
        && item.len() == 36
        && item
            .bytes()
            .all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'|b'-'))
    {
        return Some((id, op));
    }
    (matches!(kind, "guidance" | "commands")
        && (1..=64).contains(&item.len())
        && item
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
    .then_some((id, op))
}
fn cursor(url: &Url, op: &str) -> Result<u64, ReadError> {
    let raw = url
        .query_pairs()
        .find(|(k, _)| k == "after")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    number(&raw).ok_or(ReadError::Http(
        400,
        if op == "actions" {
            "动作游标无效。"
        } else {
            "事件游标无效。"
        },
    ))
}
pub(super) fn number(raw: &str) -> Option<u64> {
    let s = raw.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
    if s.is_empty() {
        return Some(0);
    }
    let n = match s.get(..2).map(str::to_ascii_lowercase).as_deref() {
        Some("0x") => u64::from_str_radix(&s[2..], 16).ok().map(|n| n as f64),
        Some("0b") => u64::from_str_radix(&s[2..], 2).ok().map(|n| n as f64),
        Some("0o") => u64::from_str_radix(&s[2..], 8).ok().map(|n| n as f64),
        _ => s.parse::<f64>().ok(),
    };
    n.filter(|n| n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(n))
        .map(|n| n as u64)
}
pub(super) fn page(
    dir: &Path,
    after: u64,
    limit: usize,
) -> Result<(Vec<Value>, u64, u64), ReadError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((vec![], 0, 0)),
        Err(e) => return Err(e.into()),
    };
    let mut sequences = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        if let Some(n) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".json"))
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse::<u64>().ok())
        {
            sequences.push(n);
        }
    }
    sequences.sort_unstable();
    let mut items = Vec::new();
    for n in sequences.iter().filter(|n| **n > after).take(limit) {
        // Allow an incremental reader to retry a record interrupted during immutable creation.
        let Ok(Some(item)) = record(&dir.join(format!("{n}.json"))) else {
            break;
        };
        items.push(item);
    }
    Ok((
        items,
        sequences.first().copied().unwrap_or(0),
        sequences.last().copied().unwrap_or(0),
    ))
}
fn by_id<'a>(values: &'a Value, id: &str) -> Option<&'a Value> {
    values.as_array()?.iter().find(|value| value["id"] == id)
}
fn field(to: &mut Value, key: &str, value: Option<&Value>) {
    if let Some(value) = value {
        to[key] = value.clone();
    } else if let Some(obj) = to.as_object_mut() {
        obj.shift_remove(key);
    }
}
fn receipt(run: &Value, mut saved: Value, id: &str) -> Value {
    let obs = &run["observation"];
    if !obs.is_null() {
        saved["observation"] = obs.clone();
    }
    if let Some(guidance) = by_id(&obs["guidance"], id) {
        saved["status"] = guidance["status"].clone();
        field(&mut saved, "reason", guidance.get("reason"));
        saved["guidance"] = guidance.clone();
    } else if let Some(edit) = by_id(&obs["inspection"]["edits"], id) {
        saved["status"] = edit["status"].clone();
        field(&mut saved, "reason", edit.get("reason"));
        field(&mut saved, "planVersion", edit.get("planVersion"));
        for (key, source) in [
            ("baseVersion", "baseVersion"),
            ("affectedTaskIds", "affectedTasks"),
        ] {
            if let Some(value) = edit.get(source).filter(|v| !v.is_null()) {
                saved[key] = value.clone();
            }
        }
        saved["edit"] = edit.clone();
    } else {
        let plan = &obs["inspection"]["planApproval"];
        if let Some(approved) = [&run["initialPlanApproval"]["receipt"], plan]
            .into_iter()
            .find(|v| v["approvedId"] == id)
        {
            saved["status"] = "approved".into();
            field(&mut saved, "reason", None);
            field(&mut saved, "planVersion", approved.get("approvedVersion"));
        } else if let Some(rejected) = by_id(&plan["rejections"], id) {
            saved["status"] = "rejected".into();
            field(&mut saved, "reason", rejected.get("reason"));
            if let Some(v) = rejected.get("planVersion").filter(|v| !v.is_null()) {
                saved["planVersion"] = v.clone();
            }
        }
    }
    saved
}
fn body(
    run: &Value,
    access: &Access,
    app: &crate::App,
    url: &Url,
    sample: Option<&Value>,
) -> Result<Value, ReadError> {
    let (id, op) = route(url.path()).unwrap();
    let dir = app
        .data
        .join("owners")
        .join(&access.owner)
        .join("runs")
        .join(id);
    match op {
        "" => Ok(json!({"run":run})),
        "trajectory" | "trajectory/version" => {
            app.trajectories
                .read(&dir, sample, url, op == "trajectory/version")
        }
        "observation" => Ok(json!({"observation":match sample {
            Some(s)=>s["observations"].as_array().and_then(|v|v.last()).unwrap_or(&Value::Null),
            None=>&run["observation"],
        }})),
        "snapshot" | "download" => {
            if sample.is_none()
                && run["result"].is_null()
                && !matches!(
                    run["status"].as_str(),
                    Some("completed" | "cancelled" | "error")
                )
            {
                return Err(ReadError::Http(409, "运行尚未结束，且结果尚未生成。"));
            }
            if op == "download" {
                return run_archive::bundle(run, &dir, sample);
            }
            Ok(json!({"schema":"theorem-os.web-export.v1","run":run}))
        }
        "share" => {
            let saved = if sample.is_some() {
                None
            } else {
                record(&dir.join("share.json"))?
            };
            let link = saved.map(|link| {
                let mut location = app.public.clone();
                location.set_path("/share.html");
                location.set_fragment(link["token"].as_str());
                json!({"token":link["token"],"createdAt":link["createdAt"],"url":location.as_str()})
            });
            Ok(json!({"share":link}))
        }
        "events" | "actions" => {
            let after = cursor(url, op)?;
            let limit = if op == "actions" { 500 } else { 200 };
            let (items, first, last) = if let Some(sample) = sample {
                let records = sample[op].as_array().map(Vec::as_slice).unwrap_or_default();
                let seq = |r: &Value| r["sequence"].as_u64().unwrap_or(0);
                (
                    records
                        .iter()
                        .filter(|r| seq(r) > after)
                        .take(limit)
                        .cloned()
                        .collect(),
                    records.first().map(seq).unwrap_or(0),
                    records.last().map(seq).unwrap_or(0),
                )
            } else {
                page(&dir.join(op), after, limit)?
            };
            if op == "events" {
                Ok(
                    json!({"events":items,"firstSequence":first,"lastSequence":last,"droppedBefore":(sample.is_none()&&first>1).then_some(first)}),
                )
            } else {
                let count = sample.map_or_else(
                    || run["actions"]["count"].as_u64().unwrap_or(0),
                    |s| s["actions"].as_array().map_or(0, Vec::len) as u64,
                );
                Ok(
                    json!({"actions":items,"count":count,"dropped":if sample.is_some(){0}else{run["actions"]["dropped"].as_u64().unwrap_or(0)}}),
                )
            }
        }
        op if op.starts_with("archives/") => run_archive::saved(&dir, &op[9..]),
        op if op.starts_with("tasks/") || op.starts_with("checks/") => {
            let frames = run_observations::observations(&dir, sample)?;
            let source = op.starts_with("tasks/");
            let segment = if source {
                &op[6..op.len() - 7]
            } else {
                &op[7..]
            };
            let item = crate::decode_path(segment).ok_or(ReadError::Http(400, "访问地址无效。"))?;
            let query = |k: &str| url.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v);
            let version = query("version");
            let commit = query("commit");
            for frame in frames.iter().rev() {
                if source {
                    if let Some(saved) =
                        run_observations::items(frame, "sources").iter().find(|s| {
                            s["taskId"] == item
                                && version
                                    .as_ref()
                                    .is_none_or(|v| s["taskVersion"].as_str() == Some(v.as_ref()))
                                && commit
                                    .as_ref()
                                    .is_none_or(|v| s["commit"].as_str() == Some(v.as_ref()))
                        })
                    {
                        return Ok(json!({"source":saved}));
                    }
                } else if let Some(found) = by_id(&frame["checks"], &item) {
                    return Ok(json!({"check":found}));
                }
            }
            Err(ReadError::Http(
                404,
                if source {
                    "该任务版本没有已保存的源码。"
                } else {
                    "检查回执不存在或未保存。"
                },
            ))
        }
        _ => {
            let (kind, item) = op.split_once('/').unwrap();
            let saved = record(&dir.join("commands").join(format!("{}.json", digest(item))))?;
            if kind == "guidance" {
                let guidance = by_id(&run["observation"]["guidance"], item)
                    .or_else(|| saved.as_ref()?.get("guidance"))
                    .ok_or(ReadError::Http(404, "指导回执尚不可用。"))?;
                Ok(json!({"guidance":guidance}))
            } else {
                let saved = saved.ok_or(ReadError::Http(404, "命令回执尚不可用。"))?;
                Ok(json!({"receipt":receipt(run,saved,item)}))
            }
        }
    }
}
pub fn response(
    access: Access,
    app: &crate::App,
    url: &Url,
    sample: Option<&Value>,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let (id, op) = route(url.path()).unwrap();
    let run = sample
        .map(|s| &s["run"])
        .or_else(|| by_id(&access.view["runs"], id));
    let mut res = match run {
        None => api_json(Err(MISSING), accept)?,
        Some(run) if matches!(op, "outline" | "verification-kit") => {
            crate::proof_download::response(run, op, accept)?
        }
        Some(run) => match body(run, &access, app, url, sample) {
            Ok(value) => {
                let mut reply = community_json(value, accept)?;
                let suffix = match op {
                    "snapshot" => Some("-snapshot"),
                    "download" => Some(""),
                    op if op.starts_with("archives/") => Some("-archive"),
                    _ => None,
                };
                if let Some(suffix) = suffix {
                    reply.headers_mut().insert(
                        "content-disposition",
                        format!("attachment; filename=\"theoremos-{id}{suffix}.json\"").parse()?,
                    );
                }
                reply
            }
            Err(err) => api_json(Err(err), accept)?,
        },
    };
    res.headers_mut()
        .insert("x-theoremos-owner", access.owner.parse()?);
    if let Some(cookie) = access.cookie {
        res.headers_mut().append("set-cookie", cookie.parse()?);
    }
    Ok(res)
}
