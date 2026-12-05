use super::view::{Project, Viewer};
use super::{
    INVALID, Mutation, ReadError, Value, current_observation, digest, id, json, participants,
    project_file, record, rows, run,
};
use crate::{record_file, session_http::millis};
use theoremos_lean::{configuration::canonical_json, declarations::whitespace};

const NO_EDIT: ReadError = ReadError::Http(403, "没有修改权限。");
const CLASH: ReadError = ReadError::Http(409, "请求 ID 已用于另一份内容。");
const SOURCE_LIMIT: usize = 128 * 1024;
const PROJECT_FIELDS: &[&str] = &[
    "title",
    "description",
    "fields",
    "visibility",
    "candidateDeliveryPolicy",
];
const GRANTS: &[&str] = &["guidance", "edit", "approve", "proof"];

pub(super) fn now() -> String {
    millis(chrono::Utc::now().timestamp_millis())
}

pub(super) fn random_id() -> Result<String, ReadError> {
    Ok(std::fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .to_owned())
}

pub(super) fn bounded(value: &Value, max: usize, nonempty: bool) -> bool {
    value.as_str().is_some_and(|text| {
        text.encode_utf16().count() <= max
            && !text.contains('\0')
            && (!nonempty || !text.trim_matches(whitespace).is_empty())
    })
}

fn strings(value: &Value, limit: usize, len: usize) -> bool {
    value.as_array().is_some_and(|items| {
        items.len() <= limit && items.iter().all(|item| bounded(item, len, true))
    })
}

pub(super) fn revision(value: &Value) -> Option<u64> {
    let number = value.as_f64()?;
    (number.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&number))
        .then_some(number as u64)
}

pub(super) fn validate(kind: &str, input: &Value) -> Result<(), ReadError> {
    let fields = input.as_object().ok_or(INVALID)?;
    if !input["requestId"].as_str().is_some_and(id)
        || fields
            .get("expectedRevision")
            .is_some_and(|value| revision(value).is_none())
    {
        return Err(INVALID);
    }
    for (key, value) in fields {
        let valid = match (kind, key.as_str()) {
            (_, "requestId" | "expectedRevision") => true,
            ("create" | "update", "title") => bounded(value, 200, true),
            ("create" | "update", "description") => bounded(value, 8000, false),
            ("create" | "update" | "profile", "fields") => strings(value, 20, 80),
            ("profile", "displayName") => bounded(value, 100, true),
            ("profile", "bio") => bounded(value, 4000, false),
            ("profile", "visibility") => matches!(value.as_str(), Some("private" | "public")),
            ("profile", "links") => value.as_array().is_some_and(|links| {
                links.len() <= 10
                    && links.iter().all(|link| {
                        bounded(link, 2048, true)
                            && link.as_str().is_some_and(|url| {
                                (url.starts_with("https://") || url.starts_with("http://"))
                                    && url::Url::parse(url).is_ok()
                            })
                    })
            }),
            ("create" | "update", "visibility") => {
                matches!(value.as_str(), Some("private" | "members" | "public"))
            }
            ("create" | "update", "candidateDeliveryPolicy") => {
                matches!(value.as_str(), Some("direct" | "reviewed"))
            }
            ("version", "statement") => bounded(value, 8000, true),
            ("version", "source") => {
                bounded(value, SOURCE_LIMIT, true) && value.as_str().unwrap().len() <= SOURCE_LIMIT
            }
            ("version", "environment") => matches!(value.as_str(), Some("standard" | "mathlib")),
            ("version", "assumptions") => strings(value, 100, 4000),
            ("version", "targets") => value.as_array().is_some_and(|items| {
                items.len() <= 100
                    && items.iter().all(|target| {
                        target.as_object().is_some_and(|fields| fields.len() == 2)
                            && bounded(&target["theoremName"], 512, true)
                            && bounded(&target["proofPath"], 512, true)
                    })
            }),
            ("version", "environmentDigest") => value.as_str().is_some_and(|text| {
                text.len() == 64
                    && text
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            }),
            ("version", "formalizationId") | ("binding", "runId" | "statementVersionId") => {
                value.as_str().is_some_and(id)
            }
            ("version", "confirmation") => value.as_object().is_some_and(|fields| {
                value["confirmed"].is_boolean()
                    && fields.iter().all(|(key, value)| {
                        key == "confirmed" || (key == "note" && bounded(value, 4000, false))
                    })
            }),
            ("binding", "exposure") => matches!(value.as_str(), Some("members" | "public")),
            ("binding", "grants") => value.as_object().is_some_and(|fields| {
                fields
                    .iter()
                    .all(|(key, value)| GRANTS.contains(&key.as_str()) && value.is_boolean())
            }),
            ("member", "role") => {
                value.is_null() || matches!(value.as_str(), Some("reader" | "collaborator"))
            }
            ("member", "confirmMembersVisibility") => value == true,
            ("assignment", "status") => {
                matches!(value.as_str(), Some("claimed" | "released" | "submitted"))
            }
            ("assignment", "target") => participants::valid_target(value),
            ("assignment", "feedbackId") => value.as_str().is_some_and(id),
            _ => false,
        };
        if !valid {
            return Err(INVALID);
        }
    }
    let required: &[&str] = match kind {
        "create" => &["title"],
        "profile" => &["displayName"],
        "version" => &["statement", "source", "environment"],
        "binding" => &["runId", "statementVersionId"],
        "member" => &["role"],
        "assignment" => &["target", "status"],
        _ => &[],
    };
    if required.iter().any(|key| !fields.contains_key(*key)) {
        return Err(INVALID);
    }
    Ok(())
}

pub(super) fn list_mut<'a>(
    project: &'a mut Value,
    key: &str,
) -> Result<&'a mut Vec<Value>, ReadError> {
    project[key]
        .as_array_mut()
        .ok_or_else(|| ReadError::Invalid(format!("invalid research project {key}")))
}

pub(super) fn add_event(
    project: &mut Value,
    viewer: &Viewer,
    event: (&str, &str),
    contribution: Option<(&str, &str)>,
    refs: &Value,
) -> Result<(), ReadError> {
    let project_id = project["project"]["id"].clone();
    let activity = list_mut(project, "activity")?;
    let sequence = activity
        .last()
        .and_then(|item| item["sequence"].as_u64())
        .unwrap_or_default()
        + 1;
    let mut item = json!({
        "id":random_id()?,"actor":viewer.author(),"projectId":project_id,"type":event.0,
        "summary":event.1,"sequence":sequence,"createdAt":now(),
    });
    item.as_object_mut()
        .unwrap()
        .extend(refs.as_object().unwrap().clone());
    activity.push(item);
    if let Some((kind, summary)) = contribution {
        add_contribution(project, viewer, kind, summary, refs)?;
    }
    Ok(())
}

pub(super) fn add_contribution(
    project: &mut Value,
    viewer: &Viewer,
    kind: &str,
    summary: &str,
    refs: &Value,
) -> Result<(), ReadError> {
    let mut item = json!({
        "id":random_id()?,"author":viewer.author(),"projectId":project["project"]["id"],
        "kind":kind,"summary":summary,"evidenceRefs":[],"createdAt":now(),
    });
    item.as_object_mut()
        .unwrap()
        .extend(refs.as_object().unwrap().clone());
    list_mut(project, "contributions")?.push(item);
    Ok(())
}

fn append_version(
    project: &mut Value,
    input: &Value,
    viewer: &Viewer,
    short_id: &str,
    preserve_source: bool,
) -> Result<String, ReadError> {
    let mut version = input.clone();
    let fields = version.as_object_mut().unwrap();
    fields.remove("requestId");
    fields.remove("expectedRevision");
    let mut source = input["source"].as_str().unwrap();
    if !preserve_source && input.get("formalizationId").is_none() {
        source = source.trim_matches(whitespace);
    }
    let version_id = format!("version-{short_id}");
    version["source"] = source.into();
    version["sourceDigest"] = digest(source).into();
    version["id"] = version_id.clone().into();
    version["author"] = viewer.author();
    version["createdAt"] = now().into();
    list_mut(project, "versions")?.push(version);
    project["project"]["currentStatementVersionId"] = version_id.clone().into();
    add_event(
        project,
        viewer,
        ("statement-created", "建立新的形式化陈述版本"),
        Some(("formalization", "建立形式化陈述版本")),
        &json!({"statementVersionId":version_id}),
    )?;
    Ok(version_id)
}

fn bind(
    project: &mut Value,
    input: &Value,
    viewer: &Viewer,
    new_statement: Option<(&Value, &str)>,
) -> Result<String, ReadError> {
    let run_id = input["runId"].as_str().unwrap();
    let stored = run(viewer.root, viewer.owner, run_id)?;
    let version = rows(&project["versions"])
        .iter()
        .find(|version| version["id"] == input["statementVersionId"]);
    if version.is_none() && new_statement.is_none() {
        return Err(ReadError::Http(404, "陈述版本不存在。"));
    }
    let stored = stored.ok_or(ReadError::Http(404, "运行不存在或不属于本人。"))?;
    let run = &stored["run"];
    let environment = if new_statement.is_some()
        || version.is_some_and(|version| version.get("environmentDigest").is_some())
    {
        current_observation(viewer.root, viewer.owner, run_id, &stored)?["inspection"]["configuration"]["environmentDigest"].clone()
    } else {
        Value::Null
    };
    if version.is_some_and(|version| {
        run["source"] != version["source"]
            || run["environment"] != version["environment"]
            || version
                .get("environmentDigest")
                .is_some_and(|expected| expected != &environment)
    }) {
        return Err(ReadError::Http(409, "运行的原题或环境与陈述版本不一致。"));
    }
    if let Some((statement, short_id)) = new_statement {
        let mut statement = statement.clone();
        statement["requestId"] = input["requestId"].clone();
        statement["source"] = run["source"].clone();
        statement["environment"] = run["environment"].clone();
        if !environment.is_null() {
            statement["environmentDigest"] = environment;
        }
        validate("version", &statement)?;
        append_version(project, &statement, viewer, short_id, true)?;
    }
    let mut grants = json!({});
    for grant in GRANTS {
        grants[*grant] = json!(input["grants"][*grant] == true);
    }
    let mut binding = json!({
        "runId":run_id,"statementVersionId":input["statementVersionId"],"owner":viewer.author(),
        "runOwner":viewer.owner,"exposure":input["exposure"].as_str().unwrap_or("members"),
        "grants":grants,"createdAt":now(),
    });
    let bindings = list_mut(project, "bindings")?;
    let summary = if let Some(existing) = bindings.iter_mut().find(|item| item["runId"] == run_id) {
        if existing["runOwner"] != viewer.owner
            || existing["statementVersionId"] != input["statementVersionId"]
        {
            return Err(ReadError::Http(409, "运行已经绑定其他陈述。"));
        }
        binding["createdAt"] = existing["createdAt"].clone();
        *existing = binding;
        "更新运行共享与操作授权"
    } else {
        bindings.push(binding);
        "关联研究运行"
    };
    add_event(
        project,
        viewer,
        ("run-bound", summary),
        None,
        &json!({"statementVersionId":input["statementVersionId"],"runId":run_id}),
    )?;
    Ok(run_id.to_owned())
}

pub(super) fn apply(
    viewer: &Viewer,
    operation: Mutation,
    input: Value,
) -> Result<(u16, Value), ReadError> {
    apply_with_statement(viewer, operation, input, None)
}

pub(super) fn start_from_run(
    viewer: &Viewer,
    run_id: &str,
    input: &Value,
) -> Result<(u16, Value), ReadError> {
    const INVALID_START: ReadError = ReadError::Http(400, "请填写项目名称并核对原题。");
    let request_id = input["requestId"]
        .as_str()
        .filter(|value| id(value))
        .ok_or(INVALID_START)?;
    let title = input["title"]
        .as_str()
        .map(|value| value.trim_matches(whitespace))
        .filter(|value| !value.is_empty() && value.encode_utf16().count() <= 200)
        .ok_or(INVALID_START)?;
    if input["confirmed"] != true || input.as_object().is_none_or(|fields| fields.len() != 3) {
        return Err(INVALID_START);
    }
    let stored = run(viewer.root, viewer.owner, run_id)?
        .ok_or(ReadError::Http(404, "运行不存在或不属于本人。"))?;
    let run = &stored["run"];
    // Match the persisted request IDs and bodies so a partial conversion can resume on either host.
    let request = |step| {
        format!(
            "from-run-{}",
            &digest(&format!("{run_id}:{request_id}:{step}"))[..48]
        )
    };
    let (_, created) = apply(
        viewer,
        Mutation::Create,
        json!({
            "requestId":request("project"),"title":title,"description":run["task"],"visibility":"private",
        }),
    )?;
    let project = created["item"]["id"].as_str().unwrap().to_owned();
    let version_request = request("statement");
    let version_key = digest(&format!("{}:{version_request}", viewer.researcher));
    let statement = run["formalization"]["original"]
        .as_str()
        .filter(|value| !value.is_empty())
        .map_or_else(|| run["task"].clone(), Value::from);
    let mut version = json!({
        "requestId":version_request,"expectedRevision":1,"statement":statement,"source":run["source"],
        "environment":run["environment"],"assumptions":[],"confirmation":{"confirmed":true},
    });
    if let Some(formalization) = run["formalizationId"]
        .as_str()
        .filter(|value| !value.is_empty())
    {
        version["formalizationId"] = formalization.into();
    }
    apply(
        viewer,
        Mutation::Version {
            project: project.clone(),
            preserve_source: true,
        },
        version,
    )?;
    apply(
        viewer,
        Mutation::Bind(project),
        json!({
            "requestId":request("binding"),"expectedRevision":2,"runId":run_id,
            "statementVersionId":format!("version-{}", &version_key[..32]),"exposure":"members",
            "grants":{"guidance":false,"edit":false,"approve":false,"proof":false},
        }),
    )
}

pub(super) fn bind_with_statement(
    viewer: &Viewer,
    project_id: &str,
    input: Value,
    statement: Option<Value>,
) -> Result<Value, ReadError> {
    let (_, mut reply) = apply_with_statement(
        viewer,
        Mutation::Bind(project_id.to_owned()),
        input,
        statement.as_ref(),
    )?;
    Ok(reply["item"].take())
}

fn apply_with_statement(
    viewer: &Viewer,
    operation: Mutation,
    mut input: Value,
    new_statement: Option<&Value>,
) -> Result<(u16, Value), ReadError> {
    let (kind, target) = match &operation {
        Mutation::Create => ("create", None),
        Mutation::Update(project) => ("update", Some(project)),
        Mutation::Version { project, .. } => ("version", Some(project)),
        Mutation::Bind(project) => ("binding", Some(project)),
        Mutation::Assignment(project) => ("assignment", Some(project)),
        Mutation::AttachLibraryProposal(..) => {
            unreachable!("proposal attachment is resolved first")
        }
        Mutation::Member(project, person) => {
            if !id(person) {
                return Err(INVALID);
            }
            ("member", Some(project))
        }
    };
    let mut previous = target
        .map(|project_id| Project::read(viewer, project_id))
        .transpose()?;
    if let Some(project) = &previous {
        let access = project.access(viewer);
        if (kind == "member" && !access.manage) || !access.edit {
            return Err(if kind == "binding" {
                ReadError::Http(403, "只有协作者可绑定研究运行。")
            } else {
                NO_EDIT
            });
        }
    }
    let request_id = input["requestId"]
        .as_str()
        .filter(|request_id| id(request_id))
        .ok_or(INVALID)?;
    let key = digest(&format!("{}:{}", viewer.researcher, request_id));
    if new_statement.is_some() {
        input["statementVersionId"] = format!("version-{}", &key[..32]).into();
    }
    validate(kind, &input)?;
    let receipt_kind = match &operation {
        Mutation::Member(_, person) => format!("member:{person}"),
        _ => kind.to_owned(),
    };
    let mut request = json!({"kind":receipt_kind,"input":input});
    if let Some(statement) = new_statement {
        request["input"]["newStatement"] = statement.clone();
    }
    let request_digest = digest(&canonical_json(&request));
    let project_id = target
        .cloned()
        .unwrap_or_else(|| format!("theorem-{}", &key[..32]));
    let file = project_file(viewer.root, &project_id)?;
    if target.is_none() {
        previous = record(&file)?.map(Project);
    }
    let status = if matches!(kind, "update" | "member" | "assignment") {
        200
    } else {
        201
    };
    if let Some(project) = &previous {
        if !project.access(viewer).visible {
            return Err(super::MISSING);
        }
        let is_owner = project.0["owner"] == viewer.owner;
        if let Mutation::Member(_, person) = &operation
            && project.0["project"]["owner"]["id"] == person.as_str()
        {
            return Err(ReadError::Http(400, "不能改变发起者角色。"));
        }
        if kind == "update" && !is_owner {
            if input.get("visibility").is_some() {
                return Err(ReadError::Http(403, "只有发起者可改变公开范围。"));
            }
            if input.get("candidateDeliveryPolicy").is_some() {
                return Err(ReadError::Http(403, "只有项目发起者能改变候选投递策略。"));
            }
        }
        if let Some(receipt) = project.0["requests"].get(&key) {
            if receipt["digest"] != request_digest {
                return Err(CLASH);
            }
            return Ok((status, json!({"item":project.detail(viewer)?})));
        }
        if kind == "create" {
            return Ok((status, json!({"item":project.detail(viewer)?})));
        }
        let expected =
            revision(&input["expectedRevision"]).ok_or(ReadError::Http(400, "请提供预期版本。"))?;
        if project.0["project"]["revision"].as_u64() != Some(expected) {
            return Err(ReadError::Http(409, "资料已经更新，请重新核对当前版本。"));
        }
    }

    let mut project = previous.map_or_else(|| {
        let at = now();
        json!({
            "schema":"theoremos.research-project.v1","owner":viewer.owner,
            "project":{"id":project_id,"description":"","fields":[],"visibility":"private","candidateDeliveryPolicy":"direct",
                "owner":viewer.author(),"members":[],"revision":0,"createdAt":at,"updatedAt":at},
            "versions":[],"bindings":[],"feedback":[],"activity":[],"contributions":[],"requests":{},
        })
    }, |project| project.0);
    let result_id = match operation {
        Mutation::Create | Mutation::Update(_) => {
            for key in PROJECT_FIELDS {
                if let Some(value) = input.get(*key) {
                    project["project"][*key] = value.clone();
                }
            }
            if kind == "create" {
                add_event(
                    &mut project,
                    viewer,
                    ("project-created", "提出研究问题"),
                    Some(("problem", "提出研究问题")),
                    &json!({}),
                )?;
                Some(project_id)
            } else {
                add_event(
                    &mut project,
                    viewer,
                    ("project-updated", "更新研究资料"),
                    None,
                    &json!({}),
                )?;
                None
            }
        }
        Mutation::Version {
            preserve_source, ..
        } => Some(append_version(
            &mut project,
            &input,
            viewer,
            &key[..32],
            preserve_source,
        )?),
        Mutation::Bind(_) => Some(bind(
            &mut project,
            &input,
            viewer,
            new_statement.map(|statement| (statement, &key[..32])),
        )?),
        Mutation::Member(_, person) => {
            participants::set_member(&mut project, viewer, &person, &input)?;
            None
        }
        Mutation::Assignment(_) => Some(participants::assign(&mut project, viewer, &input)?),
        Mutation::AttachLibraryProposal(..) => {
            unreachable!("proposal attachment is resolved first")
        }
    };
    let mut receipt = json!({"digest":request_digest});
    if let Some(result_id) = result_id {
        receipt["resultId"] = result_id.into();
    }
    project["requests"][key] = receipt;
    project["project"]["revision"] = (project["project"]["revision"].as_u64().unwrap() + 1).into();
    project["project"]["updatedAt"] = now().into();
    let project = Project(project);
    let detail = project.detail(viewer)?;
    record_file::write_record(&file, &project.0)?;
    Ok((status, json!({"item":detail})))
}
