//! Read the packaged team catalog and the current owner's saved module plans.
use crate::{ErrBox, ReadError, Resp, api_json, identity::run_list::Access, module_plans};
use regex::Regex;
use serde_json::{Value, json};
use std::{fs, io, path::Path, sync::LazyLock};

static DOMAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\| (D[0-9]{3}) \| \[([^\]]+)\]\(domain-experts/[a-z-]+\.md#[a-z0-9-]+\) \| ([^|]+) \| `([^`]+)` \|$").unwrap()
});
static ROLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\| (.+?) \(`([a-z-]+)`\) \| [^|\n]* \|(?: ([^|\n]+) \|)?$").unwrap()
});
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[([^\]]+)\]\([a-z-]+\.md#[a-z-]+\)$").unwrap());

fn text(path: &Path) -> Result<String, ReadError> {
    match fs::read_to_string(path) {
        Ok(value) => Ok(value),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn team_profiles() -> Result<Value, ReadError> {
    let source = Path::new("skills/theoremos-research/references");
    let domains = text(&source.join("domain-experts.md"))?;
    let roles = text(&source.join("team-roles.md"))?;
    let mut profiles = domains
        .lines()
        .filter_map(|line| DOMAIN.captures(line))
        .map(|entry| {
            json!({"id":&entry[1],"name":entry[3].trim(),"nameZh":&entry[2],"alias":&entry[4],"kind":"domain"})
        })
        .collect::<Vec<_>>();
    for entry in roles.lines().filter_map(|line| ROLE.captures(line)) {
        let id = &entry[2];
        if id == "lead" {
            continue;
        }
        let name = match LINK.captures(&entry[1]) {
            Some(link) => link.get(1).unwrap().as_str(),
            None if roles.lines().any(|line| {
                line.strip_prefix("### ")
                    .and_then(|heading| heading.strip_prefix(&entry[1]))
                    .is_some_and(|suffix| suffix.starts_with(" — "))
            }) =>
            {
                &entry[1]
            }
            None => continue,
        };
        let mut result = json!({"id":id,"name":name,"kind":"work"});
        if let Some(name) = entry
            .get(3)
            .map(|m| m.as_str().trim())
            .filter(|s| !s.is_empty())
        {
            result["nameZh"] = name.into();
        }
        profiles.push(result);
    }
    if profiles.is_empty() {
        return Err(ReadError::Http(503, "原生团队的角色目录不可用。"));
    }
    Ok(json!({"profiles":profiles}))
}

pub fn route(path: &str) -> bool {
    matches!(
        path,
        "/api/team-profiles" | "/api/module-plans" | "/api/module-registry" | "/api/modules"
    )
}

pub fn response(data: &Path, access: Access, path: &str, accept: &str) -> Result<Resp, ErrBox> {
    let reply = match path {
        "/api/team-profiles" => team_profiles(),
        "/api/module-plans" => module_plans::list(data, &access.owner),
        _ => Ok(module_plans::registry()),
    };
    let mut response = api_json(reply, accept)?;
    response
        .headers_mut()
        .insert("x-theoremos-owner", access.owner.parse()?);
    if let Some(cookie) = access.cookie {
        response.headers_mut().insert("set-cookie", cookie.parse()?);
    }
    Ok(response)
}
