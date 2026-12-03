//! Wire contract for independent Codex sessions and captured team members. Filesystem and network
//! permissions stay in the host's validated profile across both transports.
use serde::Deserialize;
use serde_json::{Value, json};

pub fn initialize(experimental: bool) -> Value {
    json!({
        "clientInfo": {"name":"deepscientist-math","version":"0.1.0"},
        "capabilities": if experimental { json!({"experimentalApi":true}) } else { Value::Null },
    })
}

pub struct Request {
    pub method: &'static str,
    pub params: Value,
}

/// Keep the host's settings together with the parent's captured fork history.
pub fn thread(
    id: &str,
    metadata_only: bool,
    mut settings: Value,
    tools: Option<Vec<Value>>,
    bootstrap: Option<Value>,
) -> Result<Request, &'static str> {
    if !settings.is_object() {
        return Err("math_codex_invalid_message");
    }
    let resume = !id.is_empty();
    if resume {
        settings["threadId"] = id.into();
        if metadata_only {
            settings["excludeTurns"] = true.into();
        }
    } else if let Some(definitions) = tools.as_ref().filter(|list| !list.is_empty()) {
        settings["dynamicTools"] = json!(definitions);
    }
    if let Some(mut captured) = bootstrap {
        if !captured.is_object() {
            return Err("math_codex_invalid_message");
        }
        if captured["hostOverrides"].is_null() {
            captured["hostOverrides"] = json!({});
        }
        let overrides = captured["hostOverrides"]
            .as_object_mut()
            .ok_or("math_codex_invalid_message")?;
        overrides.insert(
            "developerInstructions".into(),
            settings["developerInstructions"].clone(),
        );
        if let Some(definitions) = tools {
            overrides.insert("dynamicTools".into(), definitions.into());
        }
        let mut params = json!({"version":1});
        params["bootstrap"] = captured;
        params[if resume { "resume" } else { "thread" }] = settings;
        Ok(Request {
            method: "theoremos/agentControl/start",
            params,
        })
    } else {
        Ok(Request {
            method: if resume {
                "thread/resume"
            } else {
                "thread/start"
            },
            params: settings,
        })
    }
}

#[derive(Deserialize)]
pub struct Skill {
    name: String,
    path: String,
    loading: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    thread_id: String,
    message_id: String,
    cwd: String,
    model: String,
    effort: String,
    message: String,
    isolated: bool,
    output_schema: Option<Value>,
    skills: Vec<Skill>,
}

pub fn turn(spec: Turn) -> Value {
    let mut items = vec![json!({"type":"text","text":spec.message,"text_elements":[]})];
    for skill in spec.skills {
        let item = if skill.loading == "native" {
            json!({"type":"skill","name":skill.name,"path":skill.path})
        } else {
            let quoted_path = Value::String(skill.path);
            let message = format!(
                "Use the frozen {} research skill. Read {quoted_path} before research and follow its relevant references on demand. This session uses explicit file loading, not native skill injection.",
                skill.name
            );
            json!({"type":"text","text":message,"text_elements":[]})
        };
        items.push(item);
    }
    let mut params = json!({
        "threadId":spec.thread_id, "clientUserMessageId":spec.message_id, "cwd":spec.cwd,
        "model":spec.model, "effort":spec.effort, "approvalPolicy":"never", "input":items,
    });
    if let Some(schema) = spec.output_schema {
        params["outputSchema"] = schema;
    }
    if spec.isolated {
        params["sandboxPolicy"] = json!({"type":"dangerFullAccess"});
    }
    params
}

/// The first member input carries the parent's attribution, dispatch options and history.
/// Later inputs keep the author and start a new user-input turn.
pub fn member_input(
    mut envelope: Value,
    thread_id: &str,
    message: &str,
    first: bool,
    skills: Vec<Skill>,
) -> Result<Value, &'static str> {
    let captured = envelope
        .as_object_mut()
        .ok_or("math_codex_invalid_message")?;
    if first {
        let mut context = message.to_owned();
        for skill in skills {
            let quoted_path = Value::String(skill.path);
            context.push_str(&format!(
                "\nUse the frozen {} research skill. Read {quoted_path} before research and follow its relevant references on demand.",
                skill.name
            ));
        }
        captured.insert(
            "contextItems".into(),
            json!([{
                "type":"message","role":"user","content":[{"type":"input_text","text":context}]
            }]),
        );
    } else {
        let author = captured.remove("author");
        envelope = json!({
            "startOptions":{},
            "input":{"kind":"userInput","items":[{"type":"text","text":message,"text_elements":[]}]}
        });
        if let Some(author) = author {
            envelope["author"] = author;
        }
    }
    envelope["version"] = 1.into();
    envelope["threadId"] = thread_id.into();
    Ok(envelope)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    thread_id: Option<String>,
    model: String,
    effort: String,
    provider_id: Option<String>,
    isolated: bool,
    permission_profile: String,
    member: Option<Value>,
}

/// Confirm the peer applied the requested restrictions before sending a turn.
pub fn bind(spec: Binding, result: &Value) -> Result<String, &'static str> {
    let thread = result["thread"]
        .as_object()
        .ok_or("math_codex_invalid_message")?;
    let thread = thread
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or("math_codex_thread_missing")?;
    let member_control = if let Some(member) = &spec.member {
        if member["threadId"] != thread {
            return Err("math_native_agent_control_child_binding_mismatch");
        }
        let control = result["agentControl"]
            .as_object()
            .ok_or("math_codex_invalid_message")?;
        if control.get("sessionId") != member.get("sessionId")
            || control
                .get("agent")
                .and_then(Value::as_object)
                .ok_or("math_codex_invalid_message")?
                .get("threadId")
                .and_then(Value::as_str)
                != Some(thread)
        {
            return Err("math_native_agent_control_child_binding_mismatch");
        }
        Some(control)
    } else {
        None
    };
    if spec
        .thread_id
        .as_deref()
        .is_some_and(|id| !id.is_empty() && id != thread)
        || result["model"] != spec.model
        || result["reasoningEffort"] != spec.effort
        || result["approvalPolicy"] != "never"
        || spec
            .provider_id
            .is_some_and(|id| !id.is_empty() && result["modelProvider"] != id)
    {
        return Err("math_codex_session_binding_mismatch");
    }
    if let Some(control) = member_control {
        let config = control
            .get("configSnapshot")
            .and_then(Value::as_object)
            .ok_or("math_codex_invalid_message")?;
        if config.get("fullAccess").and_then(Value::as_bool) != Some(false) {
            return Err("math_codex_sandbox_profile_mismatch");
        }
        let profile = config
            .get("permissionProfile")
            .filter(|value| !value.is_null());
        if profile.is_some_and(|value| !value.is_object()) {
            return Err("math_codex_invalid_message");
        }
        if profile.and_then(|value| value["type"].as_str()) != Some("managed") {
            return Err("math_codex_sandbox_profile_mismatch");
        }
    } else if !spec.isolated && spec.thread_id.as_deref().is_none_or(str::is_empty) {
        let granted = &result["activePermissionProfile"];
        if !granted.is_null() && !granted.is_object() {
            return Err("math_codex_invalid_message");
        }
        if granted["id"] != spec.permission_profile {
            return Err("math_codex_sandbox_profile_mismatch");
        }
    }
    Ok(thread.into())
}
