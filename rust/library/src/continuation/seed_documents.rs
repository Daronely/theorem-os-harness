//! Preserve framed historical text when repeated migrations exceed the attachment limit.
use super::{
    freeze,
    seed::{digest, pick},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path};
use theoremos_lean::configuration::canonical_json;

const MAX_ITEM: usize = 16_000_000;
const MAX_TOTAL: usize = 64_000_000;
fn sha(bytes: &str) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn text(v: &Value) -> Result<&str, String> {
    v.as_str()
        .ok_or_else(|| "math_continuation_snapshot_invalid".into())
}
fn provenance(source: &Value) -> Value {
    let origin = &source["source"];
    json!({"source":origin["stateFile"],"runId":origin["runId"],"evidence":"recorded-not-replayed","commit":origin["canonicalCommit"]})
}
fn bundle(documents: &[Value], source: &Value) -> Result<Vec<Value>, String> {
    if documents.len() <= 32 {
        return Ok(documents.to_vec());
    }
    let mut compact = documents[..8].to_vec();
    for kind in ["proof-source", "research-notes", "diagnostics", "reference"] {
        let mut chunk = String::new();
        let flush = |chunk: &mut String, compact: &mut Vec<Value>| {
            if !chunk.is_empty() {
                compact.push(json!({"id":format!("seed-archive-{}",compact.len()+1),"kind":kind,"text":std::mem::take(chunk),"provenance":provenance(source)}))
            }
        };
        for item in documents[8..].iter().filter(|v| v["kind"] == kind) {
            let body = text(&item["text"])?;
            let header = canonical_json(
                &json!({"schema":"theorem-os.continuation-text-record.v1","id":item["id"],"kind":kind,"provenance":item["provenance"],"textLength":body.encode_utf16().count(),"textBytes":body.len(),"textSha256":sha(body)}),
            );
            let bytes = header.len() + body.len() + 2;
            if chunk.len() + bytes > MAX_ITEM {
                flush(&mut chunk, &mut compact)
            }
            if bytes > MAX_ITEM {
                compact.push(item.clone())
            } else {
                chunk.push_str(&header);
                chunk.push('\n');
                chunk.push_str(body);
                chunk.push('\n')
            }
        }
        flush(&mut chunk, &mut compact)
    }
    Ok(compact)
}
fn index(archive: &str, source: &Value, source_digest: &str) -> Result<String, String> {
    let archive: Value = serde_json::from_str(archive).map_err(|e| e.to_string())?;
    let artifacts = if let Some(entries) = archive.as_array() {
        entries.iter().map(|e| &e["artifact"]).collect()
    } else {
        archive["artifacts"]
            .as_array()
            .ok_or("math_continuation_snapshot_invalid")?
            .iter()
            .collect::<Vec<_>>()
    };
    let declarations = artifacts
        .into_iter()
        .map(|a| {
            let mut row = pick(a, &["id"]);
            for k in ["file", "name"] {
                if let Some(v) = a["declaration"].get(k) {
                    row[k] = v.clone()
                }
            }
            if let Some(v) = a["proof"].get("commit") {
                row["commit"] = v.clone()
            }
            row
        })
        .collect::<Vec<_>>();
    Ok(canonical_json(
        &json!({"schema":"theorem-os.continuation-declaration-archive-index.v1","capture":{"runId":source["destination"]["runId"],"file":"continuation-single-source.json","sha256":source_digest},"declarations":declarations}),
    ))
}
pub fn publish(source: &Value, source_digest: &str, directory: &Path) -> Result<Value, String> {
    let canonical = json!({"id":"seed-canonical","kind":"proof-source","text":canonical_json(&json!({"sources":source["canonicalSources"],"notes":source["canonicalNotes"]})),"provenance":provenance(source)});
    let mut draft = vec![canonical];
    draft.extend(
        source["documents"]
            .as_array()
            .ok_or("math_continuation_snapshot_invalid")?
            .iter()
            .cloned(),
    );
    let bytes = |v: &Value| v["text"].as_str().map_or(0, str::len);
    let mut docs = if draft.iter().all(|d| bytes(d) <= MAX_ITEM)
        && draft.iter().map(bytes).sum::<usize>() <= MAX_TOTAL
    {
        Some(bundle(&draft, source)?)
    } else {
        None
    };
    if docs
        .as_ref()
        .is_none_or(|docs| docs.iter().map(bytes).sum::<usize>() > MAX_TOTAL)
    {
        for d in &mut draft {
            if d["id"] == "seed-declaration-artifacts" {
                d["text"] = index(text(&d["text"])?, source, source_digest)?.into()
            }
        }
        docs = Some(bundle(&draft, source)?);
    }
    let mut attachments = vec![];
    let mut contents = HashMap::new();
    for doc in docs.unwrap_or_default() {
        let body = text(&doc["text"])?;
        let hash = sha(body);
        let id = text(&doc["id"])?;
        let mut p = doc["provenance"].clone();
        if p.get("evidence").is_none() {
            p["evidence"] = "recorded-not-replayed".into()
        }
        attachments.push(json!({"id":id,"kind":doc["kind"],"path":format!("{id}.json"),"bytes":body.len(),"sha256":hash,"provenance":p,"contentPath":format!("continuation/{hash}.txt")}));
        contents.insert(hash, body.to_owned());
    }
    let manifest = json!({"schema":"theorem-os.continuation-snapshot.v1","taskDigest":source["taskDigest"],"problemReceiptDigest":source["problemReceiptDigest"],"attachments":attachments});
    let hash = digest(&manifest);
    let file = freeze::publish(directory, &canonical_json(&manifest), &hash, &contents)?;
    Ok(json!({"file":file,"manifest":manifest,"digest":hash}))
}
