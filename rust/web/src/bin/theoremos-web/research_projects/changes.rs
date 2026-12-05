//! Persist personal reading positions and the frozen records behind their changes.
use super::{
    ReadError, Value, digest,
    journey::{self, Journey, href, text},
    journey_evidence::{Located, sources},
    json, record, rows,
    view::{Viewer, query_param},
    write::{now, revision},
};
use crate::{conversations, record_file::write_record, run_reads::by_id};
use std::{collections::HashSet, path::PathBuf};
use theoremos_lean::configuration::canonical_json;
use url::Url;

const BAD_QUERY: ReadError = ReadError::Http(400, "研究路线请求格式无效。");
const NO_RECORD: ReadError = ReadError::Http(404, "变化对应的保存记录不存在。");

fn fingerprint(value: &Value) -> String {
    digest(&canonical_json(value))
}

fn section(title: &str, text: &str) -> Value {
    json!({"title":title,"text":text})
}

fn lines(value: &Value) -> String {
    rows(value).iter().map(text).collect::<Vec<_>>().join("\n")
}

fn add(
    records: &mut Vec<Value>,
    run: &Value,
    project: &Value,
    authority: &str,
    id: &Value,
    mut row: Value,
) {
    row["id"] = fingerprint(&json!([
        run,
        if authority == "decision" {
            "human"
        } else {
            authority
        },
        id
    ]))
    .into();
    row["runId"] = run.clone();
    if !project.is_null() {
        row["projectId"] = project.clone();
    }
    row["authority"] = json!({"kind":authority,"id":id});
    row["digest"] = if authority == "task" {
        let mut evidence = row.clone();
        evidence["task"]["checks"] = json!([]);
        evidence["task"]["href"] = "".into();
        fingerprint(&evidence)
    } else {
        fingerprint(&row)
    }
    .into();
    records.push(row);
}

fn collect_records(journey: &Journey<'_>) -> Result<Vec<Value>, ReadError> {
    let mut records = Vec::new();
    let attempts = journey.projected_attempts();
    for attempt in &attempts {
        let run = &attempt["id"];
        let project = &attempt["projectId"];
        let (located, _) = journey
            .attempts
            .iter()
            .find(|(located, _)| located.run["id"] == *run)
            .unwrap();
        for item in rows(&attempt["tasks"]) {
            let task = &item["task"];
            let mut row = json!({
                "kind":"task","title":task["title"],"version":task["version"],"task":task,
                "sections":[
                    section("Status", &format!("{} · {}", text(&task["status"]), text(&task["proofStatus"]))),
                    section("Statement", text(task.get("statement").unwrap_or(&task["objective"]))),
                    section("Premises", &lines(&task["premises"])),
                    section("Derivation", text(&task["derivation"])),
                    section("Dependencies", &lines(&task["dependsOn"])),
                    section("Finding", text(&task["finding"])),
                    section("Feedback", text(&task["feedback"])),
                ],
            });
            if let Some(source) = item.get("source") {
                row["source"] = source.clone();
            }
            add(&mut records, run, project, "task", &task["id"], row);
        }
        for check in rows(&attempt["checks"]) {
            let mut row = json!({
                "kind":"check","title":check["taskId"],"version":check["taskVersion"],"check":check,
                "sections":[
                    section("Check receipt", text(&check["id"])),
                    section("Status", if check["record"]["passed"] == true { "passed" } else { "failed" }),
                    section("Recorded result", &serde_json::to_string_pretty(&check["record"])?),
                ],
            });
            if let Some(source) = sources(&located.frames, &check["taskId"]).find(|source| {
                ["commit", "taskVersion", "sourceDigest", "environmentDigest"]
                    .iter()
                    .all(|field| source.source[*field] == check[*field])
            }) {
                row["source"] = located.source_ref(source);
            }
            add(&mut records, run, project, "check", &check["id"], row);
        }
        for decision in rows(&attempt["decisions"]) {
            let version = decision["after"]
                .get("planVersion")
                .or_else(|| decision.get("planVersion"))
                .or_else(|| decision["before"].get("planVersion"))
                .unwrap_or(&decision["id"]);
            add(
                &mut records,
                run,
                project,
                "decision",
                &decision["id"],
                json!({
                    "kind":"human","title":decision["text"],"version":version,"decision":decision,
                    "sections":[
                        section("Human action", text(&decision["text"])),
                        section("Delivery", text(&decision["delivery"])),
                        section("Decision", text(&decision["decision"])),
                        section("Reason", text(&decision["reason"])),
                        section("Execution", text(&decision["execution"])),
                        section("Evidence", &lines(&decision["evidenceRefs"])),
                    ],
                }),
            );
        }
    }

    let selected_run = &journey.attempts[0].0.run["id"];
    let mut seen = HashSet::new();
    for (_, problem) in &journey.attempts {
        let project = &problem["project"];
        if project["permissions"]["member"] != true || !seen.insert(text(&project["id"])) {
            continue;
        }
        for (kind, items) in project_records(problem) {
            for item in rows(items) {
                let run = item["target"].get("runId").unwrap_or(selected_run);
                let Some(attempt) = attempts.iter().find(|attempt| attempt["id"] == *run) else {
                    continue;
                };
                if kind == "feedback"
                    && rows(&attempt["decisions"]).iter().any(|decision| {
                        decision["id"] == item["id"] || decision["id"] == item["requestId"]
                    })
                {
                    continue;
                }
                let title = match kind {
                    "feedback" => &item["text"],
                    "assignment" => item["target"]["taskRef"].get("id").unwrap_or(&item["id"]),
                    "handoff" => &item["note"],
                    _ => &item["title"],
                };
                let version = item["revision"]
                    .as_u64()
                    .map_or_else(|| text(&item["id"]).to_owned(), |n| n.to_string());
                add(
                    &mut records,
                    run,
                    &project["id"],
                    kind,
                    &item["id"],
                    json!({
                        "kind":"human","title":title,"version":version,
                        "sections":[section("Recorded action",&serde_json::to_string_pretty(item)?)],
                    }),
                );
            }
        }
    }
    records.sort_by(|a, b| text(&a["id"]).cmp(text(&b["id"])));
    Ok(records)
}

fn project_records(problem: &Value) -> [(&str, &Value); 4] {
    [
        ("feedback", &problem["project"]["feedback"]),
        ("assignment", &problem["project"]["assignments"]),
        ("handoff", &problem["collaboration"]["handoffs"]),
        ("issue", &problem["collaboration"]["issues"]),
    ]
}

fn visible_in(located: &Located, problem: &Value, row: &Value) -> bool {
    let id = &row["authority"]["id"];
    match text(&row["authority"]["kind"]) {
        "task" => located.frames.iter().any(|frame| {
            rows(&frame["inspection"]["tasks"])
                .iter()
                .chain(rows(&frame["history"]))
                .any(|item| item["id"] == *id && item["version"] == row["version"])
        }),
        "check" => located
            .frames
            .iter()
            .any(|frame| by_id(&frame["checks"], text(id)).is_some()),
        "decision" => by_id(&problem["brief"]["decisions"], text(id)).is_some(),
        kind => {
            problem["project"]["permissions"]["member"] == true
                && project_records(problem)
                    .iter()
                    .any(|(name, items)| *name == kind && by_id(items, text(id)).is_some())
        }
    }
}

fn visible(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    attempts: &[(Located, Value)],
    row: &Value,
) -> Result<bool, ReadError> {
    let run = text(&row["runId"]);
    let project = row["projectId"].as_str();
    if let Some((located, problem)) = attempts
        .iter()
        .find(|(located, _)| located.run["id"] == run && located.project.as_deref() == project)
    {
        return Ok(visible_in(located, problem, row));
    }
    let lookup = || {
        let located = Located::read(viewer, run, project)?;
        let problem = journey::problem(viewer, conversations, url, &located)?;
        Ok(visible_in(&located, &problem, row))
    };
    match lookup() {
        Err(ReadError::Http(403 | 404, _)) => Ok(false),
        result => result,
    }
}

fn directory(viewer: &Viewer) -> PathBuf {
    viewer
        .root
        .join("owners")
        .join(digest(viewer.owner))
        .join("research-reading")
}

fn position_path(viewer: &Viewer, key: &str) -> PathBuf {
    directory(viewer).join(format!("{key}.json"))
}

fn snapshot_path(viewer: &Viewer, key: &str, snapshot: &str) -> PathBuf {
    directory(viewer).join(key).join(format!("{snapshot}.json"))
}

fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn capture(viewer: &Viewer, key: &str, journey: &Journey<'_>) -> Result<Value, ReadError> {
    let records = collect_records(journey)?;
    let identities = records
        .iter()
        .map(|record| [&record["id"], &record["digest"]])
        .collect::<Vec<_>>();
    let snapshot = fingerprint(&json!({"key":key,"records":identities}));
    let path = snapshot_path(viewer, key, &snapshot);
    if let Some(previous) = record(&path)? {
        return Ok(previous);
    }
    let captured = json!({"key":key,"digest":snapshot,"capturedAt":now(),"records":records});
    write_record(&path, &captured)?;
    Ok(captured)
}

fn link(located: &Located, row: &Value, snapshot: &Value) -> Value {
    let query = href(
        located,
        [
            ("tab", "overview"),
            ("snapshot", text(snapshot)),
            ("changeRecord", text(&row["id"])),
        ],
    );
    json!({
        "id":row["id"],"kind":row["kind"],"runId":row["runId"],"title":row["title"],"version":row["version"],
        "snapshotDigest":snapshot,"href":format!("{query}#research-changes"),
    })
}

pub(super) fn get(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    run: &str,
) -> Result<Value, ReadError> {
    let journey = journey::collect(viewer, conversations, url, run)?;
    let (selected, problem) = &journey.attempts[0];
    let key = text(&problem["key"]);
    let current = capture(viewer, key, &journey)?;
    let path = position_path(viewer, key);
    let (state, baseline_created) = match record(&path)? {
        Some(state) => (state, false),
        None => {
            let state = json!({
                "revision":1,"snapshotDigest":current["digest"],"readAt":current["capturedAt"],"operations":{},
            });
            write_record(&path, &state)?;
            (state, true)
        }
    };
    let mut changes = vec![];
    if !baseline_created
        && let Some(snapshot) = state["snapshotDigest"]
            .as_str()
            .filter(|digest| hash(digest))
        && snapshot != text(&current["digest"])
        && let Some(baseline) = record(&snapshot_path(viewer, key, snapshot))?
    {
        let mut before = serde_json::Map::new();
        for row in rows(&baseline["records"]) {
            if journey
                .attempts
                .iter()
                .any(|(located, _)| located.run["id"] == row["runId"])
                && visible(viewer, conversations, url, &journey.attempts, row)?
            {
                before.insert(text(&row["id"]).to_owned(), row.clone());
            }
        }
        let current_rows = rows(&current["records"]);
        let after = current_rows
            .iter()
            .map(|row| (text(&row["id"]), row))
            .collect::<std::collections::HashMap<_, _>>();
        for id in before.keys().map(String::as_str).chain(
            current_rows
                .iter()
                .map(|row| text(&row["id"]))
                .filter(|id| !before.contains_key(*id)),
        ) {
            let old = before.get(id);
            let new = after.get(id).copied();
            if old.map(|row| &row["digest"]) == new.map(|row| &row["digest"]) {
                continue;
            }
            let row = new.or(old).unwrap();
            let mut change = json!({
                "id":id,"kind":row["kind"],"title":row["title"],"runId":row["runId"],
                "change":match (old,new) { (None,_) => "added", (_,None) => "removed", _ => "updated" },
            });
            if let Some(old) = old {
                change["before"] = link(selected, old, &baseline["digest"]);
            }
            if let Some(new) = new {
                change["after"] = link(selected, new, &current["digest"]);
            }
            changes.push(change);
        }
    }
    let count = |kind: &str| changes.iter().filter(|row| row["kind"] == kind).count();
    Ok(json!({
        "schema":"theorem-os.research-unread.v1","key":key,
        "revision":state["revision"],"readAt":state["readAt"],"snapshotDigest":current["digest"],
        "capturedAt":current["capturedAt"],"baselineCreated":baseline_created,"changes":changes,
        "counts":{"task":count("task"),"check":count("check"),"human":count("human")},
    }))
}

pub(super) fn mark(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    run: &str,
    input: &Value,
) -> Result<Value, ReadError> {
    let request = input["requestId"]
        .as_str()
        .filter(|id| !id.is_empty() && id.encode_utf16().count() <= 500)
        .ok_or(BAD_QUERY)?;
    let expected = revision(&input["expectedRevision"])
        .filter(|rev| *rev > 0)
        .ok_or(BAD_QUERY)?;
    let snapshot = input["snapshotDigest"]
        .as_str()
        .filter(|digest| hash(digest))
        .ok_or(BAD_QUERY)?;
    if !input.as_object().is_some_and(|fields| fields.len() == 3) {
        return Err(BAD_QUERY);
    }
    let journey = journey::collect(viewer, conversations, url, run)?;
    let key = text(&journey.attempts[0].1["key"]);
    let path = position_path(viewer, key);
    let mut state = record(&path)?.ok_or(ReadError::Http(409, "请先读取变化摘要。"))?;
    let signature = fingerprint(
        &json!({"problemKey":key,"requestId":request,"expectedRevision":expected,"snapshotDigest":snapshot}),
    );
    if let Some(previous) = state["operations"].get(request) {
        if previous["digest"] != signature {
            return Err(ReadError::Http(409, "此请求 ID 已用于另一项已阅操作。"));
        }
        return Ok(previous["receipt"].clone());
    }
    if state["revision"] != expected {
        return Err(ReadError::Http(
            409,
            "另一页面已更新已阅位置，请刷新摘要后重试。",
        ));
    }
    let saved = record(&snapshot_path(viewer, key, snapshot))?
        .ok_or(ReadError::Http(409, "请先读取要标记的变化记录。"))?;
    let inaccessible = ReadError::Http(409, "部分研究记录已不可访问，请刷新摘要后重试。");
    if saved["key"] != key {
        return Err(inaccessible);
    }
    for row in rows(&saved["records"]) {
        if !visible(viewer, conversations, url, &journey.attempts, row)? {
            return Err(inaccessible);
        }
    }
    let receipt = json!({"revision":expected+1,"snapshotDigest":saved["digest"],"readAt":now()});
    for field in ["revision", "snapshotDigest", "readAt"] {
        state[field] = receipt[field].clone();
    }
    state["operations"][request] = json!({"digest":signature,"receipt":receipt});
    write_record(&path, &state)?;
    Ok(receipt)
}

pub(super) fn saved_record(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    run: &str,
) -> Result<Value, ReadError> {
    let snapshot = query_param(url, "snapshot")
        .filter(|digest| hash(digest))
        .ok_or(BAD_QUERY)?;
    let id = query_param(url, "record")
        .filter(|id| hash(id))
        .ok_or(BAD_QUERY)?;
    let located = Located::read(viewer, run, query_param(url, "project").as_deref())?;
    let problem = journey::problem(viewer, conversations, url, &located)?;
    let saved =
        record(&snapshot_path(viewer, text(&problem["key"]), &snapshot))?.ok_or(NO_RECORD)?;
    let row = by_id(&saved["records"], &id).ok_or(NO_RECORD)?;
    if !visible(viewer, conversations, url, &[(located, problem)], row)? {
        return Err(ReadError::Http(404, "变化对应的记录已不可访问。"));
    }
    Ok(row.clone())
}
