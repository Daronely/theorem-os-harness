//! Private bookmark collections and follows for pinned research asset releases.
use super::{
    ReadError, digest, rows, shared_proofs,
    view::{Project, Viewer},
    write,
};
use crate::{
    record_file::{self, read_record, write_record},
    research_assets::{self, reads, segment},
    run_list, run_observations,
};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use theoremos_lean::{configuration::canonical_json, declarations::whitespace};
use url::form_urlencoded::Serializer;

type Result<T> = std::result::Result<T, ReadError>;
const INVALID: ReadError = ReadError::Http(400, "收藏请求格式无效。");
const SIGN_IN: ReadError = ReadError::Http(401, "请先登录。");
const MISSING: ReadError = ReadError::Http(404, "资料夹不存在或不属于当前账号。");
const BINDING_MISSING: ReadError = ReadError::Http(404, "运行关联不存在。");
const ITEM_MISSING: ReadError = ReadError::Http(404, "收藏条目不存在。");
const REVISED: ReadError = ReadError::Http(409, "资料夹已更新，请载入最新内容后重试。");
const CONFLICT: ReadError = ReadError::Http(409, "请求 ID 已用于另一项收藏操作。");
const MATH_ONLY: ReadError = ReadError::Http(400, "只有已发布的数学成果可以加入研究配置。");

pub(crate) enum Route {
    List,
    Get(String),
    Create,
    Update(String),
    Remove(String),
    SaveItem(String),
    EditItem(String, String, bool),
    Prepare(String),
    Follows,
    Follow(String),
    Unsupported,
}

impl Route {
    pub(super) fn writes(&self) -> bool {
        !matches!(
            self,
            Self::List | Self::Get(_) | Self::Follows | Self::Unsupported
        )
    }
}

pub(super) fn route(method: &str, path: &str) -> Option<Route> {
    let parts: Vec<_> = path
        .strip_prefix("/api/research/")?
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    Some(match (method, parts.as_slice()) {
        ("GET", ["collections"]) => Route::List,
        ("POST", ["collections"]) => Route::Create,
        ("GET", ["collections", id]) => Route::Get((*id).into()),
        ("PATCH", ["collections", id]) => Route::Update((*id).into()),
        ("DELETE", ["collections", id]) => Route::Remove((*id).into()),
        ("POST", ["collections", id, "items"]) => Route::SaveItem((*id).into()),
        ("PATCH" | "DELETE", ["collections", id, "items", item]) => {
            Route::EditItem((*id).into(), (*item).into(), method == "DELETE")
        }
        ("POST", ["collections", id, "prepare"]) => Route::Prepare((*id).into()),
        (_, ["collections", ..]) => Route::Unsupported,
        ("GET", ["asset-follows"]) => Route::Follows,
        ("POST", ["asset-follows", id]) => Route::Follow((*id).into()),
        _ => return None,
    })
}

#[derive(serde::Deserialize, serde::Serialize, Default)]
struct State {
    collections: Vec<Value>,
    follows: Vec<Value>,
    operations: Map<String, Value>,
}

pub(super) fn handle(viewer: &Viewer, route: Route, mut input: Value) -> Result<(u16, Value)> {
    if matches!(route, Route::Unsupported) {
        return Err(ReadError::Http(405, "此收藏操作不支持该请求方式。"));
    }
    if viewer.owner.is_empty() || viewer.owner == "public" {
        return Err(SIGN_IN);
    }
    let path = viewer
        .root
        .join("owners")
        .join(digest(viewer.owner))
        .join("research-collections.json");
    let mut state: State = read_record(&path)?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    match &route {
        Route::List => {
            let mut items = state
                .collections
                .iter()
                .map(|c| view(viewer, c))
                .collect::<Result<Vec<_>>>()?;
            items.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
            return Ok((200, json!({"items":items})));
        }
        Route::Get(id) => return Ok((200, json!({"item":view(viewer, collection(&state, id)?)?}))),
        Route::Follows => return Ok((200, follows_view(viewer, &state)?)),
        Route::Prepare(id) => {
            return Ok((200, json!({"item":prepare(viewer, &state, id, &input)?})));
        }
        _ => {}
    }
    let operation = validate_mutation(&route, &mut input)?;
    let request_id = input["requestId"].as_str().ok_or(INVALID)?;
    let request_digest = digest(&canonical_json(
        &json!({"operation":operation,"input":input}),
    ));
    let collection_id = if let Some(previous) = state.operations.get(request_id) {
        if previous["digest"] != request_digest {
            return Err(CONFLICT);
        }
        previous["collectionId"].as_str().map(str::to_owned)
    } else {
        let collection_id = apply(viewer, &mut state, &route, &input)?;
        let mut receipt = json!({"digest":request_digest});
        if let Some(id) = &collection_id {
            receipt["collectionId"] = id.as_str().into();
        }
        state.operations.insert(request_id.to_owned(), receipt);
        write_record(&path, &state)?;
        collection_id
    };
    match route {
        Route::Remove(_) => Ok((200, json!({"item":{"deleted":true}}))),
        Route::Follow(_) => Ok((200, follows_view(viewer, &state)?)),
        _ => {
            let id = collection_id
                .ok_or_else(|| ReadError::Invalid("missing collection receipt target".into()))?;
            let status = if matches!(route, Route::Create) {
                201
            } else {
                200
            };
            Ok((
                status,
                json!({"item":view(viewer, collection(&state, &id)?)?}),
            ))
        }
    }
}

fn key(value: &Value) -> Result<&str> {
    text(value, 128, true).and_then(checked_key)
}

fn checked_key(s: &str) -> Result<&str> {
    segment(s, false).then_some(s).ok_or(INVALID)
}

fn release_version(value: &Value) -> Result<&str> {
    text(value, 64, true).and_then(|s| segment(s, true).then_some(s).ok_or(INVALID))
}

fn hash<'a>(value: &'a Value, lengths: &[usize]) -> Result<&'a str> {
    value
        .as_str()
        .filter(|s| {
            lengths.contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
        .ok_or(INVALID)
}

fn text(value: &Value, max: usize, nonempty: bool) -> Result<&str> {
    value
        .as_str()
        .filter(|s| (!nonempty || !s.is_empty()) && s.encode_utf16().count() <= max)
        .ok_or(INVALID)
}

fn shape(value: &Value, required: &[&str], optional: &[&str]) -> Result<()> {
    let fields = value.as_object().ok_or(INVALID)?;
    if required.iter().any(|k| !fields.contains_key(*k))
        || fields
            .keys()
            .any(|k| !required.contains(&k.as_str()) && !optional.contains(&k.as_str()))
    {
        return Err(INVALID);
    }
    Ok(())
}

fn validate_target(target: &Value) -> Result<()> {
    match target["kind"].as_str() {
        Some("theorem") => {
            shape(target, &["kind", "projectId"], &["statementVersionId"])?;
            key(&target["projectId"])?;
            if let Some(version) = target.get("statementVersionId") {
                text(version, 200, true)?;
            }
        }
        Some("run" | "task") => {
            if target["kind"] == "task" {
                shape(
                    target,
                    &["kind", "runId", "taskId", "taskVersion", "commit"],
                    &["projectId"],
                )?;
                text(&target["taskId"], 200, true)?;
                text(&target["taskVersion"], 200, true)?;
                hash(&target["commit"], &[40, 64])?;
            } else {
                shape(target, &["kind", "runId"], &["projectId"])?;
            }
            if let Some(project) = target.get("projectId") {
                key(project)?;
            }
            key(&target["runId"])?;
        }
        Some("release") => {
            shape(target, &["kind", "assetId", "version"], &["digest"])?;
            key(&target["assetId"])?;
            release_version(&target["version"])?;
            if let Some(digest) = target.get("digest") {
                hash(digest, &[64])?;
            }
        }
        Some("share") => {
            shape(target, &["kind", "shareId"], &[])?;
            key(&target["shareId"])?;
        }
        _ => return Err(INVALID),
    }
    Ok(())
}

fn revision(value: &Value) -> Result<u64> {
    write::revision(value).filter(|r| *r > 0).ok_or(INVALID)
}

fn validate_mutation(route: &Route, input: &mut Value) -> Result<String> {
    let operation = match route {
        Route::Create | Route::Update(_) => {
            let operation = if let Route::Update(id) = route {
                checked_key(id)?;
                shape(
                    input,
                    &["requestId", "expectedRevision", "title"],
                    &["description"],
                )?;
                format!("update:{id}")
            } else {
                shape(input, &["requestId", "title"], &["description"])?;
                "create".into()
            };
            let title = input["title"]
                .as_str()
                .ok_or(INVALID)?
                .trim_matches(whitespace);
            if title.is_empty() || title.encode_utf16().count() > 120 {
                return Err(INVALID);
            }
            input["title"] = title.to_owned().into();
            if let Some(description) = input.get("description") {
                text(description, 2_000, false)?;
            } else {
                input["description"] = "".into();
            }
            operation
        }
        Route::Remove(id) => {
            checked_key(id)?;
            shape(input, &["requestId", "expectedRevision"], &[])?;
            format!("remove:{id}")
        }
        Route::SaveItem(id) => {
            checked_key(id)?;
            shape(
                input,
                &["requestId", "expectedRevision", "target"],
                &["note"],
            )?;
            validate_target(&input["target"])?;
            format!("save-item:{id}")
        }
        Route::EditItem(id, item, remove) => {
            checked_key(id)?;
            shape(input, &["requestId", "expectedRevision"], &["note"])?;
            let verb = if *remove { "remove" } else { "edit" };
            format!("{verb}-item:{id}:{item}")
        }
        Route::Follow(id) => {
            checked_key(id)?;
            shape(
                input,
                &["requestId", "following"],
                &["version", "readVersion"],
            )?;
            input["following"].as_bool().ok_or(INVALID)?;
            for field in ["version", "readVersion"] {
                if let Some(value) = input.get(field) {
                    release_version(value)?;
                }
            }
            format!("follow:{id}")
        }
        _ => unreachable!("only mutation routes reach input validation"),
    };
    key(&input["requestId"])?;
    if let Some(value) = input.get("expectedRevision") {
        input["expectedRevision"] = revision(value)?.into();
    }
    if let Some(note) = input.get("note") {
        text(note, 4_000, false)?;
    }
    Ok(operation)
}

fn collection<'a>(state: &'a State, id: &str) -> Result<&'a Value> {
    checked_key(id)?;
    state
        .collections
        .iter()
        .find(|c| c["id"] == id)
        .ok_or(MISSING)
}

fn check_revision(collection: &Value, input: &Value) -> Result<u64> {
    let expected = revision(&input["expectedRevision"])?;
    if collection["revision"].as_u64() != Some(expected) {
        return Err(REVISED);
    }
    Ok(expected)
}

fn apply(
    viewer: &Viewer,
    state: &mut State,
    route: &Route,
    input: &Value,
) -> Result<Option<String>> {
    let id = match route {
        Route::Create => {
            let suffix = digest(&format!("{}\0{}", viewer.owner, key(&input["requestId"])?));
            let id = format!("collection_{}", &suffix[..32]);
            let now = write::now();
            state.collections.push(json!({
                "id":id,"title":input["title"],"description":input["description"],"revision":1,
                "createdAt":now,"updatedAt":now,"items":[],
            }));
            return Ok(Some(id));
        }
        Route::Follow(id) => {
            follow(viewer, state, id, input)?;
            return Ok(None);
        }
        Route::Update(id) | Route::Remove(id) | Route::SaveItem(id) | Route::EditItem(id, ..) => id,
        _ => unreachable!("only mutation routes reach apply"),
    };
    let position = state
        .collections
        .iter()
        .position(|c| c["id"] == id.as_str())
        .ok_or(MISSING)?;
    let collection = &mut state.collections[position];
    let revision = check_revision(collection, input)?;
    let now = write::now();
    match route {
        Route::Update(_) => {
            collection["title"] = input["title"].clone();
            collection["description"] = input["description"].clone();
        }
        Route::Remove(_) => {
            state.collections.remove(position);
            return Ok(None);
        }
        Route::SaveItem(_) => {
            let target = resolve(viewer, &input["target"])?["target"].take();
            let identity = bookmark_identity(&target);
            let items = write::list_mut(collection, "items")?;
            if let Some(item) = items
                .iter_mut()
                .find(|item| bookmark_identity(&item["target"]) == identity)
            {
                if let Some(note) = input.get("note") {
                    item["note"] = note.clone();
                }
                item["updatedAt"] = now.clone().into();
            } else {
                items.push(json!({
                    "id":format!("bookmark_{}", &digest(&identity)[..32]),
                    "target":target,"note":input["note"].as_str().unwrap_or(""),
                    "createdAt":now,"updatedAt":now,
                }));
            }
        }
        Route::EditItem(_, id, remove) => {
            let items = write::list_mut(collection, "items")?;
            let index = items
                .iter()
                .position(|item| item["id"] == id.as_str())
                .ok_or(ITEM_MISSING)?;
            if *remove {
                items.remove(index);
            } else {
                items[index]["note"] = input["note"].as_str().unwrap_or("").into();
                items[index]["updatedAt"] = now.clone().into();
            }
        }
        _ => unreachable!(),
    }
    collection["revision"] = (revision + 1).into();
    collection["updatedAt"] = now.into();
    Ok(Some(id.clone()))
}

fn bookmark_identity(target: &Value) -> String {
    if target["kind"] == "release" {
        return canonical_json(
            &json!({"kind":"release","assetId":target["assetId"],"version":target["version"]}),
        );
    }
    canonical_json(target)
}

fn view(viewer: &Viewer, collection: &Value) -> Result<Value> {
    let mut result = collection.clone();
    for item in write::list_mut(&mut result, "items")? {
        match resolve(viewer, &item["target"]) {
            Ok(Value::Object(fields)) => {
                item.as_object_mut().ok_or(INVALID)?.extend(fields);
                item["available"] = true.into();
            }
            Err(ReadError::Http(403 | 404 | 409, _)) => item["available"] = false.into(),
            Err(error) => return Err(error),
            _ => unreachable!(),
        }
    }
    Ok(result)
}

fn href(page: &str, params: &[(&str, &str)]) -> String {
    let mut query = Serializer::new(String::new());
    query.extend_pairs(params.iter().copied());
    format!("{page}?{}", query.finish())
}

fn resolve(viewer: &Viewer, target: &Value) -> Result<Value> {
    match target["kind"].as_str() {
        Some("share") => {
            let id = key(&target["shareId"])?;
            let reading = shared_proofs::read(viewer, id)?;
            Ok(json!({
                "target":target,"title":reading["share"]["title"],"href":href("share.html", &[("reading", id)]),
            }))
        }
        Some("release") => {
            let id = key(&target["assetId"])?;
            let version = release_version(&target["version"])?;
            let release = reads::detail_release(viewer.root, id, version, viewer.owner)?;
            if target
                .get("digest")
                .is_some_and(|pinned| pinned != &release["digest"])
            {
                return Err(ReadError::Http(409, "收藏的成果摘要与固定版本不一致。"));
            }
            let mut pinned = target.clone();
            pinned["digest"] = release["digest"].clone();
            Ok(json!({
                "target":pinned,"title":release["name"],"assetType":release["type"],
                "href":href("library.html", &[("entry", id), ("version", version)]),
            }))
        }
        Some("theorem") => {
            let id = key(&target["projectId"])?;
            let project = Project::read(viewer, id)?;
            let mut query = vec![("id", id)];
            if let Some(version) = target["statementVersionId"].as_str() {
                if !rows(&project.0["versions"])
                    .iter()
                    .any(|row| row["id"] == version)
                {
                    return Err(ReadError::Http(404, "收藏的陈述版本不可访问。"));
                }
                query.push(("version", version));
            }
            Ok(
                json!({"target":target,"title":project.0["project"]["title"],"href":href("theorems.html", &query)}),
            )
        }
        Some("run" | "task") => resolve_run(viewer, target),
        _ => Err(INVALID),
    }
}

fn resolve_run(viewer: &Viewer, target: &Value) -> Result<Value> {
    let id = key(&target["runId"])?;
    let project_id = target.get("projectId").map(key).transpose()?;
    let mut query = Vec::new();
    let mut statement_version = None;
    let mut run_owner = viewer.owner.to_owned();
    let mut member = false;
    let page = if let Some(project_id) = project_id {
        let project = Project::read(viewer, project_id)?;
        member = project.access(viewer).member;
        let binding = rows(&project.0["bindings"])
            .iter()
            .find(|binding| binding["runId"] == id)
            .ok_or(BINDING_MISSING)?;
        let owner = binding["runOwner"].as_str().ok_or(BINDING_MISSING)?;
        if viewer.owner != owner && !member && binding["exposure"] != "public" {
            return Err(BINDING_MISSING);
        }
        run_owner = owner.to_owned();
        statement_version = binding["statementVersionId"].as_str().map(str::to_owned);
        query.push(("id", project_id));
        "theorems.html"
    } else {
        "./"
    };
    let run =
        run_list::read_owned(viewer.root, &run_owner, id)?.ok_or(if project_id.is_some() {
            BINDING_MISSING
        } else {
            ReadError::Http(404, "运行不存在或不属于你。")
        })?;
    query.push(("run", id));
    if let Some(version) = &statement_version {
        query.push(("version", version));
    }
    let title = if target["kind"] == "run" {
        run["title"].clone()
    } else {
        if project_id.is_some() && run_owner != viewer.owner && !member {
            return Err(ReadError::Http(404, "公开研究结果不提供中间任务版本。"));
        }
        let directory = viewer
            .root
            .join("owners")
            .join(digest(&run_owner))
            .join("runs")
            .join(id);
        let (frames, _, _) = record_file::page(&directory.join("observations"), 0, usize::MAX)?;
        let frames = run_observations::hydrate(&directory, frames)?;
        let task = text(&target["taskId"], 200, true)?;
        let version = text(&target["taskVersion"], 200, true)?;
        let commit = hash(&target["commit"], &[40, 64])?;
        if !frames
            .iter()
            .flat_map(|frame| rows(&frame["sources"]))
            .any(|source| {
                source["taskId"] == task
                    && source["taskVersion"] == version
                    && source["commit"] == commit
            })
        {
            return Err(ReadError::Http(404, "这个精确任务版本的源码不可访问。"));
        }
        query.extend([("task", task), ("taskVersion", version), ("commit", commit)]);
        frames
            .iter()
            .flat_map(|frame| {
                rows(&frame["inspection"]["tasks"])
                    .iter()
                    .chain(rows(&frame["history"]))
            })
            .find(|row| row["id"] == task && row["version"] == version)
            .and_then(|row| row["theorem"].as_str())
            .unwrap_or(task)
            .into()
    };
    Ok(json!({"target":target,"title":title,"href":href(page, &query)}))
}

fn prepare(viewer: &Viewer, state: &State, id: &str, input: &Value) -> Result<Value> {
    shape(
        input,
        &["expectedRevision", "itemIds"],
        &["requestId", "environment"],
    )?;
    if let Some(request) = input.get("requestId") {
        key(request)?;
    }
    let ids = rows(&input["itemIds"]);
    if !(1..=32).contains(&ids.len()) || ids.iter().any(|value| key(value).is_err()) {
        return Err(INVALID);
    }
    let mut environment = match input.get("environment") {
        Some(value) => Some(
            value
                .as_str()
                .filter(|s| matches!(*s, "standard" | "mathlib"))
                .ok_or(INVALID)?
                .to_owned(),
        ),
        None => None,
    };
    let collection = collection(state, id)?;
    check_revision(collection, input)?;
    let mut seen = HashSet::new();
    let mut refs = Vec::new();
    for item_id in ids
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| seen.insert(*id))
    {
        let item = rows(&collection["items"])
            .iter()
            .find(|item| item["id"] == item_id)
            .ok_or(ITEM_MISSING)?;
        if item["target"]["kind"] != "release" {
            return Err(MATH_ONLY);
        }
        let reference = resolve(viewer, &item["target"])?["target"].take();
        let asset_id = key(&reference["assetId"])?;
        let version = release_version(&reference["version"])?;
        let release = reads::detail_release(viewer.root, asset_id, version, viewer.owner)?;
        if release["type"] != "mathematics" {
            return Err(MATH_ONLY);
        }
        if environment.is_none() {
            environment = release["mathematics"]["environment"]
                .as_str()
                .map(str::to_owned);
        }
        refs.push(json!({"assetId":asset_id,"version":version,"digest":release["digest"]}));
    }
    let configuration = research_assets::freeze(
        viewer.root,
        viewer.owner,
        &json!({"libraries":refs}),
        environment.as_deref().ok_or(INVALID)?,
        false,
    )?;
    Ok(json!({"refs":refs,"configuration":configuration}))
}

fn asset_view(viewer: &Viewer, id: &str) -> Result<Value> {
    reads::view(viewer.root, &reads::stored(viewer.root, id)?, viewer.owner)
}

fn follow(viewer: &Viewer, state: &mut State, id: &str, input: &Value) -> Result<()> {
    if input["following"] != true {
        state.follows.retain(|row| row["assetId"] != id);
        return Ok(());
    }
    let asset = asset_view(viewer, id)?;
    let version = input["version"]
        .as_str()
        .or_else(|| asset["release"]["version"].as_str())
        .ok_or(ReadError::Http(409, "成果尚无可关注的发布版本。"))?;
    reads::detail_release(viewer.root, id, version, viewer.owner)?;
    let index = match state.follows.iter().position(|row| row["assetId"] == id) {
        Some(index) => index,
        None => {
            let releases = rows(&asset["releases"]);
            let count = releases
                .iter()
                .position(|row| row["version"] == version)
                .map_or(0, |index| index + 1);
            let seen: Vec<_> = releases
                .iter()
                .take(count)
                .map(|row| &row["digest"])
                .collect();
            state
                .follows
                .push(json!({"assetId":id,"baseline":version,"seen":seen}));
            state.follows.len() - 1
        }
    };
    if let Some(read_version) = input["readVersion"].as_str() {
        let release = reads::detail_release(viewer.root, id, read_version, viewer.owner)?;
        let seen = write::list_mut(&mut state.follows[index], "seen")?;
        if !seen.contains(&release["digest"]) {
            seen.push(release["digest"].clone());
        }
    }
    Ok(())
}

fn follows_view(viewer: &Viewer, state: &State) -> Result<Value> {
    let mut items = Vec::new();
    let mut updates = Vec::new();
    for follow in &state.follows {
        let id = key(&follow["assetId"])?;
        let asset = match asset_view(viewer, id) {
            Ok(asset) => asset,
            Err(ReadError::Http(403 | 404, _)) => {
                items.push(json!({"assetId":id,"available":false}));
                continue;
            }
            Err(error) => return Err(error),
        };
        items.push(json!({"assetId":id,"available":true,"title":asset["name"],"version":follow["baseline"]}));
        for info in rows(&asset["releases"]).iter().filter(|info| {
            info["withdrawn"] != true && !rows(&follow["seen"]).contains(&info["digest"])
        }) {
            let release = match reads::detail_release(
                viewer.root,
                id,
                release_version(&info["version"])?,
                viewer.owner,
            ) {
                Ok(release) => release,
                Err(ReadError::Http(403 | 404, _)) => {
                    items.push(json!({"assetId":id,"available":false}));
                    break;
                }
                Err(error) => return Err(error),
            };
            let mut update = json!({
                "assetId":id,"title":release["name"],"fromVersion":follow["baseline"],"toVersion":release["version"],
                "digest":release["digest"],"createdAt":release["createdAt"],
            });
            if let Some(notes) = release.get("releaseNotes") {
                update["releaseNotes"] = notes.clone();
            }
            updates.push(update);
        }
    }
    updates.sort_by(|a, b| b["createdAt"].as_str().cmp(&a["createdAt"].as_str()));
    Ok(json!({"items":items,"updates":updates}))
}
