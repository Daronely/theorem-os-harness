//! Finish the writer host's last saved checkpoint before admitting the public archive.
use super::{Result, arr, digest, fields, metrics, read, render_sections, text};
use crate::{informalization::freeze, io};
use serde_json::{Value, json};
use std::{fs, path::Path};
use theoremos_lean::{configuration::canonical_json, image::hash};

pub fn publish_reviewed(
    directory: &Path,
    request: &Value,
    state: &Value,
    lease_held: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let saved = &state["outline"];
    let load_outline = || -> Result<Value> {
        let file = io::resolve(&directory.join(text(&saved["file"])))?;
        let outline =
            serde_json::from_str(&io::text(&file, 64_000_000)?).map_err(|e| e.to_string())?;
        if saved["digest"] != digest(&outline) {
            return Err("digest".into());
        }
        Ok(outline)
    };
    let outline = load_outline().map_err(|_| "informalization_checkpoint_changed:outline")?;
    let mut evidence = fields(
        request,
        &[
            "protocol",
            "language",
            "toolchain",
            "mathlibRevision",
            "statementSha256",
            "formalization",
            "alignment",
            "explanationPolicy",
            "outlinePolicy",
            "sources",
            "batching",
            "writer",
            "auditors",
        ],
    );
    evidence["schema"] = "theorem-os.informalization-evidence.v1".into();
    evidence["status"] = "approved".into();
    evidence["authority"] = "model".into();
    evidence["proofCompiledByHost"] = true.into();
    evidence["humanReviewed"] = false.into();
    evidence["requestDigest"] = digest(request).into();
    evidence["target"] = outline["target"].clone();
    evidence["outlineDigest"] = saved["digest"].clone();
    evidence["outline"] = outline;
    evidence["sessions"] = arr(&state["sessions"])
        .iter()
        .map(|record| {
            fields(
                record,
                &[
                    "role",
                    "batch",
                    "round",
                    "attempt",
                    "auditorId",
                    "threadId",
                    "turnId",
                    "status",
                    "model",
                    "effort",
                    "inputDigest",
                    "outputDigest",
                    "usage",
                ],
            )
        })
        .collect();
    evidence["batches"] = arr(&state["batches"])
        .iter()
        .map(|record| {
            let accepted = &record["accepted"];
            json!({
                "index": record["index"],
                "declarations": record["declarations"],
                "rounds": record["rounds"],
                "writerInputDigest": accepted["writerInputDigest"],
                "writer": accepted["writer"],
                "audits": accepted["audits"],
            })
        })
        .collect();
    let sections = arr(&evidence["batches"])
        .iter()
        .flat_map(|b| arr(&b["writer"]["sections"]))
        .cloned()
        .collect::<Vec<_>>();
    evidence["metrics"] = metrics(&evidence["outline"]["units"], &sections);
    let markdown = render_sections(&evidence, &sections)?;
    evidence["proofMarkdownSha256"] = hash(&markdown).into();
    let artifact = io::resolve(&directory.join("artifact"))?;
    let staging = tempfile::Builder::new()
        .prefix(".artifact-")
        .tempdir_in(directory)
        .map_err(|e| e.to_string())?;
    freeze(&staging.path().join("proof.md"), &markdown)?;
    freeze(
        &staging.path().join("informalization.json"),
        &canonical_json(&evidence),
    )?;
    // The same reader that admits existing artifacts reconstructs every review and source quotation.
    read(staging.path())?;
    lease_held()?;
    if artifact.try_exists().map_err(|e| e.to_string())? {
        let (existing, _) = read(&artifact)?;
        if existing["requestDigest"] != evidence["requestDigest"] {
            return Err("informalization_artifact_request_mismatch".into());
        }
        return Ok(());
    }
    fs::File::open(staging.path())
        .and_then(|dir| dir.sync_all())
        .and_then(|_| fs::rename(staging.path(), &artifact))
        .and_then(|_| fs::File::open(directory)?.sync_all())
        .map_err(|e| e.to_string())
}
