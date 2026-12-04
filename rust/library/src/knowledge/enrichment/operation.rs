//! Freeze the original request across collection, including retry indices and retained artifact bytes.
use super::{
    binding::{MISMATCH, open},
    reports::ARTIFACT,
    validate,
};
use crate::{
    author::{frozen, sync},
    catalog::hash,
    io,
    knowledge::{
        self, LIMIT, Result, accepted,
        archive::{COLLATOR, arr, digest_json},
    },
    terms::re,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use theoremos_lean::configuration::canonical_json;

pub fn prepare(file: &str, problem: &str, retry: Option<&str>) -> Result<Value> {
    let mut request = accepted::prepare_enrichment(file, problem)?;
    let roots = arr(&request["binding"]["roots"]);
    if roots.is_empty() {
        return Err("math_knowledge_enrichment_no_roots".into());
    }
    let mut indices = (0..roots.len()).collect::<Vec<_>>();
    if let Some(file) = retry {
        let previous = open(file)?;
        let record = arr(&previous["records"])
            .iter()
            .find(|r| r["problemId"] == problem)
            .ok_or(MISMATCH)?;
        let mut binding = record.clone();
        let collection = binding
            .as_object_mut()
            .unwrap()
            .shift_remove("collection")
            .unwrap();
        if previous["manifest"] != request["manifest"]
            || binding != request["binding"]
            || collection["identity"]["toolchain"] != request["toolchain"]
        {
            return Err(MISMATCH.into());
        }
        let done = arr(&collection["roots"])
            .iter()
            .filter(|r| r["status"] == "collected")
            .filter_map(|r| r["id"].as_str())
            .collect::<HashSet<_>>();
        indices.retain(|i| !done.contains(roots[*i]["id"].as_str().unwrap()));
        if indices.is_empty() {
            return Err("math_knowledge_enrichment_no_retry_roots".into());
        }
    }
    request["roots"] = json!(
        indices
            .iter()
            .map(|i| {
                let r = &roots[*i];
                json!({"id":r["id"],"name":r["name"],"file":r["file"]})
            })
            .collect::<Vec<_>>()
    );
    request["indices"] = json!(indices);
    Ok(request)
}
pub fn finish(request: &Value, collection: &Value) -> Result<Value> {
    if collection["identity"]["toolchain"] != request["toolchain"]
        || arr(&collection["roots"]).iter().any(|r| {
            !arr(&request["roots"])
                .iter()
                .any(|requested| requested["id"] == r["id"])
        })
    {
        return Err(MISMATCH.into());
    }
    let current = accepted::prepare_enrichment(
        request["manifest"]["file"].as_str().ok_or(MISMATCH)?,
        request["binding"]["problemId"].as_str().ok_or(MISMATCH)?,
    )?;
    if ["manifest", "binding", "projectRoot"]
        .iter()
        .any(|field| current[field] != request[field])
    {
        return Err(MISMATCH.into());
    }
    let project = Path::new(current["projectRoot"].as_str().unwrap());
    let mut embedded = HashMap::new();
    for artifact in arr(&collection["roots"])
        .iter()
        .flat_map(|r| arr(&r["artifacts"]))
    {
        let path = artifact["path"].as_str().ok_or(MISMATCH)?;
        if !re!(r"^\.lake/knowledge-enrichment/[^/]+/.+").is_match(path)
            || path.contains(['\\', '\0'])
            || path.split('/').any(|p| matches!(p, "" | "." | ".."))
        {
            return Err(MISMATCH.into());
        }
        let absolute = project.join(path);
        io::canonical(&absolute)?;
        let bytes = io::bytes(&absolute, 16 << 20)?;
        if bytes.len() as f64 != artifact["bytes"].as_f64().ok_or(ARTIFACT)?
            || artifact["digest"] != format!("{:x}", Sha256::digest(&bytes))
        {
            return Err(ARTIFACT.into());
        }
        let value = json!({"path":path,"digest":artifact["digest"],"bytes":bytes.len(),"contentsBase64":STANDARD.encode(bytes)});
        if embedded
            .insert(path, value.clone())
            .is_some_and(|previous| previous != value)
        {
            return Err(MISMATCH.into());
        }
    }
    let mut artifacts = embedded.into_iter().collect::<Vec<_>>();
    artifacts.sort_by(|(left, _), (right, _)| COLLATOR.compare(left, right));
    let mut record = request["binding"].clone();
    record["collection"] = collection.clone();
    let mut payload = json!({"schema":"theorem-os.knowledge-enrichment.v1","evidence":"recorded-not-replayed","requiresFreshCheck":true,"manifest":request["manifest"],"records":[record],"artifacts":artifacts.into_iter().map(|(_,v)|v).collect::<Vec<_>>()});
    payload["digest"] = digest_json(&payload).into();
    validate(&payload)
}
pub fn write(file: &str, value: &Value) -> Result<Value> {
    let value = validate(value)?;
    let file = io::resolve(Path::new(file))?;
    let text = canonical_json(&value) + "\n";
    if text.len() > LIMIT {
        return Err("math_knowledge_enrichment_too_large".into());
    }
    let parent = file.parent().ok_or(MISMATCH)?;
    knowledge::mkdir(parent, true)?;
    frozen(&file, &text)?;
    sync(parent)?;
    let records = arr(&value["records"]);
    let declared: usize = records.iter().map(|r| arr(&r["roots"]).len()).sum();
    let roots = records
        .iter()
        .flat_map(|r| arr(&r["collection"]["roots"]))
        .collect::<Vec<_>>();
    let missing = declared - roots.len();
    let count = |status: &str| roots.iter().filter(|r| r["status"] == status).count();
    Ok(
        json!({"file":file,"sha256":hash(&text),"digest":value["digest"],"records":records.len(),"roots":declared,"reportedRoots":roots.len(),"missing":missing,"collected":count("collected"),"failed":count("failed"),"unavailable":count("unavailable")+missing}),
    )
}
