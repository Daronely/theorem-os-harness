//! Derive declaration edits and their insertion anchors from two committed sources.
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use theoremos_lean::{
    declarations::{self, Mode, Region, whitespace},
    type_query,
};

pub(super) struct Source<'a> {
    pub(super) text: &'a str,
    pub(super) regions: Vec<Region<'a>>,
    pub(super) qualified: Vec<String>,
    pub(super) keys: Vec<String>,
}

fn counts<'a>(names: impl Iterator<Item = &'a str>) -> HashMap<&'a str, usize> {
    let mut counts = HashMap::new();
    for name in names {
        *counts.entry(super::leaf(name)).or_insert(0) += 1;
    }
    counts
}

impl<'a> Source<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        let regions = declarations::scan(text, Mode::Named);
        let qualified = declarations::qualified_names(text, &regions);
        let occurrences = counts(regions.iter().map(|r| r.name));
        let keys = regions
            .iter()
            .zip(&qualified)
            .map(|(r, q)| {
                if occurrences[super::leaf(r.name)] > 1 {
                    q.clone()
                } else {
                    r.name.to_owned()
                }
            })
            .collect();
        Self {
            text,
            regions,
            qualified,
            keys,
        }
    }
    pub(super) fn contents(&self, index: usize) -> String {
        let region = &self.regions[index];
        let start = self.text[..region.start].rfind('\n').map_or(0, |i| i + 1);
        format!(
            "{}\n",
            self.text[start..region.end].trim_end_matches(whitespace)
        )
    }
    fn is_theorem(&self, index: usize) -> bool {
        let region = &self.regions[index];
        let header = &self.text[region.start..region.body];
        ["theorem", "lemma"].iter().any(|keyword| {
            header
                .strip_prefix(keyword)
                .and_then(|s| s.chars().next())
                .is_some_and(whitespace)
        })
    }
}

pub fn changes(
    file: &str,
    path: &str,
    originals: &[Value],
    before: &str,
    after: &str,
    task: Option<&Value>,
    seed: &str,
) -> Result<Vec<Value>, String> {
    let before = Source::new(before);
    let after = Source::new(after);
    let mut repeated = counts(after.regions.iter().map(|r| r.name));
    let mut expected = counts(originals.iter().filter_map(|v| v["name"].as_str()));
    repeated.retain(|_, n| *n > 1);
    expected.retain(|_, n| *n > 1);
    let after_indices: HashMap<_, _> = after.keys.iter().enumerate().map(|(i, k)| (k, i)).collect();
    if after_indices.len() != after.keys.len() || repeated != expected {
        return Err("math_task_ambiguous_declaration".into());
    }
    let before_indices: HashMap<_, _> = before
        .keys
        .iter()
        .enumerate()
        .map(|(i, k)| (k, i))
        .collect();
    let mut changes = Vec::new();
    for (i, key) in before.keys.iter().enumerate() {
        let j = *after_indices
            .get(key)
            .ok_or("math_task_existing_declaration_removed")?;
        let old = before.contents(i);
        let new = after.contents(j);
        if old == new {
            continue;
        }
        if let Some(task) = task {
            let r = &before.regions[i];
            let assigned = task["proofPath"] == file
                && task["theoremName"]
                    .as_str()
                    .is_some_and(|n| super::leaf(n) == super::leaf(r.name));
            let original = originals.iter().any(|o| {
                o["name"] == r.name
                    && o.get("qualifiedName")
                        .is_none_or(|q| q == &before.qualified[i])
            });
            let repair = !original
                && before.is_theorem(i)
                && after.is_theorem(j)
                && r.declaration_type == after.regions[j].declaration_type;
            if !assigned && !repair {
                return Err(format!(
                    "math_task_existing_declaration_changed\nFile: {path}/{file}\nDeclaration: {key}\nRestore this declaration's exact name, parameters, proof and namespace/section placement from git show {seed}:{path}/{file}. Proof-only repairs to solver-created lemmas are allowed; preserve their statements. Add a differently named helper if different parameters are needed. Do not reset the worktree."
                ));
            }
        }
        changes.push(json!({"file":file,"name":key,"before":old,"after":new}));
    }
    let inherited: Vec<_> = after
        .keys
        .iter()
        .enumerate()
        .filter_map(|(i, k)| before_indices.contains_key(k).then_some(i))
        .collect();
    let mut context = HashMap::new();
    let mut same_scope = |left: usize, right: usize| -> Result<bool, String> {
        for i in [left, right] {
            if let std::collections::hash_map::Entry::Vacant(entry) = context.entry(i) {
                entry.insert(type_query::context(after.text, &after.keys[i])?);
            }
        }
        Ok(context[&left] == context[&right])
    };
    if inherited
        .iter()
        .zip(&before.keys)
        .any(|(i, k)| &after.keys[*i] != k)
    {
        for pair in inherited.windows(2) {
            let (prior, i) = (pair[0], pair[1]);
            if same_scope(i, prior)? {
                let key = &after.keys[i];
                changes.push(json!({"file":file,"name":key,"before":before.contents(before_indices[key]),"after":after.contents(i),"afterName":after.keys[prior]}));
            }
        }
    }
    let kept: HashSet<_> = inherited.iter().copied().collect();
    for (i, key) in after
        .keys
        .iter()
        .enumerate()
        .filter(|(i, _)| !kept.contains(i))
    {
        let mut change = json!({"file":file,"name":key,"after":after.contents(i)});
        if let Some(&next) = inherited.iter().find(|&&idx| idx > i) {
            if !same_scope(next, i)? {
                let mut anchor = None;
                for prior in (0..i).rev() {
                    if same_scope(prior, i)? {
                        anchor = Some(prior);
                        break;
                    }
                }
                if let Some(anchor) = anchor {
                    change["afterName"] = json!(after.keys[anchor]);
                    changes.push(change);
                    continue;
                }
            }
            change["beforeName"] = json!(after.keys[next]);
        } else {
            let previous = if before.regions.is_empty() {
                &after
            } else {
                &before
            };
            change["tail"] = json!(&previous.text[previous.regions.last().unwrap().end..]);
        }
        changes.push(change);
    }
    Ok(changes)
}
