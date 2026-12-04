//! Resolve imports only against the pinned compiler and files named by the frozen pack.
use super::Result;
use std::collections::{BTreeSet, HashMap, HashSet};
use theoremos_lean::header::header;

fn identifier(part: &str) -> bool {
    !part.is_empty()
        && part.bytes().enumerate().all(|(i, b)| {
            b.is_ascii_alphabetic() || b == b'_' || (i > 0 && (b.is_ascii_digit() || b == b'\''))
        })
}
pub(super) fn compiler_module(name: &str) -> bool {
    let mut parts = name.split('.');
    matches!(parts.next(), Some("Init" | "Std" | "Lean")) && parts.all(identifier)
}
pub(super) fn external_module(name: &str) -> bool {
    let root = name.split('.').next().unwrap_or("");
    !matches!(
        root,
        "Init" | "Std" | "Lean" | "LeanExport" | "Submission" | "Replay" | "Export" | "Challenge"
    ) && name.split('.').all(identifier)
}
pub(super) fn library_file(file: &str) -> bool {
    file.strip_prefix("Submission/Library/")
        .and_then(|tail| tail.strip_suffix(".lean"))
        .is_some_and(|tail| tail.split('/').all(identifier))
}

pub(super) struct Imports {
    pub compiler: Vec<String>,
    pub files: Vec<String>,
}
impl Imports {
    pub fn resolve(source: &str, modules: &HashMap<String, String>) -> Result<Option<Self>> {
        Self::with_external(source, modules, false)
    }
    pub fn with_external(
        source: &str,
        modules: &HashMap<String, String>,
        external: bool,
    ) -> Result<Option<Self>> {
        Self::resolve_with_base(source, modules, external, false)
    }

    pub fn resolve_with_base(
        source: &str,
        modules: &HashMap<String, String>,
        external: bool,
        compiled: bool,
    ) -> Result<Option<Self>> {
        let valid_file = |file: &str| {
            library_file(file)
                || (external
                    && file.strip_suffix(".lean").is_some_and(|path| {
                        !path.contains('.') && external_module(&path.replace('/', "."))
                    }))
        };
        let mut compiler = BTreeSet::new();
        let mut graph = HashMap::new();
        let dependencies = |text: &str,
                            compiler: &mut BTreeSet<String>|
         -> Result<Option<Vec<String>>> {
            let mut deps = Vec::new();
            for import in header(text)?.imports {
                if compiler_module(&import.name) || (compiled && external_module(&import.name)) {
                    compiler.insert(import.name);
                } else {
                    let file = format!("{}.lean", import.name.replace('.', "/"));
                    if !valid_file(&file) || !modules.contains_key(&file) {
                        return Ok(None);
                    }
                    deps.push(file);
                }
            }
            Ok(Some(deps))
        };
        if dependencies(source, &mut compiler)?.is_none() {
            return Ok(None);
        }
        for (file, text) in modules {
            if !valid_file(file) {
                return Ok(None);
            }
            let Some(deps) = dependencies(text, &mut compiler)? else {
                return Ok(None);
            };
            graph.insert(file.clone(), deps);
        }
        // The pack may contain published modules that the writer first imports in its candidate.
        let mut files = Vec::new();
        let mut done = HashSet::new();
        while done.len() < graph.len() {
            let ready: BTreeSet<_> = graph
                .iter()
                .filter(|(file, deps)| {
                    !done.contains(*file) && deps.iter().all(|f| done.contains(f))
                })
                .map(|(f, _)| f.clone())
                .collect();
            if ready.is_empty() {
                return Ok(None);
            }
            for f in ready {
                done.insert(f.clone());
                files.push(f);
            }
        }
        Ok(Some(Self {
            compiler: compiler.into_iter().collect(),
            files,
        }))
    }
}
