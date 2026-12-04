//! Prepare compact Lean sources for independent helper checks.
pub mod assignment;
pub mod changes;
pub mod closure;
pub mod fingerprints;
pub mod lookup;
pub mod merge;
pub mod opens;
pub mod render;
pub mod syntax;
pub mod target;
use regex::Regex;
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::LazyLock,
};
use theoremos_lean::declarations::{self, Mode, whitespace};

static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*").unwrap()
});
fn leaf(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}
struct Node {
    file: usize,
    range: Range<usize>,
    removable: bool,
}
struct File {
    name: String,
    masked: String,
    nodes: Range<usize>,
}

fn references(
    text: &str,
    names: &HashMap<String, Vec<usize>>,
    keep: &mut HashSet<usize>,
    pending: &mut Vec<usize>,
) {
    for token in IDENTIFIER.find_iter(text) {
        let raw = token.as_str();
        let mut prefix = raw.strip_prefix("_root_.").unwrap_or(raw);
        loop {
            for key in [prefix, leaf(prefix)] {
                for &id in names.get(key).into_iter().flatten() {
                    if keep.insert(id) {
                        pending.push(id);
                    }
                }
            }
            let Some((parent, _)) = prefix.rsplit_once('.') else {
                break;
            };
            prefix = parent;
        }
    }
}
/// Keep frozen declarations, context commands, definitions and transitive references.
/// Unchanged files retain their original bytes, including comments. The caller retries
/// the complete projection if a compact proof fails Lean verification.
pub fn compact(
    originals: &Value,
    sources: &Map<String, Value>,
    task: &Value,
    retained: &[String],
    preserved: &[Value],
) -> Result<Map<String, Value>, String> {
    let mut files = Vec::new();
    let mut nodes = Vec::new();
    let mut names: HashMap<String, Vec<usize>> = HashMap::new();
    for (file, raw) in sources.iter().filter(|(file, _)| file.ends_with(".lean")) {
        let masked =
            declarations::without_comments(raw.as_str().ok_or("math_task_source_invalid")?);
        let regions = declarations::scan(&masked, Mode::Named);
        let qualified = declarations::qualified_names(&masked, &regions);
        let frozen: HashSet<_> = originals[file]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| d["name"].as_str().map(leaf))
            .collect();
        let first = nodes.len();
        let mut previous = 0;
        for (region, qualified) in regions.iter().zip(qualified) {
            let line = masked[..region.start].rfind('\n').map_or(0, |i| i + 1);
            let plain = masked[line..region.start]
                .trim_matches(whitespace)
                .is_empty();
            let start = if plain { line } else { region.start };
            let gap = masked.get(previous..start).unwrap_or("");
            let local = leaf(region.name);
            let rooted = task["proofPath"] == file.as_str()
                && task["theoremName"]
                    .as_str()
                    .is_some_and(|n| leaf(n) == local)
                || retained.iter().any(|n| n == &qualified || n == region.name)
                || preserved.iter().any(|d| {
                    d["file"] == file.as_str()
                        && d["name"].as_str().is_some_and(|n| leaf(n) == local)
                });
            let header = &masked[region.start..];
            let theorem = ["theorem", "lemma"].iter().any(|k| {
                header
                    .strip_prefix(k)
                    .and_then(|s| s.chars().next())
                    .is_some_and(whitespace)
            });
            let simple = IDENTIFIER
                .find(region.name)
                .is_some_and(|m| m.as_str() == region.name);
            let removable = theorem
                && simple
                && plain
                && gap.trim_matches(whitespace).is_empty()
                && !rooted
                && !frozen.contains(local);
            let id = nodes.len();
            if leaf(&qualified) != qualified {
                names
                    .entry(leaf(&qualified).to_owned())
                    .or_default()
                    .push(id);
            }
            names.entry(qualified).or_default().push(id);
            nodes.push(Node {
                file: files.len(),
                range: start..region.end,
                removable,
            });
            previous = region.end;
        }
        files.push(File {
            name: file.clone(),
            masked,
            nodes: first..nodes.len(),
        });
    }
    let mut keep = HashSet::new();
    let mut pending = Vec::new();
    for file in &files {
        let mut cursor = 0;
        for id in file.nodes.clone() {
            let node = &nodes[id];
            references(
                file.masked.get(cursor..node.range.start).unwrap_or(""),
                &names,
                &mut keep,
                &mut pending,
            );
            if !node.removable && keep.insert(id) {
                pending.push(id);
            }
            cursor = node.range.end;
        }
        references(&file.masked[cursor..], &names, &mut keep, &mut pending);
    }
    while let Some(id) = pending.pop() {
        let node = &nodes[id];
        references(
            &files[node.file].masked[node.range.clone()],
            &names,
            &mut keep,
            &mut pending,
        );
    }
    let mut out = sources.clone();
    for file in files {
        if file.nodes.clone().all(|id| keep.contains(&id)) {
            continue;
        }
        let mut result = String::new();
        let mut cursor = 0;
        for id in file.nodes {
            let node = &nodes[id];
            let gap = file.masked.get(cursor..node.range.start).unwrap_or("");
            if !gap.trim_matches(whitespace).is_empty() {
                result.push_str(gap);
            }
            if keep.contains(&id) {
                result.push_str(file.masked[node.range.clone()].trim_end_matches(whitespace));
                result.push_str("\n\n");
            }
            cursor = node.range.end;
        }
        let tail = &file.masked[cursor..];
        if !tail.trim_matches(whitespace).is_empty() {
            result.push_str(tail);
        }
        out.insert(file.name, Value::String(result));
    }
    Ok(out)
}
