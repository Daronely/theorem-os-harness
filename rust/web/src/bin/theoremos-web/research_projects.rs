//! Research project records shared with the original workbench.
mod annotations;
mod brief;
mod budget;
pub(super) mod candidate_check;
mod candidate_review;
mod candidate_scope;
mod candidate_submit;
mod changes;
mod cleanup;
mod collaboration_writes;
mod collections;
mod discussion;
mod feedback_observation;
mod history;
mod inbox;
mod invitations;
mod journey;
mod journey_evidence;
mod library_discovery;
mod library_proposal;
mod library_trials;
mod notifications;
mod overview;
mod participants;
mod people;
mod personal_drafts;
mod personal_problems;
mod plan_approval;
mod release_compare;
mod reviews;
mod run_evidence;
mod search;
mod shared_proofs;
mod usage;
mod view;
mod work_continuation;
mod work_impact;
mod write;

use crate::{
    App, ErrBox, ReadError, Resp, api_json,
    community_account::writable,
    field,
    identity::{Reply, RequestScope, digest, record},
    read_json,
};
use hyper::{Request, body::Incoming};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use url::Url;
use view::{Project, Viewer};

const MISSING: ReadError = ReadError::Http(404, "研究不存在。");
const INVALID: ReadError = ReadError::Http(400, "研究资料格式无效。");
const RETIRED_COORDINATION: ReadError = ReadError::Http(
    409,
    "旧协作任务请使用对应的历史版本继续。新建多人研究使用 Codex 原生团队。",
);

pub(super) enum Route {
    Session,
    People,
    Feed,
    Profile(String, bool),
    SaveProfile,
    Notifications,
    ReadNotifications,
    Follow(String, String),
    Inbox,
    Overview,
    Usage,
    Search,
    Brief(String),
    Budget(String, budget::Route),
    Problem(String),
    PersonalProblems { write: bool },
    PersonalDrafts(Option<String>),
    LibraryDiscovery,
    LibraryTrial(library_trials::Route),
    SavePersonalDraft,
    UpdatePersonalDraft(String),
    JourneyEvidence(String, journey_evidence::Route),
    UnreadChanges(String),
    MarkChangesRead(String),
    StartProject(String),
    SaveStage(String),
    ReferenceStage(String, String),
    Knowledge(String),
    History(String),
    InboxReadAll,
    InboxMark(String),
    PrivateAnnotations(String),
    SavePrivateAnnotation(String, Option<String>),
    ProjectAnnotations(String, String),
    SaveProjectAnnotation(String, String, Option<String>),
    ReviewFeedback(String, String),
    SubmitFeedback(String),
    ProjectPlanApproval(String, String),
    DecideFeedback(String, String),
    ReadFeedback(String, Option<String>),
    CandidateReview(String, String),
    CommentOnReview(String, String),
    RetiredCoordination,
    Collections(collections::Route),
    SharedProofs(shared_proofs::Route),
    Invitations(invitations::Route),
    CollaborationWrite(String, collaboration_writes::Route),
    CompareRelease(String),
    List,
    Detail(String),
    Activity(String),
    Collaboration(String),
    RunEvidence(String, String, run_evidence::Route),
    WorkImpact(String, String),
    ContinueWork(String),
    PrepareLibraryProposal(String, String),
    Mutate(Mutation),
}

pub(super) enum Mutation {
    Create,
    Update(String),
    Version {
        project: String,
        preserve_source: bool,
    },
    Bind(String),
    Member(String, String),
    Assignment(String),
    AttachLibraryProposal(String, String),
}

impl Route {
    fn writes(&self) -> bool {
        match self {
            Self::SaveProfile
            | Self::StartProject(_)
            | Self::SaveStage(_)
            | Self::ReferenceStage(..)
            | Self::ReadNotifications
            | Self::Follow(..)
            | Self::InboxReadAll
            | Self::InboxMark(_)
            | Self::SavePrivateAnnotation(..)
            | Self::SaveProjectAnnotation(..)
            | Self::SubmitFeedback(_)
            | Self::ProjectPlanApproval(..)
            | Self::ContinueWork(_)
            | Self::ReviewFeedback(..)
            | Self::DecideFeedback(..)
            | Self::CommentOnReview(..)
            | Self::SavePersonalDraft
            | Self::UpdatePersonalDraft(_)
            | Self::MarkChangesRead(_)
            | Self::RetiredCoordination
            | Self::CollaborationWrite(..)
            | Self::Mutate(_) => true,
            Self::Budget(_, route) => route.writes(),
            Self::LibraryTrial(route) => route.writes(),
            Self::Collections(route) => route.writes(),
            Self::SharedProofs(route) => route.writes(),
            Self::Invitations(route) => route.writes(),
            Self::PersonalProblems { write } => *write,
            _ => false,
        }
    }
}

pub(super) fn forget_owner(data: &Path, owner: &str) -> Result<(), ReadError> {
    cleanup::forget_owner(data, owner)
}

pub(super) fn validate_library_proposal_origin(
    data: &Path,
    owner: &str,
    origin: &Value,
) -> Result<(), ReadError> {
    library_proposal::validate_origin(data, owner, origin)
}

pub(super) fn route(method: &str, path: &str) -> Option<Route> {
    let path = path.trim_end_matches('/');
    if let Some((run, route)) = budget::route(method, path) {
        return Some(Route::Budget(run, route));
    }
    if let Some(route) = collections::route(method, path) {
        return Some(Route::Collections(route));
    }
    if let Some(route) = shared_proofs::route(method, path) {
        return Some(Route::SharedProofs(route));
    }
    if let Some(route) = invitations::route(method, path) {
        return Some(Route::Invitations(route));
    }
    if let Some((project, route)) = collaboration_writes::route(method, path) {
        return Some(Route::CollaborationWrite(project, route));
    }
    if let Some(tail) = path.strip_prefix("/api/research/") {
        let parts: Vec<_> = tail.split('/').collect();
        if let Some(route) = library_trials::route(method, &parts) {
            return Some(Route::LibraryTrial(route));
        }
        match (method, parts.as_slice()) {
            ("GET", ["library-discovery"]) => return Some(Route::LibraryDiscovery),
            ("GET", ["personal", "drafts"]) => return Some(Route::PersonalDrafts(None)),
            ("GET", ["personal", "drafts", id]) => {
                return Some(Route::PersonalDrafts(Some((*id).into())));
            }
            ("POST", ["personal", "drafts"]) => return Some(Route::SavePersonalDraft),
            ("PATCH", ["personal", "drafts", id]) => {
                return Some(Route::UpdatePersonalDraft((*id).into()));
            }
            ("GET" | "PUT", ["personal", "problems"]) => {
                return Some(Route::PersonalProblems {
                    write: method == "PUT",
                });
            }
            ("GET", ["workspace", "problem", run, "journey"]) => {
                return Some(Route::JourneyEvidence(
                    (*run).into(),
                    journey_evidence::Route::Overview,
                ));
            }
            ("GET", ["workspace", "problem", run, "journey", evidence]) => {
                let evidence = match *evidence {
                    "source" => journey_evidence::Route::Source,
                    "check" => journey_evidence::Route::Check,
                    "evolution" => journey_evidence::Route::Evolution,
                    "record" => journey_evidence::Route::Record,
                    _ => return None,
                };
                return Some(Route::JourneyEvidence((*run).into(), evidence));
            }
            ("GET", ["workspace", "problem", run, "changes"]) => {
                return Some(Route::UnreadChanges((*run).into()));
            }
            ("POST", ["workspace", "problem", run, "changes", "read"]) => {
                return Some(Route::MarkChangesRead((*run).into()));
            }
            ("POST", ["workspace", "problem", run, "project"]) if !run.is_empty() => {
                return Some(Route::StartProject((*run).into()));
            }
            ("POST", ["workspace", "problem", run, "stages"]) if !run.is_empty() => {
                return Some(Route::SaveStage((*run).into()));
            }
            ("POST", ["workspace", "problem", run, "stages", stage, "reference"]) => {
                return Some(Route::ReferenceStage((*run).into(), (*stage).into()));
            }
            ("GET", ["collaboration", "inbox"]) => return Some(Route::Inbox),
            ("POST", ["collaboration", "inbox", "read-all"]) => return Some(Route::InboxReadAll),
            ("POST", ["collaboration", "inbox", item]) => {
                return Some(Route::InboxMark((*item).into()));
            }
            ("GET", ["runs", run, "annotations"]) => {
                return Some(Route::PrivateAnnotations((*run).into()));
            }
            ("POST", ["runs", run, "annotations"]) => {
                return Some(Route::SavePrivateAnnotation((*run).into(), None));
            }
            ("POST", ["runs", run, "annotations", item]) => {
                return Some(Route::SavePrivateAnnotation(
                    (*run).into(),
                    Some((*item).into()),
                ));
            }
            ("POST", ["theorems", project, "runs", run, "plan-approval"]) => {
                return Some(Route::ProjectPlanApproval((*project).into(), (*run).into()));
            }
            ("POST", ["theorems", _, "runs", _, "guidance" | "edits"])
            | ("POST", ["theorems", _, "feedback", _, "candidate-delivery"]) => {
                return Some(Route::RetiredCoordination);
            }
            ("GET", ["theorems", project, "runs", run, "annotations"]) => {
                return Some(Route::ProjectAnnotations((*project).into(), (*run).into()));
            }
            ("GET", ["theorems", project, "runs", run, "work-impact"]) => {
                return Some(Route::WorkImpact((*project).into(), (*run).into()));
            }
            ("GET", ["theorems", project, "runs", run, tail @ ..]) => {
                return run_evidence::Route::parse(tail)
                    .map(|route| Route::RunEvidence((*project).into(), (*run).into(), route));
            }
            ("POST", ["theorems", project, "runs", run, "annotations"]) => {
                return Some(Route::SaveProjectAnnotation(
                    (*project).into(),
                    (*run).into(),
                    None,
                ));
            }
            ("POST", ["theorems", project, "runs", run, "annotations", item]) => {
                return Some(Route::SaveProjectAnnotation(
                    (*project).into(),
                    (*run).into(),
                    Some((*item).into()),
                ));
            }
            ("POST", ["theorems", project, "feedback", feedback, "review"]) => {
                return Some(Route::ReviewFeedback((*project).into(), (*feedback).into()));
            }
            ("POST", ["theorems", project, "feedback", feedback, "decision"]) => {
                return Some(Route::DecideFeedback((*project).into(), (*feedback).into()));
            }
            ("GET", ["theorems", project, "feedback"]) => {
                return Some(Route::ReadFeedback((*project).into(), None));
            }
            ("POST", ["theorems", project, "feedback"]) => {
                return Some(Route::SubmitFeedback((*project).into()));
            }
            ("POST", ["theorems", project, "work-continuations"]) => {
                return Some(Route::ContinueWork((*project).into()));
            }
            ("GET", ["theorems", project, "feedback", feedback]) => {
                return Some(Route::ReadFeedback(
                    (*project).into(),
                    Some((*feedback).into()),
                ));
            }
            (
                "GET",
                [
                    "theorems",
                    project,
                    "feedback",
                    feedback,
                    "candidate-review",
                ],
            ) => {
                return Some(Route::CandidateReview(
                    (*project).into(),
                    (*feedback).into(),
                ));
            }
            ("POST", ["theorems", project, "feedback", feedback, "review-comments"]) => {
                return Some(Route::CommentOnReview(
                    (*project).into(),
                    (*feedback).into(),
                ));
            }
            _ => {}
        }
    }
    if method == "PUT" && path == "/api/research/profile" {
        return Some(Route::SaveProfile);
    }
    if method == "POST" && path == "/api/research/notifications/read" {
        return Some(Route::ReadNotifications);
    }
    if matches!(method, "POST" | "DELETE")
        && let Some((kind, target)) = path
            .strip_prefix("/api/research/follows/")
            .and_then(|tail| tail.split_once('/'))
        && matches!(kind, "person" | "theorem")
        && !target.contains('/')
    {
        return Some(Route::Follow(kind.into(), target.into()));
    }
    if method == "GET" {
        if path == "/api/research/notifications" {
            return Some(Route::Notifications);
        }
        if let Some(id) = path
            .strip_prefix("/api/research/library/")
            .and_then(|tail| tail.strip_suffix("/compare"))
            .filter(|id| !id.contains('/'))
        {
            return Some(Route::CompareRelease(id.into()));
        }
        if path == "/api/research/session" {
            return Some(Route::Session);
        }
        if path == "/api/research/overview" {
            return Some(Route::Overview);
        }
        if path == "/api/research/workspace/usage" {
            return Some(Route::Usage);
        }
        if path == "/api/research/workspace/search" {
            return Some(Route::Search);
        }
        for (prefix, constructor) in [
            (
                "/api/research/workspace/brief/",
                Route::Brief as fn(String) -> Route,
            ),
            ("/api/research/workspace/problem/", Route::Problem),
        ] {
            if let Some(id) = path
                .strip_prefix(prefix)
                .filter(|id| !id.is_empty() && !id.contains('/'))
            {
                return Some(constructor(id.into()));
            }
        }
        if let Some(id) = path
            .strip_prefix("/api/research/workspace/knowledge/")
            .filter(|id| !id.is_empty() && !id.contains('/'))
        {
            return Some(Route::Knowledge(id.into()));
        }
        if let Some(id) = path
            .strip_prefix("/api/research/workspace/history/")
            .filter(|id| !id.is_empty() && !id.contains('/'))
        {
            return Some(Route::History(id.into()));
        }
        if path == "/api/research/people" {
            return Some(Route::People);
        }
        if path == "/api/research/feed" {
            return Some(Route::Feed);
        }
        if let Some(tail) = path.strip_prefix("/api/research/people/") {
            return match tail.split_once('/') {
                None => Some(Route::Profile(tail.into(), false)),
                Some((id, "activity")) => Some(Route::Profile(id.into(), true)),
                _ => None,
            };
        }
    }
    let tail = path.strip_prefix("/api/research/theorems")?;
    if tail.is_empty() {
        return match method {
            "GET" => Some(Route::List),
            "POST" => Some(Route::Mutate(Mutation::Create)),
            _ => None,
        };
    }
    let tail = tail.strip_prefix('/')?;
    if let [project, "library-proposals", feedback, action] =
        tail.split('/').collect::<Vec<_>>().as_slice()
        && id(project)
        && id(feedback)
    {
        return match (method, *action) {
            ("GET", "prepare") => Some(Route::PrepareLibraryProposal(
                (*project).into(),
                (*feedback).into(),
            )),
            ("POST", "attempts") => Some(Route::Mutate(Mutation::AttachLibraryProposal(
                (*project).into(),
                (*feedback).into(),
            ))),
            _ => None,
        };
    }
    match (method, tail.split_once('/')) {
        ("GET", None) => Some(Route::Detail(tail.into())),
        ("GET", Some((id, "activity"))) => Some(Route::Activity(id.into())),
        ("GET", Some((id, "collaboration"))) => Some(Route::Collaboration(id.into())),
        ("PATCH", None) => Some(Route::Mutate(Mutation::Update(tail.into()))),
        ("POST", Some((id, "versions"))) => Some(Route::Mutate(Mutation::Version {
            project: id.into(),
            preserve_source: false,
        })),
        ("POST", Some((id, "runs"))) => Some(Route::Mutate(Mutation::Bind(id.into()))),
        ("POST", Some((id, "assignments"))) => Some(Route::Mutate(Mutation::Assignment(id.into()))),
        ("PUT", Some((id, tail))) => {
            let researcher = tail.strip_prefix("members/")?;
            Some(Route::Mutate(Mutation::Member(
                id.into(),
                researcher.into(),
            )))
        }
        _ => None,
    }
}

pub(super) fn researcher_id(owner: &str) -> String {
    format!(
        "researcher-{}",
        &digest(&format!("theoremos.research:{owner}"))[..32]
    )
}

fn id(text: &str) -> bool {
    (1..=128).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(super) struct AssetBinding {
    pub project_id: String,
    pub owner: String,
    pub binding: Value,
    pub member: bool,
    pub run: Value,
}

pub(super) fn asset_bindings(
    data: &Path,
    viewer: &str,
    run_filter: Option<&str>,
    members_only: bool,
) -> Result<Vec<AssetBinding>, ReadError> {
    let viewer = Viewer::new(data, viewer)?;
    let mut results = Vec::new();
    for (project, access) in view::visible_projects(&viewer)? {
        let Some(project_id) = project.0["project"]["id"].as_str() else {
            continue;
        };
        if members_only && !access.member {
            continue;
        }
        for binding in rows(&project.0["bindings"]) {
            let (Some(run_id), Some(owner)) =
                (binding["runId"].as_str(), binding["runOwner"].as_str())
            else {
                continue;
            };
            if run_filter.is_some_and(|id| id != run_id)
                || (!access.member && owner != viewer.owner && binding["exposure"] != "public")
            {
                continue;
            }
            if let Some(run) = crate::run_list::read_owned(data, owner, run_id)? {
                results.push(AssetBinding {
                    project_id: project_id.to_owned(),
                    binding: binding.clone(),
                    owner: owner.to_owned(),
                    member: access.member,
                    run,
                });
            }
        }
    }
    Ok(results)
}

fn person(root: &Path, id_value: &str) -> Result<Option<Value>, ReadError> {
    if !id(id_value) {
        return Err(INVALID);
    }
    record(
        &root
            .join("research/people")
            .join(format!("{id_value}.json")),
    )
}

fn project_file(root: &Path, id_value: &str) -> Result<PathBuf, ReadError> {
    if !id(id_value) {
        return Err(INVALID);
    }
    Ok(root
        .join("research/projects")
        .join(format!("{id_value}.json")))
}

fn run(root: &Path, owner: &str, id_value: &str) -> Result<Option<Value>, ReadError> {
    if !id(id_value) {
        return Ok(None);
    }
    match crate::proof_explanations::owned_run(root, &digest(owner), id_value) {
        Ok(stored) => Ok(Some(stored)),
        Err(ReadError::Http(404, _)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn observation(
    root: &Path,
    owner: &str,
    run_id: &str,
    sequence: u64,
) -> Result<Option<Value>, ReadError> {
    record(
        &root
            .join("owners")
            .join(digest(owner))
            .join("runs")
            .join(run_id)
            .join("observations")
            .join(format!("{sequence}.json")),
    )
}

fn current_observation(
    root: &Path,
    owner: &str,
    run_id: &str,
    stored: &Value,
) -> Result<Value, ReadError> {
    if let Some(sequence) = stored["observationSequence"].as_u64()
        && let Some(current) = observation(root, owner, run_id, sequence)?
    {
        return Ok(current);
    }
    Ok(stored["run"]["observation"].clone())
}

pub(super) async fn handle(
    app: &Arc<App>,
    mut req: Request<Incoming>,
    url: Url,
    route: Route,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let read = !route.writes();
    let scope = if read {
        RequestScope::ResearchRead
    } else {
        RequestScope::ResearchWrite
    };
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let state = app.clone();
    let cookie = cookies.clone();
    let admission = tokio::task::spawn_blocking(move || {
        let mut sessions = state.sessions.lock().unwrap();
        match sessions.begin_request(&state.data, &cookie, &csrf, state.secure, scope) {
            Ok((reply, session)) if reply.status == 200 => {
                let owner = sessions
                    .proof_owner(&session)
                    .ok_or(ReadError::Http(401, "请先登录。"))?;
                Ok((reply, Some((session, owner))))
            }
            Ok((mut reply, _)) if read && reply.status == 401 => {
                reply.status = 200;
                Ok((reply, None))
            }
            Err(ReadError::Http(401, _)) if read => Ok((
                Reply {
                    status: 200,
                    body: Value::Null,
                    owner: None,
                    cookies: vec![],
                    worker_image: None,
                },
                None,
            )),
            Ok((reply, _)) => Ok((reply, None)),
            Err(error) => Err(error),
        }
    })
    .await?;
    let (reply, identity) = match admission {
        Ok(result) => result,
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let input = if matches!(route, Route::RetiredCoordination) {
        return api_json(Err(RETIRED_COORDINATION), accept);
    } else if read {
        None
    } else {
        match read_json(&mut req).await {
            Ok(value) => Some(value),
            Err(error) => return api_json(Err(error), accept),
        }
    };
    if let Route::LibraryTrial(library_trials::Route::Check(id)) = &route {
        let Some((session, owner)) = identity else {
            return api_json(Err(ReadError::Http(401, "请先登录。")), accept);
        };
        let authorize = || {
            let mut sessions = app.sessions.lock().unwrap();
            if !sessions.admission_current(
                &app.data,
                &cookies,
                &session,
                chrono::Utc::now().timestamp_millis(),
            )? {
                return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
            }
            if !writable(&app.data)? {
                return Err(ReadError::Http(503, "服务暂不接收研究修改，请稍后重试。"));
            }
            Ok(sessions)
        };
        let result = library_trials::check(app, &owner, id, input.unwrap(), authorize)
            .await
            .map(|draft| (200, json!({"item":draft})));
        return finish(app, reply, result, accept).await;
    }
    let approval = match &route {
        Route::ProjectPlanApproval(project, run) => Some((project.clone(), Some(run.clone()))),
        Route::SubmitFeedback(project)
            if input
                .as_ref()
                .is_some_and(|input| input["kind"] == "plan-approval") =>
        {
            Some((project.clone(), None))
        }
        _ => None,
    };
    if let Some((project, run)) = approval {
        let Some((session, owner)) = identity else {
            return api_json(Err(ReadError::Http(401, "请先登录。")), accept);
        };
        let result = plan_approval::handle(
            app.clone(),
            cookies,
            session,
            owner,
            project,
            run,
            input.unwrap(),
        )
        .await;
        return finish(app, reply, result, accept).await;
    }
    let candidate = match &route {
        Route::SubmitFeedback(project) => Some((project.clone(), "item")),
        Route::ContinueWork(project) => Some((project.clone(), "feedback")),
        _ => None,
    }
    .zip(identity.as_ref().map(|(_, owner)| owner.clone()));
    let state = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        if !read {
            let (session, owner) = identity.ok_or(ReadError::Http(401, "请先登录。"))?;
            let mut sessions = state.sessions.lock().unwrap();
            if !sessions.admission_current(
                &state.data,
                &cookies,
                &session,
                chrono::Utc::now().timestamp_millis(),
            )? {
                return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
            }
            if !writable(&state.data)? {
                return Err(ReadError::Http(503, "服务暂不接收研究修改，请稍后重试。"));
            }
            let viewer = Viewer::new(&state.data, &owner)?;
            let input = input.expect("mutation request body");
            match route {
                Route::LibraryTrial(route) => {
                    library_trials::handle(&viewer, &url, route, input, &state.candidate_checks)
                }
                Route::Budget(run, route) => {
                    budget::handle(&viewer, &state.conversations, &url, &run, route, input)
                }
                Route::PersonalProblems { .. } => {
                    personal_problems::handle(&viewer, &state.conversations, &url, Some(input))
                }
                Route::SavePersonalDraft => {
                    let source_limit = state.limits["sourceBytes"].as_u64().unwrap() as usize;
                    let item = personal_drafts::save(&viewer, input, source_limit)?;
                    Ok((201, json!({"item":item})))
                }
                Route::UpdatePersonalDraft(id) => {
                    let item = personal_drafts::update(&viewer, &id, input)?;
                    Ok((200, json!({"item":item})))
                }
                Route::MarkChangesRead(run) => {
                    let item = changes::mark(&viewer, &state.conversations, &url, &run, &input)?;
                    Ok((200, json!({"item":item})))
                }
                Route::StartProject(run) => write::start_from_run(&viewer, &run, &input),
                Route::SaveStage(id) => {
                    let item = brief::save_stage(&viewer, &state.conversations, &url, &id, input)?;
                    Ok((201, json!({"item":item})))
                }
                Route::ReferenceStage(run, stage) => {
                    brief::reference_stage(&viewer, &state.conversations, url, &run, &stage, input)
                }
                Route::SaveProfile => {
                    let item = people::save_profile(&viewer, input)?;
                    Ok((200, json!({"item":item})))
                }
                Route::ReadNotifications => Ok((
                    200,
                    json!({"item":notifications::mark_read(&viewer, input)?}),
                )),
                Route::Follow(kind, target) => Ok((
                    200,
                    json!({"item":notifications::follow(&viewer, &kind, &target, input)?}),
                )),
                Route::InboxReadAll => Ok((200, inbox::read_all(&viewer, input)?)),
                Route::InboxMark(item) => Ok((200, inbox::mark(&viewer, &item, input)?)),
                Route::SavePrivateAnnotation(run, item) => {
                    if let Some(item) = item {
                        Ok((200, json!({"item":annotations::update(&viewer, &run, &item, input)?})))
                    } else {
                        Ok((201, json!({"item":annotations::create(&viewer, &run, input)?})))
                    }
                }
                Route::SaveProjectAnnotation(project, run, item) => {
                    if let Some(item) = item {
                        Ok((200, json!({"item":annotations::update_project(&viewer, &project, &run, &item, input)?})))
                    } else {
                        Ok((201, json!({"item":annotations::create_project(&viewer, &project, &run, input)?})))
                    }
                }
                Route::CollaborationWrite(project, operation) => {
                    collaboration_writes::handle(&viewer, &project, operation, input)
                }
                Route::ReviewFeedback(project, feedback) => {
                    let item = reviews::review_feedback(&viewer, &project, &feedback, input)?;
                    Ok((200, json!({"item":item})))
                }
                Route::SubmitFeedback(project) => {
                    let item = match input["kind"].as_str() {
                        Some("discussion") => discussion::submit(&viewer, &project, input)?,
                        Some("proof-submission") => candidate_submit::submit(&viewer, &project, &input)?,
                        Some("guidance" | "plan-edit" | "route-control") => return Err(RETIRED_COORDINATION),
                        _ => return Err(INVALID),
                    };
                    Ok((201, json!({"item":item})))
                }
                Route::ContinueWork(project) => {
                    let body = work_continuation::apply(&viewer, &project, input)?;
                    Ok((200, body))
                }
                Route::DecideFeedback(project, feedback) => {
                    let item = reviews::decide_feedback(&viewer, &project, &feedback, input)?;
                    Ok((200, json!({"item":item})))
                }
                Route::CommentOnReview(project, feedback) => {
                    let item = reviews::add_comment(&viewer, &project, &feedback, input)?;
                    Ok((200, json!({"item":item})))
                }
                Route::Collections(route) => collections::handle(&viewer, route, input),
                Route::SharedProofs(route) => shared_proofs::handle(&viewer, &url, route, input),
                Route::Invitations(route) => invitations::handle(&viewer, route, input),
                Route::Mutate(Mutation::AttachLibraryProposal(project, feedback)) => {
                    let item = library_proposal::attach(&viewer, &project, &feedback, input)?;
                    Ok((200, json!({"item":item})))
                }
                Route::Mutate(operation) => write::apply(&viewer, operation, input),
                _ => unreachable!("write route"),
            }
        } else {
            let owner = identity.as_ref().map_or("public", |(_, owner)| owner);
            let viewer = Viewer::new(&state.data, owner)?;
            let body = match route {
                Route::Session => {
                    if identity.is_none() {
                        json!({"authenticated":false,"researcherId":null,"profile":null})
                    } else {
                        let profile = people::profile(&viewer, &viewer.researcher)?;
                        json!({"authenticated":true,"researcherId":viewer.researcher,"profile":profile})
                    }
                }
                Route::People => {
                    let locale = state.sessions.lock().unwrap().locale().to_owned();
                    people::directory(&viewer, &url, &locale)?
                }
                Route::Feed => people::feed(&viewer, &url)?,
                Route::Notifications => notifications::list(&viewer, &url)?,
                Route::Inbox => inbox::list(&viewer)?,
                Route::Overview => overview::read(&viewer)?,
                Route::Usage => usage::read(&viewer, &state.conversations)?,
                Route::Search => search::read(&viewer, &state.conversations, &url)?,
                Route::Brief(id) => json!({"item":brief::read(&viewer, &state.conversations, &url, &id, false)?}),
                Route::Budget(run, route) => {
                    return budget::handle(&viewer, &state.conversations, &url, &run, route, Value::Null);
                }
                Route::Problem(id) => json!({"item":brief::read(&viewer, &state.conversations, &url, &id, true)?}),
                Route::PersonalProblems { .. } => {
                    return personal_problems::handle(&viewer, &state.conversations, &url, None);
                }
                Route::JourneyEvidence(run, route) => {
                    json!({"item":journey_evidence::read(&viewer, &state.conversations, &url, &run, route)?})
                }
                Route::UnreadChanges(run) => {
                    let (session, _) = identity.as_ref().ok_or(ReadError::Http(401, "请先登录。"))?;
                    let mut sessions = state.sessions.lock().unwrap();
                    if !sessions.admission_current(
                        &state.data, &cookies, session, chrono::Utc::now().timestamp_millis(),
                    )? {
                        return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
                    }
                    json!({"item":changes::get(&viewer, &state.conversations, &url, &run)?})
                }
                Route::PersonalDrafts(id) => {
                    personal_drafts::read(&viewer, &url, id.as_deref())?
                }
                Route::Knowledge(id) => json!({
                    "item":crate::knowledge_reads::workspace_record(viewer.root, viewer.owner, &id)?,
                }),
                Route::LibraryDiscovery => json!({"item":library_discovery::read(&viewer, &url)?}),
                Route::LibraryTrial(route) => {
                    return library_trials::handle(&viewer, &url, route, Value::Null, &state.candidate_checks);
                }
                Route::History(id) => json!({"item":history::read(&viewer, &id)?}),
                Route::PrivateAnnotations(run) => annotations::list(&viewer, &run, &url)?,
                Route::ProjectAnnotations(project, run) => annotations::list_project(&viewer, &project, &run, &url)?,
                Route::Collections(route) => return collections::handle(&viewer, route, Value::Null),
                Route::SharedProofs(route) => {
                    return shared_proofs::handle(&viewer, &url, route, Value::Null);
                }
                Route::Invitations(route) => return invitations::handle(&viewer, route, Value::Null),
                Route::CompareRelease(id) => json!({"item":release_compare::compare(&viewer, &id, &url)?}),
                Route::Profile(id, activity) => {
                    let item = people::profile(&viewer, &id)?;
                    if activity {
                        json!({"items":item["contributions"]})
                    } else {
                        json!({"item":item})
                    }
                }
                Route::Detail(id) => {
                    let _guard = state.sessions.lock().unwrap();
                    json!({"item":run_evidence::project_detail(&viewer, &id)?})
                }
                Route::ReadFeedback(project, feedback) => {
                    let _guard = state.sessions.lock().unwrap();
                    let mut detail = run_evidence::project_detail(&viewer, &project)?;
                    if let Some(id) = feedback {
                        let item = crate::run_reads::by_id(&detail["feedback"], &id)
                            .ok_or(ReadError::Http(404, "反馈不存在。"))?;
                        json!({"item":item})
                    } else {
                        json!({"items":detail["feedback"].take()})
                    }
                }
                Route::CandidateReview(project, feedback) => {
                    json!({"item":candidate_review::read(&viewer, &project, &feedback)?})
                }
                Route::Activity(id) => Project::read(&viewer, &id)?.activity(&viewer, &url)?,
                Route::Collaboration(id) => {
                    let project = Project::read(&viewer, &id)?;
                    json!({"item":participants::collaboration(&project, &viewer, &id)?})
                }
                Route::RunEvidence(project, run, route) => {
                    let _guard = state.sessions.lock().unwrap();
                    run_evidence::read(&viewer, &url, &project, &run, route)?
                }
                Route::WorkImpact(project, run) => {
                    work_impact::read(&viewer, &url, &project, &run, true)?
                }
                Route::PrepareLibraryProposal(project, feedback) => {
                    json!({"item":library_proposal::prepare(&viewer, &project, &feedback)?})
                }
                Route::List => view::list(&viewer, &url)?,
                _ => unreachable!("read route"),
            };
            Ok((200, body))
        }
    })
    .await?;
    let result = match (result, candidate) {
        (Ok((status, mut body)), Some(((project, key), owner)))
            if body[key]["kind"] == "proof-submission" =>
        {
            let id = body[key]["id"]
                .as_str()
                .ok_or("candidate feedback id missing")?
                .to_owned();
            candidate_check::finish(app.clone(), owner, project, id)
                .await
                .map(|feedback| {
                    body[key] = feedback;
                    (status, body)
                })
        }
        (result, _) => result,
    };
    finish(app, reply, result, accept).await
}

async fn finish(
    app: &App,
    mut reply: Reply,
    result: Result<(u16, Value), ReadError>,
    accept: &str,
) -> Result<Resp, ErrBox> {
    match result {
        Ok((status, body)) => {
            reply.status = status;
            reply.body = body;
        }
        Err(ReadError::Http(status, message)) => {
            reply.status = status as u16;
            reply.body = json!({"error":message});
        }
        Err(error) => return api_json(Err(error), accept),
    }
    app.finish_reply(reply, accept).await
}
