//! Generate audited explanations only after the independent proof verdict is durable.
use super::{Env, Lease, Path, Result, Value, build, canonical, digest, emit, json, write};
use theoremos_library::{informalization, io};
use tokio::{signal::unix::Signal, sync::watch};

pub(super) struct Accepted<'a> {
    pub state: &'a Value,
    pub dir: &'a Path,
    pub worktree: &'a Path,
    pub root: &'a Path,
    pub output: &'a Path,
    pub lease: &'a Lease,
    pub options: &'a Value,
    pub profile: &'a Path,
    pub env: &'a Env,
    pub environment: &'a str,
}

impl Accepted<'_> {
    pub async fn run(&self, result: &mut Value, interrupt: &mut Signal, terminate: &mut Signal) {
        let (sender, cancel) = watch::channel(false);
        let work = self.generate(result, cancel);
        tokio::pin!(work);
        let report = tokio::select! {
            value = &mut work => value,
            _ = interrupt.recv() => { sender.send_replace(true); work.await },
            _ = terminate.recv() => { sender.send_replace(true); work.await },
        };
        if let Err(error) = report {
            emit(
                "explanation_failed",
                self.state,
                json!({"reason":error.to_string(),"output":self.output}),
            );
        }
    }

    async fn generate(&self, result: &mut Value, cancel: watch::Receiver<bool>) -> Result<()> {
        if result["status"] != "evaluated_passed" {
            return Ok(());
        }
        let language = self.options["explanation-language"]
            .as_str()
            .or_else(|| result["explanations"]["language"].as_str())
            .filter(|language| matches!(*language, "zh" | "en"))
            .unwrap_or("zh")
            .to_owned();
        let directory = self.dir.join("explanations").join(&language);
        let problem = &self.state["problem"];
        let targets = problem["targets"]
            .as_array()
            .ok_or("math_original_targets_missing")?;
        let mut rows = targets.iter().map(|target| {
            let name = target["theoremName"].as_str().unwrap();
            let path = target["proofPath"].as_str().unwrap();
            json!({"target":name,"proofPath":path,"directory":directory.join(digest(format!("{path}\n{name}"))),"status":"pending"})
        }).collect::<Vec<_>>();
        let save = |result: &mut Value, status, rows: &[Value]| {
            result["explanations"] =
                json!({"status":status,"language":language,"directory":directory,"targets":rows});
            write(self.output, result, 0o600, self.lease)
        };
        let snapshot = if super::lean_eval::matches(problem) {
            super::lean_eval::accepted_sources(
                problem,
                self.worktree,
                &self.state["check"],
                &json!(self.env),
            )
            .await?
        } else {
            theoremos_solver::proof::accepted_sources(problem, self.worktree, &self.state["check"])
                .await?
        };
        let manifest = build::resolve(Path::new(self.options["build-manifest"].as_str().unwrap()))?;
        let executable = self.options["codex"]
            .as_str()
            .or_else(|| {
                self.env
                    .get("DEEPSCIENTIST_MATH_CODEX_EXECUTABLE")
                    .and_then(Value::as_str)
            })
            .unwrap_or("codex");
        let writer = json!({"model":self.state["model"],"effort":self.state["effort"],"profile":self.profile,"executable":executable});
        let auditors = (1..=2)
            .map(|n| {
                let mut auditor = writer.clone();
                auditor["id"] = format!("auditor-{n}").into();
                auditor
            })
            .collect::<Vec<_>>();
        let statement = problem["contract"]["informalStatement"]
            .as_str()
            .filter(|s| !s.is_empty());
        let build_digest = digest(build::verify_solver_manifest(&manifest, self.root)?);
        super::directory(&directory)?;
        for index in 0..rows.len() {
            let name = rows[index]["target"].as_str().unwrap().to_owned();
            if *cancel.borrow() {
                rows[index]["status"] = "stopped".into();
                rows[index]["reason"] = "informalization_stopped".into();
                continue;
            }
            let target_dir = std::path::PathBuf::from(rows[index]["directory"].as_str().unwrap());
            let proof = snapshot
                .path()
                .join(rows[index]["proofPath"].as_str().unwrap());
            rows[index]["status"] = "running".into();
            save(result, "running", &rows)?;
            emit(
                "explanation_started",
                self.state,
                json!({"target":name,"language":language,"directory":target_dir}),
            );
            let verdict = async {
                if !target_dir.try_exists()? {
                    informalization::prepare(&target_dir, &json!({
                        "proofId": format!("proof_{}", &digest(&name)[..32]),
                        "target": name,"proofFile":proof,"projectRoot":snapshot.path(),"environment":self.environment,
                        "statement":statement,"language":language,"writer":writer,"auditors":auditors,
                        "outputDelivery":"native-schema","alignment":"lean-phrase-alignment-v2",
                        "explanationPolicy":"mathematical-steps-v2","outlinePolicy":"proof-outline-v1",
                        "batching":{"maxUnits":12,"maxSourceBytes":60_000},"maxRoundsPerBatch":6,
                        "maxRunSeconds":0,"maxTurnSeconds":0,"maxCompileSeconds":0,"maxTotalTokens":0,
                        "buildManifestRef":manifest,
                    }))?;
                }
                let frozen = informalization::read(&target_dir)?;
                let request = &frozen["request"];
                if request["target"] != name || request["environment"] != self.environment || request["language"] != language
                    || request["statement"] != json!(statement)
                    || canonical(&request["writer"]) != canonical(&writer)
                    || canonical(&request["auditors"]) != canonical(&json!(auditors))
                    || request["buildManifestRef"] != json!(manifest) || request["buildDigest"] != build_digest
                    || request["sources"].as_array().is_none_or(|sources| sources.iter().any(|source| {
                        let file = snapshot.path().join(source["origin"].as_str().unwrap_or_default());
                        io::text(&file, 16_000_000)
                            .map(|bytes| source["sha256"] != digest(bytes))
                            .unwrap_or(true)
                    }))
                {
                    return Err("informalization_resume_identity_changed".into());
                }
                Ok::<Value, Box<dyn std::error::Error>>(
                    crate::informalize::run_frozen(&target_dir, self.root, &frozen, cancel.clone()).await?
                )
            }.await;
            let target = &mut rows[index];
            match verdict {
                Ok(verdict) => {
                    target["status"] = verdict["status"].clone();
                    for key in ["artifact", "proof", "error"] {
                        if let Some(value) = verdict.get(key) {
                            target[if key == "error" { "reason" } else { key }] = value.clone();
                        }
                    }
                }
                Err(error) => {
                    target["status"] = if *cancel.borrow() { "stopped" } else { "error" }.into();
                    target["reason"] = error.to_string().into();
                }
            }
            emit("explanation_finished", self.state, target.clone());
        }
        let status = if rows.iter().all(|row| row["status"] == "approved") {
            "approved"
        } else if rows.iter().any(|row| row["status"] == "approved") {
            "partial"
        } else if rows.iter().any(|row| row["status"] == "stopped") {
            "stopped"
        } else {
            "error"
        };
        save(result, status, &rows)
    }
}
