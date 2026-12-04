//! Build reusable Lean library packs from local repository revisions and saved runs.
mod cli;
mod prune;
use crate::{
    author::pack::{self, Pack, Requirement, Source},
    catalog::{self, Origin},
    io,
    terms::re,
};
pub use cli::run;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::Path,
    time::Duration,
};

type Env = HashMap<String, String>;
type Result<T> = std::result::Result<T, String>;
fn reason(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Input {
    #[serde(default)]
    files: Vec<String>,
    state_file: Option<String>,
    repository: Option<String>,
    commit: Option<String>,
    into: Option<String>,
    base: Option<Pack>,
    #[serde(default)]
    keep_originals: bool,
    #[serde(default)]
    drop_unproved: bool,
    #[serde(default)]
    module_paths: BTreeMap<String, String>,
}
pub(crate) struct Git<'a> {
    env: &'a Env,
    rt: tokio::runtime::Runtime,
    root: String,
}
impl<'a> Git<'a> {
    pub(crate) fn new(root: String, env: &'a Env) -> Result<Self> {
        Ok(Self {
            env,
            rt: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(reason)?,
            root,
        })
    }
    pub(crate) fn read(&self, args: &[&str], limit: usize, code: &str) -> Result<String> {
        self.bytes(args, limit, code)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }
    pub(crate) fn bytes(&self, args: &[&str], limit: usize, code: &str) -> Result<Vec<u8>> {
        let args = args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let result = self.rt.block_on(theoremos_solver::git::run(
            &self.root,
            &args,
            self.env,
            &[],
            limit,
            Duration::from_secs(30),
        ));
        if result.error.is_some() || !result.status.is_some_and(|s| s.success()) {
            return Err(code.to_owned());
        }
        Ok(result.stdout)
    }
    fn source(&self, commit: &str, file: &str, code: &str) -> Result<String> {
        self.read(
            &["show", &format!("{commit}:{file}")],
            4 * 1024 * 1024 + 1,
            code,
        )
    }
}
fn valid_into(into: &str) -> bool {
    re!(r"^[A-Z][A-Za-z0-9_]*(?:/[A-Z][A-Za-z0-9_]*)*$").is_match(into)
}
fn sorted(files: Vec<String>) -> Vec<String> {
    let mut files = files;
    files.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    files.dedup();
    files
}
fn rewrite(source: &str, mut target: impl FnMut(&str) -> Result<Option<String>>) -> Result<String> {
    let mut chars = source.char_indices();
    let mut offset = 0;
    let mut byte_at = |units| {
        while offset < units {
            let Some((_, c)) = chars.next() else {
                break;
            };
            offset += c.len_utf16();
        }
        source.len() - chars.as_str().len()
    };
    let spans = theoremos_lean::header::header(source)?
        .imports
        .into_iter()
        .map(|span| (byte_at(span.start)..byte_at(span.end), span.name))
        .collect::<Vec<_>>();
    let mut result = source.to_owned();
    for (range, name) in spans.into_iter().rev() {
        if let Some(replacement) = target(&name)? {
            result.replace_range(range, &replacement);
        }
    }
    Ok(result)
}
pub(crate) fn merge(packs: impl IntoIterator<Item = Pack>) -> Result<Pack> {
    let mut modules = Vec::new();
    let mut requires = BTreeMap::new();
    for pack in packs {
        modules.extend(pack.modules);
        for requirement in pack.requires.into_iter().flatten() {
            let file = requirement.file;
            if requires
                .insert(file.clone(), requirement.digest.clone())
                .is_some_and(|d| d != requirement.digest)
            {
                return Err(format!("math_library_pack_requirement_conflict: {file}"));
            }
        }
    }
    let pack = Pack {
        schema: pack::SCHEMA.to_owned(),
        modules,
        requires: (!requires.is_empty()).then(|| {
            requires
                .into_iter()
                .map(|(file, digest)| Requirement { file, digest })
                .collect()
        }),
    };
    pack::validate(&pack)?;
    Ok(pack)
}
fn with_base(pack: Pack, base: Option<Pack>) -> Result<Pack> {
    if let Some(base) = base {
        merge([base, pack])
    } else {
        pack::validate(&pack)?;
        Ok(pack)
    }
}
fn upstream(input: Input, env: &Env) -> Result<Pack> {
    let root =
        fs::canonicalize(input.repository.ok_or("upstream requires --repo")?).map_err(reason)?;
    let rev = input.commit.as_deref().unwrap_or_default();
    if !re!(r"^[A-Za-z0-9._/-]{1,256}$").is_match(rev) || rev.starts_with('-') {
        return Err("math_library_upstream_commit_invalid".into());
    }
    let git = Git::new(root.to_string_lossy().into_owned(), env)?;
    let commit = git
        .read(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{rev}^{{commit}}"),
            ],
            4096,
            "math_library_upstream_commit_unavailable",
        )?
        .trim()
        .to_owned();
    let label = git
        .read(
            &["config", "--get", "remote.origin.url"],
            4096,
            "git config",
        )
        .map(|s| {
            re!(r"^(https?://)[^/@]*@")
                .replace(s.trim(), "${1}")
                .into_owned()
        })
        .unwrap_or_else(|_| git.root.clone());
    let label = String::from_utf16_lossy(&label.encode_utf16().take(512).collect::<Vec<_>>());
    let into = input.into.as_deref().unwrap_or("Upstream");
    if !valid_into(into) {
        return Err("math_library_upstream_into_invalid".into());
    }
    let selected = sorted(input.files);
    if selected.is_empty() {
        return Err("math_library_upstream_files_required".into());
    }
    let mut renamed = HashMap::new();
    for file in &selected {
        if !catalog::relative_path(file) || !file.ends_with(".lean") {
            return Err(format!("math_library_upstream_file_invalid: {file}"));
        }
        renamed.insert(
            pack::import_name(file),
            pack::import_name(&format!("Submission/Library/{into}/{file}")),
        );
    }
    let mut modules = Vec::new();
    for file in selected {
        let original = git.source(
            &commit,
            &file,
            &format!("math_library_upstream_source_unavailable: {file}"),
        )?;
        let source = rewrite(&original, |raw| {
            Ok(renamed.get(&raw.replace(['«', '»'], "")).cloned())
        })?;
        let origin = Origin::Upstream {
            repository: label.clone(),
            commit: commit.clone(),
            file: file.clone(),
        };
        modules.push(Source {
            file: format!("Submission/Library/{into}/{file}"),
            source,
            origin,
        });
    }
    with_base(
        Pack {
            schema: pack::SCHEMA.into(),
            modules,
            requires: None,
        },
        input.base,
    )
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Problem {
    project_relative: String,
    owned_files: Vec<String>,
    trusted_files: HashMap<String, String>,
    declarations: HashMap<String, Vec<Declaration>>,
    #[serde(default)]
    frozen_files: HashMap<String, String>,
    receipt_digest: Option<Value>,
}
#[derive(Deserialize)]
struct Declaration {
    name: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    run_id: String,
    worktree: String,
    environment_digest: Option<Value>,
    cooperation: Option<Value>,
    problem: Problem,
}
fn hash(value: &Option<Value>) -> Option<String> {
    value
        .as_ref()?
        .as_str()
        .filter(|s| catalog::digest(s))
        .map(str::to_owned)
}
fn extract(input: Input, env: &Env) -> Result<Pack> {
    let file = input
        .state_file
        .as_deref()
        .ok_or("extract requires --state")?;
    let text = io::text(&io::absolute(Path::new(file))?, 64 * 1024 * 1024)?;
    let state: State =
        serde_json::from_str(&text).map_err(|_| "math_library_extract_state_invalid")?;
    let problem = state.problem;
    let commit=input.commit.as_deref().or_else(||state.cooperation.as_ref()?.get("canonicalCommit")?.as_str()).filter(|s|matches!(s.len(),40|64)&&catalog::hex(s)).ok_or("math_library_extract_commit_required: pass --commit when the run has no canonical commit")?;
    let into = input.into.unwrap_or_else(|| {
        format!(
            "Run{}",
            state
                .run_id
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .take(12)
                .collect::<String>()
        )
    });
    if !valid_into(&into) {
        return Err("math_library_extract_into_invalid".into());
    }
    let selected = sorted(input.files);
    if selected.is_empty() {
        return Err("math_library_extract_files_required".into());
    }
    for file in &selected {
        if !problem.owned_files.contains(file) || !file.ends_with(".lean") {
            return Err(format!("math_library_extract_not_owned: {file}"));
        }
        if problem.frozen_files.contains_key(file) {
            return Err(format!(
                "math_library_extract_frozen: {file} is already a library module; pass its pack as --base"
            ));
        }
    }
    for (file, target) in &input.module_paths {
        if !selected.contains(file) || !catalog::module_file(target) {
            return Err(format!("math_library_extract_module_path_invalid: {file}"));
        }
    }
    let destination = |file: &str| {
        input.module_paths.get(file).cloned().unwrap_or_else(|| {
            format!(
                "Submission/Library/{into}/{}",
                file.strip_prefix("Submission/").unwrap_or(file)
            )
        })
    };
    let renamed: HashMap<_, _> = selected
        .iter()
        .map(|file| {
            (
                pack::import_name(file),
                pack::import_name(&destination(file)),
            )
        })
        .collect();
    let originals = problem
        .declarations
        .iter()
        .filter(|(file, _)| !input.keep_originals && !problem.frozen_files.contains_key(*file))
        .flat_map(|(_, items)| items.iter().map(|d| d.name.rsplit('.').next().unwrap()))
        .collect();
    let git = Git::new(state.worktree, env)?;
    let read = |file: &str| {
        let prefix = problem.project_relative.trim_end_matches('/');
        let path = if prefix == "." || prefix.is_empty() {
            file.to_owned()
        } else {
            format!("{prefix}/{file}")
        };
        git.source(
            commit,
            &path,
            &format!("math_library_extract_source_unavailable: {file}"),
        )
    };
    let mut required = BTreeSet::new();
    let mut sources = Vec::new();
    for file in selected {
        let original = read(&file)?;
        let rewritten = rewrite(&original, |raw| {
            let plain = raw.replace(['«', '»'], "");
            let target = theoremos_lean::sources::module_file(raw)?;
            if let Some(name) = renamed.get(&plain) {
                return Ok(Some(name.clone()));
            }
            if problem.frozen_files.contains_key(&target) {
                if !input
                    .base
                    .as_ref()
                    .is_some_and(|p| p.modules.iter().any(|m| m.file == target))
                {
                    return Err(format!(
                        "math_library_extract_base_required: {file} imports {plain}"
                    ));
                }
            } else if problem.owned_files.contains(&target) {
                return Err(format!(
                    "math_library_extract_import_not_selected: {file} imports {plain}"
                ));
            } else if problem.trusted_files.contains_key(&target) {
                let mut pending = vec![target];
                while let Some(item) = pending.pop() {
                    if !required.insert(item.clone()) {
                        continue;
                    }
                    for name in pack::imports(&read(&item)?)? {
                        let dep = theoremos_lean::sources::module_file(&name)?;
                        if problem.trusted_files.contains_key(&dep) {
                            pending.push(dep);
                        }
                    }
                }
            }
            Ok(None)
        })?;
        sources.push((file, rewritten));
    }
    let selected = prune::prune(&sources, &originals, input.drop_unproved)?;
    let modules = sources
        .into_iter()
        .zip(selected)
        .map(|((file, _), (source, dropped))| Source {
            file: destination(&file),
            source,
            origin: Origin::Run {
                run_id: state.run_id.clone(),
                commit: commit.into(),
                file,
                receipt_digest: hash(&problem.receipt_digest),
                environment_digest: hash(&state.environment_digest),
                dropped: (!dropped.is_empty()).then_some(dropped),
            },
        })
        .collect();
    let requires = (!required.is_empty()).then(|| {
        required
            .into_iter()
            .map(|file| Requirement {
                digest: problem.trusted_files[&file].clone(),
                file,
            })
            .collect()
    });
    with_base(
        Pack {
            schema: pack::SCHEMA.into(),
            modules,
            requires,
        },
        input.base,
    )
}
pub fn build(command: &str, input: Value, env: &Env) -> Result<Value> {
    let input: Input = serde_json::from_value(input).map_err(reason)?;
    match command {
        "extract" => extract(input, env),
        "upstream" => upstream(input, env),
        _ => Err(format!("Unknown library-pack command: {command}")),
    }
    .map(|p| json!(p))
}
