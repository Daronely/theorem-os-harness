use super::io;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
pub fn canonical(mut json: Value) -> String {
    json.sort_all_objects();
    json.to_string()
}
pub fn hex(s: &str) -> bool {
    s.bytes()
        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
pub(super) fn digest(s: &str) -> bool {
    s.len() == 64 && hex(s)
}
fn string(s: &str, max: usize) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= max
}
pub(super) fn relative(s: &str) -> bool {
    string(s, 512) && relative_path(s)
}
pub(crate) fn relative_path(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(['\0', '\\'])
        && !s
            .as_bytes()
            .get(..2)
            .is_some_and(|b| b[0].is_ascii_alphabetic() && b[1] == b':')
        && s.split('/').all(|p| !matches!(p, "" | "." | ".."))
}
static FILE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Submission/Library(?:/[A-Z][A-Za-z0-9_]*)+\.lean$").unwrap());
pub(super) fn module_file(s: &str) -> bool {
    FILE.is_match(s)
        && !s.strip_suffix(".lean").unwrap_or(s).split('/').any(|p| {
            matches!(
                p.to_ascii_lowercase().as_str(),
                "bench"
                    | "benchmark"
                    | "benchmarks"
                    | "build"
                    | "example"
                    | "examples"
                    | "lakefile"
                    | "private"
                    | "reference"
                    | "references"
                    | "solution"
                    | "solutions"
                    | "workspacetest"
                    | "test"
                    | "tests"
                    | "comparator"
                    | "comparators"
                    | "challenge"
                    | "challenges"
            )
        })
}

pub(super) fn optional<'de, D, T>(de: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(de).map(Some)
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Dropped {
    pub(crate) name: String,
    pub(crate) reason: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    deny_unknown_fields,
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub(super) enum Origin {
    Run {
        run_id: String,
        commit: String,
        file: String,
        #[serde(
            default,
            deserialize_with = "optional",
            skip_serializing_if = "Option::is_none"
        )]
        receipt_digest: Option<String>,
        #[serde(
            default,
            deserialize_with = "optional",
            skip_serializing_if = "Option::is_none"
        )]
        environment_digest: Option<String>,
        #[serde(
            default,
            deserialize_with = "optional",
            skip_serializing_if = "Option::is_none"
        )]
        dropped: Option<Vec<Dropped>>,
    },
    Upstream {
        repository: String,
        commit: String,
        file: String,
    },
}
impl Origin {
    pub(super) fn valid(&self) -> bool {
        let (file, commit) = match self {
            Self::Run {
                run_id,
                commit,
                file,
                receipt_digest,
                environment_digest,
                dropped,
            } => {
                if !string(run_id, 128)
                    || !receipt_digest.as_deref().is_none_or(digest)
                    || !environment_digest.as_deref().is_none_or(digest)
                    || !dropped.as_ref().is_none_or(|d| {
                        d.len() <= 4096
                            && d.iter().all(|v| {
                                string(&v.name, 512)
                                    && matches!(
                                        v.reason.as_str(),
                                        "original" | "unproved" | "dependent"
                                    )
                            })
                    })
                {
                    return false;
                }
                (file, commit)
            }
            Self::Upstream {
                repository,
                commit,
                file,
            } => {
                if !string(repository, 512) {
                    return false;
                }
                (file, commit)
            }
        };
        relative(file) && matches!(commit.len(), 40 | 64) && hex(commit)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub name: String,
    pub kind: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub description: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub file: String,
    pub sha256: String,
    pub(super) bytes: f64,
    pub(super) origin: Origin,
    pub(super) imports: Vec<String>,
    pub declarations: Vec<String>,
    pub entries: Vec<Entry>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Manifest {
    schema: String,
    pub id: String,
    pub revision: String,
    pub(super) environment: String,
    pub environment_digest: String,
    pub(super) toolchain: String,
    pub modules: Vec<Module>,
}
impl Manifest {
    pub fn toolchain(&self) -> &str {
        &self.toolchain
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    file: String,
    digest: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Context {
    schema: String,
    catalog: Release,
    pub problem_receipt_digest: String,
    pub seed_commit: String,
    frozen_files: HashMap<String, String>,
    pub request_installation: Option<bool>,
}

pub struct Catalog {
    pub manifest: Manifest,
    pub context: Option<Context>,
    pub file: PathBuf,
    pub declarations: HashMap<String, usize>,
    pub identity: Value,
}

pub(super) const ENVS: [(&str, &str, &str); 6] = [
    (
        "standard",
        "4.36.0",
        "7cd199b8744418ab314e29c99b9c0432a06de3564bdfcc7e1b95a9be383e01a9",
    ),
    (
        "mathlib",
        "4.36.0",
        "c7d5cf55e182a082cd42869ec94656a48032afee154a2bdac4ec8553e738afb5",
    ),
    (
        "mathlib-4.8",
        "4.8.0",
        "e1f82ec58d5f6efe17c8b527cec12b932cceb3837705ccc17bb7aefb9ae97514",
    ),
    (
        "openai-math",
        "4.34.1",
        "13885dacf3f162feab001e999f6372c116222d4b30ee896f4f0e43bd04549e2b",
    ),
    (
        "openai-math-cartier-reviewed-v1",
        "4.34.1",
        "a8cdd8e06146d3a9695fd194f25aa8aeafc72d6ac7b6f819eb2769185b267cc7",
    ),
    (
        "openai-math-character-reviewed-v1",
        "4.34.1",
        "776e5201fa24ba3dba47f84d50336a9c3426372bd58f711b923b94219c4b632d",
    ),
];
const MAX: usize = 4 * 1024 * 1024;
fn label(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|v| v.is_ascii_alphanumeric() || b"_.-".contains(&v))
}
pub(super) fn valid_manifest(m: &Manifest) -> Result<HashMap<String, usize>, String> {
    let valid = m.schema == "theorem-os.library-catalog.v1"
        && m.id
            .split_once('/')
            .is_some_and(|(a, b)| label(a) && label(b))
        && label(&m.revision)
        && m.revision.len() <= 128
        && (1..=100000).contains(&m.modules.len())
        && digest(&m.environment_digest)
        && !m.toolchain.is_empty();
    if !valid {
        return Err("math_library_catalog_invalid".into());
    }
    if !ENVS.iter().any(|(id, v, h)| {
        *id == m.environment
            && *h == m.environment_digest
            && m.toolchain == format!("leanprover/lean4:v{v}")
    }) {
        return Err("math_library_catalog_environment_changed".into());
    }
    let mut files = HashMap::new();
    for (i, module) in m.modules.iter().enumerate() {
        if !module_file(&module.file)
            || !digest(&module.sha256)
            || module.bytes.fract() != 0.
            || !(0.0..=MAX as f64).contains(&module.bytes)
            || !module.origin.valid()
            || module.imports.iter().any(|s| !module_file(s))
            || module.declarations.iter().any(String::is_empty)
            || module.entries.iter().any(|v| {
                v.name.is_empty()
                    || !matches!(v.kind.as_str(), "definition" | "lemma")
                    || v.ty.is_empty()
            })
        {
            return Err("math_library_catalog_invalid".into());
        }
        if files.insert(&module.file, i).is_some() {
            return Err("math_library_catalog_duplicate_module".into());
        }
    }
    let mut declarations: HashMap<String, usize> = HashMap::new();
    for (i, module) in m.modules.iter().enumerate() {
        for name in &module.declarations {
            if let Some(previous) = declarations.insert(name.clone(), i)
                && previous != i
            {
                return Err(format!(
                    "math_library_catalog_duplicate_declaration: {name}: {}, {}",
                    m.modules[previous].file, module.file
                ));
            }
        }
    }
    let mut remaining = vec![0; m.modules.len()];
    let mut dependents = vec![Vec::new(); m.modules.len()];
    let mut ready = VecDeque::new();
    for (i, module) in m.modules.iter().enumerate() {
        let mut seen = HashSet::new();
        for target in &module.imports {
            let missing = || format!("math_library_catalog_dependency_missing: {}", module.file);
            let index = *files.get(target).ok_or_else(missing)?;
            if !seen.insert(index) {
                return Err(missing());
            }
            dependents[index].push(i);
        }
        remaining[i] = seen.len();
        if seen.is_empty() {
            ready.push_back(i)
        }
    }
    let mut visited = 0;
    while let Some(i) = ready.pop_front() {
        visited += 1;
        for j in &dependents[i] {
            remaining[*j] -= 1;
            if remaining[*j] == 0 {
                ready.push_back(*j)
            }
        }
    }
    if visited != m.modules.len() {
        return Err("math_library_catalog_import_cycle".into());
    }
    Ok(declarations)
}
impl Catalog {
    pub fn load(worktree: &Path) -> Result<Self, String> {
        let text = io::text(&worktree.join("LIBRARY.json"), 128 * 1024)?;
        let raw: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if raw.get("requestInstallation").is_some_and(Value::is_null) {
            return Err("math_library_access_invalid".into());
        }
        let context: Context = serde_json::from_value(raw).map_err(|e| e.to_string())?;
        if context.schema != "theorem-os.library-access.v1"
            || !digest(&context.catalog.digest)
            || !digest(&context.problem_receipt_digest)
            || context.request_installation == Some(true)
            || !context.frozen_files.values().all(|d| digest(d))
        {
            return Err("math_library_access_invalid".into());
        }
        let file = io::resolve(Path::new(&context.catalog.file))?;
        let digest = context.catalog.digest.clone();
        Self::open(&file, Some(&digest), Some(context))
    }
    pub(super) fn open(
        file: &Path,
        pin: Option<&str>,
        context: Option<Context>,
    ) -> Result<Self, String> {
        let file = io::resolve(file)?;
        let text = io::text(&file, 128 * 1024 * 1024)?;
        Self::from_text(file, &text, pin, context)
    }
    pub(super) fn from_text(
        file: PathBuf,
        text: &str,
        pin: Option<&str>,
        context: Option<Context>,
    ) -> Result<Self, String> {
        let digest = hash(text);
        if pin.is_some_and(|expected| expected != digest) {
            return Err("math_library_catalog_changed".into());
        }
        let manifest: Manifest = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let declarations = valid_manifest(&manifest)?;
        let identity = json!({"id":manifest.id,"revision":manifest.revision,"catalogDigest":digest,"environmentDigest":manifest.environment_digest});
        Ok(Self {
            manifest,
            context,
            file,
            declarations,
            identity,
        })
    }
    pub fn find(&self, name: &str) -> Result<(&Module, Value), String> {
        let name = name.strip_prefix("_root_.").unwrap_or(name);
        let index = self
            .declarations
            .get(name)
            .ok_or_else(|| format!("math_library_catalog_declaration_missing: {name}"))?;
        let module = &self.manifest.modules[*index];
        let mut out = json!({"name":name,"file":module.file,"import":import(&module.file),"sourceDigest":module.sha256,"origin":module.origin});
        if let Some(entry) = module.entries.iter().find(|e| e.name == name) {
            out["kind"] = json!(entry.kind);
            out["type"] = json!(entry.ty);
            out["typeKind"] = json!("source-header")
        } else {
            out["kind"] = json!("type")
        }
        Ok((module, out))
    }
    pub fn source(&self, module: &Module) -> Result<String, String> {
        let path = self
            .file
            .with_file_name("objects")
            .join(format!("{}.lean", module.sha256));
        io::canonical(&path)?;
        let source = io::text(&path, MAX)?;
        if source.len() != module.bytes as usize || hash(&source) != module.sha256 {
            return Err(format!(
                "math_library_catalog_source_changed: {}",
                module.file
            ));
        }
        Ok(source)
    }
    pub fn installed(&self, m: &Module) -> &'static str {
        if self
            .context
            .as_ref()
            .and_then(|context| context.frozen_files.get(&m.file))
            == Some(&m.sha256)
        {
            "installed-frozen"
        } else {
            "not-installed"
        }
    }
}
pub fn import(file: &str) -> String {
    format!(
        "import {}",
        file.strip_suffix(".lean").unwrap_or(file).replace('/', ".")
    )
}
