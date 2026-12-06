//! Apply the frozen source contract before checking current solver-owned files.
use crate::{
    configuration::canonical,
    declarations::{self, Mode, Region, whitespace},
    header::header,
    sources,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

static MATHLIB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Mathlib(?:\.[A-Za-z_][A-Za-z0-9_']*)*$").unwrap());
static OWNED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Z][A-Za-z0-9_]*(?:/[A-Z][A-Za-z0-9_]*)*\.lean$").unwrap());
static QUERY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#check[ \t]+[\p{L}_][\p{L}\p{M}\p{N}_'.]*$").unwrap());
static SYNTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#synth[ \t]+[\p{L}_][\p{L}\p{M}\p{N}_'.]*(.*)$").unwrap());
static BARE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[\p{L}_][\p{L}\p{M}\p{N}_'.]*|[0-9]+)$").unwrap());
static MODIFIER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u:\b)noncomputable[ \t]+$").unwrap());
static SPACES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""(?:\\.|[^"\\])*"|[ \t]+"#).unwrap());
type Result<T> = std::result::Result<T, Value>;
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn general(message: impl ToString) -> Value {
    json!({"message":message.to_string()})
}
fn violation(file: &str, message: &str, declaration: Option<&str>) -> Value {
    json!({"file":file,"message":message,"declaration":declaration})
}
fn member<'a>(map: &'a Value, field: &str) -> Result<&'a Map<String, Value>> {
    map[field]
        .as_object()
        .ok_or_else(|| general(format!("invalid frozen source {field}")))
}
fn project_file(root: &Path, relative: &str) -> Result<PathBuf> {
    if relative.is_empty()
        || Path::new(relative)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(general("math_path_invalid"));
    }
    let file = root.join(relative);
    canonical(&file).map_err(general)?;
    Ok(file)
}
pub fn read_source(file: &Path) -> std::result::Result<Vec<u8>, Value> {
    fs::read(file).map_err(|e| {
        let errno = e.raw_os_error().map(|code| -code);
        json!({"message":crate::file_error(e, "open", file), "errno":errno, "syscall":"open", "path":file})
    })
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Original {
    name: String,
    qualified_name: Option<String>,
    header: String,
    body: Option<String>,
}
fn valid_bare(word: &str) -> bool {
    word.is_empty()
        || (BARE.is_match(word)
            && !matches!(
                word,
                "import"
                    | "public"
                    | "private"
                    | "meta"
                    | "namespace"
                    | "section"
                    | "end"
                    | "theorem"
                    | "lemma"
                    | "def"
                    | "example"
                    | "abbrev"
                    | "opaque"
                    | "instance"
                    | "inductive"
                    | "structure"
                    | "class"
                    | "axiom"
                    | "constant"
                    | "variable"
                    | "universe"
                    | "open"
                    | "export"
                    | "set_option"
                    | "attribute"
                    | "noncomputable"
                    | "unsafe"
                    | "syntax"
                    | "macro"
                    | "elab"
                    | "notation"
                    | "infix"
                    | "infixl"
                    | "infixr"
                    | "prefix"
                    | "postfix"
                    | "initialize"
                    | "builtin_initialize"
            ))
}
fn instance_query(line: &str) -> bool {
    let Some(c) = SYNTH.captures(line) else {
        return false;
    };
    let rest = &c[1];
    if rest.contains(['"', '`', '#', ';']) {
        return false;
    }
    let (mut word, mut depth) = (String::new(), 0i32);
    for c in rest.chars() {
        match c {
            '(' => {
                if depth == 0 && !valid_bare(&word) {
                    return false;
                }
                word.clear();
                depth += 1;
            }
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            ' ' | '\t' if depth == 0 => {
                if !valid_bare(&word) {
                    return false;
                }
                word.clear();
            }
            c if depth == 0 => word.push(c),
            _ => (),
        }
    }
    depth == 0 && valid_bare(&word)
}

fn example_line(source: &str) -> Option<usize> {
    declarations::masked(source)
        .lines()
        .position(|line| {
            line.trim_start()
                .strip_prefix("example")
                .is_some_and(|tail| {
                    tail.starts_with(|ch: char| ch.is_whitespace() || "([{⦃:".contains(ch))
                        || tail.is_empty()
                })
        })
        .map(|index| index + 1)
}

/// Normalize surrounding whitespace and comments for source context comparison.
pub fn normalize_comments(source: &str) -> String {
    declarations::without_comments(source)
        .split('\n')
        .filter_map(|line| {
            let line = line.trim_matches(whitespace);
            (!line.is_empty()).then(|| {
                SPACES
                    .replace_all(line, |c: &regex::Captures<'_>| {
                        if c[0].starts_with('"') {
                            c[0].to_owned()
                        } else {
                            " ".into()
                        }
                    })
                    .into_owned()
            })
        })
        .collect::<Vec<_>>()
        .join("\n")
}

struct Contract<'a> {
    original: Vec<Original>,
    qualified: HashMap<usize, &'a str>,
    source: &'a str,
    added_imports: HashSet<&'a str>,
    context: &'a Value,
    context_digest: &'a Value,
}
impl Contract<'_> {
    fn check(&self, regions: &[Region<'_>]) -> (Option<&Original>, bool) {
        let mut matched = HashSet::new();
        let mut changed = None;
        for original in &self.original {
            let mut matches = regions.iter().filter(|r| {
                r.name == original.name
                    && original
                        .qualified_name
                        .as_deref()
                        .is_none_or(|q| self.qualified.get(&r.start).copied() == Some(q))
            });
            let first = matches.next();
            if let Some(r) = first {
                matched.insert(r.start);
            }
            let mut multiple = false;
            for other in matches {
                matched.insert(other.start);
                multiple = true;
            }
            if changed.is_none()
                && (multiple
                    || first.is_none_or(|r| {
                        r.declaration_type != original.header
                            || original.body.as_deref().is_some_and(|body| {
                                !body.is_empty()
                                    && digest(self.source[r.body..r.end].trim_matches(whitespace))
                                        != body
                            })
                    }))
            {
                changed = Some(original);
            }
        }
        let context = source_context(self.source, regions, &matched, &self.added_imports);
        let context_ok = self.context_digest == digest(&context).as_str()
            || self.context.as_str().is_some_and(|original| {
                self.context_digest == digest(original).as_str()
                    && normalize_comments(&context) == normalize_comments(original)
            });
        (changed, context_ok)
    }
}

/// Build the original source context using the same projection as the verifier.
pub fn original_context(source: &str, regions: &[Region<'_>]) -> String {
    let matched = regions.iter().map(|r| r.start).collect();
    source_context(source, regions, &matched, &HashSet::new())
}

/// Project the surrounding context, retaining only the specified declaration
/// headers and omitting explicitly allowed added imports and read-only queries.
pub fn source_context(
    source: &str,
    regions: &[Region<'_>],
    matched: &HashSet<usize>,
    added_imports: &HashSet<&str>,
) -> String {
    let mut frozen = String::new();
    let mut cursor = 0;
    for r in regions {
        // Nested regions may overlap. JavaScript slice then contributes no context.
        let context = source.get(cursor..r.start).unwrap_or("");
        if matched.contains(&r.start) {
            frozen.push_str(context);
            frozen.push_str(&r.declaration_type);
            frozen.push('\n');
        } else {
            frozen.push_str(&MODIFIER.replace(context, ""));
        }
        cursor = r.end;
    }
    frozen.push_str(&source[cursor..]);
    frozen
        .split('\n')
        .map(|s| s.trim_matches(whitespace))
        .filter(|line| {
            if line.is_empty() || QUERY.is_match(line) || instance_query(line) {
                return false;
            }
            let module = line.strip_prefix("import").and_then(|rest| {
                rest.starts_with([' ', '\t'])
                    .then(|| rest.trim_start_matches([' ', '\t']))
            });
            !module.is_some_and(|name| added_imports.contains(name))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn local_imports(
    problem: &Value,
    declarations: &Map<String, Value>,
    trusted: &Map<String, Value>,
) -> HashSet<String> {
    let mut local = HashSet::new();
    if let Some(imports) = problem["sourceImports"].as_object() {
        for name in imports
            .values()
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(Value::as_str)
        {
            let file = format!("{}.lean", name.replace('.', "/"));
            if sources::allowed(&file) && trusted.contains_key(&file) {
                local.insert(name.to_owned());
            }
        }
    }
    for file in declarations
        .keys()
        .filter(|f| sources::allowed(f) && OWNED.is_match(f))
    {
        local.insert(file.trim_end_matches(".lean").replace('/', "."));
    }
    local
}

pub fn proof_imports(problem: &Value, source: &str) -> std::result::Result<Vec<String>, String> {
    let local = local_imports(
        problem,
        problem["declarations"]
            .as_object()
            .ok_or("math_task_source_invalid")?,
        problem["trustedFiles"]
            .as_object()
            .ok_or("math_task_source_invalid")?,
    );
    Ok(header(source)?
        .imports
        .into_iter()
        .map(|item| item.name)
        .filter(|name| local.contains(name) || MATHLIB.is_match(name))
        .collect())
}

pub fn check(root: &Path, problem: &Value) -> Result<()> {
    let trusted = member(problem, "trustedFiles")?;
    let declarations = member(problem, "declarations")?;
    let structure = member(problem, "sourceStructure")?;
    for (relative, hash) in trusted {
        let file = project_file(root, relative)?;
        if hash != &digest(read_source(&file)?) {
            return Err(general("math_trusted_source_changed"));
        }
    }
    let mut frozen_files = HashSet::new();
    let mut frozen_names = HashSet::new();
    if let Some(frozen) = problem["frozenFiles"].as_object() {
        for (relative, hash) in frozen {
            let file = project_file(root, relative)?;
            let bytes = fs::read(&file)
                .ok()
                .filter(|b| hash == &digest(b))
                .ok_or_else(|| violation(relative, "math_library_module_changed", None))?;
            let raw = String::from_utf8_lossy(&bytes);
            frozen_names.extend(declarations::qualified_names(
                &raw,
                &declarations::scan(&raw, Mode::Named),
            ));
            frozen_files.insert(relative.as_str());
        }
    }
    let local = local_imports(problem, declarations, trusted);
    let mut added_import_file = None;
    let mut conflict = None;
    for (relative, originals) in declarations {
        if frozen_files.contains(relative.as_str()) {
            continue;
        }
        let bytes = read_source(&project_file(root, relative)?)?;
        let source = String::from_utf8_lossy(&bytes);
        let header = header(&source).map_err(general)?;
        let original_imports = problem["sourceImports"][relative].as_array();
        let added: HashSet<_> = header
            .imports
            .iter()
            .map(|i| i.name.as_str())
            .filter(|i| local.contains(*i) || MATHLIB.is_match(i))
            .filter(|i| {
                !original_imports.is_some_and(|items| items.iter().any(|original| original == *i))
            })
            .collect();
        if !added.is_empty() {
            added_import_file = Some(relative);
        }
        let regions = declarations::scan(&source, Mode::Named);
        let names = declarations::qualified_names(&source, &regions);
        if conflict.is_none()
            && let Some(name) = names.iter().find(|q| frozen_names.contains(*q))
        {
            conflict = Some(violation(
                relative,
                "math_library_declaration_redeclared",
                Some(name),
            ));
        }
        let contract = Contract {
            original: serde_json::from_value(originals.clone()).map_err(general)?,
            source: &source,
            qualified: regions
                .iter()
                .zip(&names)
                .map(|(r, q)| (r.start, q.as_str()))
                .collect(),
            added_imports: if original_imports.is_some() {
                added
            } else {
                HashSet::new()
            },
            context: &problem["sourceContexts"][relative],
            context_digest: structure.get(relative).unwrap_or(&Value::Null),
        };
        let (changed, context_ok) = contract.check(&regions);
        if changed.is_none() && context_ok {
            continue;
        }
        let legacy = declarations::scan(&source, Mode::LegacyWhere);
        let (old_changed, old_context_ok) = contract.check(&legacy);
        if old_changed.is_none() && old_context_ok {
            continue;
        }
        if let Some(original) = changed
            && old_changed.is_some()
        {
            return Err(violation(
                relative,
                "math_original_declaration_changed",
                Some(original.qualified_name.as_ref().unwrap_or(&original.name)),
            ));
        }
        let mut error = violation(relative, "math_original_context_changed", None);
        if contract
            .context
            .as_str()
            .is_some_and(|text| example_line(text).is_none())
            && let Some(line) = example_line(&source)
        {
            error["exampleLine"] = json!(line);
        }
        return Err(error);
    }
    if let Some(conflict) = conflict {
        return Err(conflict);
    }
    if let Some(file) = added_import_file {
        let files = declarations.keys().cloned().collect::<Vec<_>>();
        if let Err(e) = sources::graph(
            root.to_str().ok_or_else(|| general("math_path_invalid"))?,
            &files,
        ) {
            return Err(if e == "math_local_module_import_cycle" {
                violation(file, &e, None)
            } else {
                general(e)
            });
        }
    }
    Ok(())
}
