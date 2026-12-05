//! Bind library discovery to an exact saved Lean task and its source.
use super::{
    ReadError, Value, history, id,
    journey::{href, text},
    journey_evidence::Located,
    json, rows,
    view::{Viewer, query_param},
    write::bounded,
};
use crate::run_list;
use url::Url;

const BAD_QUERY: ReadError = ReadError::Http(400, "成果试用请求格式无效。");
const NO_RUN: ReadError = ReadError::Http(404, "研究不存在或不可访问。");
const NO_STEP: ReadError = ReadError::Http(409, "未能定位这个精确步骤。请回到题目重新选择。");

fn key(value: &str) -> bool {
    id(value) && value.as_bytes()[0].is_ascii_alphanumeric()
}

pub(super) fn read(viewer: &Viewer, url: &Url) -> Result<Value, ReadError> {
    if viewer.owner == "public" {
        return Err(ReadError::Http(401, "请先登录后试用数学成果。"));
    }
    let run_id = query_param(url, "run")
        .filter(|run| key(run))
        .ok_or(BAD_QUERY)?;
    let project = query_param(url, "project");
    if project.as_deref().is_some_and(|project| !key(project)) {
        return Err(BAD_QUERY);
    }
    let task = query_param(url, "task").unwrap_or_default();
    let version = query_param(url, "taskVersion").unwrap_or_default();
    let commit = query_param(url, "commit").unwrap_or_default();
    if [&task, &version]
        .into_iter()
        .any(|value| value.is_empty() || !bounded(&json!(value), 200, false))
        || !matches!(commit.len(), 40 | 64)
        || !commit
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(BAD_QUERY);
    }
    let located = if let Some(project) = project.as_deref() {
        match Located::read(viewer, &run_id, Some(project)) {
            Err(ReadError::Http(403, _)) => {
                return Err(ReadError::Http(
                    403,
                    "只有项目成员可读取这一步的研究上下文。",
                ));
            }
            result => result?,
        }
    } else {
        let run = run_list::read_owned(viewer.root, viewer.owner, &run_id)?.ok_or(NO_RUN)?;
        let frames = history::observations(viewer.root, viewer.owner, &run)?;
        Located {
            run,
            project: None,
            frames,
        }
    };
    let same_task = |item: &Value| item["id"] == task && item["version"] == version;
    let mut selected: Option<(&Value, Option<&Value>)> = None;
    let mut latest = None;
    for frame in &located.frames {
        let mut matching = rows(&frame["sources"])
            .iter()
            .filter(|source| source["taskId"] == task && source["taskVersion"] == version);
        if let Some(first) = matching.next() {
            latest = Some(first);
            for source in std::iter::once(first)
                .chain(matching)
                .filter(|source| source["commit"] == commit)
            {
                if selected.is_some_and(|(previous, _)| {
                    ["sourceDigest", "environmentDigest", "file"]
                        .iter()
                        .any(|field| previous[*field] != source[*field])
                }) {
                    return Err(NO_STEP);
                }
                let task = rows(&frame["inspection"]["tasks"])
                    .iter()
                    .chain(rows(&frame["history"]))
                    .find(|item| same_task(item));
                selected = Some((source, task));
            }
        }
    }
    let (source, Some(step)) = selected.ok_or(NO_STEP)? else {
        return Err(NO_STEP);
    };
    if !matches!(step["kind"].as_str(), Some("goal" | "lemma")) {
        return Err(NO_STEP);
    }
    let current = rows(&located.run["observation"]["inspection"]["tasks"])
        .iter()
        .any(same_task)
        && latest.is_some_and(|source_now| {
            source_now["commit"] == source["commit"]
                && source_now["sourceDigest"] == source["sourceDigest"]
        });
    let mut reference = json!({
        "runId":run_id,"taskId":task,"taskVersion":version,"commit":commit,
        "sourceDigest":source["sourceDigest"],"environmentDigest":source["environmentDigest"],"file":source["file"],
    });
    if let Some(project) = project {
        reference["projectId"] = project.into();
    }
    let objective = text(&step["objective"]);
    let goal_type = text(&step["type"]);
    Ok(json!({
        "ref":reference,"runTitle":located.run["title"],"title":step["theorem"].as_str().unwrap_or(objective),
        "objective":objective,"statement":step["informalStatement"].as_str().or_else(|| step["type"].as_str()).unwrap_or(objective),
        "type":goal_type,"premises":rows(&step["premises"]),"environment":located.run["environment"],"current":current,
        "returnHref":href(&located,[("tab","route"),("task",&task),("taskVersion",&version),("commit",&commit)]),
    }))
}
