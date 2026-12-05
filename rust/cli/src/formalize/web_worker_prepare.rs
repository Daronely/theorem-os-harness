//! Freeze authoring requests from the private Web worker input.
use super::{Result, library, online, web_worker_input::Generate};
use crate::build;
use serde_json::{Value, json};
use std::{
    env, fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};
use theoremos_lean::{configuration::canonical_json, image::hash};
use theoremos_library::{
    author::OpenRelease, formal_eval::frozen, formalization::request, io,
    lean_task::environment_digest,
};

const CATALOG_LIMIT: usize = 128 * 1024 * 1024;

fn library_access(root: &Path, request: &Value) -> Result<Value> {
    let catalog = env::var_os("THEOREMOS_LIBRARY_CATALOG").filter(|value| !value.is_empty());
    let pin = env::var_os("THEOREMOS_LIBRARY_CATALOG_SHA256").filter(|value| !value.is_empty());
    let (catalog, digest) = match (catalog, pin) {
        (None, None) => {
            let bundled =
                io::resolve(&root.join("resources/theorem-os-library/release/catalog.json"))?;
            let digest = hash(io::text(&bundled, CATALOG_LIMIT)?);
            (bundled, digest)
        }
        (Some(catalog), Some(pin)) => (
            io::resolve(Path::new(&catalog))?,
            pin.into_string()
                .map_err(|_| "math_library_catalog_changed")?,
        ),
        _ => return Err("web_library_catalog_pin_missing".into()),
    };
    if OpenRelease::open(&catalog, &digest)?
        .manifest()
        .environment_digest
        != request["environmentDigest"]
    {
        return Err("web_library_release_changed".into());
    }
    let agent_catalog = env::var_os("THEOREMOS_AGENT_LIBRARY_CATALOG")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/opt/theoremos-library/release/catalog.json"));
    library::prepare(&agent_catalog, &digest, request)
}

pub(super) fn prepare(
    input: &Generate,
    scratch: &Path,
    root: &Path,
    manifest: &Path,
    profile: &Path,
    executable: &str,
) -> Result<PathBuf> {
    let directory = io::resolve(&scratch.join("run"))?;
    if directory.try_exists().map_err(|error| error.to_string())? {
        return Err("formalization_directory_exists".into());
    }
    let manifest = io::resolve(manifest)?;
    let build =
        build::verify_solver_manifest(&manifest, root).map_err(|error| error.to_string())?;
    let common = &input.common;
    let environment_digest =
        environment_digest(&common.environment).ok_or("formalization_request_identity_changed")?;
    let author = json!({
        "model":common.model,"effort":common.effort,"profile":profile,"executable":executable,
    });
    let mut request = json!({
        "schema":"theorem-os.formalization-request.v3", "execution":"model",
        "problemId":common.id, "statement":common.original, "statementSha256":hash(&common.original),
        "environment":common.environment, "environmentDigest":environment_digest,
        "model":common.model, "effort":common.effort, "profile":profile, "executable":executable,
        "buildManifestRef":manifest, "buildDigest":hash(build),
        "contextProtocol":input.context_protocol.as_deref().unwrap_or("kernel-v3"),
        "outputDelivery":input.output_delivery.as_deref().unwrap_or("file"),
        "maxRounds":input.max_rounds, "maxRunSeconds":common.max_run_seconds,
        "maxTurnSeconds":0, "maxCompileSeconds":0, "maxTotalTokens":common.max_total_tokens,
    });
    if input.review_mode.as_deref() == Some("direct") {
        request["reviewMode"] = "direct".into();
    } else {
        let reviewers: Vec<_> = (1..=input.reviewers)
            .map(|number| {
                let mut reviewer = author.clone();
                reviewer["id"] = format!("reviewer-{number}").into();
                reviewer
            })
            .collect();
        request["workflow"] = json!({
            "schema":"theorem-os.formalization-workflow.v2",
            "planner":author, "backtranslator":author, "reviewers":reviewers,
            "maxPlanningRounds":input.max_planning_rounds, "reviewScheduling":"parallel",
            "reviewPolicy":"all-approve", "candidateSelection":"first-unanimously-approved",
        });
        request["fidelityPolicy"] = "task-preserving-v2".into();
    }
    if common.environment == "mathlib" {
        request["library"] = library_access(root, &request)?;
    }
    let request = request::parse(&request)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .map_err(|error| error.to_string())?;
    online::record_engine(&directory, &request)?;
    frozen(&directory.join("request.json"), &canonical_json(&request))?;
    fs::File::open(&directory)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| error.to_string())?;
    Ok(directory)
}
