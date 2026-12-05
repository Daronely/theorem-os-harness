//! Invitations and membership changes share the stored project and its request receipts.
use super::participants::{close_joined_invitations, invitation_member, invitation_view};
use super::view::{Project, Viewer};
use super::write::{add_event, bounded, list_mut, now, random_id, revision};
use super::{
    INVALID, MISSING, ReadError, Value, digest, id, json, person, project_file, record, rows,
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use rand::{RngCore, rngs::OsRng};
use std::{fs, io};
use theoremos_lean::configuration::canonical_json;

const FORBIDDEN: ReadError = ReadError::Http(403, "没有修改权限。");
const STALE: ReadError = ReadError::Http(409, "资料已经更新，请重新核对当前版本。");
const LINK_MISSING: ReadError = ReadError::Http(404, "研究邀请不存在或已失效。");
const LINK_HANDLED: ReadError = ReadError::Http(409, "邀请已处理，请重新读取当前状态。");

pub(crate) enum Route {
    Create(String),
    Apply(String),
    Respond(String, String),
    CreateLink(String),
    RevokeLink(String, String),
    PreviewLink(String),
    AcceptLink(String),
}

impl Route {
    pub fn writes(&self) -> bool {
        !matches!(self, Self::PreviewLink(_))
    }
}

pub(super) fn route(method: &str, path: &str) -> Option<Route> {
    let parts: Vec<_> = path.strip_prefix("/api/research/")?.split('/').collect();
    Some(match (method, parts.as_slice()) {
        ("POST", ["theorems", project, "invitations"]) => Route::Create((*project).into()),
        ("POST", ["theorems", project, "join-requests"]) => Route::Apply((*project).into()),
        ("POST", ["theorems", project, "invitations", invite, "respond"]) => {
            Route::Respond((*project).into(), (*invite).into())
        }
        ("POST", ["theorems", project, "invitation-links"]) => Route::CreateLink((*project).into()),
        ("POST", ["theorems", project, "invitation-links", link, "revoke"]) => {
            Route::RevokeLink((*project).into(), (*link).into())
        }
        ("GET", ["invitation-links", token]) => Route::PreviewLink((*token).into()),
        ("POST", ["invitation-links", token, "accept"]) => Route::AcceptLink((*token).into()),
        _ => return None,
    })
}

fn validate(route: &Route, input: &mut Value) -> Result<(), ReadError> {
    if !input["requestId"].as_str().is_some_and(id)
        || input
            .get("expectedRevision")
            .is_some_and(|expected| revision(expected).is_none())
    {
        return Err(INVALID);
    }
    let fields = input.as_object().ok_or(INVALID)?;
    let extra = |keys: &[&str]| {
        fields.keys().all(|key| {
            matches!(key.as_str(), "requestId" | "expectedRevision") || keys.contains(&key.as_str())
        })
    };
    let role = matches!(input["role"].as_str(), Some("reader" | "collaborator"));
    let valid = match route {
        Route::Create(_) => {
            extra(&["role", "note", "recipientId"])
                && role
                && bounded(&input["note"], 4000, true)
                && input["recipientId"].as_str().is_some_and(id)
        }
        Route::Apply(_) => extra(&["role", "note"]) && role && bounded(&input["note"], 4000, true),
        Route::Respond(..) => {
            extra(&["action"])
                && matches!(
                    input["action"].as_str(),
                    Some("accept" | "decline" | "cancel")
                )
        }
        Route::CreateLink(_) => {
            extra(&["role", "note", "confirmed"])
                && role
                && input["confirmed"] == true
                && input
                    .get("note")
                    .is_none_or(|note| bounded(note, 4000, false))
        }
        Route::RevokeLink(..) => extra(&[]),
        Route::AcceptLink(_) => extra(&["confirmed"]) && input["confirmed"] == true,
        Route::PreviewLink(_) => unreachable!(),
    };
    if !valid {
        return Err(INVALID);
    }
    if matches!(route, Route::CreateLink(_)) && input.get("note").is_none() {
        input["note"] = "".into();
    }
    if let Some(expected) = input.get("expectedRevision").and_then(revision) {
        input["expectedRevision"] = expected.into();
    }
    Ok(())
}

fn compare(current: &Value, input: &Value) -> Result<(), ReadError> {
    let expected =
        revision(&input["expectedRevision"]).ok_or(ReadError::Http(400, "请提供预期版本。"))?;
    if revision(current) != Some(expected) {
        return Err(STALE);
    }
    Ok(())
}

fn bump(record: &mut Value) -> Result<(), ReadError> {
    let value = revision(&record["revision"])
        .ok_or_else(|| ReadError::Invalid("invalid research revision".into()))?;
    record["revision"] = (value + 1).into();
    record["updatedAt"] = now().into();
    Ok(())
}

fn collection<'a>(project: &'a mut Project, field: &str) -> Result<&'a mut Vec<Value>, ReadError> {
    if project.0.get("collaboration").is_none() {
        project.0["collaboration"] = json!({"invitations": [], "handoffs": [], "issues": []});
    }
    let state = &mut project.0["collaboration"];
    if field == "invitationLinks" && state.get(field).is_none() {
        state[field] = json!([]);
    }
    list_mut(state, field)
}

fn find_link(viewer: &Viewer, token: &str) -> Result<(Project, usize), ReadError> {
    if token.len() != 43 || !id(token) {
        return Err(LINK_MISSING);
    }
    let dir = match fs::read_dir(viewer.root.join("research/projects")) {
        Ok(dir) => dir,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(LINK_MISSING),
        Err(error) => return Err(error.into()),
    };
    for entry in dir {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "json")
            || !path
                .file_stem()
                .and_then(|name| name.to_str())
                .is_some_and(id)
        {
            continue;
        }
        if let Some(project) = record(&path)?
            && let Some(index) = rows(&project["collaboration"]["invitationLinks"])
                .iter()
                .position(|link| link["token"] == token)
        {
            return Ok((Project(project), index));
        }
    }
    Err(LINK_MISSING)
}

fn preview(project: &Project, index: usize, viewer: &Viewer) -> Value {
    let link = &project.0["collaboration"]["invitationLinks"][index];
    let access = project.access(viewer);
    let member = viewer.owner != "public" && access.member && access.visible;
    if link["status"] == "revoked"
        || (link["status"] == "accepted"
            && (!member || (link["acceptedBy"]["id"] != viewer.researcher && !access.manage)))
    {
        return json!({"status":link["status"], "available":false, "canAccept":false, "member":false});
    }
    let stored = &project.0["project"];
    json!({
        "status":link["status"], "available":true, "member":member,
        "canAccept":viewer.owner != "public" && !access.member && link["status"] == "pending",
        "revision":link["revision"], "project":{"id":stored["id"], "title":stored["title"]},
        "author":link["author"], "role":link["role"], "note":link["note"],
    })
}

fn join(project: &mut Project, researcher: Value, role: Value) -> Result<(), ReadError> {
    let stored = &mut project.0["project"];
    list_mut(stored, "members")?.push(json!({"researcherId":researcher, "role":role}));
    if stored["visibility"] == "private" {
        stored["visibility"] = "members".into();
    }
    Ok(())
}

pub(super) fn handle(
    viewer: &Viewer,
    route: Route,
    mut input: Value,
) -> Result<(u16, Value), ReadError> {
    if let Route::PreviewLink(token) = &route {
        let (project, index) = find_link(viewer, token)?;
        return Ok((200, json!({"item":preview(&project, index, viewer)})));
    }
    let (mut project, accept_index) = match &route {
        Route::Respond(project, _) => (Project::raw(viewer, project)?, None),
        Route::Create(project) | Route::CreateLink(project) | Route::RevokeLink(project, _) => {
            let project = Project::read(viewer, project)?;
            if !project.access(viewer).manage {
                return Err(FORBIDDEN);
            }
            (project, None)
        }
        Route::Apply(project) => (Project::read(viewer, project)?, None),
        Route::AcceptLink(token) => {
            validate(&route, &mut input)?;
            let (project, index) = find_link(viewer, token)?;
            (project, Some(index))
        }
        Route::PreviewLink(_) => unreachable!(),
    };
    validate(&route, &mut input)?;
    let (kind, field, existing, status) = match &route {
        Route::Create(_) => ("invite".into(), "invitations", None, 201),
        Route::Apply(_) => ("join".into(), "invitations", None, 201),
        Route::CreateLink(_) => (
            "invitation-link-create".into(),
            "invitationLinks",
            None,
            201,
        ),
        Route::Respond(_, invite) => {
            let index = rows(&project.0["collaboration"]["invitations"])
                .iter()
                .position(|item| {
                    item["id"] == *invite
                        && (item["author"]["id"] == viewer.researcher
                            || item["recipient"]["id"] == viewer.researcher)
                })
                .ok_or(MISSING)?;
            (
                format!("invitation:{invite}"),
                "invitations",
                Some(index),
                200,
            )
        }
        Route::RevokeLink(_, link) => {
            let index = rows(&project.0["collaboration"]["invitationLinks"])
                .iter()
                .position(|item| item["id"] == *link)
                .ok_or(LINK_MISSING)?;
            (
                format!("invitation-link-revoke:{link}"),
                "invitationLinks",
                Some(index),
                200,
            )
        }
        Route::AcceptLink(_) => {
            let index = accept_index.unwrap();
            let link = &project.0["collaboration"]["invitationLinks"][index];
            let link = link["id"].as_str().ok_or(LINK_MISSING)?;
            (
                format!("invitation-link-accept:{link}"),
                "invitationLinks",
                Some(index),
                200,
            )
        }
        Route::PreviewLink(_) => unreachable!(),
    };
    let key = digest(&format!(
        "{}:{}",
        viewer.researcher,
        input["requestId"].as_str().unwrap()
    ));
    let request_digest = digest(&canonical_json(&json!({"kind":kind, "input":input})));
    let render = |project: &Project, index: usize| match route {
        Route::AcceptLink(_) => preview(project, index, viewer),
        Route::Respond(..) => {
            invitation_view(&project.0, &project.0["collaboration"][field][index])
        }
        _ => project.0["collaboration"][field][index].clone(),
    };
    if let Some(previous) = project.0["requests"].get(&key) {
        if previous["digest"] != request_digest {
            return Err(ReadError::Http(409, "请求 ID 已用于另一份内容。"));
        }
        let index = existing
            .or_else(|| {
                rows(&project.0["collaboration"][field])
                    .iter()
                    .position(|item| item["id"] == previous["resultId"])
            })
            .ok_or_else(|| {
                ReadError::Invalid("missing research invitation receipt target".into())
            })?;
        return Ok((status, json!({"item":render(&project, index)})));
    }

    let project_id = project.0["project"]["id"].clone();
    let index = match &route {
        Route::Create(_) | Route::Apply(_) => create_invitation(
            &mut project,
            viewer,
            &input,
            matches!(route, Route::Apply(_)),
        )?,
        Route::Respond(..) => {
            let index = existing.unwrap();
            respond(&mut project, index, viewer, &input)?;
            index
        }
        Route::CreateLink(_) => {
            compare(&project.0["project"]["revision"], &input)?;
            let mut token = [0; 32];
            OsRng.try_fill_bytes(&mut token).map_err(io::Error::other)?;
            let link = json!({
                "id":random_id()?, "projectId":project_id, "token":BASE64_URL_SAFE_NO_PAD.encode(token),
                "author":viewer.author(), "role":input["role"], "note":input["note"], "status":"pending",
                "revision":0, "createdAt":now(), "updatedAt":now(),
            });
            let links = collection(&mut project, field)?;
            links.push(link);
            links.len() - 1
        }
        Route::RevokeLink(..) | Route::AcceptLink(_) => {
            let index = existing.unwrap();
            let link = &project.0["collaboration"][field][index];
            compare(&link["revision"], &input)?;
            if link["status"] != "pending" {
                return Err(LINK_HANDLED);
            }
            let accept = matches!(route, Route::AcceptLink(_));
            if accept {
                if project.access(viewer).member {
                    return Err(ReadError::Http(409, "你已经是这个项目的成员。"));
                }
                let role = link["role"].clone();
                join(&mut project, json!(viewer.researcher), role)?;
                close_joined_invitations(&mut project.0)?;
                add_event(
                    &mut project.0,
                    viewer,
                    ("membership-updated", "通过邀请加入研究项目"),
                    None,
                    &json!({}),
                )?;
            }
            let link = &mut project.0["collaboration"][field][index];
            link["status"] = if accept { "accepted" } else { "revoked" }.into();
            if accept {
                link["acceptedBy"] = viewer.author();
            }
            bump(link)?;
            index
        }
        Route::PreviewLink(_) => unreachable!(),
    };
    let result_id = project.0["collaboration"][field][index]["id"].clone();
    project.0["requests"][key] = json!({"digest":request_digest, "resultId":result_id});
    bump(&mut project.0["project"])?;
    let path = project_file(viewer.root, project_id.as_str().ok_or(MISSING)?)?;
    crate::record_file::write_record(&path, &project.0)?;
    Ok((status, json!({"item":render(&project, index)})))
}

fn create_invitation(
    project: &mut Project,
    viewer: &Viewer,
    input: &Value,
    applying: bool,
) -> Result<usize, ReadError> {
    let invitations = rows(&project.0["collaboration"]["invitations"]);
    let stored = &project.0["project"];
    let (kind, recipient) = if applying {
        if stored["visibility"] != "public" || project.access(viewer).member {
            return Err(FORBIDDEN);
        }
        if invitations.iter().any(|item| {
            item["status"] == "pending"
                && ((item["kind"] == "application" && item["author"]["id"] == viewer.researcher)
                    || item["recipient"]["id"] == viewer.researcher)
        }) {
            return Err(STALE);
        }
        ("application", stored["owner"].clone())
    } else {
        compare(&stored["revision"], input)?;
        let recipient = &input["recipientId"];
        let profile = person(viewer.root, recipient.as_str().unwrap())?
            .filter(|person| person["profile"]["visibility"] == "public")
            .ok_or(ReadError::Http(404, "数学家资料不存在。"))?;
        if stored["owner"]["id"] == *recipient
            || rows(&stored["members"])
                .iter()
                .any(|item| item["researcherId"] == *recipient)
            || invitations
                .iter()
                .any(|item| item["recipient"]["id"] == *recipient && item["status"] == "pending")
        {
            return Err(STALE);
        }
        (
            "invitation",
            json!({"id":profile["profile"]["id"], "displayName":profile["profile"]["displayName"]}),
        )
    };
    let at = now();
    let invitation = json!({
        "id":random_id()?, "projectId":stored["id"], "kind":kind, "author":viewer.author(), "recipient":recipient,
        "role":input["role"], "note":input["note"], "status":"pending", "revision":0,
        "createdAt":at, "updatedAt":at,
    });
    let invitations = collection(project, "invitations")?;
    invitations.push(invitation);
    Ok(invitations.len() - 1)
}

fn respond(
    project: &mut Project,
    index: usize,
    viewer: &Viewer,
    input: &Value,
) -> Result<(), ReadError> {
    let record = &project.0["collaboration"]["invitations"][index];
    let action = input["action"].as_str().unwrap();
    let application = record["kind"] == "application";
    if if action == "cancel" {
        record["author"]["id"] != viewer.researcher
    } else {
        record["recipient"]["id"] != viewer.researcher
            || (application && !project.access(viewer).manage)
    } {
        return Err(FORBIDDEN);
    }
    if record["status"] == "joined"
        || (record["status"] == "pending" && invitation_member(&project.0, record).is_some())
    {
        return close_joined_invitations(&mut project.0);
    }
    compare(&record["revision"], input)?;
    if record["status"] != "pending" {
        return Err(STALE);
    }
    if action == "accept" {
        let member = record[if application { "author" } else { "recipient" }]["id"].clone();
        let role = record["role"].clone();
        join(project, member, role)?;
        add_event(
            &mut project.0,
            viewer,
            ("membership-updated", "更新研究成员"),
            None,
            &json!({}),
        )?;
    }
    let record = &mut project.0["collaboration"]["invitations"][index];
    record["status"] = match action {
        "accept" => "accepted",
        "decline" => "declined",
        _ => "cancelled",
    }
    .into();
    bump(record)?;
    if action == "accept" {
        close_joined_invitations(&mut project.0)?;
    }
    Ok(())
}
