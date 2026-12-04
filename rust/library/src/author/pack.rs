//! Validate the proof-source and dependency contracts before publishing catalog material.
use super::super::{
    catalog::{self, Origin},
    io,
    terms::re,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

pub const MAX_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_MODULES: usize = 256;
pub const SCHEMA: &str = "theorem-os.library-pack.v1";
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub file: String,
    pub source: String,
    pub(crate) origin: Origin,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub(crate) file: String,
    pub(crate) digest: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub schema: String,
    pub modules: Vec<Source>,
    #[serde(
        default,
        deserialize_with = "catalog::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub requires: Option<Vec<Requirement>>,
}

pub(crate) fn forbidden(mask: &str) -> Option<(usize, &str)> {
    let name = |c: char| re!(r"^[\p{L}\p{M}\p{N}_']$").is_match(c.encode_utf8(&mut [0; 4]));
    let forbidden = re!(
        r"sorryAx|sorry|admit|native_decide|axiom|unsafe|implemented_by|extern|trustCompiler|ofReduceBool|ofReduceNat|skipKernelTC|addAndCompile|addDecl|run_cmd|run_elab|run_meta|run_tac|#eval(?-u:\b)"
    );
    for token in forbidden.find_iter(mask) {
        let preceding = mask[..token.start()].chars().next_back();
        let following = mask[token.end()..].chars().next();
        if token.as_str() == "#eval"
            || (!preceding.is_some_and(name) && !following.is_some_and(name))
        {
            let line = 1 + mask[..token.start()]
                .bytes()
                .filter(|b| *b == b'\n')
                .count();
            return Some((line, token.as_str()));
        }
    }
    None
}
pub fn imports(source: &str) -> Result<Vec<String>, String> {
    Ok(theoremos_lean::header::header(source)?
        .imports
        .into_iter()
        .map(|i| i.name)
        .collect())
}
pub fn import_name(file: &str) -> String {
    file.trim_end_matches(".lean").replace('/', ".")
}
pub fn validate(pack: &Pack) -> Result<(), String> {
    if pack.schema != SCHEMA
        || !(1..=MAX_MODULES).contains(&pack.modules.len())
        || pack.requires.as_ref().is_some_and(|r| r.len() > 256)
    {
        return Err("math_library_pack_invalid".into());
    }
    let mut names = HashMap::new();
    let mut bytes = 0;
    for m in &pack.modules {
        if !m.origin.valid() {
            return Err("math_library_pack_invalid: origin".into());
        }
        if !catalog::module_file(&m.file) {
            return Err(format!("math_library_pack_path_invalid: {}", m.file));
        }
        if names
            .insert(import_name(&m.file), m.file.as_str())
            .is_some()
        {
            return Err(format!("math_library_pack_duplicate_module: {}", m.file));
        }
        bytes += m.source.len();
        if m.source.len() > 4 * 1024 * 1024 || bytes > MAX_BYTES {
            return Err(format!("math_library_pack_too_large: {}", m.file));
        }
        if m.source.contains('\0') {
            return Err(format!("math_library_pack_source_invalid: {}", m.file));
        }
        if let Some((line, token)) = forbidden(&theoremos_lean::declarations::masked(&m.source)) {
            return Err(format!(
                "math_library_pack_forbidden_token: {}:{line} {token}",
                m.file
            ));
        }
    }
    let mut required = HashSet::new();
    for item in pack.requires.iter().flatten() {
        if !catalog::relative(&item.file) || !catalog::digest(&item.digest) {
            return Err("math_library_pack_invalid: requires".into());
        }
        if !theoremos_lean::sources::allowed(&item.file)
            || item.file == "Submission.lean"
            || item.file.starts_with("Submission/")
            || !required.insert(&item.file)
        {
            return Err(format!(
                "math_library_pack_requirement_invalid: {}",
                item.file
            ));
        }
    }
    let mut edges = HashMap::new();
    for m in &pack.modules {
        let imports = imports(&m.source)
            .map_err(|_| format!("math_library_pack_header_invalid: {}", m.file))?;
        let mut deps = vec![];
        for name in imports {
            let plain = name.replace(['«', '»'], "");
            if let Some(file) = names.get(&plain) {
                deps.push(*file);
            } else if plain == "Submission" || plain.starts_with("Submission.") {
                return Err(format!(
                    "math_library_pack_import_outside_pack: {} imports {plain}",
                    m.file
                ));
            }
        }
        edges.insert(m.file.as_str(), deps);
    }
    fn visit<'a>(
        file: &'a str,
        edges: &HashMap<&'a str, Vec<&'a str>>,
        state: &mut HashMap<&'a str, bool>,
    ) -> Result<(), String> {
        match state.get(file) {
            Some(true) => return Ok(()),
            Some(false) => return Err(format!("math_library_pack_import_cycle: {file}")),
            None => (),
        }
        state.insert(file, false);
        for dep in &edges[file] {
            visit(dep, edges, state)?;
        }
        state.insert(file, true);
        Ok(())
    }
    let mut state = HashMap::new();
    for m in &pack.modules {
        visit(&m.file, &edges, &mut state)?;
    }
    Ok(())
}
pub fn read(file: &str) -> Result<Pack, String> {
    let file = io::resolve(Path::new(file))?;
    let text = io::text(&file, 2 * MAX_BYTES + 1024 * 1024)
        .map_err(|e| format!("math_library_pack_unreadable: {e}"))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|e| format!("math_library_pack_unreadable: {e}"))?;
    let pack: Pack =
        serde_json::from_value(value).map_err(|e| format!("math_library_pack_invalid: {e}"))?;
    validate(&pack)?;
    Ok(pack)
}
pub fn summary(pack: &Pack) -> Result<Value, String> {
    let local: HashSet<_> = pack.modules.iter().map(|m| import_name(&m.file)).collect();
    let mut modules = vec![];
    for m in &pack.modules {
        let mut origin = json!(&m.origin);
        if let Some(dropped) = origin.get("dropped").and_then(Value::as_array) {
            origin["dropped"] = json!(dropped.len());
        }
        let declarations = theoremos_lean::declarations::scan(
            &m.source,
            theoremos_lean::declarations::Mode::Named,
        );
        let external: Vec<_> = imports(&m.source)?
            .into_iter()
            .map(|n| n.replace(['«', '»'], ""))
            .filter(|s| !local.contains(s))
            .collect();
        modules.push(json!({"file":m.file,"bytes":m.source.len(),"origin":origin,"declarations":declarations.len(),"externalImports":external}));
    }
    Ok(
        json!({"digest":catalog::hash(&catalog::canonical(json!(pack))),"requires":pack.requires.as_deref().unwrap_or(&[]),"modules":modules}),
    )
}

impl Pack {
    /// Install fresh modules and verify the transitive project-local imports against the declared requirements.
    pub fn install(
        &self,
        project: &Path,
        trusted: &[String],
        owned: &[String],
    ) -> Result<Value, String> {
        use std::{
            fs,
            io::Write,
            os::unix::fs::{DirBuilderExt, OpenOptionsExt},
        };
        validate(self)?;
        let project = fs::canonicalize(project).map_err(|e| e.to_string())?;
        let mut allowed = HashSet::new();
        for requirement in self.requires.iter().flatten() {
            let file = project.join(&requirement.file);
            io::canonical(&file)?;
            if !trusted.contains(&requirement.file)
                || !fs::read(file).is_ok_and(|bytes| {
                    format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&bytes))
                        == requirement.digest
                })
            {
                return Err(format!(
                    "math_library_pack_requirement_changed: {}",
                    requirement.file
                ));
            }
            allowed.insert(requirement.file.as_str());
        }
        let mut installed = json!({});
        let mut entries = Vec::new();
        for module in &self.modules {
            if trusted.contains(&module.file) || owned.contains(&module.file) {
                return Err(format!("math_library_pack_collides: {}", module.file));
            }
            let file = project.join(&module.file);
            io::canonical(&file)?;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(file.parent().unwrap())
                .map_err(|e| e.to_string())?;
            io::canonical(&file)?;
            let mut fd = fs::OpenOptions::new()
                .create_new(true)
                .mode(0o600)
                .write(true)
                .open(&file)
                .map_err(|e| match e.kind() {
                    std::io::ErrorKind::AlreadyExists => {
                        format!("EEXIST: file already exists, open '{}'", file.display())
                    }
                    _ => e.to_string(),
                })?;
            fd.write_all(module.source.as_bytes())
                .map_err(|e| e.to_string())?;
            installed[&module.file] = catalog::hash(&module.source).into();
            allowed.insert(module.file.as_str());
            entries.push(module.file.clone());
        }
        let graph =
            theoremos_lean::sources::graph(project.to_str().ok_or("math_path_invalid")?, &entries)?;
        if let Some(module) = graph.iter().find(|m| !allowed.contains(m.file.as_str())) {
            return Err(format!(
                "math_library_pack_requirement_missing: {}",
                module.file
            ));
        }
        Ok(installed)
    }
    pub fn digest(&self) -> String {
        catalog::hash(&catalog::canonical(json!(self)))
    }
}
