//! Discover implicit instance dependencies conservatively for projection pruning.
use super::{Declaration, Lookup, Reference};
use crate::projection::{IDENTIFIER, leaf, syntax};
use regex::Regex;
use serde::Serialize;
use std::{
    collections::{BTreeSet, HashSet},
    sync::LazyLock,
};
use theoremos_lean::{declarations::whitespace, offsets::Offsets};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub(super) index: usize,
    head: String,
    subjects: BTreeSet<String>,
    pub(super) context_names: Vec<String>,
}
static BINDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]").unwrap());

impl Lookup {
    fn subjects(&self, declaration: &Declaration, refs: &[Reference]) -> BTreeSet<String> {
        refs.iter()
            .flat_map(|r| self.groups(declaration, r))
            .flatten()
            .filter(|id| self.subject(id).is_some())
            .collect()
    }
    fn subject(&self, id: &str) -> Option<usize> {
        let &index = self.by_id.get(id)?;
        let item = &self.declarations[index];
        (!item.theorem && !item.instance && !item.notation).then_some(index)
    }
    pub(super) fn providers(&self) -> Vec<Provider> {
        self.declarations
            .iter()
            .enumerate()
            .filter(|(_, d)| d.instance)
            .filter_map(|(index, item)| {
                let result = item.result_type.trim_start_matches(whitespace);
                let head = IDENTIFIER
                    .find(result)
                    .filter(|name| name.start() == 0)?
                    .as_str()
                    .to_owned();
                let references = syntax::tokens(&item.result_type, item.result_offset);
                let subjects = self.subjects(item, &references);
                let context_names = references
                    .iter()
                    .filter(|r| !item.bound_at(r.name.split('.').next().unwrap(), r.offset))
                    .map(|r| leaf(&r.name).to_owned())
                    .collect();
                Some(Provider {
                    index,
                    head,
                    subjects,
                    context_names,
                })
            })
            .collect()
    }
    pub fn implicit_groups(&self, index: u32) -> Result<Vec<Vec<String>>, String> {
        let item = self
            .declarations
            .get(index as usize)
            .ok_or("math_task_source_invalid")?;
        if !item.instance
            || !item
                .references
                .iter()
                .any(|r| matches!(r.name.as_str(), "inferInstance" | "infer_instance"))
            || item
                .references
                .iter()
                .any(|r| matches!(r.name.as_str(), "letI" | "haveI"))
        {
            return Ok(vec![]);
        }
        let providers: Vec<_> = self
            .providers
            .iter()
            .filter(|p| {
                let d = &self.declarations[p.index];
                d.file == item.file
                    && d.namespace == item.namespace
                    && d.start_offset < item.start_offset
            })
            .collect();
        let mut seen = HashSet::from([item.id.clone()]);
        let mut names = HashSet::new();
        let mut inputs = vec![index as usize];
        let mut cursor = 0;
        while cursor < inputs.len() {
            let input = &self.declarations[inputs[cursor]];
            cursor += 1;
            for r in &input.references {
                if input.bound_at(r.name.split('.').next().unwrap(), r.offset) {
                    continue;
                }
                names.insert(r.name.clone());
                for id in self.groups(input, r).into_iter().flatten() {
                    if let Some(index) = self.subject(&id)
                        && seen.insert(id)
                    {
                        inputs.push(index)
                    }
                }
            }
        }
        // A generic provider exposes its prerequisite classes in its binders.
        let mut expanded = HashSet::new();
        loop {
            let before = expanded.len();
            for p in &providers {
                let provider = &self.declarations[p.index];
                if names.contains(&p.head) && expanded.insert(&provider.id) {
                    names.extend(
                        syntax::tokens(&provider.parameters, 0)
                            .into_iter()
                            .map(|r| r.name),
                    );
                }
            }
            if expanded.len() == before {
                break;
            }
        }
        let mut supplied = HashSet::new();
        let offsets = Offsets::new(&item.parameters);
        for binder in BINDER.captures_iter(&item.parameters) {
            let terms = binder.get(1).unwrap();
            let references = syntax::tokens(
                terms.as_str(),
                item.parameters_offset + offsets.units(terms.start()),
            );
            let subjects = self.subjects(item, &references);
            for p in &providers {
                if references.iter().any(|r| r.name == p.head) {
                    supplied.insert((&p.head, subjects.clone()));
                }
            }
        }
        let mut groups = Vec::new();
        let mut keys = std::collections::HashMap::new();
        for p in providers {
            if names.contains(&p.head)
                && !supplied.contains(&(&p.head, p.subjects.clone()))
                && p.subjects.iter().all(|id| seen.contains(id))
            {
                let i = *keys.entry((&p.head, &p.subjects)).or_insert_with(|| {
                    groups.push(Vec::new());
                    groups.len() - 1
                });
                groups[i].push(self.declarations[p.index].id.clone());
            }
        }
        Ok(groups)
    }
}
