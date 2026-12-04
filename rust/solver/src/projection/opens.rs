//! Resolve each open command at its original location against the visible owned modules.
use super::{
    IDENTIFIER,
    lookup::{Alias, Open},
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};
use theoremos_lean::{declarations::whitespace, header::header};

static SELECTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\S+)\s*\(([^()]*)\)\s*$").unwrap());
static RESTRICTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\S+)\s+(hiding|renaming)\s+(.+)$").unwrap());
static ARROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*(?:→|->)\s*").unwrap());

fn simple(name: &str) -> bool {
    IDENTIFIER.find(name).is_some_and(|m| m.as_str() == name)
}
fn members(text: &str) -> Option<Vec<String>> {
    let words: Vec<_> = text
        .split(whitespace)
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect();
    (!words.is_empty() && words.iter().all(|word| simple(word))).then_some(words)
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OpenCommand {
    pub(super) namespace: String,
    pub(super) command: String,
    pub(super) start_offset: usize,
    pub(super) end_offset: usize,
    pub(super) local: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub(super) file: String,
    pub(super) qualified_name: String,
    pub(super) namespace: String,
    pub(super) opens: Vec<OpenCommand>,
}
#[derive(Serialize)]
pub struct Restricted {
    #[serde(flatten)]
    pub(super) command: OpenCommand,
    pub(super) name: String,
    pub(super) mode: &'static str,
    pub(super) namespaces: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) excluded: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) aliases: Option<Vec<Alias>>,
}
struct Parsed {
    names: Vec<String>,
    mode: Option<&'static str>,
    excluded: Option<Vec<String>>,
    aliases: Option<Vec<Alias>>,
}
fn parse(command: &str) -> Option<Parsed> {
    let mut parsed = Parsed {
        names: vec![],
        mode: None,
        excluded: None,
        aliases: None,
    };
    if let Some(m) = SELECTED.captures(command) {
        parsed.names.push(m[1].to_owned());
        parsed.mode = Some("selected");
        parsed.aliases = Some(
            members(&m[2])?
                .into_iter()
                .map(|from| Alias {
                    to: from.clone(),
                    from,
                })
                .collect(),
        );
    } else if let Some(m) = RESTRICTED.captures(command) {
        parsed.names.push(m[1].to_owned());
        if &m[2] == "hiding" {
            parsed.mode = Some("hiding");
            parsed.excluded = Some(members(&m[3])?);
        } else {
            parsed.mode = Some("renaming");
            let mut aliases = Vec::new();
            for rename in m[3].split(',') {
                let pair: Vec<_> = ARROW.split(rename.trim_matches(whitespace)).collect();
                let [from, to] = pair.as_slice() else {
                    return None;
                };
                if !simple(from) || !simple(to) {
                    return None;
                }
                aliases.push(Alias {
                    from: from.to_string(),
                    to: to.to_string(),
                });
            }
            parsed.aliases = Some(aliases);
        }
    } else {
        parsed.names = members(command)?;
    }
    parsed
        .names
        .iter()
        .all(|name| simple(name))
        .then_some(parsed)
}
fn resolve(item: &Item, known: &HashSet<String>, restricted: &mut Vec<Restricted>) -> Vec<Open> {
    let mut resolved: Vec<Open> = Vec::new();
    for command in &item.opens {
        let Some(parsed) = parse(&command.command) else {
            continue;
        };
        let start = resolved.len();
        for name in &parsed.names {
            let mut candidates = Vec::new();
            if let Some(root) = name.strip_prefix("_root_.") {
                if known.contains(root) {
                    candidates.push(root.to_owned())
                }
            } else {
                let mut scope = command.namespace.as_str();
                loop {
                    let qualified = if scope.is_empty() {
                        name.clone()
                    } else {
                        format!("{scope}.{name}")
                    };
                    if known.contains(&qualified) {
                        candidates.push(qualified);
                        break;
                    }
                    if scope.is_empty() {
                        break;
                    }
                    scope = scope.rsplit_once('.').map_or("", |(parent, _)| parent);
                }
                for open in resolved.iter().filter(|o| o.aliases.is_none()) {
                    for qualified in open.names(name) {
                        if known.contains(&qualified) && !candidates.contains(&qualified) {
                            candidates.push(qualified)
                        }
                    }
                }
            }
            resolved.extend(candidates.into_iter().map(|namespace| Open {
                namespace,
                excluded: parsed.excluded.clone(),
                aliases: parsed.aliases.clone(),
            }));
        }
        if let Some(mode) = parsed.mode {
            let result = Restricted {
                command: command.clone(),
                name: parsed.names[0].clone(),
                mode,
                namespaces: resolved[start..]
                    .iter()
                    .map(|b| b.namespace.clone())
                    .collect(),
                excluded: parsed.excluded,
                aliases: parsed.aliases,
            };
            if let Some(previous) = restricted
                .iter_mut()
                .find(|r| r.command.start_offset == command.start_offset)
            {
                *previous = result
            } else {
                restricted.push(result)
            }
        }
    }
    resolved
}
#[derive(Serialize)]
pub struct OpenIndex {
    pub(super) visible: HashMap<String, Vec<String>>,
    pub(super) opened: Vec<Vec<Open>>,
    pub(super) restricted: HashMap<String, Vec<Restricted>>,
}
pub fn build(sources: &Map<String, Value>, declarations: &[Item]) -> Result<OpenIndex, String> {
    let mut imports = HashMap::new();
    for (file, text) in sources {
        let owned = header(text.as_str().ok_or("math_task_source_invalid")?)?
            .imports
            .into_iter()
            .map(|module| format!("{}.lean", module.name.replace('.', "/")))
            .filter(|file| sources.contains_key(file))
            .collect::<Vec<_>>();
        imports.insert(file.clone(), owned);
    }
    let mut visible = HashMap::new();
    let mut namespaces = HashMap::new();
    for file in sources.keys() {
        let mut files = vec![file.clone()];
        let mut seen = HashSet::from([file.clone()]);
        let mut i = 0;
        while i < files.len() {
            for dependency in &imports[&files[i]] {
                if seen.insert(dependency.clone()) {
                    files.push(dependency.clone())
                }
            }
            i += 1;
        }
        let mut names = HashSet::new();
        for item in declarations.iter().filter(|item| seen.contains(&item.file)) {
            let mut name = if item.qualified_name.is_empty() {
                item.namespace.as_str()
            } else {
                item.qualified_name.as_str()
            };
            while let Some((parent, _)) = name.rsplit_once('.') {
                names.insert(parent.to_owned());
                name = parent;
            }
        }
        namespaces.insert(file.clone(), names);
        visible.insert(file.clone(), files);
    }
    let mut restricted = HashMap::new();
    let mut opened = Vec::with_capacity(declarations.len());
    for item in declarations {
        let known = namespaces
            .get(&item.file)
            .ok_or("math_task_source_invalid")?;
        opened.push(resolve(
            item,
            known,
            restricted.entry(item.file.clone()).or_default(),
        ));
    }
    Ok(OpenIndex {
        visible,
        opened,
        restricted,
    })
}
