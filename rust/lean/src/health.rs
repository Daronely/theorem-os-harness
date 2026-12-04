//! Readiness checks for a worker namespace or a prepared project.
use crate::{
    environment::{self, Env},
    lease, sealed,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const DESCRIPTOR: &str = "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT";
const MAPPING: &str = "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SANDBOX";
const DESCRIPTOR_ERROR: &str = "Sealed proof environment descriptor is invalid.";
const MAP_ERROR: &str = "Sealed proof environment sandbox mapping is invalid.";

pub fn failure(stage: &str, message: &str) -> Value {
    let code = format!("math_lean_{}_unavailable", stage.replace('-', "_"));
    let recovery = match stage {
        "lease" | "proof-environment" => {
            "The sealed environment or its lease is unavailable in this process namespace. Report this infrastructure fault to the Lead/host. Preserve proof sources; do not infer host liveness from sandbox /proc or repeat compilation against an unchanged mapping. Retry after the host repairs the worker environment."
        }
        "toolchain" => {
            "Report the pinned Lean toolchain fault to the Lead/host. Preserve proof sources and retry after PATH, ELAN_HOME or the pinned compiler is repaired."
        }
        _ => {
            "Report the project/environment fault to the Lead/host. Preserve proof sources and retry after the path or environment projection is repaired."
        }
    };
    let message = String::from_utf16_lossy(&message.encode_utf16().take(4000).collect::<Vec<_>>());
    let fingerprint = format!(
        "{:x}",
        Sha256::digest(json!([code, stage, message]).to_string())
    );
    json!({"code":code,"stage":stage,"message":message,"recovery":recovery,"retry":"after-environment-repair","fingerprint":fingerprint})
}
fn exact(value: &Value, allowed: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|m| m.keys().all(|k| allowed.contains(&k.as_str())))
}
fn hash(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}
pub(crate) struct Binding {
    pub(crate) descriptor: Value,
    pub(crate) root: PathBuf,
    pub(crate) socket: PathBuf,
    pub(crate) mapped: bool,
}
impl Binding {
    pub(crate) fn resolve(env: &Env, project: &Path) -> Result<Option<Self>, String> {
        Self::resolve_image(env, project, false)
    }

    pub(crate) fn resolve_image(
        env: &Env,
        project: &Path,
        allow_source_packages: bool,
    ) -> Result<Option<Self>, String> {
        let mapping = env
            .get(MAPPING)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let Some(encoded) = env.get(DESCRIPTOR) else {
            return if mapping.is_none() {
                Ok(None)
            } else {
                Err("Isolated worker has a sandbox mapping without a sealed proof environment descriptor".into())
            };
        };
        let d: Value = serde_json::from_str(encoded.as_str().ok_or(DESCRIPTOR_ERROR)?)
            .map_err(|_| DESCRIPTOR_ERROR)?;
        let stats = &d["stats"];
        if !exact(
            &d,
            &[
                "schema",
                "pid",
                "rootFd",
                "rootPath",
                "device",
                "inode",
                "startTime",
                "imageSha256",
                "imageBytes",
                "seals",
                "metadataHash",
                "identity",
                "stats",
                "contents",
                "leaseSocket",
                "leaseToken",
            ],
        ) || d["schema"] != "deepscientist.math.proof-environment.v1"
            || !["device", "inode", "startTime", "rootPath"]
                .iter()
                .all(|k| d[*k].is_string())
            || !["imageSha256", "metadataHash", "identity"]
                .iter()
                .all(|k| hash(&d[*k]))
            || d["imageBytes"].as_u64().unwrap_or_default() == 0
            || !matches!(d["seals"].as_u64(), Some(0 | 15))
            || d["leaseSocket"].as_str().is_none_or(str::is_empty)
            || d["leaseToken"]
                .as_str()
                .is_none_or(|s| s.encode_utf16().count() < 16)
            || !exact(stats, &["files", "bytes", "publications"])
            || stats["files"].as_u64().is_none()
            || stats["bytes"].as_u64().is_none()
            || stats["publications"] != 1
            || d.get("contents").is_some_and(|s| s != "sources")
        {
            return Err(DESCRIPTOR_ERROR.into());
        }
        if d.get("contents").is_some() && !allow_source_packages {
            return Err("Sealed proof environment contains source packages only.".into());
        }
        let pid = d["pid"]
            .as_u64()
            .filter(|p| *p > 0)
            .ok_or(DESCRIPTOR_ERROR)?;
        let fd = d["rootFd"].as_u64().ok_or(DESCRIPTOR_ERROR)?;
        let host = format!("/proc/{pid}/fd/{fd}");
        if d["rootPath"] != host {
            return Err(DESCRIPTOR_ERROR.into());
        }
        let mut root = PathBuf::from(host);
        let mut socket = PathBuf::from(d["leaseSocket"].as_str().unwrap());
        let mut mapped = false;
        if let Some(encoded) = mapping {
            let map: Value = serde_json::from_str(encoded).map_err(|_| MAP_ERROR)?;
            if !exact(&map, &["schema", "identity", "rootPath", "leaseSocket"])
                || map["schema"] != "deepscientist.math.proof-environment-sandbox.v1"
                || !hash(&map["identity"])
                || ["rootPath", "leaseSocket"]
                    .iter()
                    .any(|k| map[*k].as_str().is_none_or(|s| !s.starts_with('/')))
            {
                return Err(MAP_ERROR.into());
            }
            if map["identity"] == d["identity"] {
                root = map["rootPath"].as_str().unwrap().into();
                socket = map["leaseSocket"].as_str().unwrap().into();
                mapped = true;
            }
        }
        sealed::verify(project, &d, &root, mapped)?;
        Ok(Some(Self {
            descriptor: d,
            root,
            socket,
            mapped,
        }))
    }
}
/// Resolve and verify the package root and identity to bind into a disposable collector project.
pub fn verified_packages(project: &Path, env: &Env) -> Result<Option<(PathBuf, String)>, String> {
    Ok(Binding::resolve(env, project)?.map(|binding| {
        (
            binding.root,
            binding.descriptor["identity"].as_str().unwrap().to_owned(),
        )
    }))
}

pub async fn check(
    project: &Path,
    source: Env,
    home: &str,
    timeout: Option<Duration>,
    cancelled: impl Future<Output = ()>,
) -> Value {
    let mut result = json!({"schema":"theoremos.lean-environment-health.v1","projectRoot":project,
        "leanStarted":false,"timedOut":false,"proofEnvironment":"unbound"});
    let mut stage = "project";
    let checking = async {
        let root =
            fs::canonicalize(project).map_err(|e| crate::file_error(e, "realpath", project))?;
        result["projectRoot"] = json!(root);
        if !root.is_dir() {
            return Err("Lean project root must be a directory".into());
        }
        stage = "environment";
        let default = Path::new(home).join(".config/deepscientist-math/math.env");
        let file = source
            .get("DEEPSCIENTIST_MATH_ENV_FILE")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default.to_str().unwrap_or(""))
            .to_owned();
        let env = environment::resolve(source, &file, &[home.to_owned()])?;
        stage = "proof-environment";
        let binding = Binding::resolve(&env, &root)?;
        let mut held_lease = None;
        if let Some(b) = binding {
            result["proofEnvironment"] = "sealed".into();
            result["proofEnvironmentIdentity"] = b.descriptor["identity"].clone();
            stage = "lease";
            let handshake = Duration::from_secs(5);
            let deadline = timeout.unwrap_or(handshake);
            held_lease = Some(
                tokio::time::timeout(
                    deadline.min(handshake),
                    lease::acquire(&b.socket, b.descriptor["leaseToken"].as_str().unwrap()),
                )
                .await
                .map_err(|_| {
                    if deadline <= handshake && timeout.is_some() {
                        "Proof environment lease deadline exceeded."
                    } else {
                        "Proof environment lease handshake timed out."
                    }
                })??,
            );
            sealed::verify(&root, &b.descriptor, &b.root, b.mapped)?;
        }
        stage = "toolchain";
        let probe = crate::readiness_async(
            root.to_str().ok_or("Invalid project path")?,
            &Value::Object(env),
            timeout.map(|t| t.as_millis().clamp(250, 180000) as u32),
        )
        .await
        .map_err(|e| e.to_string())?;
        drop(held_lease);
        if probe["status"] != "ready" {
            return Err(probe["diagnostics"]
                .as_str()
                .unwrap_or("Lean compiler unavailable")
                .into());
        }
        if let Some(pin) = probe.get("toolchain") {
            result["toolchain"] = pin.clone();
        }
        Ok(())
    };
    let checked: Option<Result<(), String>> = tokio::select! {
        result = checking => Some(result),
        _ = cancelled => None,
    };
    let checked = checked.unwrap_or_else(|| {
        Err(if stage == "lease" {
            "Proof environment lease cancelled.".into()
        } else {
            "This operation was aborted".into()
        })
    });
    match checked {
        Ok(()) => {
            result["status"] = "ready".into();
            result["classification"] = "success".into();
            result["exitCode"] = 0.into();
        }
        Err(err) => {
            result["status"] = "infrastructure-error".into();
            result["classification"] = "infrastructure".into();
            result["exitCode"] = 1.into();
            result["error"] = failure(stage, &err);
        }
    }
    result
}
