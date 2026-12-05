use super::{
    ReadError,
    view::{Viewer, query_param},
};
use crate::research_assets::{reads::detail_release, reads::rows, segment};
use serde_json::{Value, json};
use std::{borrow::Cow, collections::HashMap};
use url::Url;

type Fields<'a> = HashMap<String, Cow<'a, str>>;
const INVALID: ReadError = ReadError::Http(400, "收藏请求格式无效。");

pub(super) fn compare(viewer: &Viewer, id: &str, url: &Url) -> Result<Value, ReadError> {
    let version = |name| {
        query_param(url, name)
            .filter(|version| segment(version, true))
            .ok_or(INVALID)
    };
    if !segment(id, false) {
        return Err(INVALID);
    }
    let from = version("from")?;
    let to = version("to")?;
    let before = detail_release(viewer.root, id, &from, viewer.owner)?;
    let after = detail_release(viewer.root, id, &to, viewer.owner)?;
    if before["type"] != after["type"] {
        return Err(ReadError::Invalid(
            "Release comparison requires the same asset and type.".into(),
        ));
    }
    let old_environment = environment(&before);
    let new_environment = environment(&after);
    let mut environment = json!({"changed":old_environment != new_environment});
    if let Some(value) = old_environment {
        environment["before"] = json!(value);
    }
    if let Some(value) = new_environment {
        environment["after"] = json!(value);
    }
    let mut comparison = json!({
        "assetId":id, "from":from, "to":to, "name":after["name"],
        "declarations":changes(&declarations(&before), &declarations(&after)),
        "dependencies":changes(&dependencies(&before), &dependencies(&after)),
        "content":changes(&content(&before)?, &content(&after)?),
        "environment":environment,
        "metadata":changes(&metadata(&before), &metadata(&after)),
        "usage":usage_changes(&before, &after),
    });
    if let Some(notes) = after.get("releaseNotes") {
        comparison["releaseNotes"] = notes.clone();
    }
    Ok(comparison)
}

fn names<'a, T>(before: &'a HashMap<String, T>, after: &'a HashMap<String, T>) -> Vec<&'a str> {
    let mut names = before
        .keys()
        .chain(after.keys())
        .map(String::as_str)
        .collect::<Vec<_>>();
    // JavaScript's default sort compares UTF-16 code units.
    names.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    names.dedup();
    names
}

fn change(name: &str, before: Option<&str>, after: Option<&str>) -> Option<Value> {
    if before == after {
        return None;
    }
    let kind = match (before, after) {
        (None, _) => "added",
        (_, None) => "removed",
        _ => "changed",
    };
    let mut item = json!({"name":name,"kind":kind});
    if let Some(value) = before {
        item["before"] = value.into();
    }
    if let Some(value) = after {
        item["after"] = value.into();
    }
    Some(item)
}

fn changes(before: &Fields, after: &Fields) -> Vec<Value> {
    names(before, after)
        .into_iter()
        .filter_map(|name| {
            change(
                name,
                before.get(name).map(Cow::as_ref),
                after.get(name).map(Cow::as_ref),
            )
        })
        .collect()
}

fn declarations(release: &Value) -> Fields<'_> {
    rows(&release["mathematics"]["declarations"])
        .iter()
        .filter_map(|item| Some((item["name"].as_str()?.into(), item["type"].as_str()?.into())))
        .collect()
}

fn dependencies(release: &Value) -> Fields<'_> {
    let entries = rows(&release["dependencies"]);
    let mut counts = HashMap::new();
    for id in entries.iter().filter_map(|item| item["assetId"].as_str()) {
        *counts.entry(id).or_insert(0) += 1;
    }
    let mut fields = Fields::new();
    for item in entries {
        if let (Some(id), Some(version)) = (item["assetId"].as_str(), item["version"].as_str()) {
            let key = if counts[id] == 1 {
                id.to_owned()
            } else {
                format!("{id}@{version}")
            };
            let value = item["digest"]
                .as_str()
                .filter(|digest| !digest.is_empty())
                .map_or(Cow::Borrowed(version), |digest| {
                    Cow::Owned(format!("{version}\n{digest}"))
                });
            fields.insert(key, value);
        }
    }
    for item in rows(&release["mathematics"]["pack"]["requires"]) {
        if let (Some(file), Some(digest)) = (item["file"].as_str(), item["digest"].as_str()) {
            fields.insert(format!("module: {file}"), digest.into());
        }
    }
    fields
}

fn environment(release: &Value) -> Option<Cow<'_, str>> {
    let mathematics = &release["mathematics"];
    if mathematics.is_null() {
        release["content"]["environment"]
            .as_str()
            .map(Cow::Borrowed)
    } else {
        Some(Cow::Owned(format!(
            "{}\n{}",
            mathematics["environment"].as_str()?,
            mathematics["environmentDigest"].as_str()?,
        )))
    }
}

fn content(release: &Value) -> Result<Fields<'_>, ReadError> {
    let mathematics = &release["mathematics"];
    if mathematics.is_null() {
        return release["content"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, value)| {
                let text = match value.as_str() {
                    Some(text) => Cow::Borrowed(text),
                    None => Cow::Owned(serde_json::to_string_pretty(value)?),
                };
                Ok((key.clone(), text))
            })
            .collect();
    }
    let modules = rows(&mathematics["pack"]["modules"]);
    let mut counts = HashMap::new();
    for path in modules
        .iter()
        .filter_map(|item| item["origin"]["file"].as_str())
    {
        *counts.entry(path).or_insert(0) += 1;
    }
    Ok(modules
        .iter()
        .filter_map(|item| {
            let path = item["origin"]["file"].as_str()?;
            let key = if counts[path] == 1 {
                path.to_owned()
            } else {
                format!("{path} ({})", item["file"].as_str()?)
            };
            Some((key, Cow::Borrowed(item["source"].as_str()?)))
        })
        .collect())
}

fn metadata(release: &Value) -> Fields<'_> {
    ["name", "description", "area", "license", "visibility"]
        .into_iter()
        .map(|key| (key.to_owned(), release[key].as_str().unwrap_or("").into()))
        .collect()
}

struct Usage<'a> {
    field: &'static str,
    value: &'a str,
    example: Option<&'a Value>,
}

fn usage(release: &Value) -> HashMap<String, Usage<'_>> {
    let mut fields = HashMap::new();
    let usage = &release["mathematics"]["usage"];
    for field in ["conditions", "result"] {
        if let Some(value) = usage[field].as_str().filter(|value| !value.is_empty()) {
            fields.insert(
                field.into(),
                Usage {
                    field,
                    value,
                    example: None,
                },
            );
        }
    }
    for example in rows(&usage["examples"]) {
        let Some(id) = example["id"].as_str() else {
            continue;
        };
        for field in ["title", "declaration", "type", "proof", "argumentNotes"] {
            if let Some(value) = example[field].as_str().filter(|value| !value.is_empty()) {
                fields.insert(
                    format!("examples.{id}.{field}"),
                    Usage {
                        field,
                        value,
                        example: Some(example),
                    },
                );
            }
        }
    }
    fields
}

fn usage_changes(before: &Value, after: &Value) -> Vec<Value> {
    let before = usage(before);
    let after = usage(after);
    names(&before, &after)
        .into_iter()
        .filter_map(|name| {
            let old = before.get(name);
            let new = after.get(name);
            let mut change = change(name, old.map(|row| row.value), new.map(|row| row.value))?;
            let identity = new.or(old).unwrap();
            change["field"] = identity.field.into();
            if let Some(example) = identity.example {
                change["exampleId"] = example["id"].clone();
                if let Some(title) = example.get("title") {
                    change["exampleTitle"] = title.clone();
                }
            }
            Some(change)
        })
        .collect()
}
