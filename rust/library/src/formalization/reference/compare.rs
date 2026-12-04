//! Run a guarded reference comparison against the exact source files authenticated by the receipt reader.
use super::{Result, source_files, text, validate};
use crate::{formal_eval::frozen, io, lean_task::current_environment};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, symlink},
    path::Path,
};
use theoremos_lean::{
    configuration::canonical_json,
    environment::{self, Env},
    image::{self, Mounted, hash},
    packages, type_worker,
    worker::{self, Cancellation},
};

fn mkdir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .map_err(|e| e.to_string())
}
fn record(path: &Path, result: &Value) -> Result<()> {
    frozen(path, &(canonical_json(result) + "\n"))
}
fn decode(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|e| e.to_string())
}
fn unread_pairs(input: &Value, reason: &str) -> Value {
    let result = json!({"status":"not-established","reason":reason});
    json!(crate::knowledge::archive::arr(&input["pairs"]).iter().map(|pair|{
        json!({"candidateTarget":pair["candidateTarget"],"referenceTarget":pair["referenceTarget"],"candidateToReference":result,"referenceToCandidate":result})
    }).collect::<Vec<_>>())
}
struct Comparison<'a> {
    input: &'a Value,
    env: Env,
    cancel: Cancellation,
    mounted: Option<Mounted>,
    pin: &'static Value,
}
impl Comparison<'_> {
    fn check_stop(&self) -> Result<()> {
        if self.cancel.stopped() {
            Err("formalization_reference_aborted".into())
        } else {
            Ok(())
        }
    }
    async fn compile(
        &mut self,
        dir: &Path,
        files: &[(String, String)],
        receipt: &mut Value,
    ) -> Result<()> {
        let project = dir.join("project");
        mkdir(&project)?;
        for (name, body) in files {
            let file = project.join(name);
            mkdir(file.parent().unwrap())?;
            frozen(&file, body)?;
        }
        self.check_stop()?;
        let mut env = self.env.clone();
        let ready = theoremos_lean::readiness_async(
            project.to_str().ok_or("math_path_invalid")?,
            &json!(env),
            Some(10000),
        )
        .await
        .map_err(|e| e.to_string())?;
        record(&dir.join("toolchain-readiness.json"), &ready)?;
        if ready["status"] != "ready" {
            return Err("formalization_reference_toolchain_unavailable".into());
        }
        let trusted = env
            .get("DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let cache = packages::verified_cache(&project, &project, trusted);
        let manifest = decode(&io::text(&project.join("lake-manifest.json"), 4_000_000)?)?;
        if cache.is_none()
            && manifest["packages"]
                .as_array()
                .is_some_and(|pkgs| !pkgs.is_empty())
        {
            return Err("formalization_reference_packages_unavailable".into());
        }
        if let Some(cache) = cache {
            let lake = project.join(".lake");
            mkdir(&lake)?;
            symlink(&cache, lake.join("packages")).map_err(|e| e.to_string())?;
            if self.mounted.is_none() {
                let image_cache = format!("/var/tmp/theoremos-proof-environments-{}", unsafe {
                    libc::getuid()
                });
                self.mounted = Some(
                    image::open(&project, &cache, Path::new(&image_cache), &json!(env)).await?,
                );
            }
            env.insert(
                "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT".into(),
                json!(self.mounted.as_ref().unwrap().descriptor.to_string()),
            );
            type_worker::write_overrides(&project)?;
        }
        self.check_stop()?;
        let diagnostics = worker::files_with_output_limit(
            &project,
            &["ReferenceComparison.lean".into()],
            env,
            None,
            self.cancel.clone(),
            |_| {},
            1_000_000,
        )
        .await?;
        record(&dir.join("diagnostics.json"), &diagnostics)?;
        self.check_stop()?;
        if diagnostics["timedOut"] == true {
            return Err("formalization_reference_timeout".into());
        }
        if diagnostics["aborted"] == true {
            return Err("formalization_reference_aborted".into());
        }
        if diagnostics["exitCode"] != 0 {
            return Err("formalization_reference_compilation_failed".into());
        }
        let refs = diagnostics["diagnosticArtifacts"]
            .as_array()
            .filter(|refs| !refs.is_empty())
            .ok_or("formalization_reference_evidence_missing")?;
        let latest = decode(&io::text(
            &project.join(".lake/lean-diagnostics-latest.json"),
            4_000_000,
        )?)?;
        let mut artifacts = Vec::new();
        for item in refs {
            let digest = text(&item["digest"]);
            if !crate::terms::re!(r"^[0-9a-f]{64}$").is_match(digest)
                || item["path"] != format!(".lake/diagnostic-artifacts/{digest}.json")
            {
                return Err("formalization_reference_evidence_invalid".into());
            }
            let file = project.join(text(&item["path"]));
            io::canonical(&file)?;
            let raw = io::text(&file, 4_000_000)?;
            if hash(&raw) != digest {
                return Err("formalization_reference_evidence_changed".into());
            }
            artifacts.push(json!({"digest":digest,"text":raw}));
        }
        for (name, body) in files {
            if io::text(&project.join(name), body.len())? != *body {
                return Err("formalization_reference_source_changed".into());
            }
        }
        let file = project.join(".lake/reference-report.json");
        io::canonical(&file)?;
        let raw = io::text(&file, 1_000_000)?;
        let report = decode(&raw)?;
        receipt["evidence"] = json!({"toolIdentity":latest["toolIdentity"],"sourceDigest":diagnostics["sourceDigest"],"environmentDigest":diagnostics["environmentDigest"],
            "latest":latest,"artifacts":artifacts,"reportText":raw,"reportSha256":hash(&raw)});
        let pairs=report["pairs"].as_array().ok_or("formalization_reference_evidence_invalid")?.iter().map(|p|json!({"candidateTarget":p["candidateTarget"],"referenceTarget":p["referenceTarget"],"candidateToReference":p["candidateToReference"],"referenceToCandidate":p["referenceToCandidate"]})).collect::<Vec<_>>();
        let established = pairs.iter().all(|p| {
            p["candidateToReference"]["status"] == "established"
                && p["referenceToCandidate"]["status"] == "established"
        });
        receipt["pairs"] = json!(pairs);
        receipt["check"] = json!("completed");
        receipt["status"] = json!(if established {
            "established"
        } else {
            "not-established"
        });
        validate(self.input, receipt, None)?;
        let archive = dir.join("compilation-artifacts");
        mkdir(&archive)?;
        for item in artifacts {
            frozen(
                &archive.join(format!("{}.json", text(&item["digest"]))),
                text(&item["text"]),
            )?;
        }
        Ok(())
    }
    async fn attempt(&mut self, dir: &Path, version: u8) -> Result<Value> {
        let input = self.input;
        let generated = source_files(input, version, text(&self.pin["dependencyDigest"]));
        if generated
            .as_ref()
            .err()
            .is_some_and(|e| e == "reference_target_mapping_incomplete")
        {
            return Err("reference_target_mapping_incomplete".into());
        }
        mkdir(dir)?;
        let mut receipt = json!({"schema":format!("theoremos.formalization-reference.v{version}"),"authority":"advisory-lean-process","status":"not-established",
            "method":match version {7=>"definitional-identity-v1",6=>"cardinality-correspondence-v7",_=>"cardinality-correspondence-v5"},"check":"unavailable",
            "proofVerified":false,"semanticEquivalenceClaimed":false,"modelInvoked":false,"inputDigest":hash(canonical_json(input)),
            "candidateSourceSha256":hash(text(&input["candidateSource"])),"referenceSourceSha256":hash(text(&input["referenceSource"])),
            "environment":input["environment"],"environmentDigest":self.pin["dependencyDigest"],"limits":{"timeoutMs":0,"maxPairs":16,"maxHeartbeats":100000},
            "pairs":unread_pairs(input,"not-run"),"files":[]});
        if let Some(lib) = input.get("libraryPack") {
            receipt["libraryPack"] = lib.clone();
        }
        let check = match generated {
            Ok(files) => {
                receipt["files"] = json!(
                    files
                        .iter()
                        .map(|(name, body)| json!({"file":name,"text":body,"sha256":hash(body)}))
                        .collect::<Vec<_>>()
                );
                self.compile(dir, &files, &mut receipt).await
            }
            Err(error) => {
                receipt["check"] = json!("unsupported");
                Err(error)
            }
        };
        if let Err(error) = check {
            let reason: String = error.chars().take(1000).collect();
            if receipt["check"] != "unsupported" {
                receipt["check"] = json!("unavailable");
            }
            receipt.as_object_mut().unwrap().remove("evidence");
            receipt["status"] = json!("not-established");
            receipt["reason"] = json!(reason);
            receipt["pairs"] = unread_pairs(input, &reason);
        }
        validate(input, &receipt, None)?;
        record(&dir.join("comparison.json"), &receipt)?;
        Ok(receipt)
    }
}

pub async fn compare(
    directory: &Path,
    input: &Value,
    env: Env,
    cancel: Cancellation,
) -> Result<Value> {
    super::input_valid(input)?;
    io::canonical(directory)?;
    if directory.try_exists().map_err(|e| e.to_string())? {
        return Err("Formalization reference comparison needs a fresh directory.".into());
    }
    let home = std::env::home_dir().unwrap_or_default();
    let default = home.join(".config/deepscientist-math/math.env");
    let file = env
        .get("DEEPSCIENTIST_MATH_ENV_FILE")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| default.to_string_lossy().into_owned());
    let env = environment::resolve(env, &file, &[home.to_string_lossy().into_owned()])?;
    let pin = current_environment(text(&input["environment"])).ok_or("reference_input_invalid")?;
    let mut check = Comparison {
        input,
        env,
        pin,
        cancel,
        mounted: None,
    };
    if input["purpose"] != "task-fidelity-v2" {
        return check.attempt(directory, 4).await;
    }
    let mut receipt = check.attempt(&directory.join("identity"), 7).await?;
    if receipt["status"] != "established"
        && !check.cancel.stopped()
        && receipt["reason"] != "formalization_reference_aborted"
    {
        receipt = check.attempt(&directory.join("correspondence"), 6).await?;
    }
    record(&directory.join("comparison.json"), &receipt)?;
    Ok(receipt)
}
