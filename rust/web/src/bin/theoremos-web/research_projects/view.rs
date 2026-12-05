use super::{
    MISSING, ReadError, Value, id, json, person, project_file, record, researcher_id, rows, run,
};
use std::{fs, io, path::Path};
use url::Url;

pub(super) struct Viewer<'a> {
    pub owner: &'a str,
    pub root: &'a Path,
    pub researcher: String,
    profile: Option<Value>,
}

impl<'a> Viewer<'a> {
    pub fn new(root: &'a Path, owner: &'a str) -> Result<Self, ReadError> {
        let researcher = researcher_id(owner);
        let profile = if owner == "public" {
            None
        } else {
            person(root, &researcher)?
        };
        Ok(Self {
            owner,
            root,
            researcher,
            profile,
        })
    }

    pub fn author(&self) -> Value {
        let name = self
            .profile
            .as_ref()
            .and_then(|person| person["profile"]["displayName"].as_str())
            .unwrap_or("Researcher");
        json!({"id":self.researcher,"displayName":name})
    }

    fn following(&self, project: &Value) -> bool {
        self.profile.as_ref().is_some_and(|person| {
            rows(&person["follows"])
                .iter()
                .any(|follow| follow["kind"] == "theorem" && follow["id"] == project["id"])
        })
    }
}

pub(super) struct Project(pub Value);

pub(super) struct Access {
    pub visible: bool,
    pub manage: bool,
    pub edit: bool,
    pub member: bool,
}

impl Project {
    pub fn raw(viewer: &Viewer, id_value: &str) -> Result<Self, ReadError> {
        Ok(Self(
            record(&project_file(viewer.root, id_value)?)?.ok_or(MISSING)?,
        ))
    }

    pub fn read(viewer: &Viewer, id_value: &str) -> Result<Self, ReadError> {
        let project = Self::raw(viewer, id_value)?;
        if !project.access(viewer).visible {
            return Err(MISSING);
        }
        Ok(project)
    }

    pub fn access(&self, viewer: &Viewer) -> Access {
        let project = &self.0["project"];
        let manage = self.0["owner"] == viewer.owner;
        let role = rows(&project["members"])
            .iter()
            .find(|member| member["researcherId"] == viewer.researcher)
            .and_then(|member| member["role"].as_str());
        let member = manage || role.is_some_and(|role| !role.is_empty());
        Access {
            visible: manage
                || project["visibility"] == "public"
                || (project["visibility"] == "members" && member),
            manage,
            edit: manage || role == Some("collaborator"),
            member,
        }
    }

    pub(super) fn summary(
        &self,
        viewer: &Viewer,
        access: &Access,
    ) -> Result<(Value, Vec<Value>), ReadError> {
        let mut view = self.0["project"].clone();
        let mut members = Vec::new();
        let mut profiles = Vec::new();
        for member in rows(&view["members"]) {
            let Some(id_value) = member["researcherId"].as_str() else {
                continue;
            };
            let mut projected = json!({"researcherId":id_value, "role":member["role"]});
            if let Some(state) = person(viewer.root, id_value)?
                && let Some(profile) = state.get("profile")
            {
                let visible = profile["visibility"] == "public" || id_value == viewer.researcher;
                if visible || access.member {
                    projected["displayName"] = profile["displayName"].clone();
                    projected["profileVisible"] = visible.into();
                }
                if visible {
                    profiles.push(json!({"id":profile["id"],"displayName":profile["displayName"]}));
                }
            }
            members.push(projected);
        }
        view["members"] = json!(members);
        view["following"] = viewer.following(&view).into();
        view["permissions"] = json!({
            "manage":access.manage,"edit":access.edit,"discuss":viewer.owner != "public","member":access.member,
        });
        Ok((view, profiles))
    }

    pub fn detail(&self, viewer: &Viewer) -> Result<Value, ReadError> {
        let access = self.access(viewer);
        let (mut view, profiles) = self.summary(viewer, &access)?;
        let mut bindings = Vec::new();
        for binding in rows(&self.0["bindings"]) {
            let (Some(owner), Some(run_id)) =
                (binding["runOwner"].as_str(), binding["runId"].as_str())
            else {
                continue;
            };
            let own = viewer.owner == owner;
            if !own && !access.member && binding["exposure"] != "public" {
                continue;
            }
            let Some(stored) = run(viewer.root, owner, run_id)? else {
                continue;
            };
            let mut projected = binding.clone();
            projected.as_object_mut().unwrap().remove("runOwner");
            projected["status"] = stored["run"]["status"].clone();
            projected["title"] = stored["run"]["title"].clone();
            let mut permissions = json!({"read":true,"manage":own});
            for grant in ["edit", "guidance", "approve", "proof"] {
                permissions[grant] = (own
                    || (access.member && access.edit && binding["grants"][grant] == true))
                    .into();
            }
            projected["permissions"] = permissions;
            bindings.push((
                projected,
                stored["run"].get("libraryProposalOrigin").cloned(),
            ));
        }
        let feedback = rows(&self.0["feedback"])
            .iter()
            .filter(|feedback| {
                (access.member
                    || feedback["visibility"] == "public"
                    || (viewer.owner != "public"
                        && feedback["kind"] == "discussion"
                        && feedback["authorReadable"] == true
                        && feedback["author"]["id"] == viewer.researcher))
                    && (feedback.get("discussionContext").is_none()
                        || bindings.iter().any(|(binding, _)| {
                            binding["runId"] == feedback["discussionContext"]["runId"]
                        }))
            })
            .collect::<Vec<_>>();
        let feedback_visible = |item: &Value| {
            item.get("feedbackId").is_none()
                || feedback
                    .iter()
                    .any(|feedback| feedback["id"] == item["feedbackId"])
        };
        let public_run_or_member = |item: &Value| {
            item.get("runId").is_none()
                || rows(&self.0["bindings"]).iter().any(|binding| {
                    binding["runId"] == item["runId"]
                        && (access.member || binding["exposure"] == "public")
                })
        };
        let activity = rows(&self.0["activity"])
            .iter()
            .filter(|item| feedback_visible(item) && public_run_or_member(item))
            .collect::<Vec<_>>();
        let contributions = rows(&self.0["contributions"])
            .iter()
            .filter(|item| feedback_visible(item) && public_run_or_member(item))
            .collect::<Vec<_>>();
        let assignments = rows(&self.0["assignments"])
            .iter()
            .filter(|item| {
                feedback_visible(item)
                    && bindings.iter().any(|(binding, _)| {
                        binding["runId"] == item["target"]["runId"]
                            && (access.member || binding["permissions"]["manage"] == true)
                    })
            })
            .collect::<Vec<_>>();
        let runs = bindings
            .into_iter()
            .map(|(mut binding, origin)| {
                if let Some(origin) = origin
                    && origin["projectId"] == view["id"]
                    && (access.member || binding["permissions"]["manage"] == true)
                    && feedback.iter().any(|item| {
                        item["id"] == origin["feedbackId"]
                            && item["payload"]["libraryTrial"]["trial"].get("digest")
                                == origin.get("trialDigest")
                            && origin["trialDigest"].is_string()
                    })
                {
                    binding["libraryProposalOrigin"] = origin;
                }
                binding
            })
            .collect::<Vec<_>>();
        view["versions"] = self.0["versions"].clone();
        view["memberProfiles"] = json!(profiles);
        view["runs"] = json!(runs);
        view["feedback"] = json!(feedback);
        view["activity"] = json!(activity);
        view["assignments"] = json!(assignments);
        view["contributions"] = json!(contributions);
        Ok(view)
    }

    pub fn activity(&self, viewer: &Viewer, url: &Url) -> Result<Value, ReadError> {
        let pagination = Pagination::new(url)?;
        let mut detail = self.detail(viewer)?;
        let activity = detail["activity"].as_array_mut().unwrap();
        activity.retain(|event| {
            event["sequence"]
                .as_u64()
                .is_some_and(|sequence| sequence > pagination.after)
        });
        let total = activity.len();
        let items: Vec<_> = std::mem::take(activity)
            .into_iter()
            .skip(pagination.offset)
            .take(pagination.limit)
            .collect();
        Ok(pagination.page(items, total))
    }
}

pub(super) fn query_param(url: &Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

pub(super) struct Pagination {
    pub(super) offset: usize,
    pub(super) limit: usize,
    after: u64,
}

impl Pagination {
    pub(super) fn new(url: &Url) -> Result<Self, ReadError> {
        let integer = |name, fallback| match query_param(url, name) {
            None => Ok(fallback),
            Some(value)
                if !value.is_empty()
                    && value.len() <= 9
                    && value.bytes().all(|b| b.is_ascii_digit()) =>
            {
                Ok(value.parse::<usize>().unwrap())
            }
            _ => Err(ReadError::Http(400, "分页参数无效。")),
        };
        let offset = integer("offset", 0)?;
        let limit = integer("limit", 25)?;
        let after = integer("after", 0)? as u64;
        if !(1..=100).contains(&limit) {
            return Err(ReadError::Http(400, "分页范围无效。"));
        }
        Ok(Self {
            offset,
            limit,
            after,
        })
    }

    pub(super) fn page(&self, items: Vec<Value>, total: usize) -> Value {
        let mut page = json!({"items":items,"total":total});
        if self.offset + self.limit < total {
            page["nextOffset"] = (self.offset + self.limit).into();
        }
        page
    }
}

pub(super) fn list(viewer: &Viewer, url: &Url) -> Result<Value, ReadError> {
    let pagination = Pagination::new(url)?;
    let get = |name| query_param(url, name);
    let q = get("q")
        .or_else(|| get("query"))
        .unwrap_or_default()
        .to_lowercase();
    let field = get("field").filter(|field| !field.is_empty());
    let author = get("author").filter(|author| !author.is_empty());
    let projects: Vec<_> = visible_projects(viewer)?
        .into_iter()
        .filter(|(project, _)| {
            let value = &project.0["project"];
            field.as_ref().is_none_or(|field| {
                rows(&value["fields"])
                    .iter()
                    .any(|item| item == field.as_str())
            }) && author.as_ref().is_none_or(|author| {
                value["owner"]["id"] == author.as_str()
                    || rows(&value["members"])
                        .iter()
                        .any(|member| member["researcherId"] == author.as_str())
            }) && (q.is_empty()
                || format!(
                    "{} {}",
                    value["title"].as_str().unwrap_or_default(),
                    value["description"].as_str().unwrap_or_default()
                )
                .to_lowercase()
                .contains(&q))
        })
        .collect();
    let total = projects.len();
    let items = projects
        .iter()
        .skip(pagination.offset)
        .take(pagination.limit)
        .map(|(project, access)| project.summary(viewer, access).map(|(value, _)| value))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(pagination.page(items, total))
}

pub(super) fn all_projects(viewer: &Viewer) -> Result<Vec<Project>, ReadError> {
    let directory = viewer.root.join("research/projects");
    let mut projects = Vec::new();
    match fs::read_dir(directory) {
        Ok(entries) => {
            for entry in entries {
                let path = entry?.path();
                if !path.file_stem().and_then(|v| v.to_str()).is_some_and(id)
                    || path.extension().is_none_or(|ext| ext != "json")
                {
                    continue;
                }
                let Some(value) = record(&path)? else {
                    continue;
                };
                projects.push(Project(value));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    projects.sort_by(|a, b| {
        a.0["project"]["id"]
            .as_str()
            .cmp(&b.0["project"]["id"].as_str())
    });
    Ok(projects)
}

pub(super) fn visible_projects(viewer: &Viewer) -> Result<Vec<(Project, Access)>, ReadError> {
    let mut projects = all_projects(viewer)?
        .into_iter()
        .filter_map(|project| {
            let access = project.access(viewer);
            access.visible.then_some((project, access))
        })
        .collect::<Vec<_>>();
    projects.sort_by(|(a, _), (b, _)| {
        b.0["project"]["updatedAt"]
            .as_str()
            .cmp(&a.0["project"]["updatedAt"].as_str())
            .then_with(|| {
                a.0["project"]["id"]
                    .as_str()
                    .cmp(&b.0["project"]["id"].as_str())
            })
    });
    Ok(projects)
}
