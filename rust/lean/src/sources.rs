//! Project-local import closure. Validation checks every candidate across source roots.
//! The build graph follows Lake's first matching root for each local import.
use crate::header::header;
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashSet, VecDeque},
    fs,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

type Result<T> = std::result::Result<T, String>;
const EXCLUDED: &[&str] = &[
    ".git",
    ".lake",
    "bench",
    "benchmark",
    "benchmarks",
    "build",
    "example",
    "examples",
    "lakefile",
    "private",
    "reference",
    "references",
    "solution",
    "solutions",
    "workspacetest",
    "test",
    "tests",
    "comparator",
    "comparators",
    "challenge",
    "challenges",
];

pub fn allowed(file: &str) -> bool {
    let bytes = file.as_bytes();
    file.ends_with(".lean")
        && !(bytes.get(1) == Some(&b':') && bytes[0].is_ascii_alphabetic())
        && file.split(['\\', '/']).all(|part| {
            let name = part.to_lowercase();
            !matches!(part, "" | "." | "..")
                && !EXCLUDED.contains(&name.strip_suffix(".lean").unwrap_or(&name))
        })
}

fn regular(file: &Path, invalid: &str) -> Result<Vec<u8>> {
    let real = fs::canonicalize(file).map_err(|e| super::file_error(e, "lstat", file))?;
    if real != file {
        return Err(invalid.into());
    }
    let mut fd = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)
        .map_err(|e| super::file_error(e, "open", file))?;
    if !fd.metadata().is_ok_and(|m| m.is_file()) {
        return Err(invalid.into());
    }
    let mut bytes = Vec::new();
    fd.read_to_end(&mut bytes)
        .map_err(|e| super::file_error(e, "read", file))?;
    Ok(bytes)
}
fn directories(root: &Path) -> Result<Vec<String>> {
    let mut dirs = vec![String::new(), "src".to_owned()];
    let file = root.join("lakefile.toml");
    if file.exists() {
        let text = regular(&file, "math_construction_config_path_invalid")?;
        let config: toml::Table =
            toml::from_str(&String::from_utf8_lossy(&text)).map_err(|e| e.to_string())?;
        let source_dir = |dir: &str| {
            if dir == "." {
                Ok(String::new())
            } else if dir.contains('\\') || dir.split('/').any(|p| matches!(p, "" | "." | "..")) {
                Err("math_construction_source_directory_invalid".to_owned())
            } else {
                Ok(dir.to_owned())
            }
        };
        let package_dir = source_dir(
            config
                .get("srcDir")
                .and_then(toml::Value::as_str)
                .unwrap_or("."),
        )?;
        if !dirs.contains(&package_dir) {
            dirs.push(package_dir.clone());
        }
        if let Some(libs) = config.get("lean_lib").and_then(|v| v.as_array()) {
            for dir in libs
                .iter()
                .filter_map(|l| l.get("srcDir").and_then(|v| v.as_str()))
            {
                let dir = source_dir(dir)?;
                let dir = if package_dir.is_empty() || dir.is_empty() {
                    format!("{package_dir}{dir}")
                } else {
                    format!("{package_dir}/{dir}")
                };
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
        }
    }
    Ok(dirs)
}
static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new("«[^»]+»|[^.]+").unwrap());
pub fn module_file(name: &str) -> Result<String> {
    let mut parts = Vec::new();
    for m in PART.find_iter(name) {
        let s = m.as_str().replace(['«', '»'], "");
        if matches!(s.as_str(), "" | "." | "..") || s.contains(['/', '\\', '\0']) {
            return Err("math_local_module_import_invalid".into());
        }
        parts.push(s);
    }
    Ok(format!("{}.lean", parts.join("/")))
}
#[derive(Clone)]
struct Local {
    file: String,
    source_root: String,
}

struct Project {
    root: PathBuf,
    dirs: Vec<String>,
}
impl Project {
    fn new(root: &str) -> Result<Self> {
        let path = Path::new(root);
        let root = fs::canonicalize(path).map_err(|e| super::file_error(e, "lstat", path))?;
        Ok(Self {
            dirs: directories(&root)?,
            root,
        })
    }
    fn candidates<'a>(&'a self, module: &'a str) -> impl Iterator<Item = Local> + 'a {
        self.dirs.iter().filter_map(move |dir| {
            let file = if dir.is_empty() {
                module.to_owned()
            } else {
                format!("{dir}/{module}")
            };
            self.root.join(&file).exists().then(|| Local {
                file,
                source_root: dir.clone(),
            })
        })
    }
}
pub fn validate(root: &str, files: &[String]) -> Result<()> {
    let check = |file: &str| {
        if allowed(file) {
            Ok(())
        } else {
            Err(format!("math_construction_source_excluded: {file}"))
        }
    };
    for file in files {
        check(file)?;
    }
    let project = Project::new(root)?;
    let mut queue = VecDeque::from(files.to_vec());
    let mut seen = HashSet::new();
    while let Some(file) = queue.pop_front() {
        if !seen.insert(file.clone()) {
            continue;
        }
        check(&file)?;
        let bytes = regular(
            &project.root.join(&file),
            "math_construction_source_path_invalid",
        )?;
        for import in header(&String::from_utf8_lossy(&bytes))?.imports {
            let module = module_file(&import.name)?;
            if !allowed(&module) {
                return Err(format!(
                    "math_construction_import_excluded: {}",
                    import.name
                ));
            }
            queue.extend(project.candidates(&module).map(|m| m.file));
        }
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Module {
    pub file: String,
    pub source_root: String,
    pub imports: Vec<String>,
    pub source_digest: String,
    pub module: String,
}
enum Visit {
    Enter(Local),
    Finish(Module),
}
fn normalize(path: &Path) -> PathBuf {
    let mut p = PathBuf::new();
    for c in path.components() {
        if c == Component::ParentDir {
            p.pop();
        } else {
            p.push(c);
        }
    }
    p
}

pub fn graph(root: &str, files: &[String]) -> Result<Vec<Module>> {
    let project = Project::new(root)?;
    let mut stack = files
        .iter()
        .rev()
        .map(|file| {
            let source_root = project
                .dirs
                .iter()
                .filter(|d| {
                    !d.is_empty()
                        && file
                            .strip_prefix(d.as_str())
                            .is_some_and(|s| s.starts_with('/'))
                })
                .max_by_key(|s| s.len())
                .cloned()
                .unwrap_or_default();
            Visit::Enter(Local {
                file: file.clone(),
                source_root,
            })
        })
        .collect::<Vec<_>>();
    let (mut seen, mut visiting, mut result) = (HashSet::new(), HashSet::new(), Vec::new());
    while let Some(event) = stack.pop() {
        let local = match event {
            Visit::Finish(module) => {
                visiting.remove(&module.file);
                seen.insert(module.file.clone());
                result.push(module);
                continue;
            }
            Visit::Enter(local) => local,
        };
        if seen.contains(&local.file) {
            continue;
        }
        if !visiting.insert(local.file.clone()) {
            return Err("math_local_module_import_cycle".into());
        }
        let path = normalize(&project.root.join(&local.file));
        let relative = path
            .strip_prefix(&project.root)
            .map_err(|_| "math_local_module_source_invalid")?;
        if !local.file.ends_with(".lean") || relative.to_string_lossy().starts_with("..") {
            return Err("math_local_module_source_invalid".into());
        }
        let bytes = regular(&path, "math_local_module_source_invalid")?;
        let mut deps = Vec::<Local>::new();
        for import in header(&String::from_utf8_lossy(&bytes))?.imports {
            let file = module_file(&import.name)?;
            if let Some(dep) = project.candidates(&file).next()
                && !deps.iter().any(|d| d.file == dep.file)
            {
                deps.push(dep);
            }
        }
        let relative_name = relative
            .strip_prefix(&local.source_root)
            .unwrap_or(relative)
            .to_string_lossy();
        let module = relative_name
            .strip_suffix(".lean")
            .unwrap_or(&relative_name)
            .replace('/', ".");
        stack.push(Visit::Finish(Module {
            file: local.file,
            source_root: if local.source_root.is_empty() {
                ".".into()
            } else {
                local.source_root
            },
            source_digest: format!("{:x}", Sha256::digest(&bytes)),
            imports: deps.iter().map(|d| d.file.clone()).collect(),
            module,
        }));
        stack.extend(deps.into_iter().rev().map(Visit::Enter));
    }
    Ok(result)
}
