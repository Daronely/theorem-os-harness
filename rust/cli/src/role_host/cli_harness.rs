//! Run a sealed role with a configured Responses CLI command and file delivery.
use super::{BWRAP, RoleInput, RoleResult, sandbox};
use crate::startup::{request_ledger::Ledger, responses_relay::Relay};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, rc::Rc, sync::LazyLock};
use theoremos_solver::sub2api_auth::{Credential, Source};
use tokio::{process::Command, sync::watch, time::Instant};

const BASE: &str = "http://127.0.0.1:18888/v1";
const PROMPT_FILE: &str = "/run/role-prompt";
const MAX_OUTPUT_FRAME: usize = 8 * 1024 * 1024;
static TEMPLATE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\{([A-Za-z][A-Za-z0-9]*)\}").unwrap());

type Result<T> = std::result::Result<T, String>;

fn arr(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn uuid() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map_err(|e| e.to_string())?
        .trim()
        .to_owned())
}

pub(crate) fn selected(role: &Value) -> bool {
    role["agentHarness"]["id"] == "cli"
}

fn endpoint(settings: &Value) -> Result<url::Url> {
    let invalid = "math_sealed_provider_endpoint_invalid";
    let mut base = url::Url::parse(text(&settings["baseUrl"])).map_err(|_| invalid)?;
    if base.host().is_none()
        || (base.scheme() != "https"
            && !(base.scheme() == "http"
                && matches!(base.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(invalid.into());
    }
    let ends_with_v1 = base.path().trim_end_matches('/').ends_with("/v1");
    let mut segments = base.path_segments_mut().map_err(|_| invalid)?;
    segments.pop_if_empty();
    if !ends_with_v1 {
        segments.push("v1");
    }
    segments.push("responses");
    drop(segments);
    Ok(base)
}

pub(crate) fn supports(role: &Value) -> bool {
    theoremos_library::auto::supports_sealed_responses_cli(role)
}

fn reserved(name: &str) -> bool {
    matches!(name, "HOME" | "PATH" | "TMPDIR" | "TMP" | "TEMP")
        || ["XDG_", "LEAN_", "LAKE_", "ELAN_", "FORMALIZATION_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

fn safe_relative(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('\0')
        && name.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

struct ReportedSession<'a> {
    mapping: &'a Value,
    lines: bool,
    pending: Vec<u8>,
    id: Option<String>,
}

impl<'a> ReportedSession<'a> {
    fn new(output: &'a Value) -> Self {
        Self {
            mapping: &output["sessionId"],
            lines: output["format"] == "jsonl",
            pending: Vec::new(),
            id: None,
        }
    }

    fn feed(&mut self, bytes: &[u8]) -> Result<()> {
        let lines = self.lines;
        for part in bytes.split_inclusive(|&byte| lines && byte == b'\n') {
            if self.pending.len() + part.len() > MAX_OUTPUT_FRAME {
                return Err("math_cli_output_too_large".into());
            }
            self.pending.extend_from_slice(part);
            if self.lines && part.ends_with(b"\n") {
                self.frame()?;
            }
        }
        Ok(())
    }

    fn frame(&mut self) -> Result<()> {
        let bytes = std::mem::take(&mut self.pending);
        if self.lines && bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(());
        }
        let frame: Value =
            serde_json::from_slice(&bytes).map_err(|_| "math_cli_protocol_invalid")?;
        let matches = |rule: &Value| {
            let expected = &rule["value"];
            frame.pointer(text(&rule["field"])).is_some_and(|value| {
                value == expected
                    || value
                        .as_f64()
                        .zip(expected.as_f64())
                        .is_some_and(|(x, y)| x == y)
            })
        };
        let condition = &self.mapping["when"];
        if !condition.is_null()
            && !condition
                .as_array()
                .map_or_else(|| matches(condition), |rules| rules.iter().all(matches))
        {
            return Ok(());
        }
        let Some(id) = frame.pointer(text(&self.mapping["field"])) else {
            return Ok(());
        };
        let id = id
            .as_str()
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 1024
                    && !id.starts_with('-')
                    && !id.bytes().any(|b| b <= b' ' || b == 0x7f)
            })
            .ok_or("math_cli_session_id_invalid")?;
        if self.id.as_deref().is_some_and(|saved| saved != id) {
            return Err("math_cli_session_binding_mismatch".into());
        }
        if self.id.is_none() {
            self.id = Some(id.to_owned());
        }
        Ok(())
    }

    fn finish(mut self) -> Result<String> {
        self.frame()?;
        self.id.ok_or("math_cli_session_id_missing".into())
    }
}

pub(crate) async fn run(
    input: RoleInput<'_>,
    remaining_tokens: Option<u64>,
    cancel: watch::Receiver<bool>,
    observe: impl FnMut(&str, &Value) -> Result<()>,
) -> Result<RoleResult> {
    let (prompt, deadline) = (input.prompt, input.deadline);
    let mut session = Session::open(input, remaining_tokens).await?;
    session.turn(prompt, deadline, cancel, observe).await
}

pub(crate) struct Session<'a> {
    role: &'a Value,
    instructions: &'a str,
    config: Value,
    interpreter_target: Option<String>,
    credential: Rc<Credential>,
    relay: Relay,
    sandbox: sandbox::Sandbox,
    thread_id: Option<String>,
    started: bool,
}

impl<'a> Session<'a> {
    pub(crate) fn thread_id(&self) -> Option<&str> {
        self.thread_id.as_deref()
    }

    pub(crate) async fn open(input: RoleInput<'a>, remaining_tokens: Option<u64>) -> Result<Self> {
        Self::open_inner(input, remaining_tokens, None).await
    }

    pub(crate) async fn open_proof(
        input: RoleInput<'a>,
        environment: &theoremos_lean::environment::Env,
        files: &[(&Path, &str)],
    ) -> Result<Self> {
        Self::open_inner(input, None, Some((environment, files))).await
    }

    async fn open_inner(
        input: RoleInput<'a>,
        remaining_tokens: Option<u64>,
        proof: Option<(&theoremos_lean::environment::Env, &[(&Path, &str)])>,
    ) -> Result<Self> {
        let (config, runtime) = theoremos_library::auto::sealed_cli_configuration(input.role)?;
        if !theoremos_library::auto::sealed_responses_configuration(&config)
            || input.output_schema.is_some()
        {
            return Err("math_cli_sealed_role_unsupported".into());
        }
        let model = text(&input.role["model"]);
        let effort = text(&input.role["effort"]);
        if !arr(&config["efforts"]).iter().any(|value| value == effort) {
            return Err("math_cli_effort_unsupported".into());
        }
        let selected = &config["sealedRole"];
        let provider = &selected["provider"];
        let endpoint = endpoint(provider)?;
        let credential = Rc::new(Credential::new(Source::Environment(
            std::env::var(text(&provider["apiKeyEnvironment"])).ok(),
        )));
        let secret = credential.load().await?;
        let client = &selected["client"];
        let endpoint_env = text(&client["baseUrlEnvironment"]);
        let key_env = text(&client["apiKeyEnvironment"]);
        if endpoint_env == key_env || reserved(endpoint_env) || reserved(key_env) {
            return Err("math_cli_sealed_client_environment_invalid".into());
        }
        let executable = Path::new(runtime.as_ref().map_or_else(
            || text(&input.role["executable"]),
            |runtime| text(&runtime["executable"]),
        ));
        let mut sandbox = if let Some((environment, files)) = proof {
            sandbox::Sandbox::prepare_proof_harness(&input, executable, environment, files).await?
        } else {
            sandbox::Sandbox::prepare_harness(&input, executable).await?
        };
        if let Some(runtime) = &runtime {
            for resource in arr(&runtime["resources"]) {
                sandbox::bind(
                    &mut sandbox.args,
                    Path::new(text(&resource["source"])),
                    text(&resource["target"]),
                    true,
                )?;
            }
        }
        let relay = Relay::bind_generic_role(
            &sandbox.socket(),
            Rc::clone(&credential),
            endpoint,
            model,
            effort,
            remaining_tokens,
        )
        .map_err(|e| e.to_string())?;
        let mut environment = BTreeMap::new();
        for (name, value) in config["environment"].as_object().unwrap() {
            if reserved(name)
                || ["{prompt}", "{promptFile}", "{sessionId}", "{turnId}"]
                    .iter()
                    .any(|term| text(value).contains(term))
            {
                return Err("math_cli_sealed_dynamic_environment_unsupported".into());
            }
            environment.insert(name.clone(), expand(text(value), input.role, |_| ""));
        }
        environment.insert(endpoint_env.to_owned(), BASE.into());
        environment.insert(key_env.to_owned(), relay.token().into());
        let mut profile = BTreeMap::new();
        for (name, value) in selected["profileFiles"].as_object().unwrap() {
            if !safe_relative(name) {
                return Err("math_cli_configuration_path_invalid".into());
            }
            profile.insert(
                name.clone(),
                text(value)
                    .replace("{profile}", "/profile")
                    .replace("{workspace}", "/workspace")
                    .replace("{relayBaseUrl}", BASE)
                    .replace("{relayCapability}", relay.token()),
            );
        }
        if environment
            .values()
            .chain(profile.values())
            .any(|value| value.contains(&secret))
        {
            return Err("math_sealed_credential_projection_forbidden".into());
        }
        drop(secret);
        sandbox.configure_harness(&environment, &profile)?;
        sandbox.receipt["profileDigest"] =
            input.role["agentHarness"]["configurationDigest"].clone();
        sandbox.check(input.deadline).await?;
        let interpreter_target = runtime
            .filter(|_| config["sealedRole"]["runtime"]["interpreter"].is_string())
            .map(|runtime| text(&runtime["resources"][0]["target"]).into());
        let thread_id = (config["session"]["mode"] != "reported")
            .then(uuid)
            .transpose()?;
        Ok(Self {
            role: input.role,
            instructions: input.instructions,
            config,
            interpreter_target,
            credential,
            relay,
            sandbox,
            thread_id,
            started: false,
        })
    }

    pub(crate) async fn turn(
        &mut self,
        message: &str,
        deadline: Instant,
        cancel: watch::Receiver<bool>,
        observe: impl FnMut(&str, &Value) -> Result<()>,
    ) -> Result<RoleResult> {
        self.turn_inner(message, deadline, cancel, None, observe)
            .await
    }

    pub(crate) async fn proof_turn(
        &mut self,
        message: &str,
        deadline: Instant,
        ledger: &Ledger<'_>,
        observe: impl FnMut(&str, &Value) -> Result<()>,
    ) -> Result<RoleResult> {
        let (_cancel, receive) = watch::channel(false);
        self.turn_inner(message, deadline, receive, Some(ledger), observe)
            .await
    }

    async fn turn_inner(
        &mut self,
        message: &str,
        deadline: Instant,
        mut cancel: watch::Receiver<bool>,
        ledger: Option<&Ledger<'_>>,
        mut observe: impl FnMut(&str, &Value) -> Result<()>,
    ) -> Result<RoleResult> {
        if *cancel.borrow() {
            return Err("This operation was aborted".into());
        }
        theoremos_library::auto::verify_sealed_role(self.role)?;
        let turn_id = uuid()?;
        let mut prompt = format!("{}\n\n{message}", self.instructions);
        if ledger.is_none() {
            prompt.push_str("\n\nRead the frozen INPUT.json, ROLE.md and OUTPUT.schema.json in /workspace. The host verifies a complete OUTPUT.json after this command exits.");
        }
        let mode = text(&self.config["prompt"]);
        let reported = self.config["session"]["mode"] == "reported";
        let session_args = if self.started {
            "resumeArgs"
        } else {
            "startArgs"
        };
        let args = self
            .interpreter_target
            .iter()
            .cloned()
            .chain(
                arr(&self.config["args"])
                    .iter()
                    .chain(arr(&self.config["session"][session_args]))
                    .map(|value| {
                        expand(text(value), self.role, |key| match key {
                            "prompt" if mode == "argument" => &prompt,
                            "promptFile" if mode == "file" => PROMPT_FILE,
                            "sessionId" => self.thread_id().unwrap_or_default(),
                            "turnId" => &turn_id,
                            _ => "",
                        })
                    }),
            )
            .collect::<Vec<_>>();
        let secret = self.credential.load().await?;
        if prompt.contains(&secret) || args.iter().any(|arg| arg.contains(&secret)) {
            return Err("math_sealed_credential_projection_forbidden".into());
        }
        let mut sandbox_args = self.sandbox.args.clone();
        let _prompt_file = (mode != "argument")
            .then(|| {
                self.sandbox
                    .harness_prompt(&mut sandbox_args, &prompt, mode == "stdin")
            })
            .transpose()?;
        let mut command = Command::new(BWRAP);
        command.env_clear().args(&sandbox_args);
        self.sandbox.inherit_packages(&mut command);
        command.args([
            "--",
            "/opt/formalization/role-launcher",
            "__role-launch",
            sandbox::HARNESS,
        ]);
        command.args(args);
        let mut acknowledge = |id: &str| {
            observe(
                "turn/acknowledged",
                &json!({"threadId":id,"turnId":turn_id,"messageId":turn_id}),
            )
        };
        if !reported {
            acknowledge(self.thread_id().unwrap())?;
        }
        let duration = deadline.saturating_duration_since(Instant::now());
        let (before, _) = self.relay.role_usage();
        let mut report = reported.then(|| ReportedSession::new(&self.config["output"]));
        let mut protocol_error = None;
        let captured = tokio::select! {
            result = theoremos_supervision::capture::run_with_stdout(command, 2048, Some(duration), async {
                let _ = cancel.wait_for(|done| *done).await;
            }, |bytes| {
                if protocol_error.is_none()
                    && let Some(report) = &mut report
                    && let Err(error) = report.feed(bytes)
                {
                    protocol_error = Some(error);
                }
            }) => {
                result.map_err(|e| e.to_string())?
            }
            upstream = async {
                if let Some(ledger) = ledger {
                    self.relay.serve(ledger).await
                } else {
                    self.relay.serve_role().await
                }
            } => {
                return Err(format!("math_cli_sealed_relay_stopped: {:?}", upstream.err()));
            }
        };
        if let Some(report) = report {
            let bound = match protocol_error.take() {
                Some(error) => Err(error),
                None => report.finish().and_then(|id| {
                    if id.contains(&secret) || id.contains(self.relay.token()) {
                        return Err("math_cli_session_id_invalid".into());
                    }
                    if self.thread_id().is_some_and(|saved| saved != id) {
                        return Err("math_cli_session_binding_mismatch".into());
                    }
                    acknowledge(&id)?;
                    Ok(id)
                }),
            };
            match bound {
                Ok(id) => self.thread_id = Some(id),
                Err(error) => protocol_error = Some(error),
            }
        }
        drop(secret);
        let (accounting, usage) = self.relay.role_usage();
        observe(
            "relay/settled",
            &json!({"accounting":accounting,"usage":usage,"isolationReceipt":self.sandbox.receipt}),
        )?;
        if captured["aborted"] == true {
            return Err("This operation was aborted".into());
        }
        if captured["timedOut"] == true {
            return Err("math_cli_sealed_role_timeout".into());
        }
        if captured["exitCode"] != 0 {
            return Err("math_cli_command_failed".into());
        }
        if let Some(error) = protocol_error {
            return Err(error);
        }
        if accounting["startedRequests"] == before["startedRequests"] {
            return Err("math_cli_sealed_model_request_missing".into());
        }
        self.started = true;
        Ok(RoleResult {
            thread_id: self.thread_id.clone().unwrap(),
            turn_id,
            status: "completed".into(),
            usage,
            response: None,
            isolation: self.sandbox.receipt.clone(),
        })
    }
}

fn expand<'a>(value: &str, role: &'a Value, dynamic: impl Fn(&str) -> &'a str) -> String {
    TEMPLATE
        .replace_all(value, |capture: &regex::Captures<'_>| match &capture[1] {
            "model" => text(&role["model"]),
            "effort" => text(&role["effort"]),
            "profile" => "/profile",
            "workspace" => "/workspace",
            key => dynamic(key),
        })
        .into_owned()
}
