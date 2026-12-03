//! Create or reopen a frozen role workspace. Each offline role gets its own thread and turn.
use super::*;
use theoremos_library::formal_eval::structured::output;

impl Run<'_> {
    pub(super) fn stage(
        &mut self,
        role: &str,
        payload: &Value,
        observation: &Value,
    ) -> Result<Value> {
        if self.replay.is_some() {
            self.current()?;
        }
        let id = s(&observation["caseId"]);
        let back = role == "backtranslate";
        let instructions = self.instructions(if back { "backtranslate" } else { "review" });
        let mut schema = CONTRACT[if back {
            "translation"
        } else if payload.get("fidelityPolicy").is_some() {
            "fidelityReview"
        } else {
            "review"
        }]
        .clone();
        let input_digest = digest(payload);
        if back {
            schema["properties"]["snapshotDigest"] = json!({"const":observation["snapshotDigest"]});
        } else {
            schema["properties"]["caseId"] = json!({"const":id});
            schema["properties"]["inputDigest"] = json!({"const":input_digest});
        }
        let file = self.role_file(id, role);
        let validate = |v: &Value| {
            if back {
                output::translation(observation, v)
            } else {
                output::review(payload, v)
            }
        };
        if file.try_exists().map_err(|e| e.to_string())? {
            let binding = json!({"caseId":id,"role":role,"requestDigest":self.request_digest});
            let saved =
                review_state::recover_role(self.dir, &binding, payload, &instructions, &schema)?;
            let value = validate(&saved["output"])?;
            if digest(&value) != saved["outputDigest"] {
                return Err(CHANGED.into());
            }
            let attempt = &saved["attempt"];
            if self.replay.is_none() {
                let env = current_environment(s(&self.request["environment"]["environment"]))
                    .ok_or("lean_task_environment_unavailable")?;
                model::check_sandbox(
                    attempt,
                    env,
                    canonical_json(payload) + "\n",
                    instructions,
                    canonical_json(&schema) + "\n",
                )?;
            }
            review_state::attach_thread(
                &self.state["attempts"],
                s(&attempt["id"]),
                s(&attempt["threadId"]),
            )?;
            let attempts = self.state["attempts"].as_array_mut().unwrap();
            if let Some(old) = attempts.iter_mut().find(|a| a["id"] == attempt["id"]) {
                old.as_object_mut()
                    .unwrap()
                    .extend(attempt.as_object().unwrap().clone());
            } else {
                attempts.push(attempt.clone());
            }
            return Ok(value);
        }
        if self.recovering.contains(id) {
            return Err(MISSING.into());
        }
        self.check_stop()?;
        let attempt_id = uuid()?;
        let relative = format!("roles/{attempt_id}");
        let workspace = self.dir.join(&relative);
        let input_text = canonical_json(payload) + "\n";
        let schema_text = canonical_json(&schema) + "\n";
        let check_workspace = || {
            formal_eval::role_workspace::check(
                &workspace,
                &input_text,
                &instructions,
                &schema_text,
                8_000_000,
            )
        };
        formal_eval::role_workspace::prepare(&workspace, &input_text, &instructions, &schema_text)?;
        let attempts = self.state["attempts"].as_array_mut().unwrap();
        let index = attempts.len();
        attempts.push(json!({"id":attempt_id,"caseId":id,"role":role,"workspace":relative,"inputDigest":input_digest,"status":"opening","usage":{},"usageIncomplete":false,"turns":[],"outputFeedback":[]}));
        self.save()?;
        let result = (|| {
            let thread = format!("preset-{attempt_id}");
            review_state::attach_thread(&self.state["attempts"], &attempt_id, &thread)?;
            self.state["attempts"][index]["threadId"] = json!(thread);
            self.check_stop()?;
            self.state["attempts"][index]["status"] = json!("running");
            self.save()?;
            self.current()?;
            check_workspace()?;
            let turn_id = format!("preset-turn-{attempt_id}");
            let message = if self.request["configuration"]
                .get("fidelityPolicy")
                .is_some()
            {
                "Follow the complete role protocol in the developer instructions. Read INPUT.json and OUTPUT.schema.json, submit the exact role output atomically, then stop. ROLE.md is the same protocol and need not be reread."
            } else {
                "Read INPUT.json, ROLE.md and OUTPUT.schema.json. Submit the exact role output atomically."
            };
            self.state["attempts"][index]["turns"] = json!([{"messageId":uuid()?,"messageSha256":hash(message),"usage":{},"usageIncomplete":false}]);
            self.save()?;
            self.state["attempts"][index]["turnId"] = json!(turn_id);
            self.state["attempts"][index]["turns"][0]["turnId"] = json!(turn_id);
            self.save()?;
            let output_file = workspace.join("OUTPUT.json");
            if let Some(output) = self.roles.get(&(id.to_owned(), role.to_owned())) {
                formal_eval::frozen(&output_file, &(canonical_json(output) + "\n"))?;
            }
            self.state["attempts"][index]["sessionStatus"] = json!("completed");
            self.state["attempts"][index]["turns"][0]["sessionStatus"] = json!("completed");
            self.save()?;
            self.check_stop()?;
            self.current()?;
            check_workspace()?;
            if !output_file.try_exists().map_err(|e| e.to_string())? {
                return Err(format!(
                    "ENOENT: no such file or directory, open '{}'",
                    output_file.display()
                ));
            }
            let bytes = review_state::read_frozen(&output_file, 2_000_000)?;
            let value = validate(&decode(&bytes)?)?;
            let attempt = &mut self.state["attempts"][index];
            review_state::completed_attempt(self.dir, attempt)?;
            attempt["status"] = json!("completed");
            let receipt = json!({"schema":"theorem-os.formalization-review-role-receipt.v2","caseId":id,"role":role,"requestDigest":self.request_digest,"inputDigest":input_digest,"outputDigest":digest(&value),"outputFileSha256":hash(&bytes),"attempt":attempt});
            formal_eval::frozen(&file, &canonical_json(&receipt))?;
            self.save()?;
            Ok(value)
        })();
        if let Err(error) = &result {
            self.current()?;
            self.state["attempts"][index]["status"] = json!(if STOPPED.load(Ordering::Relaxed) {
                "interrupted"
            } else {
                "failed"
            });
            self.state["attempts"][index]["error"] = json!(error);
            self.save()?;
        }
        result
    }
}
