use super::{
    ReadError, Value, inbox, json, notifications, rows,
    view::{Viewer, visible_projects},
};

fn pick(value: &Value, fields: &[&str]) -> Value {
    Value::Object(
        fields
            .iter()
            .filter_map(|field| Some(((*field).to_owned(), value.get(field)?.clone())))
            .collect(),
    )
}

pub(super) fn read(viewer: &Viewer) -> Result<Value, ReadError> {
    if viewer.owner == "public" {
        return Ok(json!({"projects":[], "notifications":[]}));
    }
    let mut projects = Vec::new();
    for (project, access) in visible_projects(viewer)? {
        if !access.member {
            continue;
        }
        let detail = project.detail(viewer)?;
        let mut summary = pick(
            &detail,
            &[
                "id",
                "title",
                "description",
                "updatedAt",
                "permissions",
                "runs",
            ],
        );
        summary["versions"] = rows(&detail["versions"])
            .iter()
            .map(|version| {
                pick(
                    version,
                    &[
                        "id",
                        "statement",
                        "sourceDigest",
                        "environment",
                        "environmentDigest",
                        "formalizationId",
                        "createdAt",
                    ],
                )
            })
            .collect();
        summary["feedback"] = rows(&detail["feedback"])
            .iter()
            .map(|feedback| {
                pick(
                    feedback,
                    &[
                        "id",
                        "kind",
                        "text",
                        "author",
                        "target",
                        "statementVersionId",
                        "decision",
                        "delivery",
                        "execution",
                        "updatedAt",
                    ],
                )
            })
            .collect();
        projects.push(summary);
    }
    let state = notifications::owner_state(viewer)?;
    let notifications = notifications::recent(viewer, &state)?;
    let feedback_actions = inbox::inbox_items(viewer, &state, &notifications)?
        .into_iter()
        .filter(|item| {
            item["feedbackId"].is_string()
                && matches!(item["kind"].as_str(), Some("review" | "needs-info"))
                && item["resolved"] == false
                && item["processed"] == false
        })
        .map(|item| {
            json!({
                "feedbackId":item["feedbackId"],"projectId":item["projectId"],
                "title":item["title"],"href":item["href"],"updatedAt":item["createdAt"],
            })
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"projects":projects, "notifications":notifications, "feedbackActions":feedback_actions}),
    )
}
