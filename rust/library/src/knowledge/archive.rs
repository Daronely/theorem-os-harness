//! Open recorded v1/v2 catalogs, verify metadata identities, and read only requested sources.
use super::{Identities, LIMIT, Result, SourceIdentity, inspect_objects, read_object, schema};
use crate::{
    catalog::{digest, hash},
    io,
};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::LazyLock,
};
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{Mode, scan, scoped_names},
};
pub(super) const V1: &str = "theorem-os.theorem-knowledge.v1";
const V2: &str = "theorem-os.theorem-knowledge.v2";
pub(crate) static COLLATOR: LazyLock<icu_collator::CollatorBorrowed<'static>> =
    LazyLock::new(|| {
        icu_collator::Collator::try_new(Default::default(), Default::default()).unwrap()
    });
pub(crate) fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(super) fn strings<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut values = values.into_iter().collect::<Vec<_>>();
    values.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    values.dedup();
    values
}
pub(super) fn allowed(file: &str) -> bool {
    !file.contains(['\\', '\0'])
        && file
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && part != "Solution.lean")
        && (file.ends_with(".lean")
            || matches!(
                file,
                "lean-toolchain" | "lakefile.toml" | "lake-manifest.json"
            ))
}
fn without(v: &Value, keys: &[&str]) -> Value {
    let mut v = v.clone();
    for key in keys {
        v.as_object_mut().unwrap().shift_remove(*key);
    }
    v
}
pub(crate) fn digest_json(v: &Value) -> String {
    hash(&canonical_json(v))
}
#[derive(Clone)]
pub(super) struct Location {
    pub name: String,
    pub qualified_name: String,
    pub declaration_type: String,
    pub namespace: String,
    pub kind: String,
    pub start: usize,
    pub body: usize,
    pub end: usize,
}
pub(super) struct Locations {
    pub entries: Vec<Location>,
    qualified: HashMap<String, Vec<usize>>,
    aliases: HashMap<String, Vec<usize>>,
}
impl Locations {
    pub(super) fn new(source: &str) -> Self {
        let regions = scan(source, Mode::Named);
        let names = scoped_names(source, &regions);
        let mut entries = Vec::new();
        let mut qualified = HashMap::<_, Vec<_>>::new();
        let mut aliases = HashMap::<_, Vec<_>>::new();
        for (region, (namespace, name)) in regions.into_iter().zip(names) {
            let i = entries.len();
            qualified.entry(name.clone()).or_default().push(i);
            aliases.entry(region.name.to_owned()).or_default().push(i);
            entries.push(Location {
                name: region.name.to_owned(),
                qualified_name: name,
                declaration_type: region.declaration_type,
                namespace,
                kind: region.kind.to_owned(),
                start: region.start,
                body: region.body,
                end: region.end,
            });
        }
        Self {
            entries,
            qualified,
            aliases,
        }
    }
    pub(super) fn find(&self, name: &str) -> Result<&Location> {
        let requested = name.strip_prefix("_root_.").unwrap_or(name);
        let index = self.qualified.get(requested).or_else(|| {
            if requested == name {
                self.aliases.get(name)
            } else {
                None
            }
        });
        match index.map(Vec::as_slice) {
            Some([id]) => Ok(&self.entries[*id]),
            _ => Err("math_knowledge_declaration_missing_or_ambiguous".into()),
        }
    }
}
pub(super) fn locate(source: &str, name: &str) -> Result<Location> {
    Locations::new(source).find(name).cloned()
}
pub struct Archive {
    pub base: Value,
    pub digest: String,
    pub format: &'static str,
    pub(super) file: PathBuf,
    directory: Option<String>,
    sizes: Identities,
}
fn fields(value: &Value, required: &[&str], optional: &[&str]) -> bool {
    value.as_object().is_some_and(|obj| {
        required.iter().all(|k| obj.contains_key(*k))
            && obj
                .keys()
                .all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str()))
    })
}
impl Archive {
    /// Validate a self-contained catalog carried in a worker response.
    pub fn validate_inline(value: Value) -> Result<Value> {
        if value["schema"] != V1 {
            return Err("math_knowledge_schema_invalid".into());
        }
        Ok(Self::validated(PathBuf::new(), value, String::new())?.base)
    }

    pub fn open(file: &str, pin: Option<&str>) -> Result<Self> {
        let file = io::resolve(Path::new(file))?;
        let text = io::text(&file, LIMIT)?;
        let actual = hash(&text);
        if pin.is_some_and(|p| !p.is_empty() && p != actual) {
            return Err("math_knowledge_identity_changed".into());
        }
        let value: Value =
            serde_json::from_str(&text).map_err(|_| "math_knowledge_schema_invalid")?;
        Self::validated(file, value, actual)
    }
    pub(super) fn validated(file: PathBuf, mut value: Value, actual: String) -> Result<Self> {
        let packed = value["schema"] == V2;
        let invalid = if packed {
            "math_knowledge_packed_schema_invalid"
        } else {
            "math_knowledge_schema_invalid"
        };
        let mut required = vec![
            "schema",
            "evidence",
            "requiresFreshCheck",
            "entries",
            "contexts",
            "sources",
        ];
        let mut optional = vec!["routeFindings", "libraryAuthorization"];
        if packed {
            required.push("objectsDirectory");
            optional.push("originSha256");
        } else if value["schema"] != V1 {
            return Err(invalid.into());
        }
        if !fields(&value, &required, &optional)
            || value["evidence"] != "recorded-not-replayed"
            || value["requiresFreshCheck"] != true
        {
            return Err(invalid.into());
        }
        if let Some(v) = value.get("originSha256")
            && !v.as_str().is_some_and(digest)
        {
            return Err(invalid.into());
        }
        let directory = if packed {
            let dir = value["objectsDirectory"].as_str().ok_or(invalid)?;
            super::root(&file, dir)?;
            Some(dir.to_owned())
        } else {
            None
        };
        for (field, root) in [("entries", "entry"), ("routeFindings", "finding")] {
            if let Some(rows) = value.get_mut(field) {
                let parsed = rows
                    .as_array()
                    .ok_or(invalid)?
                    .iter()
                    .map(|v| schema::parse_root(root, v).ok_or(invalid))
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                *rows = json!(parsed);
            }
        }
        if let Some(v) = value.get_mut("libraryAuthorization") {
            *v = schema::parse_root("authorization", v).ok_or(invalid)?;
        }
        let source_map = value["sources"].as_object().ok_or(invalid)?;
        let mut sizes = Identities::new();
        for (k, v) in source_map {
            if !digest(k) {
                return Err(invalid.into());
            }
            let bytes = if packed {
                if !fields(v, &["bytes"], &[]) {
                    return Err(invalid.into());
                }
                let n = v["bytes"].as_f64().ok_or(invalid)?;
                if n.fract() != 0. || !(0.0..=LIMIT as f64).contains(&n) {
                    return Err(invalid.into());
                }
                n as usize
            } else {
                let source = v.as_str().ok_or(invalid)?;
                if hash(source) != *k {
                    return Err("math_knowledge_source_changed".into());
                }
                source.len()
            };
            sizes.insert(k.clone(), SourceIdentity { bytes });
        }
        if packed && sizes.values().map(|s| s.bytes).sum::<usize>() > LIMIT {
            return Err("math_knowledge_packed_sources_too_large".into());
        }
        for (context, files) in value["contexts"].as_object().ok_or(invalid)? {
            if !digest(context)
                || !files
                    .as_object()
                    .ok_or(invalid)?
                    .values()
                    .all(|v| v.as_str().is_some_and(digest))
            {
                return Err(invalid.into());
            }
            if digest_json(files) != *context {
                return Err("math_knowledge_context_changed".into());
            }
            for (file, source) in files.as_object().unwrap() {
                if !allowed(file) || !sizes.contains_key(source.as_str().unwrap()) {
                    return Err("math_knowledge_forbidden_or_missing_source".into());
                }
            }
        }
        let mut ids = HashSet::new();
        let mut declarations = HashMap::new();
        for e in arr(&value["entries"]) {
            let id = e["id"].as_str().unwrap();
            if !ids.insert(id) || digest_json(&without(e, &["id", "provenance"])) != id {
                return Err("math_knowledge_entry_changed".into());
            }
            let file = e["file"].as_str().unwrap();
            let source = value["contexts"][e["contextDigest"].as_str().unwrap()][file]
                .as_str()
                .ok_or("math_knowledge_forbidden_or_missing_source")?;
            for hint in arr(&e["applicationHints"]) {
                if hint["declaration"]["name"] != e["name"]
                    || hint["declaration"]["file"] != file
                    || hint["declaration"]["sourceDigest"] != source
                    || hint["scope"]["environmentDigest"] != e["environmentDigest"]
                    || hint["historicalCheck"]["environmentDigest"]
                        != hint["scope"]["environmentDigest"]
                {
                    return Err("math_knowledge_application_hint_mismatch".into());
                }
            }
            if !packed {
                let text = source_map[source].as_str().unwrap();
                let index = declarations
                    .entry(source)
                    .or_insert_with(|| Locations::new(text));
                let location = index.find(e["name"].as_str().unwrap())?;
                if e["declaration"] != text[location.start..location.end] {
                    return Err("math_knowledge_declaration_changed".into());
                }
            }
        }
        validate_findings(arr(&value["routeFindings"]))?;
        if let Some(dir) = &directory {
            inspect_objects(file.to_str().unwrap(), dir, &sizes)?;
        }
        Ok(Self {
            file,
            directory,
            sizes,
            format: if packed { "v2" } else { "v1" },
            digest: actual,
            base: value,
        })
    }
    pub fn entry(&self, id: &str) -> Result<&Value> {
        arr(&self.base["entries"])
            .iter()
            .find(|e| e["id"] == id)
            .ok_or_else(|| "math_knowledge_theorem_not_found".into())
    }
    pub fn source_bytes(&self, sha: &str) -> usize {
        self.sizes[sha].bytes
    }
    fn load(&self, sha: &str) -> Result<String> {
        if let Some(directory) = &self.directory {
            read_object(
                self.file.to_str().unwrap(),
                directory,
                sha,
                self.source_bytes(sha),
            )
        } else {
            Ok(self.base["sources"][sha].as_str().unwrap().into())
        }
    }
    pub fn source(&self, entry: &Value, file: Option<&str>) -> Result<String> {
        let files = &self.base["contexts"][entry["contextDigest"].as_str().unwrap()];
        let name = entry["file"].as_str().unwrap();
        let selected = file.unwrap_or(name);
        let sha = files[selected]
            .as_str()
            .filter(|_| allowed(selected))
            .ok_or("math_knowledge_source_not_found")?;
        let root = self.load(files[name].as_str().unwrap())?;
        let region = locate(&root, entry["name"].as_str().unwrap())?;
        if hash(&root) != files[name] || root[region.start..region.end] != entry["declaration"] {
            return Err("math_knowledge_declaration_changed".into());
        }
        let source = if selected == name {
            root
        } else {
            self.load(sha)?
        };
        if hash(&source) != sha {
            return Err("math_knowledge_source_changed".into());
        }
        Ok(source)
    }
    pub fn stats(&self) -> Value {
        let entries = arr(&self.base["entries"]);
        let findings = arr(&self.base["routeFindings"]);
        let problems = strings(
            entries
                .iter()
                .flat_map(|e| {
                    arr(&e["provenance"])
                        .iter()
                        .map(|p| p["problemId"].as_str().unwrap())
                })
                .chain(
                    findings
                        .iter()
                        .map(|f| f["scope"]["problemId"].as_str().unwrap()),
                ),
        );
        let count = |kind: &str| {
            entries
                .iter()
                .filter(|e| arr(&e["provenance"]).iter().any(|p| p["kind"] == kind))
                .count()
        };
        json!({"entries":entries.len(),"problems":problems,"contexts":self.base["contexts"].as_object().unwrap().len(),"sourceBlobs":self.sizes.len(),"solverCheckedEntries":count("solver-check"),"acceptedArchiveEntries":count("accepted-archive"),"localVerifiedArchiveEntries":count("local-verified-archive"),"frozenLibraryPackEntries":count("frozen-library-pack"),"routeFindings":findings.len(),"evidence":"recorded-not-replayed","requiresFreshCheck":true})
    }
    pub fn pack(&self, output: &str) -> Result<Value> {
        self.publish_packed(output, Some(&self.digest))
    }
    pub fn materialize(self) -> Result<Value> {
        if self.directory.is_some() {
            self.materialized_base()
        } else {
            Ok(self.base)
        }
    }
    pub(super) fn materialized_base(&self) -> Result<Value> {
        if self.directory.is_some() {
            let mut base = self.base.clone();
            let mut sources = Map::new();
            for sha in self.sizes.keys() {
                sources.insert(sha.clone(), self.load(sha)?.into());
            }
            base["sources"] = Value::Object(sources);
            base["schema"] = V1.into();
            let root = base.as_object_mut().unwrap();
            root.shift_remove("originSha256");
            root.shift_remove("objectsDirectory");
            return Self::validated(self.file.clone(), base, String::new()).map(|c| c.base);
        }
        Ok(self.base.clone())
    }
    pub(super) fn publish_packed(&self, output: &str, origin: Option<&str>) -> Result<Value> {
        let file = io::resolve(Path::new(output))?;
        let directory = format!(
            "{}.objects",
            file.file_name()
                .and_then(|v| v.to_str())
                .ok_or("math_knowledge_packed_schema_invalid")?
        );
        let root = super::root(&file, &directory)?;
        if super::exists(&file)? || super::exists(&root)? {
            return Err("math_knowledge_packed_output_exists".into());
        }
        let mut rows = Map::new();
        let mut sources = std::collections::BTreeMap::new();
        for (hash, id) in &self.sizes {
            rows.insert(hash.clone(), json!({"bytes":id.bytes}));
            sources.insert(hash.clone(), self.load(hash)?);
        }
        if self.directory.is_some() {
            let mut locations = HashMap::new();
            for entry in arr(&self.base["entries"]) {
                let sha = self.base["contexts"][entry["contextDigest"].as_str().unwrap()]
                    [entry["file"].as_str().unwrap()]
                .as_str()
                .unwrap();
                let text = &sources[sha];
                let index = locations.entry(sha).or_insert_with(|| Locations::new(text));
                let loc = index.find(entry["name"].as_str().unwrap())?;
                if text[loc.start..loc.end] != entry["declaration"] {
                    return Err("math_knowledge_declaration_changed".into());
                }
            }
        }
        let mut manifest = self.base.clone();
        manifest["schema"] = V2.into();
        manifest["objectsDirectory"] = directory.clone().into();
        if let Some(origin) = origin {
            manifest["originSha256"] = origin.into();
        }
        manifest["sources"] = Value::Object(rows);
        let text = canonical_json(&manifest) + "\n";
        if text.len() > LIMIT {
            return Err("math_knowledge_packed_too_large".into());
        }
        super::write_objects(file.to_str().unwrap(), &directory, &text, &sources)?;
        let mut result = json!({"file":file,"sha256":hash(&text),"format":"v2"});
        result
            .as_object_mut()
            .unwrap()
            .extend(self.stats().as_object().unwrap().clone());
        Ok(result)
    }
}
fn validate_findings(entries: &[Value]) -> Result<()> {
    let mut ids = HashSet::new();
    for e in entries {
        let details = without(e, &["id", "provenance"]);
        let mut scope = e["scope"].clone();
        let mut items = std::mem::take(scope["dependencies"].as_array_mut().unwrap())
            .into_iter()
            .map(|v| (canonical_json(&v), v))
            .collect::<Vec<_>>();
        items.sort_by(|a, b| COLLATOR.compare(&a.0, &b.0));
        scope["dependencies"] = Value::Array(items.into_iter().map(|(_, v)| v).collect());
        if !ids.insert(e["id"].as_str())
            || digest_json(&details) != e["id"]
            || digest_json(&scope) != e["scopeDigest"]
        {
            return Err("math_knowledge_finding_identity_changed".into());
        }
        for p in arr(&e["provenance"]) {
            if p["findingDigest"] != hash(e["finding"].as_str().unwrap())
                || p["notesDigest"] != hash(e["notes"].as_str().unwrap())
            {
                return Err("math_knowledge_finding_source_changed".into());
            }
        }
    }
    Ok(())
}
