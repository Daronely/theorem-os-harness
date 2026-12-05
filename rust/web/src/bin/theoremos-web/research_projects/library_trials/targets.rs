//! Resolve the current task and frozen source used by a Library trial.
use super::super::{
    ReadError, Value, candidate_submit, digest, id, json, rows,
    view::{Project, Viewer, visible_projects},
};
use crate::{research_assets::reads, run_list, run_observations};
use theoremos_lean::declarations::{Mode, scan, scoped_names};

const SIGN_IN: ReadError = ReadError::Http(401, "请先登录后试用数学成果。");
const BAD_INPUT: ReadError = ReadError::Http(400, "成果试用请求格式无效。");
const NO_RUN: ReadError = ReadError::Http(404, "研究不存在或不可访问。");
const NO_TASK: ReadError = ReadError::Http(409, "目标任务已改变，请重新选择当前任务。");
const NO_SOURCE: ReadError = ReadError::Http(409, "当前任务尚未保存可试用的精确源码，请稍后刷新。");
const BAD_DECLARATION: ReadError = ReadError::Http(
    409,
    "任务的精确目标声明不可用；请选择保存了目标定理源码的任务。",
);
const STALE: ReadError = ReadError::Http(
    409,
    "任务版本或源码提交已经改变，请刷新目标并重新准备候选。",
);

pub(super) struct Resolved {
    pub run: Value,
    pub task: Value,
    pub source: Value,
    pub target: Value,
}

fn key(value: &str) -> bool {
    id(value) && value.as_bytes()[0].is_ascii_alphanumeric()
}

pub(super) fn release(
    viewer: &Viewer,
    asset: &str,
    version: &str,
    expected: Option<&str>,
) -> Result<Value, ReadError> {
    if !key(asset) || !crate::research_assets::segment(version, true) {
        return Err(BAD_INPUT);
    }
    let release = reads::detail_release(viewer.root, asset, version, viewer.owner)?;
    if rows(&reads::stored(viewer.root, asset)?["withdrawn"])
        .iter()
        .any(|item| item == version)
    {
        return Err(ReadError::Http(
            409,
            "这个成果版本已经撤回，请选择其他版本。",
        ));
    }
    if release["type"] != "mathematics" || !release["mathematics"].is_object() {
        return Err(ReadError::Http(
            400,
            "只有已发布的数学成果可以在目标中试用。",
        ));
    }
    if expected.is_some_and(|expected| release["digest"] != expected) {
        return Err(ReadError::Http(
            409,
            "成果版本的固定身份已改变，请重新选择。",
        ));
    }
    Ok(release)
}

pub(super) fn resolve_run(
    viewer: &Viewer,
    reference: &Value,
) -> Result<(Value, String), ReadError> {
    if viewer.owner == "public" {
        return Err(SIGN_IN);
    }
    let run_id = reference["runId"]
        .as_str()
        .filter(|id| key(id))
        .ok_or(BAD_INPUT)?;
    if let Some(project) = reference.get("projectId") {
        let id = project.as_str().filter(|id| key(id)).ok_or(BAD_INPUT)?;
        let project = Project::read(viewer, id)?;
        let (binding, run) = candidate_submit::bound(viewer, &project, reference)?;
        let owner = binding["runOwner"].as_str().ok_or(NO_RUN)?;
        return Ok((run, owner.to_owned()));
    }
    let run = run_list::read_owned(viewer.root, viewer.owner, run_id)?.ok_or(NO_RUN)?;
    Ok((run, viewer.owner.to_owned()))
}

fn eligible(task: &Value) -> bool {
    matches!(task["kind"].as_str(), Some("goal" | "lemma"))
}

fn observations(viewer: &Viewer, owner: &str, run_id: &str) -> Result<Vec<Value>, ReadError> {
    let dir = viewer
        .root
        .join("owners")
        .join(digest(owner))
        .join("runs")
        .join(run_id);
    run_observations::observations(&dir, None)
}

fn resolve_target<'a>(
    run: &Value,
    task: &Value,
    frames: &'a [Value],
    project_id: Option<&str>,
    release: &Value,
) -> Result<(Value, &'a Value), ReadError> {
    let task_id = task["id"].as_str().ok_or(NO_TASK)?;
    let version = task["version"].as_str().ok_or(NO_TASK)?;
    let source =
        run_observations::task_source(frames, task_id, Some(version), None).ok_or(NO_SOURCE)?;
    let observation = &run["observation"];
    if source["environmentDigest"]
        != observation["inspection"]["configuration"]["environmentDigest"]
    {
        return Err(ReadError::Http(
            409,
            "任务源码与当前证明环境记录不一致，请刷新目标后重新准备。",
        ));
    }
    let planned = rows(&observation["plan"]["tasks"])
        .iter()
        .find(|item| item["id"] == task_id)
        .unwrap_or(&Value::Null);
    let name = task["theorem"]
        .as_str()
        .or_else(|| planned["theoremName"].as_str())
        .ok_or(BAD_DECLARATION)?;
    let name = name.strip_prefix("_root_.").unwrap_or(name);
    let lean = source["source"].as_str().ok_or(NO_SOURCE)?;
    let declarations = scan(lean, Mode::Named);
    let mut matches = declarations
        .iter()
        .zip(scoped_names(lean, &declarations))
        .filter(|(region, (_, qualified))| {
            qualified == name || (!name.contains('.') && region.name == name)
        });
    let Some((declaration, (_, qualified))) = matches.next() else {
        return Err(BAD_DECLARATION);
    };
    if declaration.kind != "theorem"
        || matches.next().is_some()
        || planned["declaration"] == "definition"
        || planned["proofPath"]
            .as_str()
            .is_some_and(|path| !path.is_empty() && source["file"] != path)
    {
        return Err(BAD_DECLARATION);
    }
    if source["sourceDigest"] != digest(lean) {
        return Err(STALE);
    }
    let mut reference = json!({
        "runId":run["id"],"taskId":task_id,"taskVersion":version,"commit":source["commit"],
        "sourceDigest":source["sourceDigest"],"environmentDigest":source["environmentDigest"],"file":source["file"],
    });
    if let Some(project_id) = project_id {
        reference["projectId"] = project_id.into();
    }
    let compatible = release["mathematics"]["environment"] == run["environment"];
    let mut target = json!({
        "ref":reference,
        "runTitle":run["title"],
        "taskTitle":task["theorem"].as_str().or_else(|| task["objective"].as_str()).unwrap_or_default(),
        "declaration":qualified,
        "type":task["type"].as_str().or_else(|| planned["type"].as_str()).unwrap_or(&declaration.declaration_type),
        "environment":run["environment"],
        "premises":rows(&task["premises"]),
        "compatible":compatible,
    });
    if !compatible {
        target["incompatibility"] = "这个任务与成果使用不同的证明环境。".into();
    }
    Ok((target, source))
}

pub(super) fn exact(
    viewer: &Viewer,
    reference: &Value,
    release: &Value,
) -> Result<Resolved, ReadError> {
    let (run, owner) = resolve_run(viewer, reference)?;
    let task = rows(&run["observation"]["inspection"]["tasks"])
        .iter()
        .find(|task| task["id"] == reference["taskId"] && eligible(task))
        .ok_or(NO_TASK)?
        .clone();
    let frames = observations(viewer, &owner, run["id"].as_str().ok_or(NO_RUN)?)?;
    let (target, source) = resolve_target(
        &run,
        &task,
        &frames,
        reference["projectId"].as_str(),
        release,
    )?;
    if target["ref"] != *reference {
        return Err(STALE);
    }
    if target["compatible"] != true {
        return Err(ReadError::Http(409, "任务与成果的证明环境不一致。"));
    }
    Ok(Resolved {
        run,
        task,
        source: source.clone(),
        target,
    })
}

fn append_targets(
    viewer: &Viewer,
    owner: &str,
    run: &Value,
    project: Option<&Project>,
    release: &Value,
    items: &mut Vec<Value>,
) -> Result<(), ReadError> {
    let run_id = run["id"].as_str().ok_or(NO_RUN)?;
    let tasks = rows(&run["observation"]["inspection"]["tasks"]);
    if !tasks.iter().any(eligible) {
        return Ok(());
    }
    let frames = observations(viewer, owner, run_id)?;
    let project_id = project.and_then(|project| project.0["project"]["id"].as_str());
    for task in tasks.iter().filter(|task| eligible(task)) {
        match resolve_target(run, task, &frames, project_id, release) {
            Ok((mut target, _)) => {
                if let Some(project) = project {
                    target["projectTitle"] = project.0["project"]["title"].clone();
                }
                items.push(target);
            }
            Err(ReadError::Http(403 | 404 | 409, _)) => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub(super) fn targets(viewer: &Viewer, asset: &str, version: &str) -> Result<Value, ReadError> {
    if viewer.owner == "public" {
        return Err(SIGN_IN);
    }
    let release = release(viewer, asset, version, None)?;
    let mut items = Vec::new();
    for run in run_list::read_owned_runs(viewer.root, viewer.owner)? {
        append_targets(viewer, viewer.owner, &run, None, &release, &mut items)?;
    }
    for (project, access) in visible_projects(viewer)? {
        if !access.member {
            continue;
        }
        for binding in rows(&project.0["bindings"]) {
            let Some(owner) = binding["runOwner"].as_str() else {
                continue;
            };
            if owner != viewer.owner && !(access.edit && binding["grants"]["proof"] == true) {
                continue;
            }
            let run_id = binding["runId"].as_str().ok_or(NO_RUN)?;
            if let Some(run) = run_list::read_owned(viewer.root, owner, run_id)? {
                append_targets(viewer, owner, &run, Some(&project), &release, &mut items)?;
            }
        }
    }
    Ok(json!({"items":items}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_file::write_record;

    #[test]
    fn resolves_current_scoped_theorem_under_the_current_project_grant() {
        let dir = tempfile::tempdir().unwrap();
        let owner = "account:writer";
        let member = Viewer::new(dir.path(), "account:member").unwrap();
        let run = dir
            .path()
            .join("owners")
            .join(digest(owner))
            .join("runs/run");
        let environment = digest("standard fixture environment");
        let mut frame = json!({
            "webRunId":"run", "sequence":1, "checks":[],
            "inspection":{
                "configuration":{"environmentDigest":environment},
                "tasks":[{"id":"goal","version":"draft","kind":"goal","theorem":"Research.target","premises":[]}],
            },
            "sources":[{
                "taskId":"goal","taskVersion":"draft","environmentDigest":environment,
                "file":"Main.lean","commit":"1".repeat(40),
                "source":"namespace Research\nlemma target : True := by trivial\nend Research\n",
            }],
        });
        frame["sources"][0]["sourceDigest"] =
            digest(frame["sources"][0]["source"].as_str().unwrap()).into();
        write_record(&run.join("observations/1.json"), &frame).unwrap();
        write_record(
            &run.join("run.json"),
            &json!({"owner":owner,"observationSequence":1,
                "run":{"id":"run","environment":"standard","title":"A Lean task"}}),
        )
        .unwrap();
        let project_path = dir.path().join("research/projects/project.json");
        let mut project = json!({
            "owner":owner,
            "project":{
                "id":"project","title":"Shared trial","visibility":"members",
                "members":[{"researcherId":member.researcher,"role":"collaborator"}],
            },
            "bindings":[{"runId":"run","runOwner":owner,"exposure":"members","grants":{"proof":true}}],
        });
        write_record(&project_path, &project).unwrap();
        let asset = dir.path().join("research/assets/asset");
        let release = json!({
            "assetId":"asset","version":"1","type":"mathematics","visibility":"public",
            "mathematics":{"environment":"standard"},
        });
        write_record(
            &asset.join("asset.json"),
            &json!({"id":"asset","owner":owner,"versions":["1"]}),
        )
        .unwrap();
        write_record(&asset.join("releases/1.json"), &release).unwrap();

        let items = targets(&member, "asset", "1").unwrap();
        let target = &items["items"][0];
        assert_eq!(target["projectTitle"], "Shared trial");
        assert_eq!(target["declaration"], "Research.target");
        let reference = &target["ref"];
        assert_eq!(
            exact(&member, reference, &release).unwrap().source,
            frame["sources"][0]
        );

        frame["sources"][0]["commit"] = "2".repeat(40).into();
        write_record(&run.join("observations/1.json"), &frame).unwrap();
        assert!(matches!(
            exact(&member, reference, &release),
            Err(ReadError::Http(409, _))
        ));

        project["bindings"][0]["grants"]["proof"] = false.into();
        write_record(&project_path, &project).unwrap();
        assert_eq!(targets(&member, "asset", "1").unwrap()["items"], json!([]));
        assert!(matches!(
            resolve_run(&member, reference),
            Err(ReadError::Http(403, _))
        ));
    }
}
