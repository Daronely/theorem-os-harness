//! Replay checked declaration changes against a worktree that can contain peer edits.
use super::{IDENTIFIER, changes::Source, leaf};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::LazyLock,
};
use theoremos_lean::{
    constraints::proof_imports,
    declarations::{self, Text, whitespace},
    type_query::context,
};

const NO_CONTEXT: &str = "math_task_integration_missing_context";
const CROSS_CONTEXT: &str = "math_task_integration_missing_context\nA conditional consumer precedes its checked input across context commands. Move the consumer and its supporting helpers after that input while preserving the frozen source context.";
static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)^(?:(?:local|scoped|private|public)\s+)*(?:omit|include|open|set_option|variable|attribute|unseal|notation|macro|syntax)(?-u:\b).*\sin$").unwrap()
});
fn attached(command: &str) -> bool {
    if command.is_empty() {
        return false;
    }
    if PREFIX.is_match(command)
        || command
            .split(whitespace)
            .filter(|w| !w.is_empty())
            .all(|w| {
                matches!(
                    w,
                    "private"
                        | "protected"
                        | "public"
                        | "noncomputable"
                        | "nonrec"
                        | "unsafe"
                        | "partial"
                        | "meta"
                )
            })
    {
        return true;
    }
    let mut chars = command.chars().peekable();
    let mut depth = 0usize;
    while let Some(c) = chars.next() {
        match c {
            '[' if depth > 0 => depth += 1,
            ']' if depth > 0 => depth -= 1,
            '@' if depth == 0 && chars.next_if_eq(&'[').is_some() => depth = 1,
            _ if depth == 0 && !whitespace(c) => return false,
            _ => (),
        }
    }
    depth == 0
}
fn line_start(text: &str, position: usize) -> usize {
    text[..position].rfind('\n').map_or(0, |i| i + 1)
}
fn indentation(text: &str) -> usize {
    text.chars()
        .take_while(|c| whitespace(*c))
        .map(char::len_utf16)
        .sum()
}
/// Include only prefixes attached to this declaration, stopping at the previous declaration.
pub fn start_with_doc(source: &str, start: usize, floor: usize) -> usize {
    let line = line_start(source, start);
    let low = line.min(floor);
    let text = &source[low..line];
    let masked = declarations::without_comments(text);
    let docs = Text::new(text).docs;
    let indent = indentation(&source[line..start]);
    let mut lines = vec![(low, 0)];
    // Comments containing Unicode can have a different byte width in the masked text.
    lines.extend(
        text.match_indices('\n')
            .zip(masked.match_indices('\n'))
            .map(|((raw, _), (masked, _))| (low + raw + 1, masked + 1)),
    );
    let mut i = lines.len() - 1;
    while i > 0 {
        let start = lines[i].0;
        let trimmed_end = source[low..start].trim_end_matches(whitespace).len();
        if let Some(doc) = docs.iter().rev().find(|d| d.end == trimmed_end) {
            let pos = low + doc.start;
            let head = line_start(source, pos);
            if head >= low
                && source[head..pos].trim_matches(whitespace).is_empty()
                && let Ok(j) = lines.binary_search_by_key(&head, |line| line.0)
            {
                i = j;
                continue;
            }
        }
        let mut j = i;
        while j > 0 {
            j -= 1;
            let prev = masked[lines[j].1..lines[j + 1].1].trim_end_matches(['\n', '\r']);
            if !prev.trim_matches(whitespace).is_empty() && indentation(prev) <= indent {
                break;
            }
        }
        if !attached(masked[lines[j].1..lines[i].1].trim_matches(whitespace)) {
            break;
        }
        i = j;
    }
    lines[i].0
}
impl Source<'_> {
    fn named(&self, key: &str) -> Option<usize> {
        self.keys
            .iter()
            .position(|k| k == key)
            .or_else(|| self.regions.iter().position(|r| r.name == key))
    }
    fn attached_start(&self, i: usize) -> usize {
        let start = self.regions[i].start;
        let line = line_start(self.text, start);
        let floor = self.regions[..i]
            .iter()
            .rev()
            .find(|r| r.end <= line)
            .map_or(0, |r| r.end);
        start_with_doc(self.text, start, floor)
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    file: String,
    name: String,
    before: Option<String>,
    after: String,
    before_name: Option<String>,
    after_name: Option<String>,
    tail: Option<String>,
}
#[derive(Serialize)]
pub struct Missing {
    pub file: String,
    pub name: String,
    pub role: &'static str,
}
pub enum Error {
    Missing(Missing),
    File(Value),
    Message(String),
}
impl From<String> for Error {
    fn from(e: String) -> Self {
        Self::Message(e)
    }
}
impl From<&str> for Error {
    fn from(e: &str) -> Self {
        Self::Message(e.to_owned())
    }
}
fn missing(change: &Change, name: &str, role: &'static str) -> Error {
    Error::Missing(Missing {
        file: change.file.clone(),
        name: name.to_owned(),
        role,
    })
}
/// None means this patch is already present. Keep that file out of the write set.
fn apply_change(source: &str, change: &Change) -> Result<Option<String>, Error> {
    let parsed = Source::new(source);
    let before = change.before.as_deref().filter(|s| !s.is_empty());
    if let Some(i) = parsed.named(&change.name) {
        let r = &parsed.regions[i];
        let actual = parsed.contents(i);
        if actual != change.after && Some(actual.as_str()) != before {
            return Err("math_task_integration_conflict".into());
        }
        let line = line_start(source, r.start);
        if let Some(sibling) = change
            .after_name
            .as_deref()
            .filter(|s| !s.is_empty() && before.is_some())
        {
            let anchor = parsed
                .named(sibling)
                .ok_or_else(|| missing(change, sibling, "anchor"))?;
            if context(source, &change.name)? != context(source, sibling)? {
                return Err(NO_CONTEXT.into());
            }
            let start = parsed.attached_start(i);
            if actual == change.after && parsed.regions[anchor].end == start {
                return Ok(None);
            }
            let mut result = source.to_owned();
            result.replace_range(start..r.end, "");
            let updated = Source::new(&result);
            let offset = updated.regions[updated
                .named(sibling)
                .ok_or_else(|| missing(change, sibling, "anchor"))?]
            .end;
            result.insert_str(offset, &format!("{}{}", &source[start..line], change.after));
            return Ok(Some(result));
        }
        if actual == change.after {
            return Ok(None);
        }
        let mut result = source.to_owned();
        result.replace_range(line..r.end, &change.after);
        return Ok(Some(result));
    }
    if before.is_some() {
        return Err(missing(change, &change.name, "edited"));
    }
    let anchor = change
        .before_name
        .as_deref()
        .and_then(|name| parsed.named(name));
    let sibling = change
        .after_name
        .as_deref()
        .and_then(|name| parsed.named(name));
    let offset = anchor
        .map(|i| parsed.attached_start(i))
        .or_else(|| sibling.map(|i| parsed.regions[i].end))
        .or_else(|| {
            change
                .tail
                .as_deref()
                .and_then(|tail| source.strip_suffix(tail))
                .map(str::len)
        })
        .ok_or_else(|| {
            match change
                .before_name
                .as_deref()
                .or(change.after_name.as_deref())
                .filter(|s| !s.is_empty())
            {
                Some(name) => missing(change, name, "anchor"),
                None => NO_CONTEXT.into(),
            }
        })?;
    let mut result = source.to_owned();
    result.insert_str(offset, &change.after);
    if sibling.is_some() && offset > 0 && !source[..offset].ends_with('\n') {
        result.insert(offset, '\n')
    }
    Ok(Some(result))
}

fn order(
    mut source: String,
    file: &str,
    changes: &[Change],
    conditions: &[Value],
) -> Result<String, String> {
    let changed: HashSet<_> = changes
        .iter()
        .filter(|c| c.file == file)
        .map(|c| c.name.as_str())
        .collect();
    let initial = Source::new(&source);
    let names: Vec<_> = initial
        .qualified
        .into_iter()
        .zip(initial.keys)
        .filter(|(_, k)| changed.contains(k.as_str()))
        .map(|(q, _)| q)
        .collect();
    let mut previous = HashMap::new();
    for name in names {
        let parsed = Source::new(&source);
        let i = parsed
            .qualified
            .iter()
            .position(|q| q == &name)
            .ok_or(NO_CONTEXT)?;
        let r = &parsed.regions[i];
        let scope = context(&source, &name)?;
        let text = declarations::masked(&source[r.start..r.end]);
        let refs: HashSet<_> = IDENTIFIER
            .find_iter(&text)
            .map(|m| m.as_str().strip_prefix("_root_.").unwrap_or(m.as_str()))
            .collect();
        let inputs: Vec<_> = conditions
            .iter()
            .filter(|task| task["proofPath"] == file)
            .filter_map(|task| task["theoremName"].as_str())
            .filter(|n| refs.contains(n) || refs.contains(leaf(n)))
            .collect();
        let prior = previous.insert(scope.clone(), name);
        let Some(j) = (i + 1..parsed.regions.len()).rev().find(|&j| {
            let q = &parsed.qualified[j];
            prior.as_ref() == Some(q)
                || inputs.iter().any(|&input| {
                    q == input || (!input.contains('.') && parsed.regions[j].name == input)
                })
        }) else {
            continue;
        };
        if context(&source, &parsed.qualified[j])? != scope {
            return Err(CROSS_CONTEXT.into());
        }
        // Only declaration ranges (including their prefixes) and comments may be crossed.
        let mut gap = String::new();
        let mut cursor = r.end;
        for k in i + 1..=j {
            let start = parsed.attached_start(k);
            if start > cursor {
                gap.push_str(&source[cursor..start])
            }
            cursor = parsed.regions[k].end;
        }
        if !declarations::without_comments(&gap)
            .trim_matches(whitespace)
            .is_empty()
        {
            return Err(CROSS_CONTEXT.into());
        }
        let start = parsed.attached_start(i);
        let end = parsed.regions[j].end;
        let moved = source[start..r.end].to_owned();
        let old_end = r.end;
        source.insert_str(end, &moved);
        source.replace_range(start..old_end, "");
    }
    Ok(source)
}

#[derive(Deserialize)]
pub struct Import {
    file: String,
    module: String,
}
pub fn merge(
    root: &Path,
    problem: &Value,
    changes: &[Change],
    imports: &[Import],
    conditions: &[Value],
) -> Result<Map<String, Value>, Error> {
    let owned = problem["ownedFiles"]
        .as_array()
        .ok_or("math_task_source_invalid")?;
    let mut files = Map::new();
    let read = |files: &Map<String, Value>, file: &str| -> Result<String, Error> {
        if !owned.iter().any(|f| f == file) {
            return Err("math_task_source_outside_scope".into());
        }
        if let Some(text) = files.get(file).and_then(Value::as_str) {
            return Ok(text.to_owned());
        }
        theoremos_lean::constraints::read_source(&root.join(file))
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .map_err(Error::File)
    };
    for change in changes {
        let text = read(&files, &change.file)?;
        if let Some(updated) = apply_change(&text, change)? {
            files.insert(change.file.clone(), updated.into());
        }
    }
    for import in imports {
        if !owned.iter().any(|f| f == &import.file) {
            return Err("math_task_source_outside_scope".into());
        }
        let line = format!("import {}\n", import.module);
        if !proof_imports(problem, &line)?.contains(&import.module) {
            return Err("math_task_source_outside_scope".into());
        }
        let text = read(&files, &import.file)?;
        if !proof_imports(problem, &text)?.contains(&import.module) {
            files.insert(import.file.clone(), (line + &text).into());
        }
    }
    if !conditions.is_empty() {
        for (file, text) in files.iter_mut().filter(|(f, _)| f.ends_with(".lean")) {
            let Value::String(source) = text else {
                unreachable!()
            };
            *source = order(std::mem::take(source), file, changes, conditions)?;
        }
    }
    Ok(files)
}

#[derive(Deserialize)]
pub struct FileRevision {
    file: String,
    before: String,
    after: String,
}

/// Exact delivery includes formatting outside declaration ranges. Authorize it only on the
/// unchanged seed and only when every recorded edit and import matches the requested patch.
pub fn exact_delivery(
    root: &Path,
    problem: &Value,
    seed: &str,
    revisions: &[FileRevision],
    requested_changes: &Value,
    requested_imports: &Value,
) -> Result<Option<Map<String, Value>>, Error> {
    let owned = problem["ownedFiles"]
        .as_array()
        .ok_or("math_task_source_invalid")?;
    if !revisions
        .iter()
        .map(|r| r.file.as_str())
        .eq(owned.iter().filter_map(Value::as_str))
    {
        return Err("math_task_source_outside_scope".into());
    }
    for revision in revisions {
        let bytes = theoremos_lean::constraints::read_source(&root.join(&revision.file))
            .map_err(Error::File)?;
        if String::from_utf8_lossy(&bytes) != revision.before {
            return Ok(None);
        }
    }
    let project = problem["projectRelative"]
        .as_str()
        .ok_or("math_task_source_invalid")?;
    let mut changes = Vec::new();
    let mut imports = Vec::new();
    let mut files = Map::new();
    for revision in revisions {
        let FileRevision {
            file,
            before,
            after,
        } = revision;
        files.insert(file.clone(), Value::String(after.clone()));
        if before == after {
            continue;
        }
        if problem["frozenFiles"].get(file).is_some() {
            return Err(format!(
                "math_library_module_changed\nFile: {project}/{file}\nThis Submission/Library module is a frozen host library. Restore it with git show {seed}:{project}/{file}, import it and add new helpers in another owned file."
            ).into());
        }
        let originals = problem["declarations"][file]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        changes.extend(super::changes::changes(
            file, project, originals, before, after, None, seed,
        )?);
        if file.ends_with(".lean") {
            let previous = proof_imports(problem, before)?;
            for module in proof_imports(problem, after)? {
                if !previous.contains(&module) {
                    imports.push(serde_json::json!({"file":file,"module":module}));
                }
            }
        }
    }
    Ok((requested_changes.as_array() == Some(&changes)
        && requested_imports.as_array() == Some(&imports))
    .then_some(files))
}

pub fn omit_helpers(mut source: String, originals: &[Value], names: &[String]) -> String {
    let regions = declarations::scan(&source, declarations::Mode::Named);
    let hidden: HashSet<_> = names.iter().map(|name| leaf(name)).collect();
    let frozen: HashSet<_> = originals
        .iter()
        .filter_map(|item| item["name"].as_str())
        .collect();
    let ranges: Vec<_> = regions
        .iter()
        .enumerate()
        .filter(|(_, r)| hidden.contains(leaf(r.name)) && !frozen.contains(r.name))
        .map(|(i, r)| {
            start_with_doc(
                &source,
                r.start,
                if i == 0 { 0 } else { regions[i - 1].end },
            )..r.end
        })
        .collect();
    for range in ranges.into_iter().rev() {
        source.replace_range(range, "");
    }
    source
}
