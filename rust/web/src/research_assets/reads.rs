use super::{INVALID, MISSING, ReadError, Result, Value, json, read_record, segment, trim};
use std::{cmp::Ordering, fs, io::ErrorKind, path::Path};
use url::Url;

pub(super) const ASSET_MISSING: ReadError = ReadError::Http(404, "研究资产不存在或不可访问。");

pub(crate) fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(crate) fn names(dir: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut names = Vec::new();
    for entry in entries {
        if let Ok(name) = entry?.file_name().into_string() {
            names.push(name);
        }
    }
    names.sort_unstable();
    Ok(names)
}

pub(crate) fn stored(data: &Path, id: &str) -> Result<Value> {
    if !segment(id, false) {
        return Err(INVALID);
    }
    read_record(&data.join("research/assets").join(id).join("asset.json"))?
        .filter(|asset| asset["id"] == id)
        .ok_or(ASSET_MISSING)
}

pub(crate) fn stored_release(data: &Path, id: &str, version: &str) -> Result<Value> {
    if !segment(id, false) || !segment(version, true) {
        return Err(INVALID);
    }
    read_record(
        &data
            .join("research/assets")
            .join(id)
            .join("releases")
            .join(format!("{version}.json")),
    )?
    .filter(|release| release["assetId"] == id && release["version"] == version)
    .ok_or(MISSING)
}

fn withdrawn(asset: &Value, release: &Value) -> bool {
    rows(&asset["withdrawn"]).contains(&release["version"])
}

fn visible(asset: &Value, release: &Value, viewer: &str) -> bool {
    asset["owner"] == viewer || (release["visibility"] == "public" && !withdrawn(asset, release))
}

pub(crate) fn detail_release(data: &Path, id: &str, version: &str, viewer: &str) -> Result<Value> {
    let asset = stored(data, id)?;
    let release = stored_release(data, id, version)?;
    if !rows(&asset["versions"]).iter().any(|row| row == version)
        || !visible(&asset, &release, viewer)
    {
        return Err(MISSING);
    }
    Ok(release)
}

fn timestamp(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

// Version numbers published in the same millisecond are ordered numerically by the old workbench.
fn version_order(left: &str, right: &str) -> Ordering {
    let mut left = left.as_bytes();
    let mut right = right.as_bytes();
    let mut casing = Ordering::Equal;
    loop {
        let (Some((&a, after_a)), Some((&b, after_b))) = (left.split_first(), right.split_first())
        else {
            return left.len().cmp(&right.len()).then(casing);
        };
        if a.is_ascii_digit() && b.is_ascii_digit() {
            let (a, after_a) = digit_prefix(left);
            let (b, after_b) = digit_prefix(right);
            let order = a.len().cmp(&b.len()).then_with(|| a.cmp(b));
            if order != Ordering::Equal {
                return order;
            }
            left = after_a;
            right = after_b;
            continue;
        }
        let rank = |c: u8| match c {
            b'_' => 0,
            b'-' => 1,
            b'.' => 2,
            _ => c.to_ascii_lowercase(),
        };
        let order = rank(a).cmp(&rank(b));
        if order != Ordering::Equal {
            return order;
        }
        if casing == Ordering::Equal {
            casing = a.is_ascii_uppercase().cmp(&b.is_ascii_uppercase());
        }
        left = after_a;
        right = after_b;
    }
}

fn digit_prefix(bytes: &[u8]) -> (&[u8], &[u8]) {
    let end = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let start = bytes[..end]
        .iter()
        .take_while(|byte| **byte == b'0')
        .count();
    (&bytes[start..end], &bytes[end..])
}

fn releases(data: &Path, asset: &Value, viewer: &str) -> Result<Vec<Value>> {
    let id = super::text(&asset["id"])?;
    let mut releases = Vec::new();
    for version in rows(&asset["versions"]) {
        let release = stored_release(data, id, super::text(version)?)?;
        if visible(asset, &release, viewer) {
            releases.push(release);
        }
    }
    releases.sort_by(|a, b| {
        a["createdAt"]
            .as_str()
            .cmp(&b["createdAt"].as_str())
            .then_with(|| {
                version_order(
                    a["version"].as_str().unwrap_or_default(),
                    b["version"].as_str().unwrap_or_default(),
                )
            })
    });
    Ok(releases)
}

pub(crate) fn view(data: &Path, asset: &Value, viewer: &str) -> Result<Value> {
    let own = asset["owner"] == viewer;
    let releases = releases(data, asset, viewer)?;
    let latest = releases.iter().rfind(|release| !withdrawn(asset, release));
    let shown = if own {
        asset
    } else {
        latest.ok_or(ASSET_MISSING)?
    };
    let mut item = json!({
        "id":asset["id"], "type":asset["type"], "authorId":asset["authorId"],
        "name":shown["name"], "description":shown["description"], "area":shown["area"],
        "visibility":shown["visibility"], "revision":if own { asset["revision"].clone() } else { 0.into() },
        "editable":own,
        "createdAt":if own { &asset["createdAt"] } else { &releases[0]["createdAt"] },
        "updatedAt":if own { &asset["updatedAt"] } else { &shown["createdAt"] },
        "releases":releases.iter().map(|release| json!({
            "version":release["version"], "digest":release["digest"], "createdAt":release["createdAt"],
            "license":release["license"], "visibility":release["visibility"], "withdrawn":withdrawn(asset, release)
        })).collect::<Vec<_>>(),
    });
    if own {
        item["draft"] = asset["draft"].clone();
    }
    if let Some(latest) = latest {
        item["release"] = latest.clone();
    }
    if let Some(source) = asset.get("derivedFrom") {
        item["derivedFrom"] = source.clone();
    }
    Ok(item)
}

pub(crate) fn list(data: &Path, viewer: &str, url: &Url) -> Result<Value> {
    let param = |name| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    };
    let kind = param("type");
    let environment = param("environment");
    if kind
        .as_deref()
        .is_some_and(|v| !matches!(v, "mathematics" | "agent" | "skill"))
        || environment
            .as_deref()
            .is_some_and(|v| !matches!(v, "standard" | "mathlib"))
    {
        return Err(INVALID);
    }
    let author = param("author");
    let area = param("area");
    let mine = param("mine").is_some();
    let query = param("q")
        .or_else(|| param("query"))
        .map(|q| trim(&q).to_lowercase());
    let mut items = Vec::new();
    for id in names(&data.join("research/assets"))? {
        if !segment(&id, false) {
            continue;
        }
        let asset = match stored(data, &id) {
            Err(ReadError::Http(404, _)) => continue,
            result => result?,
        };
        if kind.as_deref().is_some_and(|kind| asset["type"] != kind)
            || author
                .as_deref()
                .is_some_and(|author| !author.is_empty() && asset["authorId"] != author)
            || (mine && asset["owner"] != viewer)
        {
            continue;
        }
        let mut item = match view(data, &asset, viewer) {
            Err(ReadError::Http(404, _)) => continue,
            result => result?,
        };
        if let Some(environment) = environment
            .as_deref()
            .filter(|_| asset["type"] == "mathematics")
        {
            let Some(release) = releases(data, &asset, viewer)?
                .into_iter()
                .rev()
                .find(|release| {
                    !withdrawn(&asset, release)
                        && release["mathematics"]["environment"] == environment
                })
            else {
                continue;
            };
            for key in ["name", "description", "area", "visibility"] {
                item[key] = release[key].clone();
            }
            item["updatedAt"] = release["createdAt"].clone();
            item["release"] = release;
        }
        if area
            .as_deref()
            .is_some_and(|area| !area.is_empty() && item["area"] != area)
        {
            continue;
        }
        if let Some(query) = query.as_ref().filter(|query| !query.is_empty()) {
            let haystack = ["name", "description", "area"]
                .iter()
                .map(|key| item[key].as_str().unwrap_or_default())
                .chain(
                    rows(&item["release"]["mathematics"]["declarations"])
                        .iter()
                        .flat_map(|row| {
                            [
                                row["name"].as_str().unwrap_or_default(),
                                row["type"].as_str().unwrap_or_default(),
                            ]
                        }),
                )
                .collect::<Vec<_>>()
                .join(" ");
            if !haystack.to_lowercase().contains(query) {
                continue;
            }
        }
        items.push(item);
    }
    items.sort_by_cached_key(|item| std::cmp::Reverse(timestamp(item, "updatedAt")));
    Ok(json!({ "items": items }))
}
