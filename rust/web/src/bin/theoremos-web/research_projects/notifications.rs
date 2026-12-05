use super::{
    INVALID, ReadError, Value, digest, id, json, people, person, rows,
    view::{Pagination, Project, Viewer, visible_projects},
    write,
};
use crate::record_file;
use std::sync::LazyLock;
use theoremos_lean::configuration::canonical_json;
use url::Url;

type Result<T> = std::result::Result<T, ReadError>;
const SIGN_IN: ReadError = ReadError::Http(401, "请先登录。");
const RECEIPT_CONFLICT: ReadError = ReadError::Http(409, "请求 ID 已用于另一份内容。");
const INVALID_STATE: &str = "invalid researcher record";

pub(super) fn owner_state(viewer: &Viewer) -> Result<Value> {
    if viewer.owner.is_empty() || viewer.owner == "public" {
        return Err(SIGN_IN);
    }
    let state = person(viewer.root, &viewer.researcher)?
        .unwrap_or_else(|| json!({"owner":viewer.owner,"follows":[],"requests":{}}));
    if state["owner"] != viewer.owner
        || !state["requests"].is_object()
        || !state["follows"].is_array()
        || !(state["inbox"].is_null() || state["inbox"].is_object())
    {
        return Err(ReadError::Invalid(INVALID_STATE.into()));
    }
    Ok(state)
}

pub(super) fn receipt_key(viewer: &Viewer, input: &Value) -> String {
    let request = input["requestId"].as_str().unwrap();
    digest(&format!("{}:{request}", viewer.researcher))
}

fn request_digest(kind: &str, input: &Value) -> String {
    digest(&canonical_json(&json!({"kind":kind,"input":input})))
}

pub(super) fn receipt<'a>(
    viewer: &Viewer,
    state: &'a Value,
    kind: &str,
    input: &Value,
) -> Result<Option<&'a Value>> {
    let previous = state["requests"].get(receipt_key(viewer, input));
    match previous {
        Some(previous) if previous["digest"] != request_digest(kind, input) => {
            Err(RECEIPT_CONFLICT)
        }
        _ => Ok(previous),
    }
}

pub(super) fn save_mutation(
    viewer: &Viewer,
    state: &mut Value,
    kind: &str,
    input: &Value,
    result_id: Option<&str>,
) -> Result<()> {
    let mut receipt = json!({"digest":request_digest(kind, input)});
    if let Some(result_id) = result_id {
        receipt["resultId"] = result_id.into();
    }
    state["requests"][receipt_key(viewer, input)] = receipt;
    let path = viewer
        .root
        .join("research/people")
        .join(format!("{}.json", viewer.researcher));
    record_file::write_record(&path, state)
}

pub(super) fn mutate(
    viewer: &Viewer,
    state: &mut Value,
    kind: &str,
    input: &Value,
    apply: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<()> {
    if receipt(viewer, state, kind, input)?.is_some() {
        return Ok(());
    }
    apply(state)?;
    save_mutation(viewer, state, kind, input, None)
}

fn validate(input: &Value, field: &str, check: impl Fn(&Value) -> bool) -> Result<()> {
    if !input["requestId"].as_str().is_some_and(id)
        || !input.as_object().is_some_and(|fields| {
            fields
                .iter()
                .all(|(key, value)| key == "requestId" || (key == field && check(value)))
        })
    {
        return Err(INVALID);
    }
    Ok(())
}

fn visible_events(viewer: &Viewer) -> Result<Vec<Value>> {
    let mut events = Vec::new();
    for (project, access) in visible_projects(viewer)? {
        let feedback = rows(&project.0["feedback"]);
        if !access.member
            && !feedback
                .iter()
                .any(|item| item["author"]["id"] == viewer.researcher)
        {
            continue;
        }
        let mut detail = project.detail(viewer)?;
        if let Some(activity) = detail["activity"].as_array_mut() {
            events.extend(std::mem::take(activity).into_iter().filter(|event| {
                event["actor"]["id"] != viewer.researcher
                    && matches!(
                        event["type"].as_str(),
                        Some("feedback-created" | "feedback-decided" | "feedback-updated")
                    )
                    && (access.member
                        || feedback.iter().any(|item| {
                            item["id"] == event["feedbackId"]
                                && item["author"]["id"] == viewer.researcher
                        }))
            }));
        }
    }
    events.sort_by(|a, b| {
        b["createdAt"]
            .as_str()
            .cmp(&a["createdAt"].as_str())
            .then_with(|| b["id"].as_str().cmp(&a["id"].as_str()))
    });
    Ok(events)
}

pub(super) fn list(viewer: &Viewer, url: &Url) -> Result<Value> {
    let page = Pagination::new(url)?;
    let state = owner_state(viewer)?;
    let (items, total) = items(viewer, &state, page.offset, page.limit)?;
    Ok(page.page(items, total))
}

pub(super) fn recent(viewer: &Viewer, state: &Value) -> Result<Vec<Value>> {
    Ok(items(viewer, state, 0, 100)?.0)
}

fn items(
    viewer: &Viewer,
    state: &Value,
    offset: usize,
    limit: usize,
) -> Result<(Vec<Value>, usize)> {
    let events = visible_events(viewer)?;
    let total = events.len();
    let notifications = events
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|mut event| {
            let id = event["id"].as_str().unwrap_or_default();
            let read = state["inbox"][format!("update:{id}")]["read"]
                .as_bool()
                .unwrap_or_else(|| {
                    state["notificationThrough"]
                        .as_str()
                        .is_some_and(|through| {
                            !through.is_empty()
                                && event["createdAt"].as_str().is_some_and(|at| at <= through)
                        })
                });
            event["read"] = read.into();
            event
        })
        .collect();
    Ok((notifications, total))
}

fn valid_cutoff(value: &Value) -> bool {
    // Match the legacy UTC datetime syntax, including optional seconds and their fraction.
    static SYNTAX: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"\A[0-9]{4}-[0-9]{2}-[0-9]{2}T(?:[01][0-9]|2[0-3]):[0-5][0-9](?::[0-5][0-9](?:\.[0-9]+)?)?Z\z",
        )
        .unwrap()
    });
    value.as_str().is_some_and(|value| {
        SYNTAX.is_match(value)
            && chrono::NaiveDate::parse_from_str(&value[..10], "%Y-%m-%d").is_ok()
    })
}

pub(super) fn mark_read(viewer: &Viewer, input: Value) -> Result<Value> {
    let mut state = owner_state(viewer)?;
    validate(&input, "through", valid_cutoff)?;
    mutate(viewer, &mut state, "notifications-read", &input, |state| {
        let now = write::now();
        let through = input["through"].as_str().unwrap_or(&now);
        if through > now.as_str() {
            return Err(ReadError::Http(400, "不能标记未来通知。"));
        }
        // Compare saved cutoffs as strings to preserve the existing watermark behavior.
        if state["notificationThrough"]
            .as_str()
            .is_none_or(|previous| through > previous)
        {
            state["notificationThrough"] = through.into();
        }
        for event in visible_events(viewer)?.into_iter().take(100) {
            if event["createdAt"].as_str().is_some_and(|at| at <= through)
                && let Some(id) = event["id"].as_str()
            {
                let mark = &mut state["inbox"][format!("update:{id}")];
                if !mark.is_null() && !mark.is_object() {
                    return Err(ReadError::Invalid(INVALID_STATE.into()));
                }
                mark["read"] = true.into();
            }
        }
        Ok(())
    })?;
    Ok(json!({"through":state["notificationThrough"]}))
}

pub(super) fn follow(viewer: &Viewer, kind: &str, target: &str, input: Value) -> Result<Value> {
    let mut state = owner_state(viewer)?;
    if !matches!(kind, "person" | "theorem") || !id(target) || !input["following"].is_boolean() {
        return Err(INVALID);
    }
    validate(&input, "following", Value::is_boolean)?;
    let is_target = |item: &Value| item["kind"] == kind && item["id"] == target;
    let operation = format!("follow:{kind}:{target}");
    mutate(viewer, &mut state, &operation, &input, |state| {
        let following = input["following"] == true;
        if following {
            if kind == "person" {
                people::profile(viewer, target)?;
            } else {
                Project::read(viewer, target)?;
            }
        }
        let follows = state["follows"].as_array_mut().unwrap();
        follows.retain(|item| !is_target(item));
        if following {
            follows.push(json!({"kind":kind,"id":target}));
        }
        Ok(())
    })?;
    let following = rows(&state["follows"]).iter().any(is_target);
    Ok(json!({"following":following}))
}

#[cfg(test)]
pub(super) fn test_directory() -> tempfile::TempDir {
    use std::path::{Path, PathBuf};

    let temporary = std::env::var_os("TMPDIR")
        .or_else(|| std::env::var_os("RUNNER_TEMP"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let local = Path::new("/data/lzh/default-storage/tmp");
            if local.is_dir() {
                local.to_path_buf()
            } else {
                std::env::temp_dir()
            }
        });
    tempfile::tempdir_in(temporary).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_marks_override_cutoff_and_replays_keep_the_latest_watermark() {
        let temporary = test_directory();
        let root = temporary.path();
        let viewer = Viewer::new(root, "account:viewer").unwrap();
        let earlier = "2020-01-01T12:01:00Z";
        let event_time = "2020-01-01T12:02:00.000Z";
        let later = "2020-01-02T00:00Z";
        let state_file = root
            .join("research/people")
            .join(format!("{}.json", viewer.researcher));
        record_file::write_record(
            &state_file,
            &json!({
                "owner": viewer.owner,
                "follows": [],
                "requests": {},
                "notificationThrough": event_time,
                "inbox": {"update:decision":{"read":false,"processed":true}},
            }),
        )
        .unwrap();
        record_file::write_record(
            &root.join("research/projects/theorem.json"),
            &json!({
                "owner":"account:author",
                "project":{"id":"theorem","visibility":"public","members":[]},
                "feedback":[{"id":"suggestion","author":{"id":viewer.researcher},"visibility":"public"}],
                "activity":[{
                    "id":"decision","feedbackId":"suggestion","actor":{"id":"author"},
                    "type":"feedback-decided","createdAt":event_time,
                }],
            }),
        )
        .unwrap();
        let url = Url::parse("https://example.test/api/research/notifications").unwrap();
        let is_read = || list(&viewer, &url).unwrap()["items"][0]["read"].clone();
        assert_eq!(is_read(), false);
        let original = json!({"requestId":"read-first","through":earlier});
        assert_eq!(
            mark_read(&viewer, original.clone()).unwrap()["through"],
            event_time
        );
        assert_eq!(is_read(), false);
        assert_eq!(
            mark_read(&viewer, json!({"requestId":"read-second","through":later})).unwrap()["through"],
            later,
        );
        assert_eq!(is_read(), true);
        assert_eq!(mark_read(&viewer, original).unwrap()["through"], later);
        assert_eq!(
            record_file::read_record(&state_file).unwrap().unwrap()["inbox"]["update:decision"],
            json!({"read":true,"processed":true}),
        );
    }
}
