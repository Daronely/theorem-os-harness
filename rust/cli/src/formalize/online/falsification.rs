//! Advisory counterexamples against the compiled, proof-erased candidate.
use super::*;
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};
use theoremos_lean::worker;
use theoremos_library::first_proof::simple_name;

static CONTRACT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("falsification-role.json")).unwrap());
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}_']+").unwrap());
static SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}_'!?]%").unwrap());
const AXIOMS: &[&str] = &["propext", "Classical.choice", "Quot.sound"];
const SENTINEL: &str = "sentinel";
const RESULT_FILE: &str = "refutation-result.json";
const TERMINAL_FAILURES: &[&str] = &[
    "unauthorized",
    "badRequest",
    "misalignmentPolicyViolation",
    "cyberPolicy",
];

pub(super) fn terminal_failure(info: &Value) -> Option<&'static str> {
    let code = info.as_str().or_else(|| {
        let object = info.as_object().filter(|object| object.len() == 1)?;
        object.keys().next().map(String::as_str)
    })?;
    TERMINAL_FAILURES
        .iter()
        .copied()
        .find(|failure| *failure == code)
}

fn instructions(request: &Value, kind: &str, text: &mut String) {
    if request.get("falsification").is_some() {
        text.push('\n');
        text.push_str(CONTRACT[kind].as_str().unwrap());
    }
}

pub(super) fn author_instructions(request: &Value, text: &mut String) {
    instructions(request, "author", text)
}

pub(super) fn review_instructions(request: &Value, text: &mut String) {
    instructions(request, "review", text)
}

fn bounded(value: &Value, max: usize) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= max)
}

fn name(value: &Value) -> bool {
    bounded(value, 512).is_some_and(simple_name)
}

fn output(value: &Value, snapshot: &Value) -> Result<Value> {
    let shape = |value: &Value, count| value.as_object().is_some_and(|obj| obj.len() == count);
    if !shape(value, 3)
        || bounded(&value["summary"], 32_000).is_none()
        || !value["refutations"].as_array().is_some_and(|probes| {
            probes.len() <= 16
                && probes.iter().all(|probe| {
                    shape(probe, 4)
                        && name(&probe["target"])
                        && bounded(&probe["proof"], 16_000).is_some()
                        && bounded(&probe["explanation"], 32_000).is_some()
                        && probe["opens"]
                            .as_array()
                            .is_some_and(|opens| opens.len() <= 16 && opens.iter().all(name))
                })
        })
    {
        return Err("formalization_refutation_output_invalid".into());
    }
    if value["snapshotDigest"] != *snapshot {
        return Err("formalization_refutation_identity_mismatch".into());
    }
    Ok(value.clone())
}

fn proof_rejection(probe: &Value) -> Option<String> {
    let proof = probe["proof"].as_str().unwrap();
    if proof.len() > 16_000 {
        return Some("proof exceeds 16000 bytes".into());
    }
    let text = std::iter::once(proof)
        .chain(
            probe["opens"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str),
        )
        .collect::<Vec<_>>()
        .join("\n");
    if text
        .bytes()
        .any(|byte| matches!(byte, 0..=8 | 11 | 12 | 14..=31 | 127))
    {
        return Some("control character".into());
    }
    if text.contains('#') {
        return Some("the # character (write Finset.card s instead of #s)".into());
    }
    if SUFFIX.is_match(&text) {
        return Some("a %-suffixed term elaborator".into());
    }
    WORD.find_iter(&text)
        .find(|token| {
            matches!(
                token.as_str(),
                "sorry"
                    | "sorryAx"
                    | "admit"
                    | "native_decide"
                    | "axiom"
                    | "opaque"
                    | "unsafe"
                    | "implemented_by"
                    | "extern"
                    | "trustCompiler"
                    | "ofReduceBool"
                    | "ofReduceNat"
                    | "reduceBool"
                    | "reduceNat"
                    | "unsafeBaseIO"
                    | "unsafeIO"
                    | "unsafeEIO"
                    | "unsafeCast"
                    | "evalExpr"
                    | "evalTerm"
                    | "run_cmd"
                    | "run_elab"
                    | "run_meta"
                    | "run_tac"
                    | "by_elab"
                    | "elab"
                    | "elab_rules"
                    | "macro"
                    | "macro_rules"
                    | "syntax"
                    | "set_option"
                    | "initialize"
                    | "IO"
                    | "EIO"
                    | "BaseIO"
                    | "ST"
                    | "EST"
                    | "RealWorld"
                    | "Lean"
                    | "polyrith"
            ) || (!text[..token.start()].ends_with('.')
                && matches!(
                    token.as_str(),
                    "trace"
                        | "success_if_fail_with_msg"
                        | "pi_lower_bound"
                        | "pi_upper_bound"
                        | "lrat_proof"
                        | "from_lrat"
                ))
        })
        .map(|token| format!("forbidden token {}", token.as_str()))
}

fn result_file(nonce: &str, index: &str) -> String {
    format!(".lake/refutation-{nonce}-{index}.json")
}

fn query(nonce: &str, probes: &[Value]) -> String {
    let target = format!("TheoremOSRefutation.sentinel_{nonce}");
    let mut query = format!(
        "import Lean\nimport Formalization\nset_option autoImplicit false\n\n\
         theorem {target} : (1 : Nat) = 0 := by sorry\n\n"
    );
    query.push_str(include_str!("falsification.lean"));
    query.push('\n');
    let mut command = |target: &str, proof: &str, index: &str, opens: &Value| {
        if let Some(opens) = opens.as_array().filter(|items| !items.is_empty()) {
            let namespaces = opens.iter().filter_map(Value::as_str).collect::<Vec<_>>();
            query.push_str(&format!("open {} in\n", namespaces.join(" ")));
        }
        let label = format!("TheoremOSRefutation.r{nonce}_{index}");
        let args = [
            target,
            proof,
            &label,
            nonce,
            index,
            &result_file(nonce, index),
        ]
        .map(|arg| serde_json::to_string(arg).unwrap());
        query.push_str(&format!(
            "run_cmd TheoremOSRefutation.checkProbe {}\n\n",
            args.join(" ")
        ));
    };
    command(&target, "by decide", SENTINEL, &Value::Null);
    for (index, probe) in probes.iter().enumerate() {
        command(
            probe["target"].as_str().unwrap(),
            probe["proof"].as_str().unwrap(),
            &index.to_string(),
            &probe["opens"],
        );
    }
    query
}

fn axioms(project: &Path, nonce: &str, index: &str) -> Result<Option<Vec<String>>> {
    let file = project.join(result_file(nonce, index));
    io::canonical(&file)?;
    if !file.try_exists().map_err(|err| err.to_string())? {
        return Ok(None);
    }
    let value: Value =
        serde_json::from_str(&io::text(&file, 1_000_000)?).map_err(|_| "result file invalid")?;
    if value["nonce"] != nonce || value["index"] != index {
        return Err("result file invalid".into());
    }
    value["axioms"]
        .as_array()
        .filter(|items| items.len() <= 4096)
        .and_then(|items| {
            items
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .map(Some)
        .ok_or_else(|| "result file invalid".into())
}

impl Job<'_> {
    pub(super) async fn refute(
        &mut self,
        round: &Path,
        evidence: &Value,
        config: &Value,
    ) -> Result<()> {
        let Some(policy) = self.request.get("falsification") else {
            return Ok(());
        };
        let seconds = policy["maxSeconds"].as_u64().unwrap();
        let result = self
            .refutation_result(round, evidence, config, seconds)
            .await;
        self.check_running()?;
        let probes = match result {
            Ok(probes) => probes,
            Err(error) => {
                if self.budget().get("reason").is_some()
                    || [
                        "formalization_sandbox",
                        "formalization_checkpoint",
                        "formalization_library",
                        "formalization_profile",
                        "math_model_api_key_missing",
                        "math_codex_transport_closed",
                        "math_codex_rpc_failed",
                        "math_codex_session_binding_mismatch",
                    ]
                    .iter()
                    .any(|kind| error.contains(kind))
                    || error
                        .strip_prefix("formalization_role_incomplete:failed:")
                        .is_some_and(|code| TERMINAL_FAILURES.contains(&code))
                {
                    return Err(error);
                }
                replay::durable(
                    &round.join(format!("refutation-failure-{}.json", id()?)),
                    &json!({"error": error.chars().take(16_000).collect::<String>()}),
                )?;
                return Ok(());
            }
        };
        if !probes.is_empty() {
            let source = json!(hash(evidence["candidate"]["source"].as_str().unwrap()));
            let mut rejected = self.state["rejectedCandidates"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if !rejected.contains(&source) {
                rejected.push(source);
            }
            self.state["rejectedCandidates"] = rejected.into();
            let names = probes
                .iter()
                .filter_map(|p| p["target"].as_str())
                .collect::<Vec<_>>();
            let counterexamples = probes
                .iter()
                .map(|p| {
                    format!(
                        "{}: {}\nLean proof: {}",
                        p["target"].as_str().unwrap(),
                        p["explanation"].as_str().unwrap(),
                        p["proof"].as_str().unwrap()
                    )
                })
                .collect::<Vec<_>>();
            return Err(format!(
                "formalization_refuted: Lean proved the negation of {}.\n{}",
                names.join(", "),
                counterexamples.join("\n"),
            ));
        }
        Ok(())
    }

    async fn refutation_result(
        &mut self,
        round: &Path,
        evidence: &Value,
        config: &Value,
        seconds: u64,
    ) -> Result<Vec<Value>> {
        let snapshot = &evidence["snapshot"];
        let snapshot_digest = &evidence["snapshotDigest"];
        let env =
            lean_task::current_environment(snapshot["environment"].as_str().unwrap()).unwrap();
        let input = json!({
            "schema": "theorem-os.formalization-refutation-input.v1",
            "protocol": "lean-refutation-v1",
            "snapshotDigest": snapshot_digest,
            "source": snapshot["source"],
            "sourceSha256": snapshot["sourceSha256"],
            "environment": snapshot["environment"],
            "toolchain": env["toolchain"],
            "targets": snapshot["targets"].as_array().unwrap().iter().map(|target| {
                json!({"name":target["name"], "type":target["context"]["type"]})
            }).collect::<Vec<_>>(),
            "universeInstantiation": "every universe parameter of a target is instantiated at 0"
        });
        let mut instructions = CONTRACT["role"].as_str().unwrap().to_owned();
        if native_output(&self.request, config) {
            instructions = instructions.replace(
                "Write exactly one strict JSON object to OUTPUT.json",
                "Return exactly one strict JSON object with the supplied native schema",
            );
        }
        let result_file = round.join(RESULT_FILE);
        let (response, _) = self
            .dispatch(
                round,
                RoleSpec {
                    role: "refute",
                    slot: "refute",
                    config,
                    reviewer: None,
                    schema: &CONTRACT["schema"],
                    instructions: &instructions,
                    input: &input,
                    input_digest: digest(&input),
                    require_cached: result_file.try_exists().map_err(|e| e.to_string())?,
                },
                |value| output(value, snapshot_digest),
            )
            .await?;
        let names = input["targets"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["name"].as_str())
            .collect::<HashSet<_>>();
        let mut seen = HashSet::new();
        let mut probes = Vec::new();
        let mut rejected = Vec::new();
        for probe in response["refutations"].as_array().unwrap() {
            let target = probe["target"].as_str().unwrap();
            let first = seen.insert(target);
            let reason = if !names.contains(target) {
                Some("unknown target".into())
            } else if !first {
                Some("duplicate target".into())
            } else {
                proof_rejection(probe)
            };
            if let Some(reason) = reason {
                let mut record = probe.clone();
                record["reason"] = reason.into();
                rejected.push(record);
            } else {
                probes.push(probe.clone());
            }
        }
        let result = if probes.is_empty() {
            json!({"status":"no-probes","rejected":rejected})
        } else {
            // Restore the role output against its frozen receipt and rerun Lean in a fresh
            // project. The prior summary by itself cannot reject a candidate after a restart.
            self.check_probes(round, evidence, probes, rejected, seconds)
                .await?
        };
        replay::durable(&result_file, &result)?;
        Ok(result["probes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|probe| probe["status"] == "refuted")
            .cloned()
            .collect())
    }

    async fn check_probes(
        &self,
        round: &Path,
        evidence: &Value,
        mut probes: Vec<Value>,
        rejected: Vec<Value>,
        seconds: u64,
    ) -> Result<Value> {
        let deadline = self
            .deadline
            .into_iter()
            .chain(after(Instant::now(), seconds, Duration::ZERO))
            .min();
        let nonce = id()?.replace('-', "");
        let directory = round.join(format!("refutation-{nonce}"));
        let source = evidence["snapshot"]["source"].as_str().unwrap();
        let name = self.request["environment"].as_str().unwrap();
        let project = compiler::project(&directory, name)?;
        let pack = library::select(&self.request, &[source])?;
        library::install(&project, pack.as_ref())?;
        frozen(&project.join("Formalization.lean"), source)?;
        let query_file = "FormalizationRefutation.lean";
        frozen(&project.join(query_file), &query(&nonce, &probes))?;
        let stage = "formalization_refutation";
        let (runtime, _mount) = compiler::prepare_runtime(
            &directory,
            &project,
            name,
            &self.env,
            deadline,
            self.cancel.clone(),
            stage,
        )
        .await?;
        let diagnostics = worker::files_with_output_limit(
            &project,
            &[query_file.into()],
            runtime,
            compiler::time_left(deadline, stage)?,
            self.cancel.clone(),
            |_| {},
            200_000,
        )
        .await?;
        self.check_running()?;
        replay::frozen_json(&directory.join("diagnostics.json"), &diagnostics)?;
        let sentinel = axioms(&project, &nonce, SENTINEL);
        let timed_out = diagnostics["timedOut"] == true;
        let status =
            match sentinel {
                Ok(Some(axioms)) if axioms.is_empty() => "checked",
                Ok(None) if timed_out => "unavailable",
                _ => return Err(
                    "formalization_refutation_harness_failed: sentinel probe missing or invalid"
                        .into(),
                ),
            };
        for (index, probe) in probes.iter_mut().enumerate() {
            let result = if status == "unavailable" {
                Ok(None)
            } else {
                axioms(&project, &nonce, &index.to_string())
            };
            probe["status"] = "not-refuted".into();
            match result {
                Ok(Some(axioms)) => {
                    let outside = axioms
                        .iter()
                        .map(String::as_str)
                        .filter(|key| !AXIOMS.contains(key))
                        .collect::<Vec<_>>();
                    if outside.is_empty() {
                        probe["status"] = "refuted".into();
                    } else {
                        probe["reason"] =
                            format!("axioms outside the allowlist: {}", outside.join(", ")).into();
                    }
                    probe["axioms"] = json!(axioms);
                }
                Ok(None) => {
                    probe["reason"] = if status == "unavailable" {
                        "timed out"
                    } else {
                        "no result: the proof did not elaborate"
                    }
                    .into()
                }
                Err(error) => probe["reason"] = error.into(),
            }
        }
        let mut result = json!({"status":status, "timedOut":timed_out, "probes":probes});
        let mut check = result.clone();
        check["schema"] = "theorem-os.formalization-refutation-check.v1".into();
        check["sourceSha256"] = hash(source).into();
        replay::frozen_json(&directory.join("refutation.json"), &check)?;
        result["rejected"] = rejected.into();
        Ok(result)
    }
}
