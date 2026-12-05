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
        Self::for_sources(&[source], modules, external, compiled)
    }

    pub fn for_sources(
        sources: &[&str],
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
        let mut pending = Vec::new();
        for source in sources {
            let Some(deps) = dependencies(source, &mut compiler)? else {
                return Ok(None);
            };
            pending.extend(deps);
        }
        // A compiled base already provides external imports. Replay only the local
        // modules used by the two submissions, leaving advisory modules frozen on disk.
        if !compiled {
            pending.extend(modules.keys().cloned());
        }
        while let Some(file) = pending.pop() {
            if graph.contains_key(&file) {
                continue;
            }
            let text = &modules[&file];
            if !valid_file(&file) {
                return Ok(None);
            }
            let Some(deps) = dependencies(text, &mut compiler)? else {
                return Ok(None);
            };
            pending.extend(deps.iter().cloned());
            graph.insert(file, deps);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiled_replay_includes_candidate_dependencies_and_omits_unused_advice() {
        let modules = HashMap::from([
            (
                "Submission/Library/Base.lean".into(),
                "import Mathlib.Data.Nat.Init\n".into(),
            ),
            (
                "Submission/Library/Used.lean".into(),
                "import Submission.Library.Base\n".into(),
            ),
            (
                "Submission/Library/Advice.lean".into(),
                "import Mathlib\n".into(),
            ),
        ]);
        let imports = Imports::for_sources(
            &[
                "import Std\n",
                "import Std\nimport Submission.Library.Used\n",
            ],
            &modules,
            true,
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            imports.files,
            [
                "Submission/Library/Base.lean",
                "Submission/Library/Used.lean"
            ]
        );
        assert_eq!(imports.compiler, ["Mathlib.Data.Nat.Init", "Std"]);
    }
}
