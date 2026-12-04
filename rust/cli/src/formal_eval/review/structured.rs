//! Run a saved structured review through primary review and the independent translation/recheck roles.
mod fidelity;
mod stage;
use super::*;
use std::{collections::HashSet, path::PathBuf, sync::LazyLock};
use theoremos_library::{
    formal_eval::structured::{agreement, observation, recheck_reasons},
    lean_task::current_environment,
};

const CHANGED: &str = "formalization_review_receipt_changed";
const MISSING: &str = "formalization_review_receipt_missing";
const PROTOCOL: &str = "structured-semantic-blind-review-v2-evidence-v1";
static CONTRACT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("structured.json")).unwrap());

fn environment(p: &Prepared, requested: &str) -> Result<Value> {
    let source = &p.bundle["provenance"];
    let legacy = source["sourceToolchain"] == "leanprover/lean4:v4.8.0";
    let env = match requested {
        "auto" if legacy => "mathlib-4.8",
        "auto" => "mathlib",
        s => s,
    };
    let active =
        current_environment(env).ok_or("--environment is not supported by --protocol v2")?;
    let known =
        legacy || source["sourceToolchain"] == current_environment("mathlib").unwrap()["toolchain"];
    let revision = &source["sourceMathlibRevision"];
    let compatibility = if !known {
        "unresolved"
    } else if source["sourceToolchain"] == active["toolchain"]
        && (revision.is_null() || *revision == active["mathlibRevision"])
    {
        "matched"
    } else {
        "mismatch"
    };
    Ok(
        json!({"sourceToolchain":source["sourceToolchain"],"sourceMathlibRevision":revision,"environment":env,"toolchain":active["toolchain"],
        "mathlibRevision":active["mathlibRevision"],"environmentDigest":active["dependencyDigest"],"compatibility":compatibility,
        "revisionBasis":if !revision.is_null(){"supplied-provenance"}else if !active["mathlibRevision"].is_null(){"runtime-pin-for-source-toolchain"}else{"no-mathlib"}}),
    )
}
fn role_instructions(protocol: Option<&str>, policy: Option<&str>, role: &str) -> String {
    let mut instructions =
        s(&CONTRACT["instructions"][protocol.unwrap_or("legacy")][role]).to_owned();
    if role == "review"
        && let Some(policy) = policy
    {
        instructions.push('\n');
        instructions.push_str(s(&CONTRACT["fidelityInstructions"][policy]));
    }
    instructions
}
struct Run<'a> {
    p: &'a Prepared,
    dir: &'a Path,
    root: &'a Path,
    lease: &'a Lease,
    replay: Option<&'a Path>,
    native_output: bool,
    active_model: bool,
    cases: Vec<String>,
    request: Value,
    request_text: String,
    request_digest: String,
    state: Value,
    presets: HashMap<String, Value>,
    roles: HashMap<(String, String), Value>,
    observations: HashMap<String, Value>,
    completed: HashMap<String, Value>,
    recovering: HashSet<String>,
}
impl Run<'_> {
    fn check_stop(&self) -> Result<()> {
        if STOPPED.load(Ordering::Relaxed) {
            Err("This operation was aborted".into())
        } else {
            Ok(())
        }
    }
    fn instructions(&self, role: &str) -> String {
        model::role_instructions(
            &role_instructions(
                self.request["configuration"]["contextProtocol"].as_str(),
                self.request["configuration"]["fidelityPolicy"].as_str(),
                role,
            ),
            self.native_output,
        )
    }
    fn role_file(&self, id: &str, role: &str) -> PathBuf {
        self.dir
            .join("role-receipts")
            .join(format!("{id}-{role}.json"))
    }
    fn save(&self) -> Result<()> {
        // Terminal model recovery publishes only after validating every receipt and rechecking the build.
        if self.replay.is_none() && !self.active_model && self.state["status"] != "complete" {
            return Ok(());
        }
        self.lease.held().map_err(|e| e.to_string())?;
        durable(&self.dir.join("state.json"), &self.state)?;
        if self.recovering.is_empty() {
            let mut file = legacy::decisions(self.p, &self.cases, &self.completed, None);
            file["origin"] = if self.replay.is_none() {
                json!({"kind":"model","model":self.request["configuration"]["model"],"reviewer":"TheoremOS structured blind semantic reviewer v2","protocol":"Source-aware erased-statement observation; structured review; routed independent backtranslation and agreement."})
            } else {
                json!({"kind":"preset","reviewer":"TheoremOS structured blind semantic reviewer v2","protocol":"Offline preset integration, including observations and role outputs; no model accuracy measured."})
            };
            durable(&self.dir.join("decisions.json"), &file)?;
        }
        Ok(())
    }
    fn current(&self) -> Result<()> {
        self.lease.held().map_err(|e| e.to_string())?;
        if self.request_text
            != review_state::read_frozen(&self.dir.join("request.json"), 32_000_000)?
            || match self.replay {
                Some(file) => hash(io::text(file, 64 << 20)?),
                None => model::binding(&self.request["configuration"], self.root)?.0,
            } != self.request["executionBinding"]
            || formal_eval::read(&self.p.directory, self.root)?.digest != self.p.digest
        {
            return Err("formalization_review_request_changed".into());
        }
        Ok(())
    }
    fn visit(&mut self, id: &str) -> Result<()> {
        if self.replay.is_some() || self.active_model {
            self.current()?;
        }
        let file = self.dir.join("observations").join(format!("{id}.json"));
        if !file.try_exists().map_err(|e| e.to_string())? {
            if self.recovering.contains(id) {
                return Err(MISSING.into());
            }
            let observed = if self.active_model {
                self.observe(&self.p.inputs[id])?
            } else {
                self.presets
                    .get(id)
                    .cloned()
                    .ok_or("formalization_review_replay_observation_missing")?
            };
            formal_eval::frozen(&file, &canonical_json(&observed))?;
        }
        let raw = review_state::read_frozen(&file, 8_000_000)?;
        theoremos_library::formalization::with_archive_json(&raw, |observed| {
            self.recover_case(id, observed, hash(&raw))
        })
    }
    fn observe(&self, input: &Value) -> Result<Value> {
        let header = s(&input["header"]);
        let newline = if !header.is_empty() && !header.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let source = format!("{header}{newline}{}", s(&input["candidate"]));
        let env = &self.request["environment"];
        let request = json!({"schema":"theorem-os.formalization-request.v3",
            "environment":env["environment"],
            "contextProtocol":self.request["configuration"]["contextProtocol"]});
        let result = if env["compatibility"] == "matched" {
            let dir = self.dir.join("elaboration").join(uuid()?);
            let env = crate::formalize::resume::environment()?;
            model::runtime()?.block_on(model::lean_task(|cancel| {
                crate::formalize::compiler::compile(&dir, &source, &request, &env, None, cancel)
            }))
        } else {
            Err(format!(
                "Source and active environment are {}",
                s(&env["compatibility"])
            ))
        };
        self.check_stop()?;
        Ok(match result {
            Ok(compiled) => json!({"schema":"theorem-os.formalization-review-observation.v2",
                "caseId":input["caseId"],"inputDigest":digest(input),"environment":env,
                "sourceSha256":compiled["sourceSha256"],"status":"elaborated",
                "snapshot":compiled["snapshot"],"snapshotDigest":compiled["snapshotDigest"],"diagnostics":""}),
            Err(error) => json!({"schema":"theorem-os.formalization-review-observation.v2",
                "caseId":input["caseId"],"inputDigest":digest(input),"environment":env,
                "sourceSha256":hash(&source),"status":"unavailable","snapshot":null,"snapshotDigest":null,
                "diagnostics":error.chars().take(8_000).collect::<String>()}),
        })
    }
    fn recover_case(
        &mut self,
        id: &str,
        observed: Value,
        observation_sha256: String,
    ) -> Result<()> {
        let input = &self.p.inputs[id];
        observation::validate(
            input,
            &self.request["environment"],
            &observed,
            self.request["configuration"]["contextProtocol"].as_str(),
        )?;
        self.observations
            .insert(id.to_owned(), observed["status"].clone());
        let mut receipt = json!({"schema":"theorem-os.formalization-review-receipt.v2","caseId":id,"requestDigest":self.request_digest,
            "inputDigest":digest(input),"observationSha256":observation_sha256,"roles":{},"verdict":"unknown","reasons":["statement-observation-unavailable"],
            "resolution":"observation-unavailable","reviewAgreement":null});
        let policy = self.request["configuration"].get("fidelityPolicy").cloned();
        if policy.is_some() {
            receipt["fidelityChecks"] = json!({});
        }
        if observed["status"] == "elaborated" {
            let mut payload = json!({"schema":"theorem-os.formalization-review-input.v2","caseId":id,"role":"primary","baseInputDigest":digest(input),
                "original":input["original"],"header":input["header"],"candidate":input["candidate"],"observation":observed,"translation":null});
            if let Some(policy) = policy {
                payload["fidelityPolicy"] = policy;
            }
            let primary = self.stage("primary", &payload, &observed)?;
            let mut reasons = recheck_reasons(&payload, &primary);
            let mut established = if payload.get("fidelityPolicy").is_some() {
                self.fidelity(
                    "primary",
                    &payload,
                    &primary,
                    &mut receipt["fidelityChecks"],
                )?
            } else {
                true
            };
            if !established {
                reasons.push("fidelity-correspondence-not-established".into());
            }
            receipt["reasons"] = json!(reasons);
            receipt["verdict"] = primary["verdict"].clone();
            receipt["resolution"] = json!("primary");
            let mut roles = vec!["primary"];
            if !reasons.is_empty() {
                let mut snapshot = observed["snapshot"].clone();
                snapshot["snapshotDigest"] = observed["snapshotDigest"].clone();
                payload["translation"] = self.stage("backtranslate", &snapshot, &observed)?;
                payload["role"] = json!("recheck");
                let recheck = self.stage("recheck", &payload, &observed)?;
                if payload.get("fidelityPolicy").is_some() {
                    established &= self.fidelity(
                        "recheck",
                        &payload,
                        &recheck,
                        &mut receipt["fidelityChecks"],
                    )?;
                }
                let both = agreement(&[primary, recheck])?;
                receipt["verdict"] = both["verdict"].clone();
                receipt["resolution"] = both["resolution"].clone();
                receipt["reviewAgreement"] = json!({"sharedMismatches":both["sharedMismatches"],"aspectDisagreements":both["aspectDisagreements"]});
                roles.extend(["backtranslate", "recheck"]);
            }
            if !established && receipt["verdict"] == "approved" {
                receipt["verdict"] = json!("unknown");
                receipt["resolution"] = json!("fidelity-not-established");
            }
            for role in roles {
                receipt["roles"][role] = json!(hash(review_state::read_frozen(
                    &self.role_file(id, role),
                    8_000_000
                )?));
            }
        }
        let raw = canonical_json(&review_state::receipt(2, &receipt)?);
        let sha = hash(&raw);
        let file = self.dir.join("receipts").join(format!("{id}.json"));
        if file.try_exists().map_err(|e| e.to_string())? {
            if review_state::read_frozen(&file, 8_000_000)? != raw
                || self.state["receipts"].get(id).is_some_and(|v| v != &sha)
            {
                return Err(CHANGED.into());
            }
        } else {
            if self.recovering.contains(id) || self.state["receipts"].get(id).is_some() {
                return Err(MISSING.into());
            }
            formal_eval::frozen(&file, &raw)?;
        }
        self.state["receipts"][id] = json!(sha);
        self.completed.insert(id.to_owned(), receipt);
        self.recovering.remove(id);
        self.state["caseErrors"].as_object_mut().unwrap().remove(id);
        self.save()
    }
}

pub(super) fn run(
    f: &Flags,
    directory: &Path,
    root: &Path,
    dir: &Path,
    saved: Option<&Value>,
) -> Result<(Value, u8)> {
    let p = formal_eval::read(directory, root)?;
    if dir.starts_with(root)
        || root.starts_with(dir)
        || dir.starts_with(&p.directory)
        || p.directory.starts_with(dir)
    {
        return Err("formalization_review_directory_must_be_external".into());
    }
    let requested = f.get("environment").copied().unwrap_or("auto");
    let environment = environment(&p, requested)?;
    let production = f.get("execution") == Some(&"model");
    let active_model = production && model::active(f);
    if !matches!(requested, "auto" | "mathlib" | "standard" | "mathlib-4.8") {
        return Err("--environment is not supported by --protocol v2".into());
    }
    let replay = (!production)
        .then(|| io::resolve(Path::new(required(f, "replay")?)))
        .transpose()?;
    let mut roles = HashMap::new();
    let mut observations = HashMap::new();
    let default_context = json!("kernel-v3");
    let context = saved
        .and_then(|v| v["configuration"].get("contextProtocol"))
        .or_else(|| (production && saved.is_none()).then_some(&default_context));
    let protocol = context.and_then(Value::as_str);
    if context.is_some() && !matches!(protocol, Some("kernel-v1" | "kernel-v2" | "kernel-v3")) {
        return Err("formalization_review_request_changed".into());
    }
    let (mut config, binding, native_output) = if let Some(replay) = &replay {
        let raw = io::text(replay, 64 << 20)?;
        let preset = formal_eval::structured::replay(&decode(&raw)?)?;
        if preset["bundleDigest"] != p.digest {
            return Err("formalization_review_replay_bundle_mismatch".into());
        }
        for obs in preset["observations"].as_array().unwrap() {
            let id = s(&obs["caseId"]);
            let input = p
                .inputs
                .get(id)
                .ok_or("formalization_review_replay_case_invalid")?;
            if observations.insert(id.to_owned(), obs.clone()).is_some() {
                return Err("formalization_review_replay_case_invalid".into());
            }
            observation::validate(input, &environment, obs, protocol)?;
        }
        for role in preset["roles"].as_array().unwrap() {
            let id = s(&role["caseId"]);
            if !p.inputs.contains_key(id)
                || roles
                    .insert(
                        (id.to_owned(), s(&role["role"]).to_owned()),
                        role["output"].clone(),
                    )
                    .is_some()
            {
                return Err("formalization_review_replay_case_invalid".into());
            }
        }
        (
            json!({"execution":"replay","replayFile":replay,"environment":requested}),
            hash(&raw),
            false,
        )
    } else {
        let config = model::configuration(f, saved.unwrap_or(&Value::Null), requested)?;
        let (binding, native_output) = model::binding(&config, root)?;
        (
            config,
            binding,
            native_output && saved.is_none_or(|v| v["outputDelivery"] == "native-schema"),
        )
    };
    config["protocol"] = "v2".into();
    let adapter = if production {
        config["agentHarness"]["id"].as_str().unwrap_or("codex")
    } else {
        "saved-preset"
    }
    .to_owned();
    let mut cases = p.inputs.keys().cloned().collect::<Vec<_>>();
    cases.sort();
    let input_digests = cases
        .iter()
        .map(|id| json!({"caseId":id,"inputDigest":digest(&p.inputs[id])}))
        .collect::<Vec<_>>();
    let instructions = &CONTRACT["instructions"][protocol.unwrap_or("legacy")];
    let default_policy = json!("task-preserving-v2");
    let policy = saved
        .and_then(|v| v["configuration"].get("fidelityPolicy"))
        .or_else(|| (production && saved.is_none()).then_some(&default_policy));
    if policy.is_some_and(|p| {
        !matches!(
            p.as_str(),
            Some("task-preserving-v1" | "task-preserving-v2")
        )
    }) {
        return Err("formalization_review_request_changed".into());
    }
    let review = role_instructions(protocol, policy.and_then(Value::as_str), "review");
    let review_hash = hash(model::role_instructions(&review, native_output));
    let back_hash = hash(model::role_instructions(
        s(&instructions["backtranslate"]),
        native_output,
    ));
    let mut request = json!({"schema":"theorem-os.formalization-review-run.v2","protocol":PROTOCOL,"bundleDirectory":p.directory,"bundleDigest":p.digest,
        "configuration":config,"adapter":adapter,"executionBinding":binding,
        "environment":environment,"timeoutMs":0,"instructions":{"primary":review_hash,"recheck":review_hash,"backtranslate":back_hash},
        "inputDigests":input_digests,"recheckPolicy":"all-rejections-and-structural-or-evidence-risk-with-shared-mismatch-aspect"});
    if let Some(policy) = policy {
        request["configuration"]["fidelityPolicy"] = policy.clone();
    }
    if let Some(context) = context {
        request["configuration"]["contextProtocol"] = context.clone();
    }
    if let Some(previous) = saved {
        if let Some(delivery) = previous.get("outputDelivery") {
            request["outputDelivery"] = delivery.clone();
        }
    } else {
        request["outputDelivery"] = json!("native-schema");
    }
    let request_text = canonical_json(&request);
    let request_digest = hash(&request_text);
    let existed = dir.try_exists().map_err(|e| e.to_string())?;
    mkdir(dir)?;
    let lease = Lease::acquire(dir, "run.lock").map_err(|e| e.to_string())?;
    let _signals = Signals::watch();
    let file = dir.join("request.json");
    if file.try_exists().map_err(|e| e.to_string())? {
        if review_state::read_frozen(&file, 32_000_000)? != request_text {
            return Err("formalization_review_request_changed".into());
        }
    } else {
        model::start_request(
            dir,
            &file,
            &request_text,
            existed,
            !production || active_model,
        )?;
    }
    let state_file = dir.join("state.json");
    let prior = if state_file.try_exists().map_err(|e| e.to_string())? {
        read(&state_file, 64_000_000)?
    } else {
        json!({"schema":"theorem-os.formalization-review-state.v2","requestDigest":request_digest,"status":"running","attempts":[],"receipts":{},"caseErrors":{}})
    };
    let mut state = review_state::recover(2, &prior, &request_digest, &cases)?;
    for subdir in [
        "roles",
        "role-receipts",
        "observations",
        "receipts",
        "elaboration",
    ] {
        mkdir(&dir.join(subdir))?;
    }
    let mut recovering = HashSet::new();
    for entry in fs::read_dir(dir.join("receipts")).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let id = name
            .to_str()
            .and_then(|n| n.strip_suffix(".json"))
            .ok_or(CHANGED)?;
        let bytes = review_state::read_frozen(&entry.path(), 8_000_000)?;
        let receipt = review_state::receipt(2, &decode(&bytes)?)?;
        if !p.inputs.contains_key(id)
            || receipt["caseId"] != id
            || receipt["requestDigest"] != request_digest
            || state["receipts"]
                .get(id)
                .is_some_and(|v| v != &hash(&bytes))
        {
            return Err(CHANGED.into());
        }
        recovering.insert(id.to_owned());
    }
    if state["receipts"]
        .as_object()
        .unwrap()
        .keys()
        .any(|id| !recovering.contains(id))
    {
        return Err(MISSING.into());
    }
    if production && !active_model && recovering.len() != cases.len() {
        return Err(MISSING.into());
    }
    let mut visits = cases.clone();
    visits.sort_by_key(|id| !recovering.contains(id));
    state["status"] = json!("running");
    let mut run = Run {
        dir,
        root,
        replay: replay.as_deref(),
        native_output,
        active_model,
        lease: &lease,
        p: &p,
        cases,
        request,
        request_text,
        request_digest,
        state,
        presets: observations,
        roles,
        recovering,
        completed: HashMap::new(),
        observations: HashMap::new(),
    };
    run.save()?;
    for id in visits {
        if run.check_stop().is_err() {
            break;
        }
        if let Err(error) = run.visit(&id) {
            run.state["caseErrors"][&id] = json!(error);
            run.save()?;
            if run.recovering.contains(&id)
                || [
                    "request_changed",
                    "protocol_changed",
                    "thread_reused",
                    "isolation_invalid",
                    "evidence_not_frozen",
                    "receipt_changed",
                    "receipt_missing",
                    "observation_invalid",
                    "observation_identity_mismatch",
                ]
                .iter()
                .any(|suffix| error.contains(&format!("formalization_review_{suffix}")))
            {
                return Err(error);
            }
        }
    }
    run.current()?;
    let complete = run.cases.len() == run.completed.len();
    let (status, code) = if complete {
        ("complete", 0)
    } else if run.check_stop().is_err() {
        ("stopped", 130)
    } else {
        ("partial", 2)
    };
    run.state["status"] = json!(status);
    run.save()?;
    let report = json!({"schema":"theorem-os.formalization-review-run-result.v2","protocol":PROTOCOL,"status":status,"directory":dir,
        "bundleDigest":p.digest,"requestDigest":run.request_digest,"execution":run.request["configuration"]["execution"],"adapter":adapter,"modelInvoked":production && run.state["attempts"].as_array().unwrap().iter().any(|a| !s(&a["turnId"]).is_empty()),
        "interpretation":if production {"structured-semantic-review-against-supplied-labels"} else {"preset-session-integration-not-model-accuracy"},"environment":environment,"totalCases":run.cases.len(),
        "completedCases":run.completed.len(),"failedOrPendingCases":run.cases.len()-run.completed.len(),
        "unknownCases":run.cases.iter().filter(|id| run.completed.get(*id).is_none_or(|r|r["verdict"]=="unknown")).count(),
        "attempts":run.state["attempts"].as_array().unwrap().len(),"decisionsFile":dir.join("decisions.json"),"compilationObserved":false,
        "caseErrors":run.state["caseErrors"],"statementObservations":{"elaborated":run.observations.values().filter(|v|*v=="elaborated").count(),
        "unavailable":run.observations.values().filter(|v|*v=="unavailable").count(),"authority":if production {"host-erased-statement-lean"} else {"preset"}},
        "recheckedCases":run.completed.values().filter(|v|v["roles"].get("recheck").is_some()).count(),
        "disagreementCases":run.completed.values().filter(|v|v["resolution"]=="review-disagreement").count(),
        "aspectDisagreementCases":run.completed.values().filter(|v|v["reviewAgreement"]["aspectDisagreements"].as_array().is_some_and(|a| !a.is_empty())).count(),
        "timeoutMs":0});
    Ok((report, code))
}
