//! Resolve references against the named declarations visible to a projected proof.
pub mod graph;
mod instances;
pub mod snapshot;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Deserialize, Clone)]
pub struct Candidate {
    file: String,
    id: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Alias {
    pub(super) from: String,
    pub(super) to: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Open {
    pub(super) namespace: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) aliases: Option<Vec<Alias>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) excluded: Option<Vec<String>>,
}
impl Open {
    pub(super) fn names(&self, name: &str) -> Vec<String> {
        if let Some(aliases) = &self.aliases {
            return aliases
                .iter()
                .filter_map(|alias| {
                    let rest = name.strip_prefix(&alias.to)?;
                    (rest.is_empty() || rest.starts_with('.'))
                        .then(|| format!("{}.{}{rest}", self.namespace, alias.from))
                })
                .collect();
        }
        if self
            .excluded
            .as_ref()
            .is_some_and(|list| list.iter().any(|v| v == name))
        {
            return Vec::new();
        }
        vec![format!("{}.{name}", self.namespace)]
    }
}
#[derive(Clone, Deserialize)]
struct Binder {
    name: String,
    offset: usize,
    scope: usize,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Declaration {
    id: String,
    qualified_name: String,
    source: String,
    body_offset: usize,
    parser: Option<graph::Notation>,
    #[serde(skip)]
    syntax_text: String,
    start_offset: usize,
    parameters_offset: usize,
    result_offset: usize,
    result_type: String,
    parameters: String,
    theorem: bool,
    instance: bool,
    notation: bool,
    references: Vec<Reference>,
    file: String,
    namespace: String,
    opens: Vec<Open>,
    bound: Vec<Binder>,
}
impl Declaration {
    fn bound_at(&self, name: &str, offset: usize) -> bool {
        self.bound
            .iter()
            .any(|b| b.name == name && (b.offset == offset || b.scope <= offset))
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub(super) name: String,
    pub(super) offset: usize,
    pub(super) receiver_field: bool,
}
pub struct Lookup {
    by_id: HashMap<String, usize>,
    providers: Vec<instances::Provider>,
    notations: Vec<usize>,
    declarations: Vec<Declaration>,
    visible: HashMap<String, HashSet<String>>,
    names: HashMap<String, Vec<Candidate>>,
    fields: HashMap<String, Vec<Candidate>>,
}
impl Lookup {
    pub fn new(
        mut declarations: Vec<Declaration>,
        visible: HashMap<String, HashSet<String>>,
        bindings: Vec<(String, Vec<Candidate>)>,
    ) -> Self {
        let mut fields: HashMap<String, Vec<Candidate>> = HashMap::new();
        for (name, candidates) in &bindings {
            fields
                .entry(super::leaf(name).to_owned())
                .or_default()
                .extend(candidates.iter().cloned());
        }
        let notations: Vec<_> = declarations
            .iter()
            .enumerate()
            .filter(|(_, d)| d.parser.is_some())
            .map(|(i, _)| i)
            .collect();
        if !notations.is_empty() {
            for d in &mut declarations {
                let syntax = if d.notation {
                    let start = theoremos_lean::offsets::Offsets::new(&d.source)
                        .byte(d.body_offset - d.start_offset)
                        .ok();
                    start.and_then(|start| d.source.get(start..)).unwrap_or("")
                } else {
                    &d.source
                };
                d.syntax_text = theoremos_lean::declarations::masked(syntax);
            }
        }
        let by_id = declarations
            .iter()
            .enumerate()
            .map(|(i, d)| (d.id.clone(), i))
            .collect();
        let mut lookup = Self {
            by_id,
            providers: vec![],
            notations,
            declarations,
            visible,
            names: bindings.into_iter().collect(),
            fields,
        };
        lookup.providers = lookup.providers();
        lookup
    }
    fn candidates(
        &self,
        file: &str,
        values: Option<&Vec<Candidate>>,
        prefer_own: bool,
    ) -> Vec<String> {
        let Some(files) = self.visible.get(file) else {
            return vec![];
        };
        let Some(values) = values else { return vec![] };
        let own = prefer_own && values.iter().any(|v| v.file == file);
        let mut seen = HashSet::new();
        values
            .iter()
            .filter(|v| {
                if own {
                    v.file == file
                } else {
                    files.contains(&v.file)
                }
            })
            .filter(|v| seen.insert(&v.id))
            .map(|v| v.id.clone())
            .collect()
    }
    fn resolve(&self, d: &Declaration, name: &str) -> Vec<String> {
        let find = |n: &str| self.candidates(&d.file, self.names.get(n), true);
        if let Some(name) = name.strip_prefix("_root_.") {
            return find(name);
        }
        let mut ns = d.namespace.as_str();
        while !ns.is_empty() {
            let found = find(&format!("{ns}.{name}"));
            if !found.is_empty() {
                return found;
            }
            ns = ns.rsplit_once('.').map_or("", |(parent, _)| parent);
        }
        let mut result = find(name);
        if name.contains('.') && !result.is_empty() {
            return result;
        }
        for open in &d.opens {
            for name in open.names(name) {
                for id in find(&name) {
                    if !result.contains(&id) {
                        result.push(id);
                    }
                }
            }
        }
        result
    }
    fn groups(&self, declaration: &Declaration, r: &Reference) -> Vec<Vec<String>> {
        let name = r.name.as_str();
        if !r.receiver_field && !name.contains('.') && declaration.bound_at(name, r.offset) {
            return vec![];
        }
        let mut found = Vec::new();
        let mut first_field = 0;
        if !r.receiver_field {
            first_field = name.find('.').map_or(name.len(), |i| i + 1);
            let mut prefix = name;
            loop {
                if prefix.contains('.') || !declaration.bound_at(prefix, r.offset) {
                    let candidates = self.resolve(declaration, prefix);
                    if !candidates.is_empty() {
                        found.push(candidates);
                        first_field = (prefix.len() + 1).min(name.len());
                        break;
                    }
                }
                let Some((parent, _)) = prefix.rsplit_once('.') else {
                    break;
                };
                prefix = parent;
            }
        }
        if !name.starts_with("_root_.") {
            for field in name[first_field..].split('.').filter(|v| !v.is_empty()) {
                let candidates = self.candidates(&declaration.file, self.fields.get(field), false);
                if !candidates.is_empty() {
                    found.push(candidates)
                }
            }
        }
        found
    }
}
