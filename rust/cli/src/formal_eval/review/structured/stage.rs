//! Create or reopen a frozen role workspace. Each role runs in an independent thread.
use super::*;
use crate::role_host::{RoleInput, RoleSession, cli_harness};
use theoremos_library::formal_eval::structured::output;
use tokio::sync::watch;

enum Session<'a> {
    Codex(Box<RoleSession>),
    Cli(Box<cli_harness::Session<'a>>),
}

impl<'a> Session<'a> {
    async fn open(input: RoleInput<'a>) -> Result<Self> {
        if cli_harness::selected(input.role) {
            return Ok(Self::Cli(Box::new(
                cli_harness::Session::open(input, None).await?,
            )));
        }
        Ok(Self::Codex(Box::new(RoleSession::open(input).await?)))
    }

    fn thread_id(&self) -> Option<&str> {
        match self {
            Self::Cli(session) => session.thread_id(),
            Self::Codex(session) => Some(session.thread_id()),
        }
    }

    async fn turn(
        &mut self,
        message: &str,
        schema: Option<&Value>,
        deadline: tokio::time::Instant,
        mut cancel: watch::Receiver<bool>,
        observe: impl FnMut(&str, &Value) -> Result<()>,
    ) -> Result<crate::role_host::RoleResult> {
        match self {
            Self::Cli(session) => session.turn(message, deadline, cancel, observe).await,
            Self::Codex(session) => tokio::select! {
                biased;
                _ = cancel.wait_for(|stop| *stop) => Err("This operation was aborted".into()),
                result = session.turn(message, schema, deadline, observe) => result,
            },
        }
    }

    fn stop(&mut self) -> Result<()> {
        if let Self::Codex(session) = self {
            session.stop()?;
        }
        Ok(())
    }
}

struct RoleWorkspace<'a> {
    directory: &'a Path,
    input: &'a str,
    instructions: &'a str,
    schema: &'a Value,
    schema_text: &'a str,
}

impl RoleWorkspace<'_> {
    fn check(&self) -> Result<()> {
        formal_eval::role_workspace::check(
            self.directory,
            self.input,
            self.instructions,
            self.schema_text,
            8_000_000,
        )
    }
}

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
                    &self.request["configuration"],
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
        let workspace = RoleWorkspace {
            directory: &workspace,
            input: &input_text,
            instructions: &instructions,
            schema: &schema,
            schema_text: &schema_text,
        };
        formal_eval::role_workspace::prepare(
            workspace.directory,
            &input_text,
            &instructions,
            &schema_text,
        )?;
        let attempts = self.state["attempts"].as_array_mut().unwrap();
        let index = attempts.len();
        attempts.push(json!({"id":attempt_id,"caseId":id,"role":role,"workspace":relative,"inputDigest":input_digest,"status":"opening","usage":{},"usageIncomplete":false,"turns":[],"outputFeedback":[]}));
        self.save()?;
        let result = (|| {
            let message = if self.request["configuration"]
                .get("fidelityPolicy")
                .is_some()
            {
                "Follow the complete role protocol in the developer instructions. Read INPUT.json and OUTPUT.schema.json, submit the exact role output atomically, then stop. ROLE.md is the same protocol and need not be reread."
            } else {
                "Read INPUT.json, ROLE.md and OUTPUT.schema.json. Submit the exact role output atomically."
            };
            let output_file = workspace.directory.join("OUTPUT.json");
            let (bytes, value) = if self.active_model {
                let (bytes, value) = self.model_turns(index, &workspace, message, &validate)?;
                model::freeze_output(&output_file, &bytes, self.native_output)?;
                (bytes, value)
            } else {
                let thread = format!("preset-{attempt_id}");
                review_state::attach_thread(&self.state["attempts"], &attempt_id, &thread)?;
                let attempt = &mut self.state["attempts"][index];
                attempt["threadId"] = json!(thread);
                attempt["status"] = json!("running");
                attempt["turnId"] = json!(format!("preset-turn-{attempt_id}"));
                attempt["turns"] = json!([{
                    "messageId":uuid()?,"messageSha256":hash(message),"turnId":attempt["turnId"],
                    "usage":{},"usageIncomplete":false,"sessionStatus":"completed"
                }]);
                if let Some(output) = self.roles.get(&(id.to_owned(), role.to_owned())) {
                    formal_eval::frozen(&output_file, &(canonical_json(output) + "\n"))?;
                }
                attempt["sessionStatus"] = json!("completed");
                self.save()?;
                if !output_file.try_exists().map_err(|e| e.to_string())? {
                    return Err(format!(
                        "ENOENT: no such file or directory, open '{}'",
                        output_file.display()
                    ));
                }
                let bytes = review_state::read_frozen(&output_file, 2_000_000)?;
                let value = validate(&decode(&bytes)?)?;
                (bytes, value)
            };
            self.check_stop()?;
            self.current()?;
            workspace.check()?;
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

    fn model_turns(
        &mut self,
        index: usize,
        workspace: &RoleWorkspace<'_>,
        message: &str,
        validate: &impl Fn(&Value) -> Result<Value>,
    ) -> Result<(String, Value)> {
        let config = &self.request["configuration"].clone();
        let name = s(&self.request["environment"]["environment"]).to_owned();
        let environment = current_environment(&name).ok_or("lean_task_environment_unavailable")?;
        let schema = self.native_output.then_some(workspace.schema);
        let execution = RoleInput {
            role: config,
            workspace: workspace.directory,
            environment: &name,
            instructions: workspace.instructions,
            prompt: message,
            output_schema: schema,
            deadline: model::deadline(),
        };
        let deadline = execution.deadline;
        let output_file = workspace.directory.join("OUTPUT.json");
        let run = &mut *self;
        let result = model::runtime()?.block_on(model::cancellable(|mut cancel| async move {
            let mut session = tokio::select! {
                biased;
                _ = cancel.wait_for(|stop| *stop) => return Err("This operation was aborted".into()),
                result = Session::open(execution) => result?,
            };
            let turns = async {
                if let Some(thread) = session.thread_id() {
                    review_state::attach_thread(
                        &run.state["attempts"],
                        s(&run.state["attempts"][index]["id"]),
                        thread,
                    )?;
                }
                let mut message = model::role_instructions(message, run.native_output);
                loop {
                    run.check_stop()?;
                    run.current()?;
                    workspace.check()?;
                    let attempt = &mut run.state["attempts"][index];
                    let turns = attempt["turns"].as_array_mut().unwrap();
                    let turn_index = turns.len();
                    turns.push(json!({"messageId":uuid()?,"messageSha256":hash(&message),
                        "usage":{},"usageIncomplete":false}));
                    attempt.as_object_mut().unwrap().shift_remove("sessionStatus");
                    run.save()?;
                    let turn = session.turn(&message, schema, deadline, cancel.clone(), |method, data| {
                            if model::observe_attempt(&mut run.state, index, method, data)? {
                                run.save()?;
                            }
                            Ok(())
                        }).await?;
                    let attempt = &mut run.state["attempts"][index];
                    if attempt["threadId"] != turn.thread_id
                        || session.thread_id() != Some(turn.thread_id.as_str())
                        || attempt["turns"][turn_index]["turnId"] != turn.turn_id
                        || !matches!(turn.status.as_str(), "completed" | "submitted")
                    {
                        return Err("formalization_review_session_incomplete".into());
                    }
                    attempt["isolationReceipt"] = turn.isolation;
                    attempt["sessionStatus"] = json!(turn.status);
                    attempt["turns"][turn_index]["sessionStatus"] = json!(turn.status);
                    if turn.usage.is_none() {
                        *attempt = review_state::usage(
                            attempt,
                            attempt["turns"][turn_index]["messageId"].as_str(),
                            None,
                        )?;
                    }
                    model::check_sandbox(
                        attempt,
                        environment,
                        config,
                        workspace.input.to_owned(),
                        workspace.instructions.to_owned(),
                        workspace.schema_text.to_owned(),
                    )?;
                    run.save()?;
                    run.check_stop()?;
                    run.current()?;
                    workspace.check()?;
                    let raw = if run.native_output {
                        turn.response.filter(|raw| raw.len() <= 2_000_000)
                    } else {
                        read_cli_output(&output_file)?
                    };
                    let output = raw
                        .as_deref()
                        .ok_or_else(|| if run.native_output {
                            "The completed final JSON response is missing or too large.".to_owned()
                        } else {
                            "OUTPUT.json is missing. Submit the complete role output file.".to_owned()
                        })
                        .and_then(decode)
                        .and_then(|value| validate(&value));
                    let error = match output {
                        Ok(value) => return Ok((raw.unwrap(), value)),
                        Err(error) => error,
                    }.chars().take(16_000).collect::<String>();
                    message = model::role_instructions(
                        &format!("The host rejected the previous role output. Correct this error and submit the complete role output again.\n\n{error}"),
                        run.native_output,
                    );
                    let attempt = &mut run.state["attempts"][index];
                    let feedback = formal_eval::role_workspace::feedback(
                        run.dir,
                        attempt,
                        &json!({"turnId":turn.turn_id,"trigger":"completed-turn-validation",
                            "error":error,"message":message,"outputText":raw}),
                    )?;
                    attempt["outputFeedback"].as_array_mut().unwrap().push(feedback);
                    if !run.native_output && raw.is_some() {
                        fs::remove_file(&output_file).map_err(|error| error.to_string())?;
                    }
                    run.save()?;
                }
            }
            .await;
            session.stop()?;
            turns
        }));
        self.check_stop()?;
        self.current()?;
        workspace.check()?;
        result
    }
}

fn read_cli_output(path: &Path) -> Result<Option<String>> {
    match path.symlink_metadata() {
        Ok(_) => io::canonical(path)
            .and_then(|_| io::text(path, 2_000_000))
            .map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}
