//! Publish, browse and select content-addressed releases of the offline Lean library.
mod interfaces;
pub use super::catalog::{Entry, Module};
pub(crate) mod pack;
pub use pack::forbidden as forbidden_library_token;
pub use pack::{Pack as LibraryPack, read as read_pack, validate as validate_pack};
mod select;
use super::{
    catalog::{self, Catalog, Manifest},
    io,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
const USAGE: &str = "Usage: theorem-os library-catalog build --pack PACK [--pack PACK] --id OWNER/NAME --revision REV
                                  --environment standard|mathlib --output NEW_DIRECTORY
       theorem-os library-catalog inspect --catalog CATALOG [--sha256 DIGEST]
       theorem-os library-catalog search --catalog CATALOG [--sha256 DIGEST] [--query WORDS] [--goal LEAN_TYPE]
       theorem-os library-catalog select --catalog CATALOG [--sha256 DIGEST] --source SOURCE.lean
                                   [--task TASK.md] --output PACK.json
Build separates searchable interfaces from content-addressed module sources. Search reads metadata only;
select reads a bounded dependency closure and writes PACK.json plus PACK.json.lock.json, pinning the release
and source hashes. The normal solver rechecks every installed module and the final proof in Lean.";
fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub(crate) fn frozen(file: &Path, content: &str) -> Result<(), String> {
    let mut fd = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o400)
        .custom_flags(libc::O_NOFOLLOW)
        .open(file)
        .map_err(error)?;
    fd.write_all(content.as_bytes()).map_err(error)?;
    fd.sync_all().map_err(error)
}
pub(crate) fn sync(dir: &Path) -> Result<(), String> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
        .and_then(|f| f.sync_all())
        .map_err(error)
}
fn build_catalog(
    inputs: impl IntoIterator<Item = Result<pack::Pack, String>>,
    retained: Option<pack::Pack>,
    id: &str,
    revision: &str,
    environment: &str,
    output: &str,
) -> Result<Value, String> {
    let (_, version, environment_digest) = catalog::ENVS
        .iter()
        .find(|(key, _, _)| *key == environment)
        .ok_or_else(|| format!("Unknown Lean task environment: {environment}"))?;
    let mut modules = BTreeMap::new();
    let inputs = inputs.into_iter().map(|result| result.map(|p| (p, false)));
    for input in inputs.chain(retained.into_iter().map(|p| Ok((p, true)))) {
        let (pack, replace) = input?;
        if pack.requires.is_some_and(|r| !r.is_empty()) {
            return Err("math_library_catalog_external_requirement".into());
        }
        for module in pack.modules {
            if !replace
                && let Some(previous) = modules.get(&module.file)
                && json!(previous) != json!(&module)
            {
                return Err(format!(
                    "math_library_catalog_module_conflict: {}",
                    module.file
                ));
            }
            modules.insert(module.file.clone(), module);
        }
    }
    let collator =
        icu_collator::Collator::try_new(Default::default(), Default::default()).map_err(error)?;
    let mut ordered = modules.values().collect::<Vec<_>>();
    ordered.sort_by(|a, b| collator.compare(&a.file, &b.file));
    let mut metadata = vec![];
    let mut count = 0;
    for m in &ordered {
        let interfaces = interfaces::inspect(&m.source, &m.file);
        count += interfaces.entries.len();
        let files = pack::imports(&m.source)?
            .iter()
            .map(|import| theoremos_lean::sources::module_file(import))
            .collect::<Result<Vec<_>, _>>()?;
        let imports: Vec<_> = files
            .iter()
            .filter(|f| modules.contains_key(f.as_str()))
            .collect();
        metadata.push(json!({"file":m.file,"sha256":catalog::hash(&m.source),"bytes":m.source.len(),"origin":m.origin,
            "imports":imports,"declarations":interfaces.declarations,"entries":interfaces.entries}));
    }
    let manifest = json!({"schema":"theorem-os.library-catalog.v1","id":id,"revision":revision,"environment":environment,
        "environmentDigest":environment_digest,"toolchain":format!("leanprover/lean4:v{version}"),"modules":metadata});
    let checked: Manifest = serde_json::from_value(manifest.clone()).map_err(error)?;
    catalog::valid_manifest(&checked)?;
    let root = io::resolve(Path::new(output))?;
    if root.exists() {
        return Err("math_library_catalog_destination_exists".into());
    }
    let objects = root.join("objects");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&objects)
        .map_err(error)?;
    let mut written = HashSet::new();
    for (m, metadata) in ordered.into_iter().zip(&checked.modules) {
        if written.insert(&metadata.sha256) {
            frozen(
                &objects.join(format!("{}.lean", metadata.sha256)),
                &m.source,
            )?;
        }
    }
    sync(&objects)?;
    let text = catalog::canonical(manifest) + "\n";
    let file = root.join("catalog.json");
    frozen(&file, &text)?;
    sync(&root)?;
    Ok(
        json!({"file":file,"digest":catalog::hash(&text),"id":id,"revision":revision,"modules":modules.len(),"declarations":count}),
    )
}
pub fn write_release(output: &str, input: Value) -> Result<Value, String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Release {
        id: String,
        revision: String,
        environment: String,
        packs: Vec<pack::Pack>,
        retained_pack: Option<pack::Pack>,
    }
    let input: Release =
        serde_json::from_value(input).map_err(|e| format!("math_library_pack_invalid: {e}"))?;
    for pack in input.packs.iter().chain(input.retained_pack.iter()) {
        pack::validate(pack)?;
    }
    build_catalog(
        input.packs.into_iter().map(Ok),
        input.retained_pack,
        &input.id,
        &input.revision,
        &input.environment,
        output,
    )
}

pub struct OpenRelease(Catalog);
impl OpenRelease {
    pub fn open(file: &Path, digest: &str) -> Result<Self, String> {
        Catalog::open(file, Some(digest), None).map(Self)
    }

    pub fn manifest(&self) -> &Manifest {
        &self.0.manifest
    }

    pub fn identity(&self) -> &Value {
        &self.0.identity
    }

    pub fn module_source(&self, module: &Module) -> Result<String, String> {
        self.0.source(module)
    }

    pub fn declaration(&self, name: &str) -> Result<Value, String> {
        self.0.find(name).map(|(_, declaration)| declaration)
    }

    pub fn from_text(file: String, text: &str, pin: &str) -> Result<Self, String> {
        Catalog::from_text(file.into(), text, Some(pin), None).map(Self)
    }
    pub fn select(&self, input: Value) -> Result<Value, String> {
        select::select(&self.0, &serde_json::from_value(input).map_err(error)?)
    }
    pub fn materialize(&self, lock: &Value) -> Result<Option<Value>, String> {
        select::materialize(&self.0, lock).map(|pack| pack.map(|p| json!(p)))
    }
}
pub fn run(args: &[String]) -> Result<(), String> {
    let Some((command, args)) = args.split_first() else {
        println!("{USAGE}");
        return Ok(());
    };
    let mut args = args.iter();
    let mut packs = vec![];
    let mut options = BTreeMap::new();
    while let Some(arg) = args.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        if key == "--help" {
            println!("{USAGE}");
            return Ok(());
        }
        if !matches!(
            key,
            "--pack"
                | "--id"
                | "--revision"
                | "--environment"
                | "--output"
                | "--catalog"
                | "--sha256"
                | "--source"
                | "--task"
                | "--query"
                | "--goal"
        ) {
            return Err(format!("Unexpected argument: {key}"));
        }
        let value = inline
            .or_else(|| {
                args.next()
                    .map(String::as_str)
                    .filter(|v| !v.starts_with('-'))
            })
            .ok_or_else(|| format!("Option {key} needs a value"))?;
        if key == "--pack" {
            packs.push(value);
        } else {
            options.insert(key, value);
        }
    }
    let value = |key: &str| options.get(key).copied().filter(|v| !v.is_empty());
    let packet = match command.as_str() {
        "--help" | "help" | "-h" => {
            println!("{USAGE}");
            return Ok(());
        }
        "build" => {
            let missing = "build requires --pack, --id, --revision, --environment and --output";
            if packs.is_empty() {
                return Err(missing.into());
            }
            build_catalog(
                packs.into_iter().map(pack::read),
                None,
                value("--id").ok_or(missing)?,
                value("--revision").ok_or(missing)?,
                value("--environment").ok_or(missing)?,
                value("--output").ok_or(missing)?,
            )?
        }
        "inspect" | "search" | "select" => {
            let file = value("--catalog").ok_or_else(|| format!("{command} requires --catalog"))?;
            let catalog = Catalog::open(Path::new(file), options.get("--sha256").copied(), None)?;
            match command.as_str() {
                "inspect" => {
                    let mut result = catalog.identity.clone();
                    result["environment"] = json!(catalog.manifest.environment);
                    result["toolchain"] = json!(catalog.manifest.toolchain);
                    result["modules"] = json!(catalog.manifest.modules.len());
                    result["declarations"] = json!(
                        catalog
                            .manifest
                            .modules
                            .iter()
                            .map(|m| m.entries.len())
                            .sum::<usize>()
                    );
                    result
                }
                "search" => {
                    let text = super::search::run(
                        &catalog,
                        value("--query").unwrap_or(""),
                        value("--goal").unwrap_or(""),
                        10.,
                    )?;
                    println!("{text}");
                    return Ok(());
                }
                _ => {
                    let missing = "select requires --source and --output";
                    let source = value("--source").ok_or(missing)?;
                    let output = value("--output").ok_or(missing)?;
                    let read = |s: &str| io::text(&io::absolute(Path::new(s))?, 256 * 1024);
                    let lock = select::select(
                        &catalog,
                        &select::Options {
                            source: read(source)?,
                            task: value("--task").map(read).transpose()?.unwrap_or_default(),
                            environment_digest: catalog.manifest.environment_digest.clone(),
                            ..Default::default()
                        },
                    )?;
                    let pack = select::materialize(&catalog, &lock)?
                        .ok_or("No matching library module.")?;
                    let output = io::absolute(Path::new(output))?;
                    let lockfile = PathBuf::from(format!("{}.lock.json", output.display()));
                    if output.exists() || lockfile.exists() {
                        return Err("Use new pack and lock output paths.".into());
                    }
                    frozen(&output, &(catalog::canonical(json!(pack)) + "\n"))?;
                    frozen(&lockfile, &(catalog::canonical(lock) + "\n"))?;
                    let mut result =
                        json!({"output":output,"lock":lockfile,"library":catalog.identity});
                    result
                        .as_object_mut()
                        .unwrap()
                        .extend(pack::summary(&pack)?.as_object().unwrap().clone());
                    result
                }
            }
        }
        _ => return Err(format!("Unknown library-catalog command: {command}")),
    };
    println!("{}", serde_json::to_string_pretty(&packet).map_err(error)?);
    Ok(())
}
