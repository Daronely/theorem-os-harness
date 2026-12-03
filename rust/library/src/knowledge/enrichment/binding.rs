//! Bind previously validated evidence to the archive's current files and ordered declaration roots.
use super::super::{
    LIMIT, Result,
    archive::{allowed, arr, digest_json},
};
use crate::{catalog::hash, io};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};
use theoremos_lean::{configuration::FILES, sources::graph};

pub(crate) const MISMATCH: &str = "math_knowledge_enrichment_mismatch";
pub(super) fn open(file: &str) -> Result<Value> {
    let file = io::resolve(Path::new(file))?;
    let text = io::text(&file, LIMIT)?;
    let value =
        serde_json::from_str(&text).map_err(|_| "math_knowledge_enrichment_schema_invalid")?;
    super::validate(&value)
}
pub(in crate::knowledge) struct Binding {
    pub details: Value,
    pub toolchain: Value,
}
impl Binding {
    pub(in crate::knowledge) fn prepare(
        project: &Path,
        record: &Value,
        identities: &Map<String, Value>,
    ) -> Result<Self> {
        let mut files = identities
            .iter()
            .map(|(name, id)| json!({"file":name,"digest":id["sha256"],"bytes":id["bytes"]}))
            .collect::<Vec<_>>();
        files.sort_by(|a, b| {
            a["file"]
                .as_str()
                .unwrap()
                .encode_utf16()
                .cmp(b["file"].as_str().unwrap().encode_utf16())
        });
        let mut remaining = files
            .iter()
            .filter_map(|f| f["file"].as_str())
            .filter(|f| allowed(f) && f.ends_with(".lean") && *f != "lakefile.lean")
            .collect::<HashSet<_>>();
        let mut dirs = vec![project.to_owned()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') || name == "Solution.lean" {
                    continue;
                }
                let file = entry.path();
                if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                    dirs.push(file);
                    continue;
                }
                let relative = file
                    .strip_prefix(project)
                    .unwrap()
                    .to_str()
                    .ok_or(MISMATCH)?;
                if relative.ends_with(".lean") && relative != "lakefile.lean" && allowed(relative) {
                    io::canonical(&file)?;
                    if !remaining.remove(relative) {
                        return Err(MISMATCH.into());
                    }
                }
            }
        }
        if !remaining.is_empty() {
            return Err(MISMATCH.into());
        }
        let mut toolchain = Value::Null;
        let mut configuration = vec![];
        for name in FILES {
            let path = project.join(name);
            io::canonical(&path)?;
            let id = if super::super::exists(&path)? {
                let bytes = io::bytes(&path, 16 * 1024 * 1024)?;
                if *name == "lean-toolchain" {
                    if bytes.len() > 1024 * 1024 {
                        return Err("math_runtime_file_too_large".into());
                    }
                    let text = std::str::from_utf8(&bytes)
                        .map_err(|_| "The encoded data was not valid for encoding utf-8")?;
                    toolchain = json!(crate::trim(text));
                }
                json!({"file":name,"digest":format!("{:x}",Sha256::digest(&bytes)),"bytes":bytes.len()})
            } else {
                json!({"file":name,"digest":null,"bytes":0})
            };
            configuration.push(id);
        }
        Ok(Self {
            details: json!({"problemId":record["problem_id"],"directory":record["directory"],"recordDigest":digest_json(record),"sourceCommit":record["original_source_commit"],"files":files,"configuration":configuration,"roots":[]}),
            toolchain,
        })
    }
    pub(in crate::knowledge) fn push(
        &mut self,
        project: &Path,
        manifest: &str,
        name: &str,
        file: &str,
        declaration: &str,
    ) -> Result<()> {
        let modules = graph(project.to_str().ok_or(MISMATCH)?, &[file.to_owned()])?;
        let source = arr(&self.details["files"])
            .iter()
            .find(|s| s["file"] == file)
            .ok_or(MISMATCH)?;
        let mut root = json!({"name":name,"file":file,"sourceDigest":source["digest"],"declarationDigest":hash(declaration),"modules":modules.iter().map(|m|json!({"file":m.file,"sourceRoot":m.source_root,"module":m.module})).collect::<Vec<_>>()});
        let mut payload = root.clone();
        payload["manifestDigest"] = manifest.into();
        payload["sourceCommit"] = self.details["sourceCommit"].clone();
        payload["recordDigest"] = self.details["recordDigest"].clone();
        root["id"] = digest_json(&payload).into();
        self.details["roots"].as_array_mut().unwrap().push(root);
        Ok(())
    }
}
pub(in crate::knowledge) struct Sidecar {
    value: Value,
    diagnostics: HashMap<String, Value>,
}
impl Sidecar {
    pub(in crate::knowledge) fn read(file: &str, manifest: &Value) -> Result<Self> {
        let value = open(file)?;
        if value["manifest"] != *manifest {
            return Err(MISMATCH.into());
        }
        let used = arr(&value["records"])
            .iter()
            .flat_map(|r| arr(&r["collection"]["roots"]))
            .flat_map(|r| arr(&r["artifacts"]))
            .filter(|a| a["kind"] == "diagnostics")
            .map(|a| a["path"].as_str().unwrap())
            .collect::<HashSet<_>>();
        let mut diagnostics = HashMap::new();
        for a in arr(&value["artifacts"])
            .iter()
            .filter(|a| used.contains(a["path"].as_str().unwrap()))
        {
            let bytes = STANDARD
                .decode(a["contentsBase64"].as_str().unwrap())
                .map_err(|_| MISMATCH)?;
            let report = serde_json::from_slice(&bytes).map_err(|_| super::reports::ARTIFACT)?;
            diagnostics.insert(a["path"].as_str().unwrap().to_owned(), report);
        }
        Ok(Self { value, diagnostics })
    }
    pub(in crate::knowledge) fn records(&self) -> &[Value] {
        arr(&self.value["records"])
    }
    pub(in crate::knowledge) fn apply(
        &self,
        record: &Value,
        root: &Value,
        details: &mut Value,
        origin: &mut Value,
    ) {
        let identity = &record["collection"]["identity"];
        let artifacts = arr(&root["artifacts"]);
        let diagnostics = artifacts
            .iter()
            .find(|a| a["kind"] == "diagnostics")
            .and_then(|a| self.diagnostics.get(a["path"].as_str()?));
        if root["status"] != "collected"
            || [
                "fullType",
                "universes",
                "sourceDigest",
                "declarationDigest",
                "queryDigest",
            ]
            .iter()
            .any(|k| root.get(k).is_none())
            || ["environmentDigest", "toolIdentity", "toolchain"]
                .iter()
                .any(|k| identity[k].as_str().is_none_or(str::is_empty))
            || diagnostics.is_none_or(|d| {
                ["sourceDigest", "environmentDigest"]
                    .iter()
                    .any(|k| d[k].as_str().is_none_or(str::is_empty))
            })
            || !["lean", "lake"]
                .iter()
                .all(|cmd| arr(&identity["tools"]).iter().any(|t| t["command"] == *cmd))
            || !artifacts.iter().any(|a| a["kind"] == "full-type")
        {
            return;
        }
        let mut elaboration = json!({"schema":"theorem-os.knowledge-elaboration.v1","evidence":"recorded-not-replayed","enrichmentDigest":self.value["digest"],"collectorDigest":identity["collector"]["digest"],"artifactsDigest":digest_json(&root["artifacts"]),"environmentDigest":identity["environmentDigest"],"toolIdentity":identity["toolIdentity"]});
        for key in [
            "fullType",
            "universes",
            "statementContext",
            "omissions",
            "sourceDigest",
            "declarationDigest",
            "queryDigest",
        ] {
            if let Some(v) = root.get(key) {
                elaboration[key] = v.clone()
            }
        }
        if let Some(v) = identity.get("sealedEnvironmentIdentity") {
            elaboration["sealedEnvironmentIdentity"] = v.clone()
        }
        details["elaboration"] = elaboration;
        origin["environmentDigest"] = identity["environmentDigest"].clone();
        if let Some(refs) = root.get("references") {
            details["dependencies"]["statement"] = refs["statement"].clone();
            details["dependencies"]["proof"] = refs["proof"].clone();
            details["dependencies"]["coverage"] = "recorded".into();
        }
    }
}
