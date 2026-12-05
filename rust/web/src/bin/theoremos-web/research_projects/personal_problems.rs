//! Private pin, status and notes for a saved statement or project.
use super::{
    ReadError, Value, brief, digest,
    history::Workspace,
    id, json, record, rows, usage,
    view::{Project, Viewer, query_param},
    write::{bounded, now, revision},
};
use crate::{conversations, record_file::write_record, run_list};
use serde_json::Map;
use std::{collections::HashSet, fs, io, path::PathBuf};
use theoremos_lean::{configuration::canonical_json, declarations::whitespace};
use url::Url;

const SIGN_IN: ReadError = ReadError::Http(401, "请先登录后保存个人研究。");
const INVALID: ReadError = ReadError::Http(400, "个人研究保存请求格式无效。");

#[derive(Default)]
struct Scope {
    workspace: Option<Workspace>,
    ledger: Option<Value>,
}

struct Located {
    key: String,
    target: Value,
    aliases: Vec<String>,
}

impl Scope {
    fn locate(
        &mut self,
        viewer: &Viewer,
        conversations: &conversations::Store,
        run: Option<&str>,
        project: Option<&str>,
    ) -> Result<Located, ReadError> {
        let run = run.filter(|value| !value.is_empty());
        let project = project.filter(|value| !value.is_empty());
        if run
            .into_iter()
            .chain(project)
            .any(|value| !valid_key(value))
        {
            return Err(INVALID);
        }
        if let Some(run_id) = run {
            if self.workspace.is_none() {
                self.workspace = Some(Workspace::read(viewer)?);
            }
            let workspace = self.workspace.as_ref().unwrap();
            let (key, project) =
                brief::personal_problem_identity(viewer, workspace, run_id, project)?;
            let mut target = json!({"runId":run_id});
            let mut aliases = Vec::new();
            if let Some(project) = project {
                target["projectId"] = project.into();
                if self.ledger.is_none() {
                    self.ledger = Some(usage::read(viewer, conversations)?);
                }
                let group = brief::proof_group(self.ledger.as_ref().unwrap(), run_id);
                let ids = brief::attempt_ids(group, run_id);
                let mut attempts = workspace
                    .runs
                    .iter()
                    .filter(|run| {
                        run.owner == viewer.owner
                            && run.value["id"].as_str().is_some_and(|id| ids.contains(id))
                    })
                    .collect::<Vec<_>>();
                attempts.sort_by(|a, b| {
                    a.value["createdAt"]
                        .as_str()
                        .cmp(&b.value["createdAt"].as_str())
                });
                aliases.extend(
                    attempts
                        .into_iter()
                        .map(|run| brief::statement_key(&run.value)),
                );
            }
            return Ok(Located {
                key,
                target,
                aliases,
            });
        }
        let Some(project_id) = project else {
            return Err(ReadError::Http(400, "请选择要整理的研究题目。"));
        };
        let project = Project::read(viewer, project_id)?;
        if !project.access(viewer).member {
            return Err(brief::PERSONAL_MEMBER_REQUIRED);
        }
        let mut aliases = Vec::new();
        for binding in rows(&project.0["bindings"]) {
            if let Some(run_id) = binding["runId"].as_str()
                && let Some(run) = run_list::read_owned(viewer.root, viewer.owner, run_id)?
            {
                aliases.push(brief::statement_key(&run));
            }
        }
        Ok(Located {
            key: digest(&format!("project:{project_id}")),
            target: json!({"projectId":project_id}),
            aliases,
        })
    }
}

fn valid_key(value: &str) -> bool {
    id(value)
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
}

fn directory(viewer: &Viewer) -> PathBuf {
    viewer
        .root
        .join("owners")
        .join(digest(viewer.owner))
        .join("research-personal/problems")
}

fn problem(viewer: &Viewer, located: &Located) -> Result<Value, ReadError> {
    let directory = directory(viewer);
    let mut latest: Option<Value> = None;
    let mut seen = HashSet::new();
    for key in std::iter::once(&located.key).chain(&located.aliases) {
        if seen.insert(key)
            && let Some(mut stored) = record(&directory.join(format!("{key}.json")))?
            && latest.as_ref().is_none_or(|prior| {
                stored["item"]["updatedAt"].as_str() > prior["updatedAt"].as_str()
            })
        {
            latest = stored.get_mut("item").map(Value::take);
        }
    }
    let mut item = latest.unwrap_or_else(
        || json!({"revision":0,"pinned":false,"status":"active","tags":[],"nextNote":""}),
    );
    item["key"] = located.key.clone().into();
    item["target"] = located.target.clone();
    Ok(item)
}

fn list(
    viewer: &Viewer,
    conversations: &conversations::Store,
    scope: &mut Scope,
) -> Result<Vec<Value>, ReadError> {
    let directory = directory(viewer);
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut entries = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort();
    let mut items = Map::new();
    for path in entries {
        if path.extension().is_none_or(|ext| ext != "json")
            || !path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| {
                    stem.len() == 64 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                })
        {
            continue;
        }
        let Some(stored) = record(&path)? else {
            continue;
        };
        let target = &stored["item"]["target"];
        let located = match scope.locate(
            viewer,
            conversations,
            target["runId"].as_str(),
            target["projectId"].as_str(),
        ) {
            Ok(located) => located,
            Err(ReadError::Http(403 | 404 | 409, _)) => continue,
            Err(error) => return Err(error),
        };
        items.insert(located.key.clone(), problem(viewer, &located)?);
    }
    Ok(items.into_values().collect())
}

fn validate(input: &mut Value) -> Result<u64, ReadError> {
    let expected = revision(&input["expectedRevision"]).ok_or(INVALID)?;
    if input.as_object().is_none_or(|fields| fields.len() != 6)
        || !input["requestId"].as_str().is_some_and(valid_key)
        || !input["pinned"].is_boolean()
        || !matches!(
            input["status"].as_str(),
            Some("active" | "parked" | "archived")
        )
        || !bounded(&input["nextNote"], 4000, false)
    {
        return Err(INVALID);
    }
    let tags = input["tags"]
        .as_array_mut()
        .filter(|tags| tags.len() <= 12)
        .ok_or(INVALID)?;
    for tag in tags {
        let trimmed = tag.as_str().ok_or(INVALID)?.trim_matches(whitespace);
        if trimmed.is_empty() || trimmed.encode_utf16().count() > 40 {
            return Err(INVALID);
        }
        *tag = trimmed.to_owned().into();
    }
    input["expectedRevision"] = expected.into();
    Ok(expected)
}

fn save(
    viewer: &Viewer,
    located: &Located,
    input: Value,
    expected: u64,
) -> Result<Value, ReadError> {
    let path = directory(viewer).join(format!("{}.json", located.key));
    let mut stored = record(&path)?.unwrap_or(Value::Null);
    let mut requests = match stored.get_mut("requests") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(requests)) => std::mem::take(requests),
        _ => {
            return Err(ReadError::Invalid(
                "invalid personal problem request receipts".into(),
            ));
        }
    };
    let request_id = input["requestId"].as_str().unwrap();
    let intent = digest(&canonical_json(&input));
    if let Some(previous) = requests.get(request_id) {
        if previous["digest"] != intent {
            return Err(ReadError::Http(409, "这个请求已用于另一份题目整理。"));
        }
        return Ok(previous["item"].clone());
    }
    if revision(&problem(viewer, located)?["revision"]) != Some(expected) {
        return Err(ReadError::Http(
            409,
            "题目整理已在其他页面更新，请重新读取后保存。",
        ));
    }
    let mut seen = HashSet::new();
    let tags = rows(&input["tags"])
        .iter()
        .filter(|tag| seen.insert(tag.as_str().unwrap()))
        .collect::<Vec<_>>();
    let item = json!({
        "key":located.key,"target":located.target,"pinned":input["pinned"],"status":input["status"],
        "tags":tags,"nextNote":input["nextNote"],"revision":expected + 1,"updatedAt":now(),
    });
    requests.insert(request_id.to_owned(), json!({"digest":intent,"item":item}));
    write_record(&path, &json!({"item":item,"requests":requests}))?;
    Ok(item)
}

pub(super) fn handle(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    input: Option<Value>,
) -> Result<(u16, Value), ReadError> {
    let mutation = input
        .map(|mut input| validate(&mut input).map(|expected| (input, expected)))
        .transpose()?;
    if viewer.owner == "public" {
        return Err(SIGN_IN);
    }
    let project = query_param(url, "projectId").filter(|value| !value.is_empty());
    let run = query_param(url, "runId").filter(|value| !value.is_empty());
    let mut scope = Scope::default();
    if mutation.is_none() && project.is_none() && run.is_none() {
        return Ok((
            200,
            json!({"items":list(viewer, conversations, &mut scope)?}),
        ));
    }
    let located = scope.locate(viewer, conversations, run.as_deref(), project.as_deref())?;
    let item = match mutation {
        Some((input, expected)) => save(viewer, &located, input, expected)?,
        None => problem(viewer, &located)?,
    };
    Ok((200, json!({"item":item})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn organization() -> Value {
        json!({"requestId":"legacy","expectedRevision":0,"pinned":true,"status":"parked",
            "tags":[" proof ","proof"],"nextNote":"Read the check."})
    }

    fn url(query: &str) -> Url {
        Url::parse(&format!(
            "http://fixture/api/research/personal/problems{query}"
        ))
        .unwrap()
    }

    #[test]
    fn replays_type_script_receipts_and_rejects_conflicting_requests() {
        let data = tempfile::tempdir().unwrap();
        let owner = "account:alice";
        let viewer = Viewer::new(data.path(), owner).unwrap();
        let conversations = conversations::Store::new(data.path().into(), false).unwrap();
        let project =
            json!({"owner":owner,"project":{"id":"one","visibility":"private","members":[]}});
        write_record(&data.path().join("research/projects/one.json"), &project).unwrap();
        let key = digest("project:one");
        let item = json!({"key":key,"target":{"projectId":"one"},"revision":1,"pinned":true,
            "status":"parked","tags":["proof"],"nextNote":"Read the check.","updatedAt":"2026-11-10T09:00:00.000Z"});
        write_record(
            &directory(&viewer).join(format!("{key}.json")),
            &json!({"item":item,"requests":{"legacy":{
                "digest":"a7d2400b937f4260cb895c3c5509965b2592ccd4f133a4d36a7b96987a44c60d",
                "item":item
            }}}),
        )
        .unwrap();
        let target = url("?projectId=one");
        let request = |input| handle(&viewer, &conversations, &target, input);
        assert_eq!(
            request(Some(organization())).unwrap(),
            (200, json!({"item":item}))
        );
        let mut changed = organization();
        changed["nextNote"] = "A different note.".into();
        assert!(matches!(
            request(Some(changed.clone())),
            Err(ReadError::Http(409, _))
        ));
        changed["requestId"] = "stale".into();
        assert!(matches!(
            request(Some(changed.clone())),
            Err(ReadError::Http(409, _))
        ));
        changed["expectedRevision"] = 1.into();
        let (_, saved) = request(Some(changed.clone())).unwrap();
        assert_eq!(saved["item"]["revision"], 2);
        assert_eq!(saved["item"]["tags"], json!(["proof"]));
        assert_eq!(request(Some(changed)).unwrap().1, saved);
        assert_eq!(
            request(Some(organization())).unwrap().1,
            json!({"item":item})
        );
    }

    #[test]
    fn inherits_private_organization_when_a_run_is_bound_and_hides_revoked_projects() {
        let data = tempfile::tempdir().unwrap();
        let owner = "account:alice";
        let viewer = Viewer::new(data.path(), owner).unwrap();
        let colleague = Viewer::new(data.path(), "account:bob").unwrap();
        let conversations = conversations::Store::new(data.path().into(), false).unwrap();
        let proof = json!({"id":"run","source":"theorem demo : True := by trivial","environment":"standard",
            "createdAt":"2026-11-10T09:00:00.000Z","status":"cancelled"});
        for id in ["run", "reattempt"] {
            let mut proof = proof.clone();
            proof["id"] = id.into();
            write_record(
                &data
                    .path()
                    .join(format!("owners/{}/runs/{id}/run.json", digest(owner))),
                &json!({"owner":owner,"run":proof}),
            )
            .unwrap();
        }
        let request = |viewer, query, input| handle(viewer, &conversations, &url(query), input);
        let (_, saved) = request(&viewer, "?runId=run", Some(organization())).unwrap();
        let (_, repeated) = request(&viewer, "?runId=reattempt", None).unwrap();
        assert_eq!(repeated["item"]["key"], saved["item"]["key"]);
        assert_eq!(repeated["item"]["nextNote"], saved["item"]["nextNote"]);

        let mut project = json!({"owner":owner,"project":{"id":"one","visibility":"members",
            "members":[{"researcherId":colleague.researcher,"role":"reader"}]},
            "bindings":[{"runId":"run","runOwner":owner,"exposure":"members"}]});
        let project_file = data.path().join("research/projects/one.json");
        write_record(&project_file, &project).unwrap();
        for query in ["?runId=run", "?projectId=one"] {
            let (_, inherited) = request(&viewer, query, None).unwrap();
            assert_eq!(inherited["item"]["key"], digest("project:one"));
            assert_eq!(inherited["item"]["nextNote"], saved["item"]["nextNote"]);
            assert_eq!(inherited["item"]["revision"], 1);
        }
        let (_, colleague_saved) =
            request(&colleague, "?projectId=one", Some(organization())).unwrap();
        assert_eq!(
            request(&colleague, "", None).unwrap().1,
            json!({"items":[colleague_saved["item"]]})
        );
        project["project"]["members"] = json!([]);
        write_record(&project_file, &project).unwrap();
        assert_eq!(
            request(&colleague, "", None).unwrap().1,
            json!({"items":[]})
        );
        assert!(matches!(
            request(&colleague, "?projectId=one", None),
            Err(ReadError::Http(404, _))
        ));
    }
}
