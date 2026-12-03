//! Determine which declarations can remain in an independent task check.
//! Ambiguous source edges may affect pruning but cannot establish a dependency hint.
use super::{Declaration, Lookup, Reference};
use crate::projection::{
    IDENTIFIER,
    closure::{self, Rule},
    leaf, syntax,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::LazyLock,
};
use theoremos_lean::declarations;

static SYMBOL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[^\s\x{feff}\p{L}\p{M}\p{N}_'".?!()\[\]{},;⟨⟩⦃⦄]+"#).unwrap());
static LOCAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:(?-u:\b)(?:let|letI|have|haveI|fun|intro|intros|rintro|obtain|rcases|case|rename_i)(?-u:\b)|∀|∃)\s+([^:=\n]*)(?:[:=\n]|$)").unwrap()
});

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Notation {
    tokens: Vec<String>,
    local: bool,
    scoped: bool,
    scope_end: usize,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub(super) target: String,
    pub(super) keep: HashSet<String>,
    pub(super) roots: Vec<(String, String)>,
    pub(super) conditions: Vec<String>,
    pub(super) task_type: String,
    pub(super) requested: String,
    pub(super) observe: bool,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub(super) removed: Vec<String>,
    pub(super) required_notations: Vec<String>,
    pub(super) closure: Vec<usize>,
    pub(super) context: Vec<usize>,
    pub(super) routes: Vec<(Vec<usize>, String)>,
}
struct Syntax {
    consumers: Vec<usize>,
    visited: HashSet<String>,
    required: Vec<String>,
    conditional: Vec<String>,
    edges: HashMap<String, Vec<String>>,
}

fn simple(token: &str) -> bool {
    IDENTIFIER.find(token).is_some_and(|m| m.as_str() == token)
}

impl Lookup {
    fn visible_notations<'a>(
        &'a self,
        item: &'a Declaration,
    ) -> impl Iterator<Item = (&'a Declaration, &'a Notation)> {
        self.notations.iter().filter_map(move |&i| {
            let candidate = &self.declarations[i];
            let notation = candidate.parser.as_ref()?;
            let visible = if candidate.file == item.file {
                candidate.start_offset < item.start_offset && item.start_offset < notation.scope_end
            } else {
                !notation.local
                    && !notation.scoped
                    && self.visible.get(&item.file)?.contains(&candidate.file)
            };
            visible.then_some((candidate, notation))
        })
    }
    fn notation_groups(&self, item: &Declaration) -> Vec<Vec<String>> {
        if self.notations.is_empty() {
            return vec![];
        }
        let symbols: HashSet<_> = SYMBOL
            .find_iter(&item.syntax_text)
            .map(|m| m.as_str())
            .collect();
        let mut indexes = HashMap::new();
        let mut groups: Vec<Vec<String>> = vec![];
        for (candidate, notation) in self.visible_notations(item) {
            for token in &notation.tokens {
                let present = if simple(token) {
                    item.references
                        .iter()
                        .any(|r| &r.name == token && !r.receiver_field)
                } else {
                    symbols.contains(token.as_str())
                };
                if present {
                    let index = *indexes.entry(token).or_insert_with(|| {
                        groups.push(vec![]);
                        groups.len() - 1
                    });
                    if !groups[index].contains(&candidate.id) {
                        groups[index].push(candidate.id.clone());
                    }
                }
            }
        }
        groups
    }
    fn syntax_closure(&self, req: &Request) -> Syntax {
        let mut consumers: Vec<_> = self
            .declarations
            .iter()
            .enumerate()
            .filter(|(_, d)| req.keep.contains(&d.id))
            .map(|(i, _)| i)
            .collect();
        let mut visited: HashSet<_> = consumers
            .iter()
            .map(|&i| self.declarations[i].id.clone())
            .collect();
        let conditions = req.conditions.join("\n");
        let mut edges = HashMap::new();
        let mut conditional = vec![];
        let mut required = vec![];
        let mut cursor = 0;
        while cursor < consumers.len() {
            let item = &self.declarations[consumers[cursor]];
            cursor += 1;
            let extra = if item.id == req.target {
                conditions.as_str()
            } else {
                ""
            };
            let mut injected = syntax::tokens(extra, 0);
            for r in &mut injected {
                r.offset = item.parameters_offset;
            }
            let mut deps = vec![];
            let mut seen = HashSet::new();
            for (r, injected) in item
                .references
                .iter()
                .map(|r| (r, false))
                .chain(injected.iter().map(|r| (r, true)))
            {
                for id in self.groups(item, r).into_iter().flatten() {
                    if req.observe && injected {
                        conditional.push(id.clone());
                    }
                    if seen.insert(id.clone()) {
                        deps.push(id);
                    }
                }
            }
            if !self.notations.is_empty() {
                let text = if extra.is_empty() {
                    None
                } else {
                    Some(format!(
                        "{}\n{}",
                        item.syntax_text,
                        declarations::masked(extra)
                    ))
                };
                for (candidate, notation) in self.visible_notations(item) {
                    if notation.tokens.iter().any(|token| {
                        if simple(token) {
                            item.references
                                .iter()
                                .chain(&injected)
                                .any(|r| r.name == *token)
                        } else {
                            text.as_deref().unwrap_or(&item.syntax_text).contains(token)
                        }
                    }) {
                        if seen.insert(candidate.id.clone()) {
                            deps.push(candidate.id.clone());
                        }
                        if !required.contains(&candidate.id) {
                            required.push(candidate.id.clone());
                        }
                    }
                }
            }
            for id in &deps {
                if let Some(&i) = self.by_id.get(id)
                    && visited.insert(id.clone())
                {
                    consumers.push(i);
                }
            }
            if req.observe {
                edges.insert(item.id.clone(), deps);
            }
        }
        Syntax {
            consumers,
            visited,
            required,
            conditional,
            edges,
        }
    }

    pub fn select(&self, req: Request) -> Result<Selection, String> {
        let syntax = self.syntax_closure(&req);
        let mut roots: HashMap<_, _> = req.roots.iter().cloned().collect();
        for d in &self.declarations {
            if d.theorem
                && !req.keep.contains(&d.id)
                && d.references
                    .iter()
                    .any(|r| matches!(r.name.as_str(), "sorry" | "admit"))
            {
                roots
                    .entry(d.id.clone())
                    .or_insert_with(|| "draft-declaration".into());
            }
        }
        let mut removed: HashSet<_> = roots.keys().cloned().collect();
        let mut changed: Vec<_> = removed.iter().cloned().collect();
        if !req.conditions.is_empty() {
            changed.push(req.target.clone());
        }
        if !changed.is_empty() {
            let candidates: Vec<_> = self
                .declarations
                .iter()
                .enumerate()
                .filter(|(_, d)| !req.keep.contains(&d.id) && !removed.contains(&d.id))
                .collect();
            let mut rules: Vec<_> = candidates
                .iter()
                .map(|(_, d)| {
                    let groups = d
                        .references
                        .iter()
                        .flat_map(|r| self.groups(d, r))
                        .chain(self.notation_groups(d));
                    if d.notation {
                        Rule {
                            id: d.id.clone(),
                            any: vec![],
                            all: groups.collect(),
                        }
                    } else {
                        Rule {
                            id: d.id.clone(),
                            any: groups
                                .flatten()
                                .collect::<HashSet<_>>()
                                .into_iter()
                                .collect(),
                            all: vec![],
                        }
                    }
                })
                .collect();
            let direct = closure::propagate(&rules, &changed);
            removed.extend(direct.iter().cloned());
            changed.extend(direct);
            if self.providers.iter().any(|p| {
                removed.contains(&self.declarations[p.index].id)
                    || (!req.conditions.is_empty() && self.declarations[p.index].id == req.target)
            }) {
                let heads: HashSet<_> = syntax
                    .consumers
                    .iter()
                    .flat_map(|&i| {
                        self.declarations[i]
                            .references
                            .iter()
                            .map(|r| leaf(&r.name))
                    })
                    .collect();
                for ((i, d), rule) in candidates.into_iter().zip(&mut rules) {
                    if !removed.contains(&d.id)
                        && !syntax.visited.contains(&d.id)
                        && !self.providers.iter().any(|p| {
                            p.index == i
                                && p.context_names.iter().any(|n| heads.contains(n.as_str()))
                        })
                    {
                        rule.all.extend(self.implicit_groups(i as u32)?);
                    }
                }
                removed.extend(closure::propagate(&rules, &changed));
            }
        }
        let mut result = Selection::default();
        if req.observe {
            self.observe(&req, &syntax, &roots, &removed, &mut result);
        }
        result.removed = removed.into_iter().collect();
        result.removed.sort_unstable();
        result.required_notations = syntax.required;
        Ok(result)
    }

    fn observe(
        &self,
        req: &Request,
        syntax: &Syntax,
        roots: &HashMap<String, String>,
        removed: &HashSet<String>,
        result: &mut Selection,
    ) {
        let mut unique = HashMap::new();
        for (i, d) in self.declarations.iter().enumerate() {
            unique
                .entry(d.id.as_str())
                .and_modify(|v| *v = None)
                .or_insert((d.notation || !d.qualified_name.is_empty()).then_some(i));
        }
        let unique_index = |id: &str| unique.get(id).copied().flatten();
        result.closure = syntax
            .consumers
            .iter()
            .copied()
            .filter(|&i| {
                let d = &self.declarations[i];
                !d.qualified_name.is_empty() && unique_index(&d.id).is_some()
            })
            .collect();
        let mut pending: VecDeque<_> = std::iter::once(&req.target)
            .chain(&syntax.required)
            .chain(&syntax.conditional)
            .collect();
        let mut visited = HashSet::new();
        while let Some(id) = pending.pop_front() {
            if !visited.insert(id) {
                continue;
            }
            let Some(i) = unique_index(id) else {
                continue;
            };
            if let Some(reason) = roots.get(id) {
                if reason == "excluded-original-target"
                    && !self.declarations[i].qualified_name.is_empty()
                {
                    result.context.push(i);
                }
            } else if let Some(deps) = syntax.edges.get(id) {
                pending.extend(deps);
            }
        }
        let Some(root) = unique_index(&req.target) else {
            return;
        };
        if self.declarations[root].qualified_name != req.requested {
            return;
        }
        // Breadth first in source order. The first path to a given declaration wins.
        let mut parents = HashMap::from([(root, root)]);
        let mut queue = VecDeque::from([root]);
        while let Some(i) = queue.pop_front() {
            let d = &self.declarations[i];
            if i != root
                && let Some(reason) = roots.get(&d.id)
            {
                let mut route = vec![i];
                let mut j = i;
                while j != root {
                    j = parents[&j];
                    route.push(j);
                }
                route.reverse();
                result.routes.push((route, reason.clone()));
                continue;
            }
            let extra: Vec<Reference> = if i == root {
                std::iter::once(&req.task_type)
                    .chain(&req.conditions)
                    .flat_map(|s| syntax::tokens(s, 0))
                    .filter(|r| r.name.contains('.'))
                    .map(|r| Reference {
                        name: r.name,
                        offset: d.body_offset,
                        receiver_field: false,
                    })
                    .collect()
            } else {
                vec![]
            };
            let masked = declarations::masked(&d.source);
            let bound: HashSet<_> = LOCAL
                .captures_iter(&masked)
                .flat_map(|m| syntax::tokens(&m[1], 0))
                .map(|r| r.name)
                .collect();
            let mut seen = HashSet::new();
            let mut enqueue = |id: &str| {
                if removed.contains(id)
                    && let Some(j) = unique_index(id)
                    && let std::collections::hash_map::Entry::Vacant(e) = parents.entry(j)
                {
                    e.insert(i);
                    queue.push_back(j);
                }
            };
            for r in d.references.iter().chain(&extra) {
                if !seen.insert((
                    &r.name,
                    r.receiver_field,
                    d.bound_at(r.name.split('.').next().unwrap(), r.offset),
                )) || (!r.receiver_field && !r.name.contains('.') && bound.contains(&r.name))
                {
                    continue;
                }
                for group in self.groups(d, r) {
                    if let [id] = group.as_slice() {
                        enqueue(id);
                    }
                }
            }
            for group in self.notation_groups(d) {
                if let [id] = group.as_slice()
                    && let Some(j) = unique_index(id)
                {
                    let provider = &self.declarations[j];
                    if let Some(n) = &provider.parser
                        && n.tokens.len() == 1
                        && (!n.scoped
                            || d.namespace == provider.namespace
                            || d.namespace.starts_with(&format!("{}.", provider.namespace)))
                    {
                        enqueue(id);
                    }
                }
            }
        }
    }
}
