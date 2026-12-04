use super::super::{catalog::Catalog, search::select_modules, terms};
use super::{interfaces, pack};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Options {
    pub source: String,
    pub task: String,
    pub environment_digest: String,
    pub root_limit: Option<f64>,
    pub automatic: Option<bool>,
    #[serde(default)]
    pub required_files: Vec<String>,
    #[serde(default)]
    pub retained_sources: HashMap<String, String>,
}
struct Selection<'a> {
    catalog: &'a Catalog,
    by_file: HashMap<&'a str, usize>,
    unavailable: HashSet<usize>,
    selected: BTreeSet<String>,
    roots: BTreeSet<String>,
    omitted: Vec<Value>,
    bytes: usize,
    retained_count: usize,
}
impl<'a> Selection<'a> {
    fn new(
        catalog: &'a Catalog,
        owned: &interfaces::Interfaces,
        retained: &HashMap<String, String>,
    ) -> Self {
        let modules = &catalog.manifest.modules;
        let by_file: HashMap<_, _> = modules
            .iter()
            .enumerate()
            .map(|(i, m)| (m.file.as_str(), i))
            .collect();
        let mut dependents = vec![vec![]; modules.len()];
        for (i, module) in modules.iter().enumerate() {
            for imported in &module.imports {
                dependents[by_file[imported.as_str()]].push(i);
            }
        }
        let mut pending: Vec<_> = owned
            .declarations
            .iter()
            .filter_map(|n| catalog.declarations.get(n).copied())
            .collect();
        for (file, source) in retained {
            for name in interfaces::inspect(source, file).declarations {
                if let Some(index) = catalog.declarations.get(&name) {
                    pending.push(*index);
                }
            }
        }
        let mut unavailable = HashSet::new();
        while let Some(i) = pending.pop() {
            if unavailable.insert(i) {
                pending.extend_from_slice(&dependents[i]);
            }
        }
        Self {
            catalog,
            by_file,
            unavailable,
            selected: BTreeSet::new(),
            roots: BTreeSet::new(),
            omitted: vec![],
            bytes: retained.values().map(String::len).sum(),
            retained_count: retained.len(),
        }
    }
    fn include(&mut self, i: usize, required: bool) -> Result<bool, String> {
        let modules = &self.catalog.manifest.modules;
        let file = &modules[i].file;
        if self.unavailable.contains(&i) {
            return if required {
                Err(format!("math_library_catalog_declaration_conflict: {file}"))
            } else {
                Ok(false)
            };
        }
        let mut closure = HashSet::new();
        let mut pending = vec![i];
        let mut bytes = 0;
        while let Some(j) = pending.pop() {
            let m = &modules[j];
            if self.selected.contains(&m.file) || !closure.insert(j) {
                continue;
            }
            bytes += m.bytes as usize;
            pending.extend(m.imports.iter().map(|name| self.by_file[name.as_str()]));
        }
        if self.retained_count + self.selected.len() + closure.len() > pack::MAX_MODULES
            || self.bytes + bytes > pack::MAX_BYTES
        {
            if required {
                return Err(format!("math_library_catalog_installation_budget: {file}"));
            }
            if self.omitted.len() < 32 {
                self.omitted
                    .push(json!({"file":file,"reason":"installation-budget"}));
            }
            return Ok(false);
        }
        self.selected
            .extend(closure.into_iter().map(|j| modules[j].file.clone()));
        self.roots.insert(file.clone());
        self.bytes += bytes;
        Ok(true)
    }
}
fn limited(text: &str, budget: usize) -> &str {
    &text[..text.floor_char_boundary(budget.min(text.len()))]
}
pub(super) fn select(catalog: &Catalog, options: &Options) -> Result<Value, String> {
    if options.environment_digest != catalog.manifest.environment_digest {
        return Err("math_library_catalog_environment_changed".into());
    }
    let limit = if options.automatic == Some(false) {
        0
    } else {
        let limit = options.root_limit.unwrap_or(4.);
        if !(1.0..=32.0).contains(&limit) || limit.fract() != 0. {
            return Err("math_library_catalog_root_limit".into());
        }
        limit as usize
    };
    let (source, task) = (options.source.as_str(), options.task.as_str());
    let owned = interfaces::inspect(source, "Submission.lean");
    let mut selection = Selection::new(catalog, &owned, &options.retained_sources);
    let mut files = options.required_files.clone();
    for module in pack::imports(source)?
        .iter()
        .filter(|n| n.starts_with("Submission.Library."))
    {
        files.push(theoremos_lean::sources::module_file(module)?);
    }
    for file in files {
        match selection.by_file.get(file.as_str()) {
            Some(index) => {
                selection.include(*index, true)?;
            }
            None if options.retained_sources.contains_key(&file) => (),
            None => return Err(format!("math_library_catalog_module_missing: {file}")),
        }
    }
    let mut attempted = HashSet::new();
    let mut count = 0;
    let include = |i: usize,
                   selection: &mut Selection<'_>,
                   attempted: &mut HashSet<usize>|
     -> Result<bool, String> {
        if selection
            .selected
            .contains(&catalog.manifest.modules[i].file)
            || !attempted.insert(i)
        {
            return Ok(false);
        }
        selection.include(i, false)
    };
    for n in terms::named(task) {
        if count == limit {
            break;
        }
        if let Some(&i) = catalog.declarations.get(n)
            && include(i, &mut selection, &mut attempted)?
        {
            count += 1;
            if count == limit {
                break;
            }
        }
    }
    if count < limit {
        let mut requests: Vec<_> = owned
            .goals
            .iter()
            .take(7)
            .map(|g| (String::new(), limited(g, 16000).to_owned()))
            .collect();
        if !task.trim().is_empty() {
            requests.push((limited(task, 4000).to_owned(), String::new()));
        }
        let results = select_modules(catalog, &requests, &selection.unavailable);
        'rank: for rank in 0..32 {
            for group in &results {
                if let Some(file) = group.get(rank)
                    && include(
                        selection.by_file[file.as_str()],
                        &mut selection,
                        &mut attempted,
                    )?
                {
                    count += 1;
                    if count == limit {
                        break 'rank;
                    }
                }
            }
        }
    }
    let mut lock = json!({"schema":"theorem-os.library-selection.v1"});
    lock.as_object_mut()
        .unwrap()
        .extend(catalog.identity.as_object().unwrap().clone());
    lock["roots"] = json!(selection.roots);
    lock["omitted"] = json!(selection.omitted);
    lock["modules"] = json!(
        selection
            .selected
            .into_iter()
            .map(|file| {
                let m = &catalog.manifest.modules[selection.by_file[file.as_str()]];
                json!({"file":file,"sha256":m.sha256})
            })
            .collect::<Vec<_>>()
    );
    Ok(lock)
}

pub(super) fn materialize(catalog: &Catalog, lock: &Value) -> Result<Option<pack::Pack>, String> {
    let changed = "math_library_catalog_selection_changed";
    if lock["schema"] != "theorem-os.library-selection.v1"
        || catalog
            .identity
            .as_object()
            .unwrap()
            .iter()
            .any(|(k, v)| lock.get(k) != Some(v))
    {
        return Err(changed.into());
    }
    let rows = lock["modules"].as_array().ok_or(changed)?;
    let by_file: HashMap<_, _> = catalog
        .manifest
        .modules
        .iter()
        .map(|m| (m.file.as_str(), m))
        .collect();
    let selected = rows
        .iter()
        .map(|row| {
            let m = by_file
                .get(row["file"].as_str().ok_or(changed)?)
                .ok_or(changed)?;
            if row["sha256"] != m.sha256 {
                return Err(changed);
            }
            Ok(*m)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if selected.len() > pack::MAX_MODULES
        || selected.iter().map(|m| m.bytes as usize).sum::<usize>() > pack::MAX_BYTES
    {
        return Err("math_library_catalog_installation_budget".into());
    }
    if selected.is_empty() {
        return Ok(None);
    }
    let mut modules = Vec::new();
    for m in selected {
        modules.push(pack::Source {
            file: m.file.clone(),
            source: catalog.source(m)?,
            origin: m.origin.clone(),
        });
    }
    let pack = pack::Pack {
        schema: pack::SCHEMA.into(),
        modules,
        requires: None,
    };
    pack::validate(&pack)?;
    Ok(Some(pack))
}
