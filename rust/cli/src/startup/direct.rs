//! Independent tutorial turns, including thread recovery and durable usage receipts.
use super::*;
use super::{
    request_ledger::{self, Ledger},
    responses_relay::{self, Relay},
};
use crate::web_proof::{action::Feed, library as web_library};
use std::{collections::HashSet, rc::Rc};
use theoremos_solver::sub2api_auth::{AuthCommand, Credential, Source};
use theoremos_solver::{
    codex_dispatch::Binding,
    codex_session::{Session, TurnAction},
    direct_context, proof, research,
};
use tokio::{signal::unix::Signal, time::Instant as Deadline};
mod team_approval;
mod team_handoff;
mod team_runtime;
mod team_state;

pub(super) struct Profile {
    path: PathBuf,
    bytes: Vec<u8>,
    provider: String,
    base: String,
    credential: Option<Rc<Credential>>,
    https_env_key: Option<String>,
    https_endpoint: Option<url::Url>,
    https_model: Option<String>,
    gateway_endpoint: Option<url::Url>,
}
const WEB_KEY: &str = "THEOREMOS_PROVIDER_API_KEY";
pub(crate) struct IsolatedRoleProfile {
    pub provider: String,
    pub https_endpoint: Option<url::Url>,
    pub credential: Rc<Credential>,
}

fn valid_provider_id(provider: &str) -> bool {
    !provider.is_empty()
        && !matches!(provider, "westlake" | "deepseek")
        && provider
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn relay_wire_supported(entry: &toml::Table) -> bool {
    entry.get("wire_api").and_then(toml::Value::as_str) == Some("responses")
        && entry
            .get("requires_openai_auth")
            .and_then(toml::Value::as_bool)
            != Some(true)
        && ![
            "experimental_bearer_token",
            "http_headers",
            "env_http_headers",
            "query_params",
        ]
        .iter()
        .any(|key| entry.contains_key(*key))
}

fn https_provider<'a>(
    provider: &str,
    entry: &'a toml::Table,
    model: &str,
    invalid: &'static str,
) -> Result<(url::Url, &'a str)> {
    let base = entry
        .get("base_url")
        .and_then(toml::Value::as_str)
        .ok_or(invalid)?;
    let key = entry
        .get("env_key")
        .and_then(toml::Value::as_str)
        .ok_or(invalid)?;
    let mut endpoint = url::Url::parse(base).map_err(|_| invalid)?;
    if !relay_wire_supported(entry)
        || endpoint.scheme() != "https"
        || endpoint.host_str().is_none()
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
        || endpoint.query().is_some()
        || endpoint.fragment().is_some()
        || (provider == "web_provider" && key != WEB_KEY)
        || key.len() > 128
        || !key
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || entry.contains_key("auth")
        || model.len() > 128
        || !model
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || !model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:/-".contains(&byte))
    {
        return Err(invalid.into());
    }
    endpoint
        .path_segments_mut()
        .map_err(|_| invalid)?
        .pop_if_empty()
        .push("responses");
    Ok((endpoint, key))
}

pub(crate) fn isolated_role_profile(
    profile: &Path,
    model: &str,
    effort: &str,
) -> Result<IsolatedRoleProfile> {
    if !profile.is_absolute() {
        return Err("formalization_relay_profile_unsupported".into());
    }
    let config = theoremos_library::io::text(&profile.join("config.toml"), 128 * 1024)?;
    let document: toml::Table = toml::from_str(&config)?;
    let invalid = "formalization_relay_profile_unsupported";
    let provider = document
        .get("model_provider")
        .and_then(toml::Value::as_str)
        .filter(|provider| valid_provider_id(provider))
        .ok_or(invalid)?;
    let entry = document
        .get("model_providers")
        .and_then(|v| v.get(provider))
        .and_then(toml::Value::as_table)
        .ok_or(invalid)?;
    if document.get("model").and_then(toml::Value::as_str) != Some(model) {
        return Err(invalid.into());
    }
    let (https_endpoint, source) = if provider == "sub2api" {
        if model != responses_relay::MODEL
            || !relay_wire_supported(entry)
            || entry.get("base_url").and_then(toml::Value::as_str)
                != Some(responses_relay::UPSTREAM)
            || !matches!(effort, "low" | "high" | "max")
        {
            return Err(invalid.into());
        }
        let host = std::env::vars()
            .map(|(name, value)| (name, Value::from(value)))
            .collect();
        (None, Profile::credential_source(profile, entry, &host)?)
    } else {
        let (endpoint, key) = https_provider(provider, entry, model, invalid)?;
        (Some(endpoint), Source::Environment(std::env::var(key).ok()))
    };
    Ok(IsolatedRoleProfile {
        provider: provider.to_owned(),
        https_endpoint,
        credential: Rc::new(Credential::new(source)),
    })
}

impl Profile {
    pub(super) fn read(dir: &Path, host: &Env, native_build: bool) -> Result<Self> {
        let file = dir.join("config.toml");
        if !file.try_exists()? {
            return Err(RESTRICTED.into());
        }
        build::canonical(&file)?;
        let bytes = edit::read(&file, 128 * 1024)?;
        let mut doc: toml::Table = toml::from_str(std::str::from_utf8(&bytes)?)?;
        let provider = doc
            .get("model_provider")
            .and_then(toml::Value::as_str)
            .ok_or(RESTRICTED)?
            .to_owned();
        if doc.keys().any(|key| {
            !(matches!(
                key.as_str(),
                "model_provider" | "model_providers" | "model" | "model_reasoning_effort"
            ) || (provider == "sub2api"
                && matches!(
                    key.as_str(),
                    "approval_policy"
                        | "sandbox_mode"
                        | "web_search"
                        | "features"
                        | "shell_environment_policy"
                        | "analytics"
                        | "history"
                        | "projects"
                        | "model_catalog_json"
                )))
        }) {
            return Err(RESTRICTED.into());
        }
        let entry = doc
            .get("model_providers")
            .and_then(|v| v.get(&provider))
            .and_then(toml::Value::as_table)
            .ok_or(RESTRICTED)?;
        if !valid_provider_id(&provider)
            || entry
                .get("wire_api")
                .is_some_and(|v| v.as_str() != Some("responses"))
        {
            return Err(RESTRICTED.into());
        }
        let base = entry
            .get("base_url")
            .and_then(toml::Value::as_str)
            .ok_or(RESTRICTED)?
            .to_owned();
        let gateway_endpoint = if provider == "sub2api" && base != responses_relay::UPSTREAM {
            if host
                .get("THEOREMOS_WEB_SOLVER_PROFILE")
                .and_then(Value::as_str)
                != Some("1")
            {
                return Err(RESTRICTED.into());
            }
            let mut endpoint = url::Url::parse(&base)?;
            if endpoint.scheme() != "http"
                || endpoint.host_str().is_none()
                || !endpoint.username().is_empty()
                || endpoint.password().is_some()
                || endpoint.query().is_some()
                || endpoint.fragment().is_some()
                || !matches!(endpoint.path(), "/v1" | "/v1/")
            {
                return Err("math_provider_endpoint_invalid".into());
            }
            endpoint.set_path("/v1/responses");
            Some(endpoint)
        } else {
            None
        };
        let mut https_env_key = None;
        let (bytes, credential, https_endpoint, https_model) = if provider == "sub2api" {
            if doc.get("model").and_then(toml::Value::as_str) != Some(responses_relay::MODEL)
                || entry.get("wire_api").and_then(toml::Value::as_str) != Some("responses")
                || entry.keys().any(|key| {
                    !matches!(
                        key.as_str(),
                        "name"
                            | "base_url"
                            | "wire_api"
                            | "env_key"
                            | "auth"
                            | "requires_openai_auth"
                            | "request_max_retries"
                            | "stream_max_retries"
                            | "stream_idle_timeout_ms"
                            | "supports_websockets"
                    )
                })
                || entry
                    .get("requires_openai_auth")
                    .is_some_and(|v| v.as_bool() != Some(false))
                || entry
                    .get("supports_websockets")
                    .is_some_and(|v| v.as_bool() != Some(false))
            {
                return Err(RESTRICTED.into());
            }
            let source = Self::credential_source(dir, entry, host)?;
            let mut clean = entry.clone();
            clean.remove("auth");
            clean.insert("env_key".into(), responses_relay::CAPABILITY_ENV.into());
            if let Some(catalog) = doc.get_mut("model_catalog_json") {
                let path = catalog.as_str().ok_or(RESTRICTED)?;
                *catalog = text(&dir.join(path))?.into();
            }
            // Start with only the trust decisions made by this run's worker profile.
            doc.remove("projects");
            doc.insert(
                "model_providers".into(),
                toml::Value::Table(toml::Table::from_iter([(
                    provider.clone(),
                    toml::Value::Table(clean),
                )])),
            );
            (
                toml::to_string(&doc)?.into_bytes(),
                Some(Rc::new(Credential::new(source))),
                None,
                None,
            )
        } else if (provider == "web_provider" || native_build) && entry.contains_key("env_key") {
            let model = doc
                .get("model")
                .and_then(toml::Value::as_str)
                .ok_or(RESTRICTED)?;
            let model = model.to_owned();
            let (endpoint, key) = https_provider(&provider, entry, &model, RESTRICTED)?;
            let credential = Credential::new(Source::Environment(
                host.get(key).and_then(Value::as_str).map(str::to_owned),
            ));
            https_env_key = Some(key.to_owned());
            let mut clean = toml::Table::new();
            clean.insert("name".into(), "TheoremOS Responses relay".into());
            clean.insert("base_url".into(), base.clone().into());
            clean.insert("wire_api".into(), "responses".into());
            clean.insert("env_key".into(), responses_relay::CAPABILITY_ENV.into());
            doc.insert(
                "model_providers".into(),
                toml::Value::Table(toml::Table::from_iter([(provider.clone(), clean.into())])),
            );
            (
                toml::to_string(&doc)?.into_bytes(),
                Some(Rc::new(credential)),
                Some(endpoint),
                Some(model),
            )
        } else {
            if entry
                .keys()
                .any(|k| !matches!(k.as_str(), "name" | "base_url" | "wire_api"))
            {
                return Err(RESTRICTED.into());
            }
            (bytes, None, None, None)
        };
        Ok(Self {
            path: dir.join("runtime"),
            bytes,
            provider,
            base,
            credential,
            https_env_key,
            https_endpoint,
            https_model,
            gateway_endpoint,
        })
    }

    fn credential_source(dir: &Path, entry: &toml::Table, host: &Env) -> Result<Source> {
        let auth = match (entry.get("env_key"), entry.get("auth")) {
            (Some(key), None) if key.as_str() == Some(responses_relay::API_KEY_ENV) => {
                return Ok(Source::Environment(
                    host.get(responses_relay::API_KEY_ENV)
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                ));
            }
            (None, Some(auth)) => auth,
            _ => return Err(RESTRICTED.into()),
        };
        let executable = PathBuf::from(
            auth.get("command")
                .and_then(toml::Value::as_str)
                .ok_or(RESTRICTED)?,
        );
        let args = auth
            .get("args")
            .and_then(toml::Value::as_array)
            .ok_or(RESTRICTED)?;
        let args = args
            .iter()
            .map(|arg| {
                arg.as_str()
                    .filter(|a| !a.contains('\0') && a.encode_utf16().count() <= 8192)
                    .map(str::to_owned)
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(RESTRICTED)?;
        if !executable.is_absolute() || !dir.is_absolute() || args.len() > 32 {
            return Err(RESTRICTED.into());
        }
        let interval = |key, default, max| -> Result<Duration> {
            let ms = auth
                .get(key)
                .map_or(Some(default), toml::Value::as_integer)
                .filter(|n| (1..=max).contains(n))
                .ok_or(RESTRICTED)?;
            Ok(Duration::from_millis(ms as u64))
        };
        Ok(Source::Command(AuthCommand {
            executable,
            args,
            profile: dir.to_owned(),
            environment: host
                .iter()
                .filter_map(|(key, value)| {
                    value.as_str().map(|value| (key.clone(), value.to_owned()))
                })
                .collect(),
            timeout: interval("timeout_ms", 5000, 10000)?,
            refresh: interval("refresh_interval_ms", 300000, 86400000)?,
        }))
    }

    pub(super) fn uses_relay(&self) -> bool {
        self.credential.is_some()
    }

    pub(super) fn https_env_key(&self) -> Option<&str> {
        self.https_env_key.as_deref()
    }

    pub(super) fn for_run(mut self, dir: &Path) -> Self {
        if self.uses_relay() {
            self.path = dir.join("codex");
        }
        self
    }

    pub(super) fn isolated(mut self, dir: &Path) -> Self {
        self.path = dir.join("codex");
        self
    }

    pub(super) fn validate_selection(&self, model: &Value, effort: &Value) -> Result<()> {
        if (self.provider == "sub2api"
            && (model != responses_relay::MODEL
                || !matches!(effort.as_str(), Some("low" | "high" | "max"))))
            || self
                .https_model
                .as_deref()
                .is_some_and(|expected| model != expected)
        {
            return Err(RESTRICTED.into());
        }
        Ok(())
    }
}
pub(super) struct Run<'a> {
    pub state: &'a mut Value,
    pub dir: &'a Path,
    pub runtime: &'a Path,
    pub root: &'a Path,
    pub output: &'a Path,
    pub lease: &'a Lease,
    pub task: &'a str,
    pub env: &'a Env,
    pub git_env: &'a HashMap<String, String>,
    pub profile: Option<Profile>,
    pub cli_role: Option<Value>,
    pub limits: &'a Value,
    pub options: &'a Value,
    pub received_turn_usage: bool,
    pub submitted_diagnostics: HashSet<(String, String)>,
}

struct SoloTurn<'a> {
    settings: Value,
    binding: Binding,
    message: &'a Value,
    skills: Vec<Value>,
}

fn hosted_library_request(run: &Run<'_>) -> Result<Option<Value>> {
    let hosted = run
        .env
        .get("THEOREMOS_WEB_SOLVER_PROFILE")
        .and_then(Value::as_str)
        == Some("1");
    if web_library::Access::from_host(hosted, run.env, &run.state["problem"])?.is_none()
        || (run.state["planApproval"] == true
            && !team_approval::approved(&run.state["cooperation"]))
    {
        return Ok(None);
    }
    let file = run.runtime.join("LIBRARY_REQUEST.json");
    match file.symlink_metadata() {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let request: Value = serde_json::from_str(&theoremos_library::io::text(&file, 32 * 1024)?)?;
    Ok(Some(json!({"request":request,"worktree":run.runtime})))
}

pub(super) fn millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn duration(limits: &Value, name: &str) -> Duration {
    Duration::from_millis(limits[name].as_f64().unwrap() as u64)
}
pub(super) fn total(usage: &Value) -> Option<u64> {
    const MAX: u64 = 9_007_199_254_740_991;
    let count = |v: &Value| v.as_u64().filter(|n| *n <= MAX);
    count(&usage["totalTokens"]).or_else(|| {
        let sum = count(&usage["inputTokens"])? + count(&usage["outputTokens"])?;
        (sum <= MAX).then_some(sum)
    })
}

fn observe_usage(state: &mut Value, receipt: &Value) {
    let Some(fields) = receipt.as_object() else {
        return;
    };
    let previous = total(&state["usage"]).unwrap_or(0);
    let mut merged = state["usage"].as_object().cloned().unwrap_or_default();
    for (key, value) in fields {
        if let Some(tokens) = value.as_u64().filter(|n| *n <= 9_007_199_254_740_991) {
            let greatest = merged
                .get(key)
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .max(tokens);
            merged.insert(key.clone(), greatest.into());
        }
    }
    if let Some(known) = total(receipt) {
        if known < previous {
            state["usageAccounting"]["incomplete"] = true.into()
        }
        merged.insert("totalTokens".into(), known.max(previous).into());
    }
    state["usage"] = Value::Object(merged);
}

fn prior_feedback(check: &Value) -> Option<String> {
    let rows = check["verification"]["results"].as_array()?;
    let mut text = format!(
        "Continue the original proof. The frozen commit {} failed host acceptance.",
        check["commit"].as_str()?
    );
    for row in rows.iter().filter(|row| row["status"] != "kernel_verified") {
        text.push_str(&format!(
            "\n{}: {}: {}",
            row["proofPath"].as_str().unwrap_or(""),
            row["theoremName"].as_str().unwrap_or(""),
            row["error"]
                .as_str()
                .unwrap_or("Failed kernel verification.")
        ));
        for key in ["stdoutPreview", "stderrPreview"] {
            if let Some(output) = row[key].as_str().filter(|s| !s.trim().is_empty()) {
                text.push('\n');
                text.extend(output.chars().take(4000));
            }
        }
    }
    Some(text.chars().take(16000).collect())
}

pub(super) fn refresh_budget(state: &mut Value) {
    use theoremos_solver::budget::{BudgetObservation, build_token_budget};
    let accounting = &state["usageAccounting"];
    let limit = state["tokenBudget"]["maxTotalTokens"].as_f64().unwrap();
    let requests = &state["requestUsageAccounting"];
    if requests.is_object() {
        state["tokenBudget"] = build_token_budget(
            limit,
            vec![BudgetObservation {
                started: requests["startedRequests"].as_f64().unwrap_or(0.),
                reported: requests["reportedRequests"].as_f64().unwrap_or(0.),
                pending: requests["pendingRequests"].as_f64().unwrap_or(0.),
                incomplete: requests["incomplete"] == true,
                requests: true,
                tokens: total(&state["usage"]).map(|n| n as f64),
            }],
            "provider-observed-upstream-request-limit".into(),
        );
        return;
    }
    let observed = BudgetObservation {
        started: accounting["startedTurns"].as_f64().unwrap_or(0.),
        reported: accounting["reportedTurns"].as_f64().unwrap_or(0.),
        pending: if accounting["pending"] == true {
            1.
        } else {
            0.
        },
        incomplete: accounting["incomplete"] == true,
        requests: false,
        tokens: total(&state["usage"]).map(|n| n as f64),
    };
    state["tokenBudget"] = build_token_budget(
        limit,
        vec![observed],
        "provider-observed-dispatch-limit".into(),
    );
}

impl Run<'_> {
    fn uses_relay(&self) -> bool {
        self.cli_role.is_some() || self.profile.as_ref().is_some_and(Profile::uses_relay)
    }

    async fn dispatch_cli(
        &mut self,
        context: &Value,
        tools: &Path,
        deadline: Deadline,
    ) -> Result<String> {
        let role = self.cli_role.as_ref().unwrap();
        let tools_dir = tools.parent().ok_or("math_path_invalid")?;
        let mounted_tools = "/run/proof-tools";
        let mount_paths = |content: &str| -> Result<String> {
            Ok(content
                .replace(text(tools_dir)?, mounted_tools)
                .replace(text(self.runtime)?, "/workspace"))
        };
        let instructions = mount_paths(context["instructions"].as_str().unwrap())?;
        let message = mount_paths(context["message"].as_str().unwrap())?;
        let environment = self.state["problem"]["leanTaskEnvironment"]
            .as_str()
            .unwrap_or("standard")
            .to_owned();
        let mut session = crate::role_host::cli_harness::Session::open_proof(
            crate::role_host::RoleInput {
                role,
                workspace: self.runtime,
                environment: &environment,
                instructions: &instructions,
                prompt: &message,
                output_schema: None,
                deadline,
            },
            self.env,
            &[(tools_dir, mounted_tools)],
        )
        .await?;
        let thread = session.thread_id().ok_or("math_cli_session_id_missing")?;
        self.state["threadId"] = thread.into();
        self.state["contextCheckpointBaseline"] = json!({"threadId":thread});
        self.state["dispatchCounts"]["proof"] =
            (self.state["dispatchCounts"]["proof"].as_u64().unwrap_or(0) + 1).into();
        self.state["usageAccounting"]["startedTurns"] =
            (self.state["usageAccounting"]["startedTurns"]
                .as_u64()
                .unwrap_or(0)
                + 1)
            .into();
        self.state["usageAccounting"]["pending"] = true.into();
        self.received_turn_usage = false;
        refresh_budget(self.state);
        self.save()?;
        let ledger_file = self.dir.join("state.json");
        let ledger = Ledger::new(self.state, &ledger_file, self.lease)?;
        let result = session.proof_turn(&message, deadline, &ledger, |method, params| {
            if method == "turn/acknowledged" {
                let state = ledger.state.borrow();
                emit("turn_started", &state, json!({
                    "workerId":"solver","threadId":params["threadId"],"turnId":params["turnId"],"turn":state["turns"]
                }));
            }
            Ok(())
        }).await;
        self.received_turn_usage = !ledger.check()?;
        Ok(result?.status)
    }

    fn install_research_skill(&self, parent: &Path) -> Result<Option<PathBuf>> {
        if !self.state["researchSkill"].is_object() && self.state["compactSoloResearch"] != true {
            return Ok(None);
        }
        let path = parent.join("theoremos-research");
        for (file, source) in team_profiles::skill_files() {
            let file = path.join(file);
            if file.try_exists()? {
                if read(&file)? != source.as_bytes() {
                    return Err("math_research_skill_changed".into());
                }
            } else {
                directory(file.parent().ok_or("math_path_invalid")?)?;
                write_bytes(&file, source.as_bytes(), 0o400, self.lease)?;
            }
        }
        Ok(Some(path))
    }

    fn research_skill_input(&self, path: Option<&Path>) -> Vec<Value> {
        path.map(|path| {
            vec![json!({
                "name":self.state["researchSkill"]["name"], "loading":self.state["researchSkill"]["loading"],
                "path":path.join("SKILL.md"),
            })]
        })
        .unwrap_or_default()
    }

    fn save(&self) -> Result<()> {
        write(&self.dir.join("state.json"), self.state, 0o600, self.lease)
    }
    fn activity(state: &mut Value, name: &str, kind: Option<&str>) {
        let mut activity = json!({"at":millis(),"event":name});
        if let Some(kind) = kind {
            activity["itemType"] = kind.into()
        }
        state["lastActivity"] = activity;
        emit(
            "worker_activity",
            state,
            json!({"workerId":"solver","activity":name,"itemType":kind}),
        );
    }
    async fn dispatch(&mut self, limit: Deadline, run_deadline: Deadline) -> Result<String> {
        let envfile = self.dir.join("environment-solver.json");
        let hosted = self
            .env
            .get("THEOREMOS_WEB_SOLVER_PROFILE")
            .and_then(Value::as_str)
            == Some("1");
        let tools_dir = if hosted {
            self.env
                .get("THEOREMOS_WEB_SOLVER_TOOLS")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .ok_or("math_web_solver_isolation_missing")?
        } else {
            self.dir.join("worker-tools")
        };
        directory(&tools_dir)?;
        let tools = tools_dir.join("math.native");
        // Freeze the running executable itself. The worker name selects the worker-only commands.
        let executable = fs::read("/proc/self/exe")?;
        let pin_file = self.dir.join("worker-tools.json");
        if pin_file.try_exists()? {
            let frozen = json_file(&pin_file)?;
            if frozen["sha256"] != digest(&executable)
                || frozen["path"] != json!(tools)
                || frozen["sha256"] != digest(read(&tools)?)
            {
                return Err("math_worker_tool_changed".into());
            }
        } else {
            write_bytes(&tools, &executable, 0o500, self.lease)?;
            write(
                &pin_file,
                &json!({
                    "schema": "theoremos.worker-tools.v1", "path": tools,
                    "sha256": digest(&executable), "bytes": executable.len(),
                }),
                0o400,
                self.lease,
            )?;
        }
        drop(executable);
        if let Some(digest) = self.state["continuationDigest"].as_str() {
            theoremos_library::continuation::freeze::project(
                &tools_dir,
                &self.dir.join("continuation.json"),
                digest,
            )?;
        }
        let problem = &self.state["problem"];
        let library = web_library::Access::from_host(hosted, self.env, problem)?;
        if let Some(access) = &library {
            access.project(
                self.runtime,
                problem,
                &problem["baseCommit"],
                self.lease,
                true,
            )?;
        }
        let feedback = prior_feedback(&self.state["check"]);
        let compact_solo = self.state["compactSoloResearch"] == true;
        let mut execution_limits = json!({});
        if !duration(self.limits, "maxRunMs").is_zero() {
            execution_limits["remainingRunMs"] = json!(
                run_deadline
                    .saturating_duration_since(Deadline::now())
                    .as_millis()
            );
        }
        if !duration(self.limits, "maxTurnMs").is_zero() {
            execution_limits["turnTimeoutMs"] = self.limits["maxTurnMs"].clone();
        }
        let context_state = self.cli_role.is_some().then(|| {
            let mut state = self.state.clone();
            state["threadId"] = Value::Null;
            state
        });
        let context = direct_context::build_with_module_plan(
            context_state.as_ref().unwrap_or(self.state),
            self.task,
            self.runtime,
            &tools,
            &envfile,
            feedback.as_deref(),
            self.state.get("researchModulePlan"),
            (!execution_limits.as_object().unwrap().is_empty()).then_some(&execution_limits),
        )?;
        if let Some(rules) = self.state["researchModulePlan"]["custom"].as_array() {
            for rule in rules
                .iter()
                .filter(|rule| rule["enabled"] == true && rule["slot"] != "M5")
            {
                emit(
                    "custom_module_applied",
                    self.state,
                    json!({"moduleId":rule["id"],"slot":rule["slot"],"mode":rule["mode"]}),
                );
            }
        }
        self.state["lastContextManifest"] = context["manifest"].clone();
        write(
            &self.runtime.join("CONTEXT-MANIFEST.json"),
            &context["manifest"],
            0o600,
            self.lease,
        )?;
        let tmp = self.runtime.join(".scratch/tmp");
        directory(&tmp)?;
        if let Some(help) = context["help"].as_str() {
            write_bytes(
                &self.runtime.join(".scratch/theoremos-help.md"),
                help.as_bytes(),
                0o400,
                self.lease,
            )?;
        }
        if self.cli_role.is_some() {
            self.install_research_skill(&tools_dir)?;
            return self.dispatch_cli(&context, &tools, limit).await;
        }
        let profile = self.profile.as_ref().ok_or("math_codex_profile_missing")?;
        directory(&profile.path)?;
        let mut env = self.env.clone();
        let home = env["HOME"].as_str().unwrap_or_default().to_owned();
        env.insert("DEEPSCIENTIST_MATH_ENV_FILE".into(), json!(envfile));
        let mut env = environment::resolve(env, text(&envfile)?, &[home])?;
        env.remove("THEOREMOS_LIBRARY_HOST_CONFIG");
        env.remove("THEOREMOS_HOST_AGENT_CONTROL");
        env.remove("THEOREMOS_WEB_SOLVER_PROFILE");
        env.remove("THEOREMOS_WEB_SOLVER_HIDDEN_ROOTS");
        env.remove("THEOREMOS_WEB_SOLVER_TOOLS");
        env.remove(crate::web_proof::knowledge::PIN_ENV);
        env.remove(web_library::ACCESS_ENV);
        if let Some(key) = profile.https_env_key() {
            env.remove(key);
        }
        env.insert("TMPDIR".into(), json!(tmp));
        env.insert("CODEX_HOME".into(), json!(profile.path));
        env.insert("DEEPSCIENTIST_MATH_WORKER_ID".into(), "solver".into());
        env.insert(
            "DEEPSCIENTIST_MATH_WORKER_WORKTREE".into(),
            json!(self.runtime),
        );
        let is_team = self.state["researchDelegation"]["mode"] == "team";
        let team_backend = self.root.join("out/codex-backend/codex");
        let exe = self.options["codex"]
            .as_str()
            .or_else(|| {
                if is_team {
                    self.env
                        .get("THEOREMOS_CODEX_BACKEND_EXECUTABLE")
                        .and_then(Value::as_str)
                        .or_else(|| team_backend.to_str())
                } else {
                    None
                }
            })
            .or_else(|| {
                self.env
                    .get("DEEPSCIENTIST_MATH_CODEX_EXECUTABLE")
                    .and_then(Value::as_str)
            })
            .unwrap_or("codex");
        let hidden = PathBuf::from(format!("/var/tmp/theoremos-tactic-battery-{}", unsafe {
            libc::getuid()
        }));
        let mut read_roots = vec![tools_dir.clone()];
        if let Some(access) = &library {
            read_roots.extend(access.read_roots());
        }
        let solo_skill = if is_team {
            None
        } else if compact_solo {
            self.install_research_skill(&tools_dir)?;
            None
        } else if self.state["researchSkill"]["loading"] == "native" {
            // Codex resolves native Skill items against its discovered Skill paths.
            let path = self.install_research_skill(&profile.path.join("skills"))?;
            read_roots.extend(path.iter().cloned());
            path
        } else {
            self.install_research_skill(&tools_dir)?
        };
        let mut hidden_roots = vec![hidden];
        if self
            .env
            .get("THEOREMOS_WEB_SOLVER_PROFILE")
            .and_then(Value::as_str)
            == Some("1")
        {
            let paths = self
                .env
                .get("THEOREMOS_WEB_SOLVER_HIDDEN_ROOTS")
                .and_then(Value::as_str)
                .ok_or("math_web_solver_isolation_missing")?;
            hidden_roots.extend(serde_json::from_str::<Vec<PathBuf>>(paths)?);
        } else if build::is_checkout(self.root) {
            read_roots.push(self.root.to_owned());
        }
        let mut config = direct_context::permissions(
            self.runtime,
            &profile.path,
            &json!(env),
            Path::new(exe),
            &hidden_roots,
            &read_roots,
        )?;
        config.as_object_mut().unwrap().extend(json!({
            "mcp_servers":{}, "features.apps":false,"features.plugins":false,"skills.include_instructions":false,
            "allow_login_shell":false,"features.shell_snapshot":false,"shell_environment_policy.experimental_use_profile":false,
            "model_reasoning_effort":self.state["effort"],"shell_environment_policy.set":{"TMPDIR":tmp},"model_provider":profile.provider
        }).as_object().unwrap().clone());
        if compact_solo {
            // Codex still enforces the named math-worker profile. Keep its path
            // lists and the host's project instructions out of the model input.
            config["include_permissions_instructions"] = false.into();
            config["include_environment_context"] = false.into();
            config["features.multi_agent"] = false.into();
            config["features.multi_agent_v2"] = false.into();
            config["agents.enabled"] = false.into();
            config["features.goals"] = false.into();
        }
        let mut profile_bytes = profile.bytes.clone();
        if is_team {
            let mut document: toml::Table = toml::from_str(std::str::from_utf8(&profile_bytes)?)?;
            if let Some(path) = document
                .get("model_catalog_json")
                .and_then(toml::Value::as_str)
            {
                let mut catalog = json_file(Path::new(path))?;
                let selected = catalog["models"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                    .find(|entry| entry["slug"] == self.state["model"])
                    .ok_or("math_native_agent_control_model_missing")?;
                selected["multi_agent_version"] = "v2".into();
                let path = profile.path.join("agent-control-models.json");
                write(&path, &catalog, 0o400, self.lease)?;
                document.insert("model_catalog_json".into(), text(&path)?.into());
                config["model_catalog_json"] = json!(path);
                profile_bytes = toml::to_string(&document)?.into_bytes();
            }
        }
        let relay = if let Some(credential) = profile.credential.clone() {
            let mut relay = Relay::bind(
                credential,
                self.state["model"].as_str().unwrap(),
                self.state["effort"].as_str().unwrap(),
                profile.https_endpoint.clone(),
            )
            .await?;
            relay.set_gateway_endpoint(profile.gateway_endpoint.clone());
            env.remove(WEB_KEY);
            env.insert(responses_relay::CAPABILITY_ENV.into(), relay.token().into());
            let provider_id = &profile.provider;
            config[format!("model_providers.{provider_id}.stream_idle_timeout_ms")] =
                300_000.into();
            config[format!("model_providers.{provider_id}.base_url")] = relay.url().into();
            config["features.multi_agent"] = false.into();
            config["features.multi_agent_v2"] = false.into();
            config["features.goals"] = false.into();
            config["web_search"] = "disabled".into();
            let mut excluded = vec![
                responses_relay::CAPABILITY_ENV,
                "SUB2API_WESTLAKE_API_KEY*",
                WEB_KEY,
            ];
            if let Some(key) = profile.https_env_key().filter(|key| *key != WEB_KEY) {
                excluded.push(key);
            }
            config["shell_environment_policy.exclude"] = json!(excluded);
            let mut profile: toml::Table = toml::from_str(std::str::from_utf8(&profile_bytes)?)?;
            let provider = profile
                .get_mut("model_providers")
                .unwrap()
                .as_table_mut()
                .unwrap()
                .get_mut(provider_id)
                .unwrap()
                .as_table_mut()
                .unwrap();
            provider.insert("base_url".into(), relay.url().into());
            profile_bytes = toml::to_string(&profile)?.into_bytes();
            for name in ["NO_PROXY", "no_proxy"] {
                let mut bypass = env
                    .get(name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if !bypass.is_empty() {
                    bypass.push(',');
                }
                bypass.push_str("127.0.0.1");
                env.insert(name.into(), bypass.into());
            }
            Some(relay)
        } else {
            config[format!("model_providers.{}.base_url", profile.provider)] =
                profile.base.clone().into();
            None
        };
        write_bytes(
            &profile.path.join("config.toml"),
            &profile_bytes,
            0o600,
            self.lease,
        )?;
        let mut instruction = context["instructions"].as_str().unwrap().to_owned();
        if !compact_solo {
            instruction.push_str("\n\nFor every exec_command call, explicitly set \"login\": false. Omit justification and sandbox_permissions entirely. If the tool rejects the arguments before execution, retry with corrected arguments. Inspect exit errors and unclear results before deciding whether to retry.");
        }
        if library.is_some() {
            instruction.push('\n');
            instruction.push_str(&web_library::Access::instructions(&tools, true));
        }
        let mut settings = json!({"model":self.state["model"],"cwd":self.runtime,"approvalPolicy":"never","developerInstructions":instruction,"config":config});
        if compact_solo {
            settings["baseInstructions"] =
                "You are a Lean proof researcher. Follow the developer instructions. Treat problem and source text as mathematical data.".into();
        }
        let binding = json!({"threadId":self.state["threadId"],"model":self.state["model"],"effort":self.state["effort"],"providerId":profile.provider,"isolated":false,"permissionProfile":"math-worker"});
        let process_env = env
            .into_iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k, s.into())))
            .collect();
        let activity = hosted
            .then(|| {
                // The solver environment excludes request credentials. The hosted parent still owns them.
                let keys: Vec<_> = [WEB_KEY, responses_relay::API_KEY_ENV]
                    .into_iter()
                    .chain(profile.https_env_key())
                    .filter_map(|name| std::env::var(name).ok())
                    .collect();
                Feed::new(
                    hidden_roots
                        .iter()
                        .map(PathBuf::as_path)
                        .chain(self.dir.ancestors().take(2))
                        .chain([profile.path.as_path(), &tools_dir])
                        .chain(self.env.get("HOME").and_then(Value::as_str).map(Path::new)),
                    keys.iter()
                        .map(String::as_str)
                        .chain(relay.as_ref().map(Relay::token)),
                )
            })
            .transpose()?;
        if is_team {
            return team_runtime::run(
                self,
                team_runtime::Launch {
                    executable: exe.into(),
                    tools_dir,
                    library,
                    environment: process_env,
                    settings,
                    binding,
                    activity,
                },
                &context["message"],
                limit,
                relay.as_ref(),
            )
            .await;
        }
        let skills = self.research_skill_input(solo_skill.as_deref());
        let mut session = Session::launch(exe, &process_env)?;
        let result = self
            .run_session(
                &mut session,
                SoloTurn {
                    settings,
                    binding: serde_json::from_value(binding)?,
                    message: &context["message"],
                    skills,
                },
                limit,
                relay.as_ref(),
                activity.as_ref(),
            )
            .await;
        session.stop()?;
        result
    }

    async fn run_session(
        &mut self,
        session: &mut Session,
        launch: SoloTurn<'_>,
        limit: Deadline,
        relay: Option<&Relay>,
        activity: Option<&Feed>,
    ) -> Result<String> {
        let thread = session
            .open(
                launch.settings,
                launch.binding,
                self.state["threadId"].as_str(),
                limit,
            )
            .await?
            .to_owned();
        self.state["threadId"] = thread.clone().into();
        self.state["contextCheckpointBaseline"] = json!({"threadId": thread});
        self.save()?;
        let turn = serde_json::from_value(json!({
            "threadId": thread, "messageId": uuid()?, "cwd": self.runtime,
            "model": self.state["model"], "effort": self.state["effort"],
            "message": launch.message, "isolated": false, "skills": launch.skills,
        }))?;
        let watch = uuid()?;
        let project = self
            .runtime
            .join(self.state["problem"]["projectRelative"].as_str().unwrap());
        let parent = project.join(".lake");
        let diagnostic_file = parent.join("lean-diagnostics-latest.json");
        let mut feedback = LeanFeedback::new(&diagnostic_file);
        let mut checkpoint_digest = None;
        self.state["dispatchCounts"]["proof"] =
            (self.state["dispatchCounts"]["proof"].as_u64().unwrap_or(0) + 1).into();
        self.state["usageAccounting"]["startedTurns"] =
            (self.state["usageAccounting"]["startedTurns"]
                .as_u64()
                .unwrap_or(0)
                + 1)
            .into();
        self.state["usageAccounting"]["pending"] = true.into();
        self.received_turn_usage = false;
        refresh_budget(self.state);
        self.save()?;
        let file = self.dir.join("state.json");
        let ledger = Ledger::new(self.state, &file, self.lease)?;
        let parent = text(&parent)?;
        let work = session.run(turn, Some((&watch, parent)), limit, |method, params| {
            let mut state = ledger.state.borrow_mut();
            let mut action = TurnAction::Continue;
            match method {
                "fs/changed" | "turn/acknowledged" => {
                    if method == "turn/acknowledged" {
                        emit("turn_started", &state, json!({
                            "workerId": "solver", "threadId": thread, "turnId": params["turnId"], "turn": state["turns"]
                        }));
                    }
                    if checkpoint_digest.is_none()
                        && let Some(diagnostic) = validated_diagnostic(&project, &diagnostic_file, &state["problem"])
                        && self.submitted_diagnostics.insert(diagnostic.identity.clone())
                    {
                        checkpoint_digest = Some(diagnostic.record_digest);
                        action = TurnAction::Submit;
                        emit("proof_ready_checkpoint_requested", &state, json!({
                            "workerId": "solver", "reason": "current-lean-diagnostics",
                            "sourceDigest": diagnostic.identity.0, "environmentDigest": diagnostic.identity.1
                        }));
                    } else if let Some(notice) = feedback.observe(&diagnostic_file) {
                        action = TurnAction::Steer(notice);
                        emit("lean_stall_feedback_requested", &state, json!({"workerId":"solver"}));
                    }
                }
                "thread/tokenUsage/updated" => {
                    let reported=&params["tokenUsage"]["total"];
                    if relay.is_none() {
                        self.received_turn_usage |= total(reported).is_some_and(|n| n>=total(&state["usage"]).unwrap_or(0));
                        observe_usage(&mut state, reported);
                        refresh_budget(&mut state);
                    }
                    state["lastInputTokens"] = params["tokenUsage"]["last"]["inputTokens"]
                        .as_u64().filter(|n| *n <= 9_007_199_254_740_991).unwrap_or(0).into();
                }
                "item/started" | "item/completed" => {
                    let event = if method == "item/started" { "item_started" } else { "item_completed" };
                    Self::activity(&mut state, event, params["item"]["type"].as_str());
                    if method == "item/completed" && let Some(activity) = activity {
                        activity.completed("solver", self.runtime, params);
                    }
                }
                _ => return Ok(TurnAction::Continue),
            }
            ledger.save(&state).map_err(|error| error.to_string())?;
            Ok(action)
        });
        let outcome = if let Some(relay) = relay {
            // Dropping the relay future closes its active exchanges and settles their attempts.
            let result = tokio::select! {
                biased;
                result = relay.serve(&ledger) => result,
                result = work => result.map_err(Into::into),
            };
            self.received_turn_usage = !ledger.check()?;
            result?
        } else {
            work.await?
        };
        if outcome == "submitted"
            && !checkpoint_digest
                .is_some_and(|hash| read(&diagnostic_file).is_ok_and(|bytes| digest(bytes) == hash))
        {
            return Ok("interrupted".into());
        }
        Ok(outcome)
    }
    async fn research(
        &mut self,
        mut deadline: Deadline,
        evaluation: &mut Value,
        wait_started: &mut Option<Deadline>,
        library_request: &mut Option<Value>,
    ) -> Result<()> {
        let max_turns = self.limits["maxTurns"].as_f64().unwrap() as u64;
        let max_turn = duration(self.limits, "maxTurnMs");
        let mut check_cache = proof::CheckCache::default();
        let mut candidate_verification = None;
        loop {
            let problem = self.state["problem"].clone();
            let env = json!(self.env);
            if self.state["planApproval"] == true
                && self.state["cooperation"].is_object()
                && !team_approval::approved(&self.state["cooperation"])
            {
                emit(
                    "plan_approval_wait_started",
                    self.state,
                    json!({"planVersion":self.state["cooperation"]["planVersion"]}),
                );
                let started = Deadline::now();
                if started >= deadline {
                    return Err("math_run_stopped".into());
                }
                *wait_started = Some(started);
                loop {
                    if team_approval::consume(self)? {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                let duration = started.elapsed();
                deadline += duration;
                *wait_started = None;
                let waiting = self.state["solveWaitingMs"].as_u64().unwrap_or(0);
                self.state["solveWaitingMs"] = (waiting + duration.as_millis() as u64).into();
                self.save()?;
                emit("plan_approval_wait_ended", self.state, json!({}));
            }
            let is_lean_eval = super::lean_eval::matches(&problem);
            if is_lean_eval {
                super::lean_eval::receipt_current(&problem, self.git_env).await?;
            } else {
                lean_task::assert_host_current(&problem, self.git_env).await?;
            }
            if self.state["researchDelegation"]["mode"] == "team" {
                team_runtime::adopt_pending(self, deadline).await?;
            }
            if self.state["check"]["passed"] == true {
                let check = &self.state["check"];
                let current = if is_lean_eval {
                    super::lean_eval::current(&problem, self.runtime, check).await?
                } else {
                    proof::current_with_env(&problem, self.runtime, check, &env).await?
                };
                if !current {
                    return Err("math_resume_completed_proof_changed".into());
                }
                self.state["phase"] = "evaluating".into();
                self.save()?;
                let manifest = Path::new(self.options["build-manifest"].as_str().unwrap());
                if digest(build::verify_solver_manifest(
                    &fs::canonicalize(manifest)?,
                    self.root,
                )?) != self.state["buildDigest"]
                {
                    return Err("math_build_manifest_identity".into());
                }
                emit(
                    "evaluation_started",
                    self.state,
                    json!({"workerId":"solver"}),
                );
                let timeout = duration(self.limits, "evaluatorMs");
                *evaluation = if is_lean_eval {
                    super::lean_eval::evaluate(
                        &problem,
                        &self.state["check"],
                        &env,
                        timeout,
                        candidate_verification.take(),
                    )
                    .await?
                } else {
                    proof::evaluate_with_command(
                        &problem,
                        &self.state["check"],
                        &env,
                        timeout,
                        self.options["evaluator-command"].as_str(),
                    )
                    .await?
                };
                emit(
                    "evaluation_finished",
                    self.state,
                    json!({"status":evaluation["status"]}),
                );
                return Ok(());
            }
            if self.state["phase"] == "checking" {
                emit(
                    "proof_check_started",
                    self.state,
                    json!({"workerId":"solver","turn":self.state["turns"]}),
                );
                let check = tokio::time::timeout_at(deadline, async {
                    let timeout = duration(self.limits, "proofTimeoutMs");
                    if is_lean_eval {
                        let (check, verified) =
                            super::lean_eval::check(&problem, self.runtime, &env, timeout).await?;
                        candidate_verification = verified;
                        Ok(check)
                    } else {
                        check_cache
                            .check(&problem, self.runtime, &env, timeout, &self.state["check"])
                            .await
                    }
                })
                .await
                .map_err(|_| "math_run_stopped")??;
                if is_lean_eval {
                    super::lean_eval::receipt_current(&problem, self.git_env).await?;
                } else {
                    lean_task::assert_host_current(&problem, self.git_env).await?;
                }
                emit(
                    "proof_checked",
                    self.state,
                    json!({"workerId":"solver","passed":check["passed"],"commit":check["commit"]}),
                );
                let unavailable = matches!(
                    check["verification"]["status"].as_str(),
                    Some("unavailable" | "blocked")
                );
                self.state["check"] = check;
                self.state["verificationCheckpoints"] = json!([]);
                self.state["failures"] = json!([]);
                self.state["phase"] = "running".into();
                self.save()?;
                if unavailable {
                    return Err("math_verifier_unavailable".into());
                }
                continue;
            }
            let turns = self.state["turns"].as_u64().unwrap_or(0);
            if self.state["tokenBudget"].get("reason").is_some()
                || (max_turns != 0 && turns >= max_turns)
            {
                return Ok(());
            }
            if Deadline::now() >= deadline {
                return Err("math_run_stopped".into());
            }
            self.state["phase"] = "running".into();
            self.state["turns"] = (turns + 1).into();
            self.save()?;
            let turn_deadline = if max_turn.is_zero() {
                deadline
            } else {
                deadline.min(Deadline::now() + max_turn)
            };
            let status =
                tokio::time::timeout_at(turn_deadline, self.dispatch(turn_deadline, deadline))
                    .await
                    .map_err(|_| "math_run_stopped")??;
            let uses_relay = self.uses_relay();
            let accounting = &mut self.state["usageAccounting"];
            accounting["pending"] = false.into();
            if self.received_turn_usage && (uses_relay || status == "completed") {
                accounting["reportedTurns"] =
                    (accounting["reportedTurns"].as_u64().unwrap_or(0) + 1).into();
            } else {
                accounting["incomplete"] = true.into()
            }
            refresh_budget(self.state);
            if status == "completed"
                && let Some(request) = hosted_library_request(self)?
            {
                *library_request = Some(request);
                return Ok(());
            }
            self.state["candidate"] = json!({"operation":"direct","worktree":self.runtime,
                "problemReceiptDigest":problem["receiptDigest"],"status":if status=="submitted" {"completed"}else{&status},
                "provenance":{"workerId":"solver","threadId":self.state["threadId"]}});
            if matches!(status.as_str(), "completed" | "submitted") {
                self.state["phase"] = "checking".into()
            }
            self.save()?;
            if status == "failed" && (max_turns == 0 || turns + 1 < max_turns) {
                tokio::time::sleep_until((Deadline::now() + Duration::from_secs(1)).min(deadline))
                    .await;
            }
        }
    }

    pub(super) async fn execute(mut self, int: &mut Signal, term: &mut Signal) -> Result<u8> {
        let now = millis();
        self.state["solveStartedAt"] = now.into();
        self.state["solveWaitingMs"] = 0.into();
        self.state.as_object_mut().unwrap().remove("error");
        if self.state["usageAccounting"].is_null() {
            self.state["usageAccounting"] =
                json!({"startedTurns":0,"reportedTurns":0,"pending":false,"incomplete":false});
        } else if self.state["usageAccounting"]["pending"] == true {
            if self.state["requestUsageAccounting"].is_null() {
                self.state["usageAccounting"]["incomplete"] = true.into();
            }
            self.state["usageAccounting"]["pending"] = false.into();
        }
        if self.uses_relay() {
            request_ledger::initialize(self.state);
        }
        if self.state["researchDelegation"]["mode"] == "team" {
            team_runtime::restore(self.dir, self.state)?;
        }
        refresh_budget(self.state);
        self.save()?;
        let max_run = duration(self.limits, "maxRunMs");
        let wall_deadline = Deadline::now()
            + if max_run.is_zero() {
                Duration::from_secs(100 * 365 * 86400)
            } else {
                max_run
            };
        let mut stopped = false;
        let mut evaluation = json!({"status":"skipped","reason":"proof_incomplete"});
        let mut wait_started = None;
        let mut library_request = None;
        let work = self.research(
            wall_deadline,
            &mut evaluation,
            &mut wait_started,
            &mut library_request,
        );
        let outcome = tokio::select! {
            biased;
            _=int.recv()=>Err("math_run_stopped".into()),
            _=term.recv()=>Err("math_run_stopped".into()),
            result=work=>result
        };
        if self.state["researchDelegation"]["mode"] == "team" {
            team_runtime::restore(self.dir, self.state)?;
        }
        if self.state["usageAccounting"]["pending"] == true {
            self.state["usageAccounting"]["pending"] = false.into();
            self.state["usageAccounting"]["incomplete"] = true.into();
            refresh_budget(self.state);
        }
        if let Err(error) = outcome {
            let reason = error.to_string();
            stopped = reason == "math_run_stopped";
            self.state["error"] = reason.clone().into();
            evaluation = if stopped {
                json!({"status":"skipped","reason":reason})
            } else {
                json!({"status":"error","reason":reason})
            };
        }
        let awaiting_approval = self.state["planApproval"] == true
            && self.state["cooperation"].is_object()
            && !team_approval::approved(&self.state["cooperation"]);
        if !(awaiting_approval || (stopped && self.state["phase"] == "checking")) {
            self.state["phase"] = "finished".into();
        }
        self.state["solveFinishedAt"] = millis().into();
        let waited = self.state["solveWaitingMs"].as_u64().unwrap_or(0)
            + wait_started.map_or(0, |started| started.elapsed().as_millis() as u64);
        self.state["solveWaitingMs"] = waited.into();
        self.save()?;
        let verdict = research::conclusion(serde_json::from_value(
            json!({"aborted":stopped,"evaluation":evaluation["status"],"limited":self.state["tokenBudget"].get("reason").is_some()}),
        )?);
        let elapsed = millis().saturating_sub(now);
        let passed = self.state["check"]["passed"] == true;
        let mut output = json!({
            "schema": "deepscientist.math.run.v2", "runId": self.state["runId"],
            "problemId": self.state["problem"]["contract"]["problemId"], "stateFile": self.dir.join("state.json"),
            "status": verdict["status"], "run_outcome": verdict["status"], "turns": self.state["turns"],
            "dispatchCounts": self.state["dispatchCounts"], "tokenBudget": self.state["tokenBudget"],
            "evaluator": evaluation, "solver_ready_receipt_valid": passed,
            "completion_signal_valid": evaluation["status"] == "passed",
            "solution_commit": passed.then_some(&self.state["check"]["commit"]),
            "solveWallMs": elapsed,"solveExecutionMs": elapsed.saturating_sub(waited),"solveWaitingMs": waited,
        });
        if let Some(usage) = self.state.get("usage") {
            output["usage"] = usage.clone();
        }
        if let Some(request) = library_request {
            output["status"] = "library_requested".into();
            output["run_outcome"] = "library_requested".into();
            output["libraryRequest"] = request;
        }
        if let Some(reason) = evaluation
            .get("reason")
            .filter(|_| evaluation["status"] == "error")
            .or_else(|| self.state.get("error"))
            .or_else(|| self.state["tokenBudget"].get("reason"))
        {
            output["reason"] = reason.clone();
        }
        write(self.output, &output, 0o600, self.lease)?;
        emit(
            "finished",
            self.state,
            json!({"status":output["status"],"output":self.output}),
        );
        Ok(verdict["code"].as_u64().unwrap() as u8)
    }
}

struct LeanFeedback {
    last_attempt: Option<String>,
    streak: Option<(String, String, String, usize)>,
    warned: bool,
}

impl LeanFeedback {
    fn new(file: &Path) -> Self {
        Self {
            last_attempt: Self::read(file).and_then(|record| {
                record["blockingError"]["attempt"]
                    .as_str()
                    .map(str::to_owned)
            }),
            streak: None,
            warned: false,
        }
    }

    fn read(file: &Path) -> Option<Value> {
        serde_json::from_slice(&edit::read(file, 2_000_000).ok()?).ok()
    }

    fn observe(&mut self, file: &Path) -> Option<&'static str> {
        let record = Self::read(file)?;
        if record["schema"] != "theoremos.lean-diagnostics-latest.v1"
            || record["authority"] != "advisory-lean-process"
            || record["timedOut"] != false
            || record["aborted"] != false
        {
            return None;
        }
        if record["exitCode"] == 0 {
            self.streak = None;
            self.warned = false;
            return None;
        }
        let blocking = &record["blockingError"];
        let attempt = blocking["attempt"].as_str()?;
        let file = blocking["file"].as_str()?;
        if record["exitCode"].as_i64().is_none_or(|code| code == 0)
            || self.last_attempt.as_deref() == Some(attempt)
            || !record["sourceFiles"]
                .as_array()?
                .iter()
                .any(|entry| entry["file"] == file)
        {
            return None;
        }
        let environment = record["environmentDigest"].as_str()?;
        let fingerprint = blocking["fingerprint"].as_str()?;
        self.last_attempt = Some(attempt.to_owned());
        let previous = self
            .streak
            .as_ref()
            .filter(|(env, name, _, _)| env == environment && name == file);
        let count = previous.map_or(1, |(_, _, _, count)| count + 1);
        let repeated = previous.is_some_and(|(_, _, digest, _)| digest == fingerprint);
        if previous.is_none() {
            self.warned = false;
        }
        self.streak = Some((environment.into(), file.into(), fingerprint.into(), count));
        if self.warned || (!repeated && count < 3) {
            return None;
        }
        self.warned = true;
        Some(if repeated {
            "Lean returned the same blocking diagnostic on consecutive checks. Isolate the failing step in a scratch probe and inspect the goal before and after one change. Use that result to choose your next proof step."
        } else {
            "Lean checks have failed three times in the same file. Run one focused scratch probe that can distinguish your current approach from an alternative. Use the result to decide which approach to continue."
        })
    }
}

struct ValidatedDiagnostic {
    identity: (String, String),
    record_digest: String,
}

fn validated_diagnostic(
    project: &Path,
    file: &Path,
    problem: &Value,
) -> Option<ValidatedDiagnostic> {
    let bytes = edit::read(file, 2_000_000).ok()?;
    let d: Value = serde_json::from_slice(&bytes).ok()?;
    let environment = d["environmentDigest"].as_str()?;
    let files = d["requestedFiles"]
        .as_array()?
        .iter()
        .map(|f| f.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    if d["schema"] != "theoremos.lean-diagnostics-latest.v1"
        || d["authority"] != "advisory-lean-process"
        || d["exitCode"] != 0
        || d["timedOut"] != false
        || d["aborted"] != false
        || environment.len() != 64
        || !environment
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || !problem["targets"]
            .as_array()?
            .iter()
            .all(|t| files.iter().any(|f| t["proofPath"] == *f))
    {
        return None;
    }
    let graph = theoremos_lean::sources::graph(project.to_str()?, &files).ok()?;
    let mut sources = vec![];
    for module in graph {
        sources.push(json!({"file":module.file,"digest":module.source_digest}));
    }
    let mut config = vec![];
    for name in [
        "lean-toolchain",
        "lakefile.toml",
        "lakefile.lean",
        "lake-manifest.json",
        ".lake/package-overrides.json",
    ] {
        let path = project.join(name);
        let pin = if path.try_exists().ok()? {
            Some(digest(read(&path).ok()?))
        } else {
            None
        };
        config.push(json!({"file":name,"digest":pin}));
    }
    let id = json!([
        config
            .iter()
            .map(|v| v["digest"].as_str().unwrap_or(""))
            .collect::<Vec<_>>(),
        sources
            .iter()
            .map(|v| json!([v["file"], v["digest"]]))
            .collect::<Vec<_>>()
    ]);
    if d["sourceFiles"] != json!(sources)
        || d["configuration"] != json!(config)
        || d["sourceDigest"] != digest(id.to_string())
    {
        return None;
    }
    let holes = regex::Regex::new(r"\b(?:sorry|admit)\b").unwrap();
    for owned in problem["ownedFiles"].as_array()? {
        if holes.is_match(&theoremos_lean::declarations::masked(
            &String::from_utf8(read(&project.join(owned.as_str()?)).ok()?).ok()?,
        )) {
            return None;
        }
    }
    Some(ValidatedDiagnostic {
        identity: (d["sourceDigest"].as_str()?.into(), environment.into()),
        record_digest: digest(bytes),
    })
}

#[cfg(test)]
mod role_profile_test {
    use super::*;

    #[tokio::test]
    async fn https_profile_pins_endpoint_and_model() {
        let profile_dir = tempfile::tempdir().unwrap();
        let write_profile = |provider: &str, url: &str, key: &str| {
            fs::write(
                profile_dir.path().join("config.toml"),
                format!(
                    "model = \"fixture/model\"\nmodel_provider = \"{provider}\"\n\
                     [model_providers.{provider}]\nbase_url = \"{url}\"\n\
                     wire_api = \"responses\"\nenv_key = \"{key}\"\n"
                ),
            )
            .unwrap();
        };
        write_profile("web_provider", "https://provider.example/v1/", WEB_KEY);
        let profile = isolated_role_profile(profile_dir.path(), "fixture/model", "high").unwrap();
        assert_eq!(
            profile.https_endpoint.unwrap().as_str(),
            "https://provider.example/v1/responses"
        );
        let profile = Profile::read(profile_dir.path(), &Env::new(), false).unwrap();
        assert!(profile.uses_relay());
        assert!(
            profile
                .validate_selection(&json!("another-model"), &json!("high"))
                .is_err()
        );
        assert!(isolated_role_profile(profile_dir.path(), "another-model", "high").is_err());
        for url in [
            "http://provider.example/v1",
            "https://provider.example/v1?route=other",
            "https://example@provider.example/v1",
            "https://provider.example/v1#fragment",
        ] {
            write_profile("web_provider", url, WEB_KEY);
            assert!(isolated_role_profile(profile_dir.path(), "fixture/model", "high").is_err());
        }
        write_profile(
            "web_provider",
            "https://provider.example/v1",
            "OTHER_SECRET",
        );
        assert!(isolated_role_profile(profile_dir.path(), "fixture/model", "high").is_err());

        write_profile("custom", "https://provider.example/api/", "OTHER_SECRET");
        let role = json!({
            "profile": profile_dir.path(), "model": "fixture/model", "effort": "high"
        });
        assert!(!crate::role_host::supports(&role, false));
        assert!(crate::role_host::supports(&role, true));
        assert!(Profile::read(profile_dir.path(), &Env::new(), false).is_err());
        let host = Env::from_iter([("OTHER_SECRET".to_owned(), json!("fixture-bearer"))]);
        let profile = Profile::read(profile_dir.path(), &host, true).unwrap();
        assert_eq!(profile.https_env_key(), Some("OTHER_SECRET"));
        match profile.credential.unwrap().load().await {
            Ok(key) => assert!(key == "fixture-bearer"),
            Err(error) => panic!("Could not load the configured fixture credential: {error}"),
        }
        assert_eq!(
            profile.https_endpoint.unwrap().as_str(),
            "https://provider.example/api/responses"
        );
        let worker: toml::Table =
            toml::from_str(std::str::from_utf8(&profile.bytes).unwrap()).unwrap();
        assert_eq!(
            worker["model_providers"]["custom"]["env_key"].as_str(),
            Some(responses_relay::CAPABILITY_ENV)
        );
        write_profile("custom", "https://provider.example/v1", "not-an-env-key");
        assert!(isolated_role_profile(profile_dir.path(), "fixture/model", "high").is_err());
        assert!(Profile::read(profile_dir.path(), &Env::new(), true).is_err());
    }
}
