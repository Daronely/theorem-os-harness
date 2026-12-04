//! Lexical imports at saved commits and in the current worker drafts.
use super::{Result, s};
use crate::{
    author::pack,
    catalog::hash,
    io,
    knowledge::{
        archive::{COLLATOR, arr},
        schema::parse_root,
    },
    packing::Git,
    terms::re,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path},
    time::SystemTime,
};
use theoremos_lean::declarations::masked;

const MODULE_LIMIT: usize = 4 * 1024 * 1024 + 1;
fn imports(source: &str) -> Vec<String> {
    pack::imports(source)
        .unwrap_or_default()
        .into_iter()
        .map(|n| n.replace(['«', '»'], ""))
        .collect()
}

fn module_usage(records: &[&Value], modules: &[(String, String)], source: &str) -> Vec<Value> {
    let by_name = modules
        .iter()
        .map(|(f, src)| (pack::import_name(f), (f, src)))
        .collect::<HashMap<_, _>>();
    let mut queue = imports(source);
    let direct: HashSet<_> = queue.iter().cloned().collect();
    let mut reached = HashSet::new();
    while let Some(name) = queue.pop() {
        if let Some((file, src)) = by_name.get(&name)
            && reached.insert(file.as_str())
        {
            queue.extend(imports(src));
        }
    }
    let masked = masked(source);
    let words: HashSet<_> =
        re!(r"[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*")
            .find_iter(&masked)
            .map(|m| m.as_str())
            .collect();
    records.iter().filter(|r| reached.contains(s(&r["file"]))).map(|r| {
        let mentioned = arr(&r["theorems"]).iter().filter(|v| {
            let name = s(v);
            words.contains(name) || name.match_indices('.').any(|(index,_)| words.contains(&name[index+1..]))
        }).collect::<Vec<_>>();
        json!({"name":r["name"],"file":r["file"],"direct":direct.contains(&pack::import_name(s(&r["file"]))),"mentioned":mentioned,"trigger":r["trigger"],"cost":r["cost"]})
    }).collect()
}

// Git expects a POSIX tree path, including normalization of historical projectRelative values.
fn tree_path(project: &str, file: &str) -> String {
    let joined = if project.is_empty() {
        file.to_owned()
    } else {
        format!("{project}/{file}")
    };
    let mut parts = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => (),
            ".." if parts.last().is_some_and(|v| *v != "..") => {
                parts.pop();
            }
            ".." if joined.starts_with('/') => (),
            _ => parts.push(part),
        }
    }
    (if joined.starts_with('/') { "/" } else { "" }).to_string() + &parts.join("/")
}

fn git_source(
    git: &Git<'_>,
    commit: &str,
    project: &str,
    file: &str,
    limit: usize,
) -> Result<String> {
    git.read(
        &["show", &format!("{commit}:{}", tree_path(project, file))],
        limit,
        &format!("auto_library_usage_source_unavailable: {file}"),
    )
}
fn live_limit(file: &str) -> usize {
    if file == "Submission.lean" {
        16 * 1024 * 1024
    } else {
        MODULE_LIMIT
    }
}

pub(super) fn report(records: &[Value], state_file: &Path, live: bool) -> Result<Value> {
    let raw = io::text(state_file, 64 * 1024 * 1024)?;
    let value: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let error = "auto_library_usage_state_invalid";
    if live {
        return live_report(records, &value, &raw);
    }
    let checked = value["check"]["passed"] == true;
    let commit = if checked {
        &value["check"]["commit"]
    } else {
        &value["cooperation"]["canonicalCommit"]
    };
    let commit = commit
        .as_str()
        .filter(|c| re!(r"^(?:[a-f0-9]{40}|[a-f0-9]{64})$").is_match(c))
        .ok_or(error)?;
    let project = value["problem"]["projectRelative"].as_str().ok_or(error)?;
    let env = std::env::vars().collect();
    let git = Git::new(value["worktree"].as_str().ok_or(error)?.to_owned(), &env)?;
    let read = |f: &str| git_source(&git, commit, project, f, MODULE_LIMIT);
    let source = read("Submission.lean")?;
    let mut frozen = value["problem"]["frozenFiles"]
        .as_object()
        .into_iter()
        .flat_map(|f| f.keys())
        .collect::<Vec<_>>();
    frozen.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let modules = frozen
        .into_iter()
        .map(|f| Ok((f.clone(), read(f)?)))
        .collect::<Result<Vec<_>>>()?;
    Ok(
        json!({"commit":commit,"checked":checked,"modules":module_usage(&records.iter().collect::<Vec<_>>(), &modules,&source)}),
    )
}

fn live_report(records: &[Value], value: &Value, raw: &str) -> Result<Value> {
    let state = parse_root("autoLiveState", value).ok_or("auto_library_usage_state_invalid")?;
    let project = s(&state["problem"]["projectRelative"]);
    if Path::new(project)
        .components()
        .any(|p| matches!(p, Component::RootDir | Component::ParentDir))
    {
        return Err("auto_library_usage_state_invalid".into());
    }
    let mut frozen = state["problem"]["frozenFiles"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, _)| {
            re!(r"^Submission/Library/(?:[A-Za-z0-9_]+/)*[A-Za-z0-9_]+\.lean$").is_match(name)
        })
        .collect::<Vec<_>>();
    frozen.sort_by(|(a, _), (b, _)| COLLATOR.compare(a, b));
    let observed_at = chrono::DateTime::<chrono::Utc>::from(SystemTime::now())
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let eligible = records
        .iter()
        .filter(|r| {
            frozen.iter().any(|(file, digest)| {
                file.as_str() == s(&r["file"]) && *digest == &r["sourceDigest"]
            })
        })
        .collect::<Vec<_>>();
    let installed = frozen
        .iter()
        .map(|(file, digest)| {
            let mut item = json!({"file":file,"sourceDigest":digest});
            if let Some(record) = eligible.iter().find(|r| s(&r["file"]) == file.as_str()) {
                for key in ["name", "trigger", "cost"] {
                    item[key] = record[key].clone();
                }
            }
            item
        })
        .collect::<Vec<_>>();
    let observe = |mut identity: Value, read: &dyn Fn(&str) -> Result<String>| {
        identity["authority"] = "lexical-import-observation".into();
        identity["proofAcceptance"] = "not-assessed".into();
        let observed = || -> Result<_> {
            let source = read("Submission.lean")?;
            let mut modules = Vec::new();
            for (file, digest) in &frozen {
                let text = read(file)?;
                if hash(&text) != s(digest) {
                    return Err(format!("auto_library_usage_frozen_source_changed: {file}"));
                }
                modules.push(((*file).clone(), text));
            }
            Ok((hash(&source), module_usage(&eligible, &modules, &source)))
        };
        match observed() {
            Ok((digest, modules)) => {
                identity["status"] = "observed".into();
                identity["sourceDigest"] = digest.into();
                identity["modules"] = json!(modules);
            }
            Err(e) => {
                identity["status"] = "unavailable".into();
                identity["modules"] = json!([]);
                identity["error"] = e.chars().take(1000).collect::<String>().into();
            }
        }
        identity
    };
    let env = std::env::vars().collect();
    let git = Git::new(s(&state["worktree"]).to_owned(), &env)?;
    let committed = |commit: &str, mut identity: Value| {
        identity["commit"] = commit.into();
        observe(identity, &|file| {
            git_source(&git, commit, project, file, live_limit(file))
        })
    };
    let canonical = state["cooperation"]["canonicalCommit"].as_str();
    let checked = state.get("check").map(|check| {
        let commit = s(&check["commit"]);
        committed(commit,json!({"stage":"checked","passed":check["passed"],"matchesCanonical":Some(commit)==canonical}))
    });
    let drafts = arr(&state["workers"])
        .iter()
        .map(|w| {
            observe(
                json!({"stage":"worker-draft","workerId":w["id"]}),
                &|file| {
                    let path = Path::new(s(&w["worktree"])).join(project).join(file);
                    if !path.is_absolute() {
                        return Err("math_path_invalid".into());
                    }
                    let path = io::resolve(&path)?;
                    io::text(&path, live_limit(file)).map_err(|e| {
                        if e.starts_with("No such file or directory (os error 2): ") {
                            format!(
                                "ENOENT: no such file or directory, open '{}'",
                                path.display()
                            )
                        } else {
                            e
                        }
                    })
                },
            )
        })
        .collect::<Vec<_>>();
    let applications = arr(&state["knowledgeUses"])
        .iter()
        .filter_map(|u| parse_root("autoKnowledgeUse", u))
        .filter(|u| u.get("application").is_some())
        .collect::<Vec<_>>();
    Ok(
        json!({"observedAt":observed_at,"runId":state["runId"],"checkpointDigest":hash(raw),"installed":installed,"drafts":drafts,
        "canonical":canonical.map(|c|committed(c,json!({"stage":"canonical"}))),"checked":checked,"knowledgeApplications":applications}),
    )
}
