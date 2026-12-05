//! Plan, backtranslate and verify each reviewer slot against the compiled statement.
use super::*;
use std::{collections::HashSet, sync::LazyLock};
use theoremos_library::{
    formal_eval::structured::{self, output},
    formalization::reference,
};

static REVIEW: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../formal_eval/review/structured.json")).unwrap()
});

fn deliver(instructions: &str, native: bool) -> String {
    let submission = if native {
        "Return one JSON object with the native structured response schema supplied by the host."
    } else {
        "Write one JSON object atomically to OUTPUT.json by renaming OUTPUT.json.tmp in this directory."
    };
    format!(
        "{instructions}\nRead INPUT.json and OUTPUT.schema.json in this workspace. {submission} Keep the frozen role files unchanged and stop after submission."
    )
}

pub(super) fn generation_instructions(native: bool) -> String {
    deliver(
        "Translate the original mathematical task into a complete Lean 4 file with the targets and definitions in INPUT.json.plan. Preserve its domains, quantifiers and hypotheses. Every theorem body must be := by sorry. Quote exact original source spans in coverage and map them to the correct target names. Use ordinary Lean imports, scopes, defs, abbrevs, named instances and theorem or lemma declarations. Keep statement types and definitions free of placeholders. Use the previous candidate and compiler or review feedback when supplied.",
        native,
    )
}

impl Job<'_> {
    pub(super) async fn plan(
        &mut self,
        round: &Path,
        workflow: &Value,
        base: &Value,
    ) -> Result<(Value, Value)> {
        let accepted = self.state["activeRound"].get("planning").cloned();
        let mut input = base.clone();
        input
            .as_object_mut()
            .unwrap()
            .shift_remove("previousCandidate");
        let mut number = 1;
        if let Some(prior) = &accepted {
            number = prior["round"].as_u64().unwrap();
            if let Some(feedback) = prior.get("feedback") {
                input["feedback"] = feedback.clone();
            } else {
                input.as_object_mut().unwrap().shift_remove("feedback");
            }
        }
        let limit = workflow["maxPlanningRounds"].as_u64().unwrap();
        let native = native_output(&self.request, &workflow["planner"]);
        let mut instructions = deliver(
            "Plan a faithful Lean formalization of the complete original mathematical task in INPUT.json. Record the actual objects, domains, conventions, assumptions, conclusions and dependencies. Classify an open yes/no question as decision, and an object deliverable without a full theorem obligation as construction. Classify an explicitly stated proposition, including an existence theorem, as prove. Reuse exact original excerpts with UTF-16 offsets and unique IDs. Separate existing library definitions and new local definitions. Record any unresolved item explicitly. Use the previous planning feedback if supplied. Do not write Lean code or proofs.",
            native,
        );
        compatibility::instruction(&self.request, &mut instructions);
        library::instruction(&self.request, &mut instructions);
        falsification::author_instructions(&self.request, &mut instructions);
        let statement = self.request["statement"].as_str().unwrap();
        if statement.len() <= 4_000 {
            let span = json!({"id":"source","start":0,"end":statement.encode_utf16().count(),"text":statement});
            instructions.push_str("\nYou may reuse this exact source span across records: ");
            instructions.push_str(&canonical_json(&span));
        }
        loop {
            input["planningRound"] = number.into();
            let result = self
                .dispatch(
                    round,
                    RoleSpec {
                        role: "plan",
                        slot: &format!("plan-{number}"),
                        config: &workflow["planner"],
                        reviewer: None,
                        schema: &replay::CONTRACTS["plan"]["outputSchema"],
                        instructions: &instructions,
                        input: &input,
                        input_digest: digest(&input),
                        require_cached: accepted.is_some(),
                    },
                    formalization::parse_plan,
                )
                .await;
            let (plan, index) = match result {
                Ok((plan, index)) => (plan, index),
                Err(error) if error.starts_with("formalization_role_output_invalid:plan:") => {
                    self.plan_feedback(round, &mut input, number, limit, &error)?;
                    number += 1;
                    continue;
                }
                Err(error) => return Err(error),
            };
            if let Err(error) = formalization::check_plan(&self.request, &plan) {
                if matches!(plan["taskKind"].as_str(), Some("decision" | "construction")) {
                    self.state["unsupportedTaskKind"] = plan["taskKind"].clone();
                    self.save()?;
                    return Err(error);
                }
                if accepted.is_some() {
                    return Err(format!("formalization_checkpoint_changed:plan: {error}"));
                }
                self.plan_feedback(round, &mut input, number, limit, &error)?;
                number += 1;
                continue;
            }
            let mut active = project(&input, &["feedback"]);
            active["round"] = number.into();
            self.state["activeRound"]["planning"] = active;
            self.save()?;
            let receipt = self.receipt(index, &plan);
            return Ok((
                json!({"input":input,"digest":digest(&plan),"output":plan}),
                receipt,
            ));
        }
    }

    fn plan_feedback(
        &self,
        round: &Path,
        input: &mut Value,
        number: u64,
        limit: u64,
        error: &str,
    ) -> Result<()> {
        let feedback = error.chars().take(4000).collect::<String>();
        replay::durable(
            &round.join(format!("plan-failure-{number}.json")),
            &json!({"error":feedback}),
        )?;
        if limit > 0 && number >= limit {
            return Err(format!("formalization_planning_exhausted: {feedback}"));
        }
        input["feedback"] = feedback.into();
        Ok(())
    }

    pub(super) async fn review(
        &mut self,
        round: &Path,
        workflow: &Value,
        plan: &Value,
        evidence: &mut Value,
        receipts: &mut Vec<Value>,
    ) -> Result<()> {
        self.refute(round, evidence, &workflow["backtranslator"])
            .await?;
        let contract =
            &REVIEW["instructions"][self.request["contextProtocol"].as_str().unwrap_or("legacy")];
        let mut translation_input = evidence["snapshot"].clone();
        translation_input["snapshotDigest"] = evidence["snapshotDigest"].clone();
        let backtranslate = deliver(
            contract["backtranslate"].as_str().unwrap(),
            native_output(&self.request, &workflow["backtranslator"]),
        );
        let observation = project(evidence, &["snapshot", "snapshotDigest"]);
        let (translation, index) = self
            .dispatch(
                round,
                RoleSpec {
                    role: "backtranslate",
                    slot: "backtranslate",
                    config: &workflow["backtranslator"],
                    reviewer: None,
                    schema: &REVIEW["translation"],
                    instructions: &backtranslate,
                    input: &translation_input,
                    input_digest: evidence["snapshotDigest"].as_str().unwrap().into(),
                    require_cached: false,
                },
                |value| output::translation(&observation, value),
            )
            .await?;
        receipts.push(self.receipt(index, &translation));
        evidence["translationDigest"] = digest(&translation).into();
        evidence["translation"] = translation;
        let base = contract["review"].as_str().unwrap();
        let policy = self.request["fidelityPolicy"]
            .as_str()
            .map(ToOwned::to_owned);
        let review_instructions = if let Some(policy) = policy.as_deref() {
            format!(
                "{base}\n{}",
                REVIEW["fidelityInstructions"][policy].as_str().unwrap()
            )
        } else {
            base.to_owned()
        };
        let reviewers = workflow["reviewers"].as_array().unwrap();
        let request = self.request.clone();
        let evidence_input = &*evidence;
        let compared = {
            let job = std::cell::RefCell::new(&mut *self);
            let run = |reviewer: Value| {
                let job = &job;
                let request = &request;
                let review_instructions = &review_instructions;
                let policy = &policy;
                async move {
                    let evidence = evidence_input;
                    let mut instructions =
                        deliver(review_instructions, native_output(request, &reviewer));
                    falsification::review_instructions(request, &mut instructions);
                    let id = &reviewer["id"];
                    let slot = format!("compare-{}", id.as_str().unwrap());
                    let input = formalization::review_input(evidence, Some((&plan["digest"], id)))?;
                    let input_digest = digest(&input);
                    let mut schema = REVIEW[if policy.is_some() {
                        "fidelityReview"
                    } else {
                        "review"
                    }]
                    .clone();
                    schema["properties"]["caseId"]["const"] = input["caseId"].clone();
                    schema["properties"]["inputDigest"]["const"] = input_digest.clone().into();
                    let (review, index) = Self::dispatch_role(
                        job,
                        round,
                        RoleSpec {
                            role: "compare",
                            slot: &slot,
                            config: &reviewer,
                            reviewer: Some(id),
                            schema: &schema,
                            instructions: &instructions,
                            input: &input,
                            input_digest,
                            require_cached: false,
                        },
                        |value| output::review(&input, value),
                    )
                    .await?;
                    Ok::<_, String>((review, index, input))
                }
            };
            // Join both roles before updating the candidate or starting a new round.
            // Only Web roles share a provider budget across simultaneous sessions.
            if workflow["reviewScheduling"] == "parallel" && job.borrow().web.is_some() {
                futures_util::future::join_all(reviewers.iter().cloned().map(run))
                    .await
                    .into_iter()
                    .collect::<Result<Vec<_>>>()?
            } else {
                let mut compared = Vec::new();
                for reviewer in reviewers {
                    compared.push(run(reviewer.clone()).await?);
                }
                compared
            }
        };
        let mut reviews = Vec::new();
        for ((review, index, input), reviewer) in compared.into_iter().zip(reviewers) {
            let id = &reviewer["id"];
            receipts.push(self.receipt(index, &review));
            let mut record = json!({"review":review,"reviewerId":id});
            if policy.is_some() && review["verdict"] == "approved" {
                record["correspondence"] = self
                    .compare(
                        &round.join(format!("fidelity-{}", id.as_str().unwrap())),
                        &input,
                        &review,
                    )
                    .await?;
            }
            reviews.push(record);
        }
        let panel = reviews
            .iter()
            .map(|record| record["review"].clone())
            .collect::<Vec<_>>();
        let decision = structured::agreement(&panel)?;
        let approved = panel.iter().all(|review| review["verdict"] == "approved");
        replay::durable(
            &round.join("reviews.json"),
            &json!({"policy":"all-approve","agreement":if approved {"unanimous-approval"} else {"no-approval"},
                "protocol":"structured-semantic-blind-review-v2-evidence-v1","decision":decision,"reviews":reviews}),
        )?;
        if !approved {
            if decision["verdict"] == "changes_requested" {
                let mut rejected = self.state["rejectedCandidates"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let source = json!(hash(evidence["candidate"]["source"].as_str().unwrap()));
                if !rejected.contains(&source) {
                    rejected.push(source);
                }
                self.state["rejectedCandidates"] = rejected.into();
                return Err(replay::roles::rejection(&reviews));
            }
            return Err(format!(
                "formalization_semantic_unknown: {}",
                replay::roles::rejection(&reviews)
            ));
        }
        if let Some(record) = reviews.iter().find(|record| {
            record.get("correspondence").is_some()
                && record["correspondence"]["status"] != "established"
        }) {
            let correspondence = &record["correspondence"];
            if correspondence["check"] == "unavailable" {
                return Err(format!(
                    "formalization_fidelity_unavailable: {}",
                    correspondence["reason"]
                        .as_str()
                        .unwrap_or("Lean check unavailable")
                ));
            }
            return Err("formalization_semantic_changes_requested: Lean did not establish source-contract correspondence.".into());
        }
        let distinct = run::configurations(&self.request)
            .into_iter()
            .map(run::config_digest)
            .collect::<HashSet<_>>()
            .len();
        evidence["review"] = panel[0].clone();
        evidence["workflow"] = json!({"schema":"theorem-os.formalization-workflow-evidence.v3",
            "plan":plan,"reviews":reviews,"reviewAgreement":"unanimous","distinctModelConfigurations":distinct,
            "profileDigest":self.state["profileDigest"],"selectionPolicy":"first-unanimously-approved"});
        if let Some(config) = workflow.get("reference") {
            let reference = self.check_reference(round, config, evidence).await?;
            evidence["workflow"]["reference"] = reference;
        }
        Ok(())
    }

    async fn check_reference(
        &self,
        round: &Path,
        config: &Value,
        evidence: &Value,
    ) -> Result<Value> {
        let target_names = |items: &Value, key: &str| {
            items
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item[key].as_str().unwrap().to_owned())
                .collect::<HashSet<_>>()
        };
        if target_names(&config["pairs"], "candidateTarget")
            != target_names(&evidence["targets"], "name")
        {
            return Err("formalization_reference_target_mapping_invalid".into());
        }
        let input = json!({
            "candidateSource":evidence["candidate"]["source"],
            "referenceSource":config["source"],
            "environment":self.request["environment"],
            "pairs":config["pairs"],
        });
        let deadline = after(
            Instant::now(),
            config["maxSeconds"].as_u64().unwrap(),
            Duration::ZERO,
        );
        let result = self
            .comparison(
                &round.join("reference"),
                &input,
                self.deadline.into_iter().chain(deadline).min(),
                "formalization_reference_timeout",
            )
            .await?;
        if result["status"] != "established" {
            return Err("formalization_reference_not_established".into());
        }
        Ok(result)
    }

    async fn compare(&self, directory: &Path, input: &Value, review: &Value) -> Result<Value> {
        let contract = &review["fidelity"]["sourceContract"];
        let snapshot = &input["observation"]["snapshot"];
        let request = json!({"candidateSource":snapshot["source"],"referenceSource":contract["source"],
            "environment":snapshot["environment"],"pairs":contract["pairs"],
            "purpose":if review["fidelity"]["policy"]=="task-preserving-v2" {"task-fidelity-v2"} else {"task-fidelity-v1"}});
        self.comparison(
            directory,
            &request,
            self.timeout("maxCompileSeconds"),
            "formalization_fidelity_comparison_timeout",
        )
        .await
    }

    async fn comparison(
        &self,
        directory: &Path,
        input: &Value,
        deadline: Option<Instant>,
        timeout_error: &str,
    ) -> Result<Value> {
        self.check_running()?;
        io::canonical(directory)?;
        let mut input = input.clone();
        if let Some(pack) = library::select(
            &self.request,
            &[
                input["candidateSource"].as_str().unwrap(),
                input["referenceSource"].as_str().unwrap(),
            ],
        )? {
            input["libraryPack"] = pack;
        }
        let environment = self.request["environmentDigest"].as_str();
        let file = directory.join("comparison.json");
        if file.try_exists().map_err(|e| e.to_string())? {
            let saved = inspect_json(&file, 16_000_000)?;
            reference::validate(&input, &saved, environment)?;
            return Ok(saved);
        }
        if !directory.try_exists().map_err(|e| e.to_string())? {
            replay::mkdir(directory)?;
        }
        let attempt = directory.join(format!("attempt-{}", id()?));
        let comparison =
            reference::compare(&attempt, &input, self.env.clone(), self.cancel.clone());
        let result = if let Some(deadline) = deadline {
            tokio::time::timeout_at(deadline.into(), comparison)
                .await
                .map_err(|_| timeout_error)??
        } else {
            comparison.await?
        };
        self.check_running()?;
        reference::validate(&input, &result, environment)?;
        frozen(&file, &canonical_json(&result))?;
        Ok(result)
    }
}
