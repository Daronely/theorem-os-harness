use super::{
    ReadError, digest, id, person, record, researcher_id, rows,
    view::{Pagination, Viewer, query_param, visible_projects},
    write,
};
use crate::{
    record_file,
    research_assets::{reads::names, segment},
};
use icu_collator::Collator;
use icu_locale_core::Locale;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use theoremos_lean::{configuration::canonical_json, declarations::whitespace};
use url::Url;

const MISSING: ReadError = ReadError::Http(404, "数学家资料不存在。");
type Result<T> = std::result::Result<T, ReadError>;

struct ProjectProjection {
    summary: Value,
    contributions: Vec<Value>,
}

fn project_projections(viewer: &Viewer) -> Result<Vec<ProjectProjection>> {
    let mut projects = visible_projects(viewer)?;
    // Profiles retain the file order used by the original workbench.
    projects
        .sort_by(|(a, _), (b, _)| string(&a.0["project"]["id"]).cmp(string(&b.0["project"]["id"])));
    projects
        .into_iter()
        .map(|(project, access)| {
            let summary = project.summary(viewer, &access)?.0;
            let mut detail = project.detail(viewer)?;
            let contributions = detail["contributions"]
                .as_array_mut()
                .map(std::mem::take)
                .unwrap_or_default();
            Ok(ProjectProjection {
                summary,
                contributions,
            })
        })
        .collect()
}

fn research(
    projects: &[ProjectProjection],
    researcher: &str,
    published: Vec<Value>,
) -> (Vec<Value>, Vec<Value>) {
    let mut summaries = Vec::new();
    let mut contributions = Vec::new();
    for project in projects {
        let from_person = project
            .contributions
            .iter()
            .filter(|row| row["author"]["id"] == researcher);
        let contributed = from_person
            .clone()
            .any(|row| row["projectId"] == project.summary["id"]);
        if contributed
            || project.summary["owner"]["id"] == researcher
            || rows(&project.summary["members"])
                .iter()
                .any(|member| member["researcherId"] == researcher)
        {
            summaries.push(project.summary.clone());
        }
        contributions.extend(from_person.cloned());
    }
    contributions.extend(
        published
            .into_iter()
            .map(|mut row| row["contribution"].take()),
    );
    (summaries, contributions)
}

pub(super) fn profile(viewer: &Viewer, researcher: &str) -> Result<Value> {
    let state = person(viewer.root, researcher)?;
    let profile = state
        .as_ref()
        .and_then(|state| state.get("profile"))
        .filter(|profile| profile.is_object());
    if profile.is_none_or(|profile| profile["visibility"] != "public")
        && (viewer.owner == "public" || viewer.researcher != researcher)
    {
        return Err(MISSING);
    }
    let owner = state
        .as_ref()
        .and_then(|state| state["owner"].as_str())
        .unwrap_or(viewer.owner);
    let mut published =
        asset_contributions(viewer, state.as_slice(), Some(&HashSet::from([owner])))?;
    let (projects, contributions) = research(
        &project_projections(viewer)?,
        researcher,
        published.remove(owner).unwrap_or_default(),
    );
    let following = viewer.owner != "public"
        && person(viewer.root, &viewer.researcher)?.is_some_and(|viewer| {
            rows(&viewer["follows"])
                .iter()
                .any(|follow| follow["kind"] == "person" && follow["id"] == researcher)
        });
    let mut profile = profile.cloned().unwrap_or_else(|| {
        json!({
            "id":viewer.researcher,"displayName":"","fields":[],"bio":"","links":[],
            "visibility":"private","revision":0,"createdAt":"","updatedAt":"",
        })
    });
    profile["following"] = following.into();
    profile["projects"] = json!(projects);
    profile["contributions"] = json!(contributions);
    Ok(profile)
}

pub(super) fn save_profile(viewer: &Viewer, input: Value) -> Result<Value> {
    write::validate("profile", &input)?;
    let path = viewer
        .root
        .join("research/people")
        .join(format!("{}.json", viewer.researcher));
    let mut state =
        record(&path)?.unwrap_or_else(|| json!({"owner":viewer.owner,"follows":[],"requests":{}}));
    if state["owner"] != viewer.owner || !state["requests"].is_object() {
        return Err(ReadError::Invalid(
            "invalid researcher record owner or receipts".into(),
        ));
    }
    let request = input["requestId"].as_str().unwrap();
    let key = digest(&format!("{}:{request}", viewer.researcher));
    let request_digest = digest(&canonical_json(&json!({"kind":"profile","input":input})));
    if let Some(previous) = state["requests"].get(&key) {
        if previous["digest"] == request_digest {
            return Ok(state["profile"].clone());
        }
        return Err(ReadError::Http(409, "请求 ID 已用于另一份内容。"));
    }
    let revision = state["profile"]["revision"].as_u64().unwrap_or_default();
    let expected = write::revision(&input["expectedRevision"])
        .ok_or(ReadError::Http(400, "请提供预期版本。"))?;
    if revision != expected {
        return Err(ReadError::Http(409, "资料已经更新，请重新核对当前版本。"));
    }
    let now = write::now();
    let updated = json!({
        "id":viewer.researcher,"displayName":input["displayName"],
        "fields":input.get("fields").cloned().unwrap_or_else(|| json!([])),
        "bio":input["bio"].as_str().unwrap_or(""),
        "links":input.get("links").cloned().unwrap_or_else(|| json!([])),
        "visibility":input["visibility"].as_str().unwrap_or("private"),
        "revision":revision+1,"createdAt":state["profile"]["createdAt"].as_str().unwrap_or(&now),"updatedAt":now,
    });
    state["requests"][key] = json!({"digest":request_digest});
    state["profile"] = updated.clone();
    record_file::write_record(&path, &state)?;
    Ok(updated)
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn normalized(text: &str) -> String {
    text.trim_matches(whitespace).to_lowercase()
}

fn latest(items: &[Value], time: &str, keys: &[&str]) -> Option<Value> {
    let row = items
        .iter()
        .rev()
        .max_by(|a, b| string(&a[time]).cmp(string(&b[time])))?;
    Some(Value::Object(
        keys.iter()
            .filter_map(|key| row.get(*key).map(|value| (key.to_string(), value.clone())))
            .collect(),
    ))
}

pub(super) fn directory(viewer: &Viewer, url: &Url, locale: &str) -> Result<Value> {
    let pagination = Pagination::new(url)?;
    let q = normalized(
        &query_param(url, "q")
            .or_else(|| query_param(url, "query"))
            .unwrap_or_default(),
    );
    let field = normalized(&query_param(url, "field").unwrap_or_default());
    let locale: Locale = locale
        .parse()
        .map_err(|_| ReadError::Invalid("invalid research collation locale".into()))?;
    let collator = Collator::try_new(locale.into(), Default::default())
        .map_err(|error| ReadError::Invalid(error.to_string()))?;
    let people = people(viewer.root)?;
    let mut fields = Vec::new();
    let mut seen_fields = HashSet::new();
    let mut matching = Vec::new();
    for state in &people {
        let profile = &state["profile"];
        if !profile.is_object()
            || (profile["visibility"] != "public" && profile["id"] != viewer.researcher)
        {
            continue;
        }
        let labels: Vec<_> = rows(&profile["fields"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for label in &labels {
            let normalized = normalized(label);
            if !normalized.is_empty() && seen_fields.insert(normalized) {
                fields.push(label.trim_matches(whitespace));
            }
        }
        if (field.is_empty() || labels.iter().any(|label| normalized(label) == field))
            && (q.is_empty()
                || format!(
                    "{} {} {}",
                    string(&profile["displayName"]),
                    string(&profile["bio"]),
                    labels.join(" ")
                )
                .to_lowercase()
                .contains(&q))
        {
            matching.push(state);
        }
    }
    fields.sort_by(|a, b| collator.compare(a, b));
    matching.sort_by(|a, b| {
        collator.compare(
            string(&a["profile"]["displayName"]),
            string(&b["profile"]["displayName"]),
        )
    });
    let total = matching.len();
    let page: Vec<_> = matching
        .into_iter()
        .skip(pagination.offset)
        .take(pagination.limit)
        .collect();
    let mut items = Vec::new();
    if !page.is_empty() {
        let owners = page
            .iter()
            .filter_map(|state| state["owner"].as_str())
            .collect();
        let mut published = asset_contributions(viewer, &people, Some(&owners))?;
        let projects = project_projections(viewer)?;
        for state in page {
            let mut profile = state["profile"].clone();
            let (projects, contributions) = research(
                &projects,
                string(&profile["id"]),
                published
                    .remove(string(&state["owner"]))
                    .unwrap_or_default(),
            );
            let mut counts =
                json!({"projectCount": projects.len(), "contributionCount": contributions.len()});
            if let Some(project) = latest(&projects, "updatedAt", &["id", "title", "updatedAt"]) {
                counts["latestProject"] = project;
            }
            if let Some(contribution) = latest(
                &contributions,
                "createdAt",
                &[
                    "summary",
                    "createdAt",
                    "projectId",
                    "assetId",
                    "assetVersion",
                    "runId",
                ],
            ) {
                counts["latestContribution"] = contribution;
            }
            profile["research"] = counts;
            items.push(profile);
        }
    }
    let mut output = pagination.page(items, total);
    output["fields"] = json!(fields);
    Ok(output)
}

fn people(data: &Path) -> Result<Vec<Value>> {
    let directory = data.join("research/people");
    let mut result = Vec::new();
    for name in names(&directory)? {
        if name.strip_suffix(".json").is_some_and(id)
            && let Some(row) = record(&directory.join(name))?
        {
            result.push(row);
        }
    }
    Ok(result)
}

pub(super) fn feed(viewer: &Viewer, url: &Url) -> Result<Value> {
    let page = Pagination::new(url)?;
    let field = query_param(url, "field").filter(|field| !field.is_empty());
    let state = if viewer.owner == "public" {
        None
    } else {
        person(viewer.root, &viewer.researcher)?
    };
    let follows = state
        .as_ref()
        .map_or(&[][..], |state| rows(&state["follows"]));
    let follows_person = |event: &Value| {
        follows.is_empty()
            || event["actor"]["id"] == viewer.researcher
            || follows
                .iter()
                .any(|follow| follow["kind"] == "person" && follow["id"] == event["actor"]["id"])
    };
    let mut events = Vec::new();
    for (project, access) in visible_projects(viewer)? {
        let project_id = &project.0["project"]["id"];
        if field.as_ref().is_some_and(|field| {
            !rows(&project.0["project"]["fields"])
                .iter()
                .any(|value| value == field)
        }) {
            continue;
        }
        let follows_project = follows
            .iter()
            .any(|follow| follow["kind"] == "theorem" && follow["id"] == *project_id);
        let mut detail = project.detail(viewer)?;
        if let Some(activity) = detail["activity"].as_array_mut() {
            events.extend(
                std::mem::take(activity)
                    .into_iter()
                    .filter(|event| access.member || follows_project || follows_person(event)),
            );
        }
    }
    if field.is_none() {
        let published = asset_contributions(viewer, &people(viewer.root)?, None)?;
        events.extend(
            published
                .into_values()
                .flatten()
                .map(|mut row| row["activity"].take())
                .filter(follows_person),
        );
    }
    events.sort_by(|a, b| {
        string(&b["createdAt"])
            .cmp(string(&a["createdAt"]))
            .then_with(|| string(&b["id"]).cmp(string(&a["id"])))
    });
    let total = events.len();
    Ok(page.page(
        events
            .into_iter()
            .skip(page.offset)
            .take(page.limit)
            .collect(),
        total,
    ))
}

fn matching_release(
    root: &Path,
    viewer: &str,
    asset: &Value,
    owner: &str,
    version: &str,
    row: &Value,
) -> Result<bool> {
    if !segment(version, true)
        || !rows(&asset["versions"])
            .iter()
            .any(|registered| registered == version)
        || rows(&asset["withdrawn"])
            .iter()
            .any(|withdrawn| withdrawn == version)
    {
        return Ok(false);
    }
    let asset_id = string(&asset["id"]);
    let Some(release) = record(
        &root
            .join(asset_id)
            .join("releases")
            .join(format!("{version}.json")),
    )?
    else {
        return Ok(false);
    };
    let author = researcher_id(owner);
    let contribution = &row["contribution"];
    let activity = &row["activity"];
    Ok(release["assetId"] == asset_id
        && release["version"] == version
        && release["authorId"] == author
        && (release["visibility"] == "public"
            || (release["visibility"] == "private" && owner == viewer))
        && row["assetId"] == asset_id
        && row["version"] == version
        && activity["assetId"] == asset_id
        && activity["assetVersion"] == version
        && activity["actor"]["id"] == author
        && contribution["assetId"] == asset_id
        && contribution["assetVersion"] == version
        && contribution["author"]["id"] == author
        && release["digest"].as_str().is_some_and(|digest| {
            let reference = format!("release:{asset_id}:{version}:{digest}");
            rows(&contribution["evidenceRefs"])
                .iter()
                .any(|value| value == &reference)
        }))
}

fn asset_contributions(
    viewer: &Viewer,
    people: &[Value],
    owners: Option<&HashSet<&str>>,
) -> Result<HashMap<String, Vec<Value>>> {
    let root = viewer.root.join("research/assets");
    let mut indexes = std::collections::BTreeMap::new();
    for asset_id in names(&root)?.into_iter().filter(|name| id(name)) {
        if let Some(asset) = record(&root.join(&asset_id).join("asset.json"))?
            .filter(|asset| asset["id"] == asset_id)
        {
            indexes.insert(asset_id, asset);
        }
    }

    let mut result: HashMap<String, Vec<Value>> = HashMap::new();
    let mut seen = HashSet::new();
    for state in people {
        let Some(owner) = state["owner"].as_str() else {
            continue;
        };
        for row in rows(&state["assetContributions"]) {
            let (Some(asset_id), Some(version)) =
                (row["assetId"].as_str(), row["version"].as_str())
            else {
                continue;
            };
            let visible = if let Some(asset) = indexes.get(asset_id) {
                asset["owner"] == owner
                    && matching_release(&root, viewer.owner, asset, owner, version, row)?
            } else {
                // Historical contributions can predate the asset index.
                row["visibility"] == "public" || owner == viewer.owner
            };
            if visible
                && seen.insert((asset_id.to_owned(), version.to_owned()))
                && owners.is_none_or(|owners| owners.contains(owner))
            {
                result
                    .entry(owner.to_owned())
                    .or_default()
                    .push(row.clone());
            }
        }
    }

    let mut current = Vec::new();
    for (asset_id, asset) in &indexes {
        let Some(owner) = asset["owner"]
            .as_str()
            .filter(|owner| owners.is_none_or(|owners| owners.contains(owner)))
        else {
            continue;
        };
        for version in rows(&asset["versions"])
            .iter()
            .filter_map(Value::as_str)
            .filter(|version| segment(version, true))
        {
            let key = (asset_id.clone(), version.to_owned());
            if seen.contains(&key)
                || rows(&asset["withdrawn"])
                    .iter()
                    .any(|withdrawn| withdrawn == version)
            {
                continue;
            }
            let path = root
                .join(asset_id)
                .join("contributions")
                .join(format!("{version}.json"));
            if let Some(row) = record(&path)?
                && matching_release(&root, viewer.owner, asset, owner, version, &row)?
            {
                seen.insert(key);
                current.push((owner, row));
            }
        }
    }
    current.sort_by(|(_, a), (_, b)| {
        string(&a["contribution"]["createdAt"]).cmp(string(&b["contribution"]["createdAt"]))
    });
    for (owner, row) in current {
        result.entry(owner.to_owned()).or_default().push(row);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_file::write_record;

    #[test]
    fn projects_mixed_release_history_for_public_and_owner() {
        let temporary = std::env::var_os("TMPDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                let local = Path::new("/data/lzh/default-storage/tmp");
                if local.is_dir() {
                    local.to_path_buf()
                } else {
                    std::env::temp_dir()
                }
            });
        let temporary = tempfile::tempdir_in(temporary).unwrap();
        let root = temporary.path();
        let owner = "account:foundations";
        let author = researcher_id(owner);
        let asset = root.join("research/assets/foundations");
        let row = |version: &str, contribution_id: &str, digest: &str| {
            json!({
                "assetId":"foundations","version":version,"visibility":"public",
                "contribution":{
                    "id":contribution_id,"assetId":"foundations","assetVersion":version,"author":{"id":author},
                    "summary":version,"createdAt":format!("2026-01-0{}T00:00:00.000Z", &version[1..]),
                    "evidenceRefs":[format!("release:foundations:{version}:{digest}")]
                },
                "activity":{"assetId":"foundations","assetVersion":version,"actor":{"id":author}}
            })
        };
        write_record(
            &root.join("research/people").join(format!("{author}.json")),
            &json!({
                "owner":owner,"profile":{"id":author,"displayName":"Éva","visibility":"public","fields":["Logic","LOGIC"]},
                "assetContributions":[row("v1", "legacy-id", "frozen")]
            }),
        ).unwrap();
        write_record(
            &asset.join("asset.json"),
            &json!({"id":"foundations","owner":owner,"versions":["v1","v2","v3","v4"],"withdrawn":["v3"]}),
        ).unwrap();
        for (version, visibility, digest) in [
            ("v1", "public", "frozen"),
            ("v2", "private", "frozen"),
            ("v3", "public", "frozen"),
            ("v4", "public", "changed"),
            ("v5", "public", "frozen"),
        ] {
            write_record(&asset.join("releases").join(format!("{version}.json")), &json!({
                "assetId":"foundations","version":version,"authorId":author,"visibility":visibility,"digest":digest,
            })).unwrap();
            write_record(
                &asset.join("contributions").join(format!("{version}.json")),
                &row(version, &format!("sidecar-{version}"), "frozen"),
            )
            .unwrap();
        }
        let public = Viewer::new(root, "public").unwrap();
        let own = Viewer::new(root, owner).unwrap();
        let contribution_ids = |viewer: &Viewer| {
            rows(&profile(viewer, &author).unwrap()["contributions"])
                .iter()
                .map(|row| string(&row["id"]).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(contribution_ids(&public), ["legacy-id"]);
        assert_eq!(contribution_ids(&own), ["legacy-id", "sidecar-v2"]);
        let page = directory(
            &public,
            &Url::parse("http://localhost/api/research/people?field=+logic+&limit=1").unwrap(),
            "en-US",
        )
        .unwrap();
        assert_eq!(page["total"], 1);
        assert_eq!(page["fields"], json!(["Logic"]));
        assert_eq!(
            page["items"][0]["research"],
            json!({
                "projectCount":0,"contributionCount":1,
                "latestContribution":{"summary":"v1","createdAt":"2026-01-01T00:00:00.000Z","assetId":"foundations","assetVersion":"v1"}
            })
        );
    }
}
