use super::{
    team_approval, team_handoff,
    team_state::{Delivery, Effect, TeamState},
    *,
};
use std::sync::{Arc, Mutex, MutexGuard};
use theoremos_library::team_profiles::{self, Assignment};
use theoremos_solver::{
    codex_child,
    codex_session::{CallbackError, Connection, TeamHost, TeamSession},
    proof::team_delivery,
    team,
};
use tokio::sync::Notify;

type TeamResult<T> = std::result::Result<T, String>;

struct Runtime {
    team: TeamState,
    cooperation: Value,
    connections: HashMap<String, Connection>,
    members: HashMap<String, TeamSession>,
    usage: HashMap<String, Value>,
    allocated_turns: u64,
}

struct Shared {
    runtime: Mutex<Runtime>,
    changed: Notify,
    lease: Lease,
    checkpoint: PathBuf,
    run_id: Value,
    build_digest: Value,
    problem: Value,
    git_env: HashMap<String, String>,
    proof_env: Value,
    proof_timeout: Duration,
    lead: PathBuf,
    directory: PathBuf,
    tools_dir: PathBuf,
    library: Option<web_library::Access>,
    skill_dir: Option<PathBuf>,
    expert_set: Value,
    continuation_digest: Option<String>,
    knowledge_digest: Option<String>,
    profile: PathBuf,
    executable: String,
    environment: HashMap<String, String>,
    settings: Value,
    binding: Value,
    activity: Option<Feed>,
    limit: Deadline,
    max_agents: usize,
    max_turns: u64,
    require_approval: bool,
}

#[derive(Clone)]
struct Host {
    shared: Arc<Shared>,
    actor: String,
    worktree: PathBuf,
}

fn value_text<'a>(value: &'a Value, field: &str) -> TeamResult<&'a str> {
    value[field]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "math_team_native_identity_required".into())
}
fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Shared {
    fn launch(
        self: &Arc<Self>,
        actor: &str,
        worktree: &Path,
        profile: &Path,
        mut environment: HashMap<String, String>,
        settings: &Value,
    ) -> TeamResult<TeamSession> {
        let expanded = |path: &Path| -> TeamResult<PathBuf> { fs::canonicalize(path).map_err(err) };
        let executable = if Path::new(&self.executable).is_absolute() {
            expanded(Path::new(&self.executable))?
        } else {
            std::env::split_paths(
                environment
                    .get("PATH")
                    .ok_or("math_codex_executable_missing")?,
            )
            .map(|dir| dir.join(&self.executable))
            .find(|file| file.is_file())
            .ok_or("math_codex_executable_missing")
            .and_then(|file| fs::canonicalize(file).map_err(|_| "math_codex_executable_missing"))?
        };
        let mut args = [
            "--die-with-parent",
            "--unshare-pid",
            "--unshare-ipc",
            "--new-session",
            "--cap-drop",
            "ALL",
            "--ro-bind",
            "/",
            "/",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--info-fd",
            "3",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        if unsafe { libc::getuid() } == 0 {
            args.extend(
                ["--unshare-user", "--uid", "10001", "--gid", "10001"]
                    .into_iter()
                    .map(str::to_owned),
            );
        }
        let files = settings["config"]["permissions.math-worker.filesystem"]
            .as_object()
            .ok_or("math_codex_sandbox_profile_mismatch")?;
        let mut masks = std::collections::BTreeSet::from([self.directory.clone()]);
        for (path, access) in files {
            if access != "none" {
                continue;
            }
            let path = Path::new(path);
            if [worktree, profile, &executable]
                .iter()
                .any(|keep| keep.starts_with(path))
            {
                continue;
            }
            let Some(existing) = path.ancestors().find(|p| p.exists()) else {
                continue;
            };
            if existing == Path::new("/")
                || [worktree, profile, &executable]
                    .iter()
                    .any(|keep| keep.starts_with(existing))
            {
                continue;
            }
            if let Ok(canonical) = expanded(existing) {
                masks.insert(canonical);
            }
        }
        for root in &masks {
            if masks
                .iter()
                .any(|parent| parent != root && root.starts_with(parent))
            {
                continue;
            }
            let name = text(root).map_err(err)?.to_owned();
            if root.is_dir() {
                args.extend(["--tmpfs".into(), name]);
            } else {
                args.extend(["--ro-bind".into(), "/dev/null".into(), name]);
            }
        }
        for (key, name) in [
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
        ] {
            let path = profile.join("xdg").join(name);
            directory(&path).map_err(err)?;
            environment.insert(key.into(), text(&path).map_err(err)?.into());
        }
        let approval_only =
            self.require_approval && !team_approval::approved(&self.lock()?.cooperation);
        for (kind, mount) in [
            (
                if approval_only { "--ro-bind" } else { "--bind" },
                worktree.to_owned(),
            ),
            ("--bind", profile.to_owned()),
            ("--ro-bind", self.tools_dir.clone()),
            ("--ro-bind", self.directory.join("environment-solver.json")),
        ] {
            let name = text(&mount).map_err(err)?.to_owned();
            args.extend([kind.into(), name.clone(), name]);
        }
        if let Some(access) = &self.library {
            for mount in access.read_roots() {
                let name = text(&mount).map_err(err)?.to_owned();
                args.extend(["--ro-bind".into(), name.clone(), name]);
            }
        }
        let worktree = text(worktree).map_err(err)?;
        let executable = text(&executable).map_err(err)?;
        args.extend(
            [
                "--chdir",
                worktree,
                "--",
                executable,
                "app-server",
                "--listen",
                "stdio://",
            ]
            .into_iter()
            .map(str::to_owned),
        );
        Session::launch_team(
            "/usr/bin/bwrap",
            &environment,
            Some(codex_child::Launch {
                args: &args,
                descriptors: &[],
                namespace: Some(Box::new(|_| {})),
            }),
            Host {
                shared: self.clone(),
                actor: actor.into(),
                worktree: PathBuf::from(worktree),
            },
        )
    }
    fn lock(&self) -> TeamResult<MutexGuard<'_, Runtime>> {
        self.runtime
            .lock()
            .map_err(|_| "math_team_native_checkpoint_invalid".into())
    }
    fn save(&self, runtime: &Runtime) -> TeamResult<()> {
        write(
            &self.checkpoint,
            &json!({
                "runId":self.run_id,"buildDigest":self.build_digest,
                "problemReceiptDigest":self.problem["receiptDigest"],
                "archive":runtime.team.archive,
                "cooperation":runtime.cooperation,
                "allocatedTurns":runtime.allocated_turns,
                "usage":runtime.usage
            }),
            0o600,
            &self.lease,
        )
        .map_err(err)
    }
    async fn deliver(&self, mut delivery: Delivery) -> TeamResult<()> {
        loop {
            let connection = self.lock()?.connections.get(&delivery.thread).cloned();
            let result = match connection {
                Some(connection) => {
                    connection
                        .request(
                            "theoremos/agentControl/update",
                            delivery.params.clone(),
                            self.limit,
                        )
                        .await
                }
                None => Err("math_team_native_runtime_unloaded".into()),
            };
            let mut runtime = self.lock()?;
            if let Ok(reply) = result
                && runtime.team.confirm(&delivery, &reply).is_ok()
            {
                let next = runtime.team.next_delivery(&delivery.thread)?;
                self.save(&runtime)?;
                if let Some(next) = next {
                    delivery = next;
                    continue;
                }
                return Ok(());
            }
            runtime.team.abandon(&delivery);
            return self.save(&runtime);
        }
    }

    async fn bind(
        &self,
        actor: &str,
        thread: &str,
        snapshot: Value,
        connection: Connection,
    ) -> TeamResult<()> {
        let queued = {
            let mut runtime = self.lock()?;
            runtime.connections.insert(thread.into(), connection);
            let queued = runtime.team.bind(actor, &snapshot)?;
            self.save(&runtime)?;
            queued
        };
        if let Some(delivery) = queued {
            self.deliver(delivery).await?;
        }
        Ok(())
    }

    fn member(&self, thread: &str) -> TeamResult<Value> {
        self.lock()?.team.archive["workers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|worker| worker["native"]["threadId"] == thread)
            .cloned()
            .ok_or_else(|| "math_team_native_member_unknown".into())
    }

    async fn launch_member(
        self: &Arc<Self>,
        worker: &Value,
        resume: bool,
    ) -> TeamResult<Connection> {
        let actor = value_text(worker, "id")?;
        let worktree = Path::new(value_text(worker, "worktree")?);
        let native = &worker["native"];
        let thread = value_text(native, "threadId")?;
        let profile = self.directory.join("team-profiles").join(actor);
        let tmp = worktree.join(".scratch/tmp");
        directory(&tmp).map_err(err)?;
        directory(&profile).map_err(err)?;
        let mut profile_bytes = read(&self.profile.join("config.toml")).map_err(err)?;
        let mut environment = self.environment.clone();
        environment.insert("CODEX_HOME".into(), text(&profile).map_err(err)?.into());
        environment.insert("TMPDIR".into(), text(&tmp).map_err(err)?.into());
        environment.insert("DEEPSCIENTIST_MATH_WORKER_ID".into(), actor.into());
        environment.insert(
            "DEEPSCIENTIST_MATH_WORKER_WORKTREE".into(),
            text(worktree).map_err(err)?.into(),
        );
        let mut settings = self.settings.clone();
        settings["cwd"] = json!(worktree);
        settings["excludeTurns"] = true.into();
        let mut instructions = format!(
            "Work in your isolated worktree at {}. Research the Lead's assignment and report findings through native collaboration. You can submit new helper theorems in Submission.lean with theoremos_team. Supply each qualified Lean name and complete closed type. Leave existing declarations unchanged and return after submitting so the host can stop your writer and check the helpers. Do not open other writers' worktrees. Use exec_command with login false.",
            worktree.display()
        );
        if let Some(skill) = &self.skill_dir {
            instructions.push_str(&format!(
                "\nRead the pinned research Skill at {}. Resolve any profile reference paths relative to {}.",
                skill.join("SKILL.md").display(),
                skill.display()
            ));
        }
        if let Some(digest) = &self.continuation_digest {
            instructions.push('\n');
            instructions.push_str(&direct_context::continuation_instruction(
                &self.tools_dir.join("math.native"),
                digest,
            )?);
        }
        if let Some(digest) = &self.knowledge_digest {
            instructions.push('\n');
            instructions.push_str(&direct_context::knowledge_instruction(
                &self.tools_dir.join("math.native"),
                digest,
            )?);
        }
        let mut read_roots = vec![self.tools_dir.clone()];
        if let Some(access) = &self.library {
            access.project(
                worktree,
                &self.problem,
                &worker["seedCommit"],
                &self.lease,
                false,
            )?;
            read_roots.extend(access.read_roots());
            instructions.push('\n');
            instructions.push_str(&web_library::Access::instructions(
                &self.tools_dir.join("math.native"),
                false,
            ));
        }
        settings["developerInstructions"] = instructions.into();
        settings["dynamicTools"] = json!([team_handoff::definition(false, false)]);
        let config = settings["config"].as_object_mut().unwrap();
        if let Some(catalog) = config.get_mut("model_catalog_json") {
            let source = PathBuf::from(catalog.as_str().ok_or("math_team_model_catalog_invalid")?);
            let target = profile.join("agent-control-models.json");
            write_bytes(&target, &read(&source).map_err(err)?, 0o400, &self.lease).map_err(err)?;
            let mut document: toml::Table =
                toml::from_str(std::str::from_utf8(&profile_bytes).map_err(err)?).map_err(err)?;
            document.insert(
                "model_catalog_json".into(),
                text(&target).map_err(err)?.into(),
            );
            profile_bytes = toml::to_string(&document).map_err(err)?.into_bytes();
            *catalog = json!(target);
        }
        write_bytes(
            &profile.join("config.toml"),
            &profile_bytes,
            0o600,
            &self.lease,
        )
        .map_err(err)?;
        config.retain(|k, _| !k.starts_with("permissions."));
        let permissions = direct_context::permissions(
            worktree,
            &profile,
            &json!(environment),
            Path::new(&self.executable),
            &[],
            &read_roots,
        )?;
        config.extend(permissions.as_object().unwrap().clone());
        config.insert("shell_environment_policy.set".into(), json!({"TMPDIR":tmp}));
        let session = self.launch(actor, worktree, &profile, environment, &settings)?;
        let connection = session.connection();
        connection.initialize(self.limit).await?;
        let mut binding = self.binding.clone();
        binding["threadId"] = thread.into();
        let mut bootstrap = native["bootstrap"].clone();
        bootstrap["hostOverrides"]["cwd"] = json!(worktree);
        bootstrap["hostOverrides"]["workspaceRelocation"] = json!({
            "from":value_text(&bootstrap["config"], "cwd")?, "to":worktree,
        });
        let (id, snapshot) = connection
            .open_thread(
                settings,
                binding,
                resume.then_some(thread),
                Some(bootstrap),
                self.limit,
            )
            .await?;
        self.bind(actor, &id, snapshot, connection.clone()).await?;
        self.lock()?.members.insert(thread.into(), session);
        Ok(connection)
    }

    fn begin_task(
        &self,
        worker_id: &str,
        message: &str,
        assignment: Option<&Assignment>,
    ) -> TeamResult<String> {
        let mut runtime = self.lock()?;
        if self.max_turns > 0 && runtime.allocated_turns >= self.max_turns {
            return Err("math_team_total_turn_limit".into());
        }
        let worker = runtime.team.archive["workers"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|w| w["id"] == worker_id)
            .ok_or("math_team_native_member_unknown")?;
        if worker["status"] == "running" {
            return Err("math_codex_turn_already_running".into());
        }
        let id = uuid().map_err(err)?;
        let mut task = json!({
            "id":id,"message":message,"status":"running","createdAt":millis(),"turns":1,
        });
        if let Some(assignment) = assignment {
            task["profileEvidence"] = assignment.evidence.clone();
        }
        worker["tasks"].as_array_mut().unwrap().push(task);
        worker["turns"] = (worker["turns"].as_u64().unwrap_or(0) + 1).into();
        worker["status"] = "running".into();
        worker["phase"] = "running".into();
        runtime.allocated_turns += 1;
        self.save(&runtime)?;
        Ok(id)
    }

    async fn check_submission(
        &self,
        actor: &str,
        thread: &str,
        task_id: &str,
    ) -> Option<TeamResult<Value>> {
        let (worker, submission, session) = {
            let mut runtime = self.lock().ok()?;
            let worker = runtime.team.archive["workers"]
                .as_array()?
                .iter()
                .find(|worker| worker["id"] == actor)?
                .clone();
            let submission = worker["tasks"]
                .as_array()?
                .iter()
                .find(|task| task["id"] == task_id)?
                .clone();
            submission.get("declarations")?;
            let Some(session) = runtime.members.remove(thread) else {
                return Some(Err("math_team_delivery_writer_stop_unconfirmed".into()));
            };
            runtime.connections.remove(thread);
            runtime.team.detach(actor);
            (worker, submission, session)
        };
        Some(
            async {
                session.stop().await?;
                lean_task::assert_host_current(&self.problem, &self.git_env)
                    .await
                    .map_err(err)?;
                let worktree = Path::new(value_text(&worker, "worktree")?);
                let seed = value_text(&worker, "seedCommit")?;
                let proof = tokio::time::timeout_at(
                    self.limit,
                    team_delivery::check(
                        &self.problem,
                        worktree,
                        seed,
                        &submission["declarations"],
                        &self.proof_env,
                        self.proof_timeout,
                    ),
                )
                .await
                .map_err(|_| "math_proof_check_timeout")??;
                lean_task::assert_host_current(&self.problem, &self.git_env)
                    .await
                    .map_err(err)?;
                team_handoff::persist(
                    &self.directory,
                    &self.lease,
                    &self.run_id,
                    &self.problem,
                    (actor, task_id),
                    submission["summary"].as_str().unwrap_or(""),
                    proof,
                )
            }
            .await,
        )
    }

    async fn start_member(
        self: &Arc<Self>,
        worker: Value,
        connection: Connection,
        envelope: Value,
        message: &str,
        assignment: Option<Assignment>,
    ) -> TeamResult<Value> {
        let actor = value_text(&worker, "id")?.to_owned();
        let thread = value_text(&worker["native"], "threadId")?.to_owned();
        let task = self.begin_task(&actor, message, assignment.as_ref())?;
        let context = match assignment {
            Some(assignment) => format!("{message}\n\n{}", assignment.text),
            None => message.to_owned(),
        };
        let turn = connection
            .member_input(envelope, &context, true, vec![], self.limit)
            .await?;
        let turn_id = turn.id().to_owned();
        let response = {
            let mut runtime = self.lock()?;
            let current = runtime.team.archive["workers"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|w| w["id"] == actor)
                .ok_or("math_team_native_member_unknown")?;
            let native = &mut current["native"];
            native["submissionId"] = turn_id.clone().into();
            native["turnId"] = turn_id.clone().into();
            let response = json!({"agent":native["agent"],"configSnapshot":native["configSnapshot"],"submissionId":turn_id});
            self.save(&runtime)?;
            response
        };
        let shared = self.clone();
        tokio::spawn(async move {
            let result = turn.wait(shared.limit).await;
            let completed = result
                .as_ref()
                .is_ok_and(|turn| turn["status"] == "completed");
            let checked = if completed {
                shared.check_submission(&actor, &thread, &task).await
            } else {
                None
            };
            let mut notice = None;
            if let Ok(mut runtime) = shared.lock() {
                if let Some(worker) = runtime.team.archive["workers"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|w| w["id"] == actor)
                {
                    worker["phase"] = "finished".into();
                    worker["status"] = (if completed { "idle" } else { "interrupted" }).into();
                    let saved = worker["tasks"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|t| t["id"] == task)
                        .unwrap();
                    saved["status"] = (if completed {
                        "completed"
                    } else {
                        "interrupted"
                    })
                    .into();
                    saved["finishedAt"] = millis().into();
                    let message = match checked {
                        Some(Ok(reference)) => {
                            saved["deliveryId"] = reference["id"].clone();
                            let message = format!(
                                "Host checked helper delivery {}. Use theoremos_team with operation=inspect or operation=adopt, passing its deliveryId.",
                                reference["id"].as_str().unwrap()
                            );
                            runtime.team.archive["deliveries"]
                                .as_array_mut()
                                .unwrap()
                                .push(reference);
                            Some(message)
                        }
                        Some(Err(error)) => {
                            saved["status"] = "failed".into();
                            let error: String = error.chars().take(4000).collect();
                            saved["error"] = error.clone().into();
                            Some(format!(
                                "Host rejected the helper delivery from {actor}: {error}"
                            ))
                        }
                        None => None,
                    };
                    if let Some(message) = message {
                        notice = runtime.team.checked_notice(&actor, &message).ok().flatten();
                    }
                    if !completed {
                        runtime.connections.remove(&thread);
                        runtime.team.detach(&actor);
                    }
                }
                let _ = shared.save(&runtime);
            }
            if let Some(delivery) = notice {
                let _ = shared.deliver(delivery).await;
            }
            shared.changed.notify_waiters();
        });
        Ok(response)
    }

    fn resolve_assignment(&self, message: &str) -> TeamResult<Option<Assignment>> {
        if self.skill_dir.is_some() {
            team_profiles::resolve_assignment(message, &self.expert_set)
        } else {
            Ok(None)
        }
    }

    async fn lifecycle(self: &Arc<Self>, action: &str, input: Value) -> TeamResult<Value> {
        if action == "configUpdate" {
            return Err("math_team_native_service_tier_unsupported".into());
        }
        if action != "interrupt" {
            lean_task::assert_host_current(&self.problem, &self.git_env)
                .await
                .map_err(err)?;
        }
        let thread = value_text(&input, "threadId")?;
        if action == "spawn" {
            let message = value_text(&input, "message")?;
            let assignment = self.resolve_assignment(message)?;
            let worker_id = uuid().map_err(err)?;
            let worktree = self
                .directory
                .join("team-workspaces")
                .join(&worker_id)
                .join("worktree");
            let seed = value_text(&self.problem, "baseCommit")?.to_owned();
            let worker = json!({
                "id":worker_id,"role":"researcher","worktree":worktree,"phase":"prepared",
                "turns":0,"status":"preparing","seedCommit":seed,"cursor":0,"tasks":[],
                "native":{"sessionId":input["sessionId"],"threadId":thread,"agentPath":input["agentPath"],
                    "parentThreadId":input["parentThreadId"],"spawnOperationId":input["operationId"],
                    "spawnRequestDigest":input["requestDigest"],"bootstrap":input["bootstrap"],"initialInput":input["initialInput"]},
            });
            {
                let mut runtime = self.lock()?;
                let workers = runtime.team.archive["workers"].as_array_mut().unwrap();
                if workers.len() >= self.max_agents.saturating_sub(1) {
                    return Err("math_team_agent_limit".into());
                }
                if workers
                    .iter()
                    .any(|w| w["native"]["agentPath"] == input["agentPath"])
                {
                    return Err("math_team_agent_exists".into());
                }
                workers.push(worker.clone());
                self.save(&runtime)?;
            }
            team::workspace(team::Workspace::Prepare {
                source_worktree: self.lead.clone(),
                worktree: worktree.clone(),
                seed_commit: seed,
                migration_directory: self.directory.join("team-workspace-migrations"),
            })
            .await
            .map_err(err)?;
            theoremos_solver::problem::prepare_worker_project(&worktree, &self.problem)?;
            let connection = self.launch_member(&worker, false).await?;
            return self
                .start_member(
                    worker,
                    connection,
                    input["initialInput"].clone(),
                    message,
                    assignment,
                )
                .await;
        }
        let worker = self.member(thread)?;
        let existing = self.lock()?.connections.get(thread).cloned();
        if action == "interrupt" {
            if let Some(connection) = existing
                && let Some(turn) = worker["native"]["turnId"].as_str()
            {
                connection
                    .request(
                        "turn/interrupt",
                        json!({"threadId":thread,"turnId":turn}),
                        self.limit,
                    )
                    .await?;
            }
            return Ok(input["snapshot"].clone());
        }
        let (message, assignment) = if action == "load" {
            ("", None)
        } else {
            let message = value_text(&input["input"]["message"], "text")?;
            let mut assignment = self.resolve_assignment(message)?;
            if assignment.is_none()
                && self.skill_dir.is_some()
                && let Some(selected) = worker["tasks"]
                    .as_array()
                    .and_then(|tasks| tasks.last())
                    .and_then(|task| task["profileEvidence"]["selected"].as_array())
                    .filter(|selected| !selected.is_empty())
            {
                let names = selected
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>();
                assignment = self.resolve_assignment(&format!("Profiles: {}", names.join(", ")))?;
            }
            (message, assignment)
        };
        let connection = match existing {
            Some(connection) => connection,
            None => self.launch_member(&worker, true).await?,
        };
        if action == "load" {
            return Ok(json!({}));
        }
        let response = self
            .start_member(worker, connection, input.clone(), message, assignment)
            .await?;
        Ok(
            json!({"threadId":thread,"metadata":response["agent"]["metadata"],"submissionId":response["submissionId"]}),
        )
    }
}

impl Host {
    async fn handle(&self, request: Value) -> TeamResult<Value> {
        loop {
            let changed = self.shared.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let effect = {
                let mut runtime = self.shared.lock()?;
                if self.shared.require_approval
                    && !team_approval::approved(&runtime.cooperation)
                    && matches!(
                        request["operation"].as_str(),
                        Some("spawn" | "ensureChildLoaded" | "sendInput")
                    )
                {
                    return Err(team_approval::REQUIRED.into());
                }
                let effect = runtime.team.request(&self.actor, &request)?;
                self.shared.save(&runtime)?;
                effect
            };
            match effect {
                Effect::Ready(response) => return Ok(response),
                Effect::Deliver { response, delivery } => {
                    self.shared.deliver(delivery).await?;
                    return Ok(response);
                }
                Effect::Pending => {
                    tokio::time::timeout_at(self.shared.limit, changed)
                        .await
                        .map_err(err)?;
                }
                Effect::Lifecycle { key, action, input } => {
                    let result = self.shared.lifecycle(action, input).await;
                    let mut runtime = self.shared.lock()?;
                    let outcome = match result {
                        Ok(response) => runtime.team.finish(&key, response),
                        Err(reason) => {
                            runtime.team.fail(&key);
                            Err(reason)
                        }
                    };
                    self.shared.changed.notify_waiters();
                    self.shared.save(&runtime)?;
                    return outcome;
                }
            }
        }
    }
}
impl TeamHost for Host {
    async fn request(
        &self,
        params: Value,
        _connection: Connection,
    ) -> std::result::Result<Value, CallbackError> {
        self.handle(params).await.map_err(CallbackError::Input)
    }
    async fn tool(&self, params: Value) -> Option<Value> {
        if params["tool"] != "theoremos_team" {
            return None;
        }
        let result: TeamResult<Value> = (|| {
            let mut runtime = self.shared.lock()?;
            if !runtime.team.owns_turn(&self.actor, &params) {
                return Err("math_agent_tool_turn_mismatch".into());
            }
            let request = &params["arguments"];
            let reply = if request["operation"] == "publish_plan" {
                if self.actor != "lead" || !self.shared.require_approval {
                    return Err("math_team_operation_unsupported".into());
                }
                team_approval::publish(request, &self.shared.problem, &mut runtime.cooperation)?
            } else {
                if self.shared.require_approval && !team_approval::approved(&runtime.cooperation) {
                    return Err(team_approval::REQUIRED.into());
                }
                team_handoff::request(
                    &self.shared.directory,
                    &self.shared.run_id,
                    &self.shared.problem,
                    &mut runtime.team.archive,
                    &self.actor,
                    request,
                )?
            };
            self.shared.save(&runtime)?;
            Ok(reply)
        })();
        let (success, content) = match result {
            Ok(result) => (true, result),
            Err(error) => (false, json!({"ok":false,"error":error})),
        };
        Some(
            json!({"success":success,"contentItems":[{"type":"inputText","text":content.to_string()}]}),
        )
    }
    fn notification(&self, method: &str, params: Value) {
        if method == "item/completed"
            && let Some(activity) = &self.shared.activity
            && self
                .shared
                .lock()
                .is_ok_and(|runtime| runtime.team.owns_turn(&self.actor, &params))
        {
            activity.completed(&self.actor, &self.worktree, &params);
            return;
        }
        if method != "thread/tokenUsage/updated" {
            return;
        }
        if let Some(thread) = params["threadId"].as_str()
            && let Ok(mut runtime) = self.shared.lock()
        {
            let reported = &params["tokenUsage"]["total"];
            if total(reported).is_some_and(|tokens| {
                tokens >= runtime.usage.get(thread).and_then(total).unwrap_or(0)
            }) {
                runtime.usage.insert(thread.into(), reported.clone());
                let _ = self.shared.save(&runtime);
            }
        }
    }
}

struct StopTeam(Arc<Shared>);
impl Drop for StopTeam {
    fn drop(&mut self) {
        if let Ok(mut runtime) = self.0.lock() {
            runtime.members.clear();
            runtime.connections.clear();
        }
    }
}

fn checkpoint(run_dir: &Path, state: &Value) -> Result<Option<Value>> {
    let file = run_dir.join("agent-team/control.json");
    if !file.try_exists()? {
        return Ok(None);
    }
    let saved = json_file(&file)?;
    if saved["runId"] != state["runId"]
        || saved["buildDigest"] != state["buildDigest"]
        || saved["problemReceiptDigest"] != state["problem"]["receiptDigest"]
        || saved["allocatedTurns"].as_u64().is_none()
        || !saved["usage"].is_object()
    {
        return Err("math_team_native_checkpoint_invalid".into());
    }
    let mut check = state.clone();
    check["agentTeam"] = saved["archive"].clone();
    if saved["cooperation"].is_object() {
        check["cooperation"] = saved["cooperation"].clone();
    }
    edit::schema::validate(&check)?;
    Ok(Some(saved))
}

fn recover_workers(archive: &mut Value) -> Result<()> {
    let addressed: std::collections::HashSet<_> = archive["nativeControl"]["mailbox"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|mail| mail["threadId"].as_str().map(str::to_owned))
        .collect();
    let workers = archive["workers"]
        .as_array_mut()
        .ok_or("math_team_native_checkpoint_invalid")?;
    // A reservation saved before the first task can have no resumable Codex thread.
    // Release it so the Lead can retry the spawn. Retain anything that has received input.
    workers.retain(|worker| {
        !worker["tasks"].as_array().is_some_and(Vec::is_empty)
            || !worker["native"]["submissionId"].is_null()
            || worker["native"]["threadId"]
                .as_str()
                .is_some_and(|thread| addressed.contains(thread))
    });
    for worker in workers {
        if worker["status"] == "running" || worker["status"] == "preparing" {
            worker["status"] = "interrupted".into();
            worker["phase"] = "finished".into();
            for task in worker["tasks"].as_array_mut().unwrap() {
                if task["status"] == "running" {
                    task["status"] = "interrupted".into();
                }
            }
        }
    }
    Ok(())
}

pub(super) fn restore(run_dir: &Path, state: &mut Value) -> Result<()> {
    if let Some(saved) = checkpoint(run_dir, state)? {
        state["agentTeam"] = saved["archive"].clone();
        if saved["cooperation"].is_object() && !team_approval::approved(&state["cooperation"]) {
            state["cooperation"] = saved["cooperation"].clone();
        }
        let count = state["turns"]
            .as_u64()
            .unwrap_or(0)
            .max(saved["allocatedTurns"].as_u64().unwrap_or(0));
        state["turns"] = count.into();
        if let Some(thread) = state["agentTeam"]["nativeControl"]["rootThreadId"].as_str() {
            state["threadId"] = thread.to_owned().into();
        }
    }
    Ok(())
}

pub(super) async fn adopt_pending(run: &mut Run<'_>, deadline: Deadline) -> Result<()> {
    let outcomes = team_handoff::apply(run, deadline).await?;
    if outcomes.is_empty() {
        return Ok(());
    }
    let mut saved = checkpoint(run.dir, run.state)?.ok_or("math_team_native_checkpoint_invalid")?;
    for outcome in outcomes {
        let index = outcome["index"]
            .as_u64()
            .ok_or("math_team_native_checkpoint_invalid")? as usize;
        let adoption = &mut run.state["agentTeam"]["adoptions"][index];
        adoption["status"] = outcome["status"].clone();
        for key in ["commit", "receiptId", "error"] {
            if let Some(value) = outcome.get(key) {
                adoption[key] = value.clone();
            }
        }
    }
    saved["archive"] = run.state["agentTeam"].clone();
    write(
        &run.dir.join("agent-team/control.json"),
        &saved,
        0o600,
        run.lease,
    )?;
    run.save()
}

pub(super) async fn run(
    run: &mut Run<'_>,
    launch: Launch,
    message: &Value,
    limit: Deadline,
    relay: Option<&Relay>,
) -> Result<String> {
    let Launch {
        executable,
        tools_dir,
        library,
        mut environment,
        mut settings,
        binding,
        activity,
    } = launch;
    environment.insert("THEOREMOS_HOST_AGENT_CONTROL".into(), "1".into());
    let config = settings["config"].as_object_mut().unwrap();
    for (key, value) in [
        ("features.multi_agent", json!(true)),
        (
            "features.multi_agent_v2",
            json!({"enabled":true, "root_agent_usage_hint_text":"",
            "subagent_usage_hint_text":"","multi_agent_mode_hint_text":""}),
        ),
        ("agents.enabled", json!(true)),
        ("features.goals", json!(false)),
    ] {
        config.insert(key.into(), value);
    }
    let instructions = value_text(&settings, "developerInstructions")?.replacen(
        " Do not spawn agents inside this session.",
        " Lead a flat team with the native collaboration tools. Assign bounded research in separate worktrees. Receive findings through native messages and integrate them in your own Submission.lean. Only the host verifies the complete proof.",
        1,
    );
    settings["developerInstructions"] = instructions.into();
    let skill_dir = run.install_research_skill(&tools_dir)?;
    let delegation = &run.state["researchDelegation"];
    let skills = run.research_skill_input(skill_dir.as_deref());
    let require_approval = run.state["planApproval"] == true;
    settings["dynamicTools"] = json!([team_handoff::definition(true, require_approval)]);
    let mut message = message.clone();
    if skill_dir.is_some() {
        let context = team_profiles::lead_context(
            &delegation["preferredProfiles"],
            &delegation["personalExperts"],
        );
        if !context.is_empty() {
            let objective = message
                .as_str()
                .ok_or("math_team_native_identity_required")?;
            message = format!("{objective}\n\n{context}").into();
        }
    }
    if require_approval {
        let original = message
            .as_str()
            .ok_or("math_team_native_identity_required")?;
        message = if team_approval::approved(&run.state["cooperation"]) {
            format!("The owner approved this plan. Use the native team tools to carry it out.\n{}\n\n{original}",
                canonical(&run.state["cooperation"]["tasks"])).into()
        } else {
            format!("The owner requires route approval before any proof work. Leave Lean sources untouched and do not dispatch members. Call theoremos_team with operation=publish_plan, one objective for every original target, and optional investigations. Return when the host has saved the plan.\n\n{original}").into()
        };
    }
    let feedback = team_handoff::feedback(&run.state["agentTeam"]);
    if !feedback.is_empty() {
        message = format!(
            "{feedback}\n{}",
            value_text(&json!({"message":message}), "message")?
        )
        .into();
    }
    settings["excludeTurns"] = true.into();
    let directory_path = run.dir.join("agent-team");
    directory(&directory_path)?;
    let saved = checkpoint(run.dir, run.state)?;
    let mut archive = saved
        .as_ref()
        .map(|doc| doc["archive"].clone())
        .unwrap_or_else(|| run.state["agentTeam"].clone());
    recover_workers(&mut archive)?;
    if !require_approval || team_approval::approved(&run.state["cooperation"]) {
        let paused = archive["workers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|worker| {
                worker["status"] == "interrupted" && worker["native"]["submissionId"].is_string()
            })
            .filter_map(|worker| worker["native"]["agentPath"].as_str())
            .collect::<Vec<_>>();
        if !paused.is_empty() {
            message = format!(
                "Recovered members with interrupted turns: {}. To continue any of these members, call followup_task with its existing full path before waiting. They have no active turn until then.\n\n{}",
                paused.join(", "),
                value_text(&json!({"message":message}), "message")?
            )
            .into();
        }
    }
    let saved_usage = saved
        .as_ref()
        .map(|doc| serde_json::from_value(doc["usage"].clone()))
        .transpose()?
        .unwrap_or_default();
    let allocated_turns = run.state["turns"].as_u64().unwrap_or(0);
    let shared = Arc::new(Shared {
        runtime: Mutex::new(Runtime {
            team: TeamState::new(archive)?,
            cooperation: run.state["cooperation"].clone(),
            connections: HashMap::new(),
            members: HashMap::new(),
            usage: saved_usage,
            allocated_turns,
        }),
        changed: Notify::new(),
        lease: run.lease.duplicate()?,
        checkpoint: directory_path.join("control.json"),
        run_id: run.state["runId"].clone(),
        build_digest: run.state["buildDigest"].clone(),
        problem: run.state["problem"].clone(),
        git_env: run.git_env.clone(),
        proof_env: json!(run.env),
        proof_timeout: duration(run.limits, "proofTimeoutMs"),
        lead: run.runtime.to_owned(),
        directory: run.dir.to_owned(),
        tools_dir,
        library,
        skill_dir,
        expert_set: delegation["personalExperts"].clone(),
        continuation_digest: run.state["continuationDigest"].as_str().map(str::to_owned),
        knowledge_digest: run.state["knowledgeDigest"].as_str().map(str::to_owned),
        profile: run
            .profile
            .as_ref()
            .ok_or("math_codex_profile_missing")?
            .path
            .clone(),
        executable,
        environment,
        settings,
        binding,
        activity,
        limit,
        max_agents: run.state["researchDelegation"]["maxAgents"]
            .as_u64()
            .ok_or("math_team_native_checkpoint_invalid")? as usize,
        max_turns: run.limits["maxTurns"].as_f64().unwrap_or(0.0) as u64,
        require_approval,
    });
    let _stop = StopTeam(shared.clone());
    {
        let runtime = shared.lock()?;
        shared.save(&runtime)?;
    }
    let session = shared.launch(
        "lead",
        &shared.lead,
        &shared.profile,
        shared.environment.clone(),
        &shared.settings,
    )?;
    let connection = session.connection();
    connection.initialize(limit).await?;
    let resume = {
        let runtime = shared.lock()?;
        runtime.team.archive["nativeControl"]["rootThreadId"]
            .as_str()
            .map(str::to_owned)
    };
    let (thread, info) = connection
        .open_thread(
            shared.settings.clone(),
            shared.binding.clone(),
            resume.as_deref(),
            None,
            limit,
        )
        .await?;
    shared
        .bind("lead", &thread, info, connection.clone())
        .await?;
    run.state["threadId"] = thread.clone().into();
    run.state["contextCheckpointBaseline"] = json!({"threadId":thread});
    run.state["dispatchCounts"]["proof"] =
        (run.state["dispatchCounts"]["proof"].as_u64().unwrap_or(0) + 1).into();
    run.state["usageAccounting"]["startedTurns"] = (run.state["usageAccounting"]["startedTurns"]
        .as_u64()
        .unwrap_or(0)
        + 1)
    .into();
    run.state["usageAccounting"]["pending"] = true.into();
    run.received_turn_usage = false;
    refresh_budget(run.state);
    run.save()?;
    let turn = serde_json::from_value(json!({
        "threadId":thread,"messageId":uuid()?,"cwd":run.runtime,"model":run.state["model"],
        "effort":run.state["effort"],"message":message,"isolated":false,"skills":skills
    }))?;
    let state_file = run.dir.join("state.json");
    let ledger = Ledger::new(run.state, &state_file, run.lease)?;
    let drive = async {
        let result = connection.start_turn(turn, limit).await?.wait(limit).await;
        if result.is_ok() {
            loop {
                let changed = shared.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                let running = shared.lock()?.team.archive["workers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|worker| worker["status"] == "running");
                if !running {
                    break;
                }
                tokio::time::timeout_at(limit, changed)
                    .await
                    .map_err(|_| "math_run_stopped")?;
            }
        }
        result
    };
    let outcome = if let Some(relay) = relay {
        tokio::select! {
            result = relay.serve(&ledger) => Err(result.err().map_or_else(|| "math_team_native_relay_closed".into(), err)),
            result = drive => result,
        }
    } else {
        drive.await
    };
    run.received_turn_usage = if relay.is_some() {
        !ledger.check()?
    } else {
        let runtime = shared.lock()?;
        let mut combined = json!({});
        for totals in runtime.usage.values() {
            for (key, value) in totals.as_object().into_iter().flatten() {
                if let Some(number) = value.as_u64() {
                    combined[key] = combined[key]
                        .as_u64()
                        .unwrap_or(0)
                        .saturating_add(number)
                        .into();
                }
            }
        }
        let received = total(&combined).is_some();
        if received {
            observe_usage(&mut ledger.state.borrow_mut(), &combined);
        }
        received
    };
    let members = {
        let mut runtime = shared.lock()?;
        runtime.connections.clear();
        std::mem::take(&mut runtime.members)
    };
    session.stop().await?;
    for (_, member) in members {
        member.stop().await?;
    }
    let runtime = shared.lock()?;
    run.state["agentTeam"] = runtime.team.archive.clone();
    if runtime.cooperation.is_object() {
        let newly_published = run.state["cooperation"].is_null();
        run.state["cooperation"] = runtime.cooperation.clone();
        if newly_published {
            run.save()?;
            emit(
                "plan_approval_requested",
                run.state,
                json!({"planVersion":runtime.cooperation["planVersion"]}),
            );
        }
    }
    run.state["turns"] = runtime.allocated_turns.into();
    let turn = outcome?;
    if require_approval && !team_approval::approved(&runtime.cooperation) {
        return Ok("planning".into());
    }
    Ok(turn["status"].as_str().unwrap_or("failed").into())
}

pub(super) struct Launch {
    pub tools_dir: PathBuf,
    pub library: Option<web_library::Access>,
    pub executable: String,
    pub environment: HashMap<String, String>,
    pub settings: Value,
    pub binding: Value,
    pub activity: Option<Feed>,
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn releases_spawn_reservations_without_losing_member_work() {
        let mut archive = json!({
            "nativeControl":{"mailbox":[{"threadId":"addressed"}]},
            "workers":[
                {"status":"preparing","native":{"threadId":"reserved"},"tasks":[]},
                {"status":"preparing","native":{"threadId":"addressed"},"tasks":[]},
                {"status":"running","native":{"threadId":"started","submissionId":"turn"},
                    "tasks":[{"status":"completed"},{"status":"running"}]}
            ]
        });
        recover_workers(&mut archive).unwrap();
        let workers = archive["workers"].as_array().unwrap();
        assert_eq!(workers.len(), 2);
        assert_eq!(workers[0]["native"]["threadId"], "addressed");
        assert_eq!(workers[1]["native"]["threadId"], "started");
        assert_eq!(workers[1]["tasks"][0]["status"], "completed");
        assert_eq!(workers[1]["tasks"][1]["status"], "interrupted");
    }
}
