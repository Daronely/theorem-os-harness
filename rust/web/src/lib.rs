pub mod community;
// The Docker supervisor compiles this source directly to avoid linking the addon.
#[cfg(not(test))]
#[allow(dead_code)]
mod proof_message;
pub mod static_files;

#[cfg(not(test))]
mod formalization_binding;
#[cfg(not(test))]
mod formalization_confirmation;

#[cfg(not(test))]
mod addon {
    use crate::static_files::StaticFiles;
    use napi::{Error, Result, bindgen_prelude::Buffer};
    use napi_derive::napi;
    use std::{collections::HashMap, path::Path};
    #[napi(object)]
    pub struct StaticReply {
        pub status: u32,
        pub headers: HashMap<String, String>,
        pub body: Option<Buffer>,
        pub error: Option<String>,
    }
    #[napi]
    #[derive(Default)]
    pub struct WorkbenchStatic {
        files: StaticFiles,
    }
    #[napi]
    impl WorkbenchStatic {
        #[napi(constructor)]
        pub fn new() -> Self {
            Self::default()
        }
        #[napi]
        pub fn serve(
            &mut self,
            root: String,
            relative: String,
            accept: String,
            validator: String,
            head: bool,
        ) -> Result<StaticReply> {
            let r = self
                .files
                .serve(Path::new(&root), &relative, &accept, &validator, head)
                .map_err(|e| Error::from_reason(e.to_string()))?;
            Ok(StaticReply {
                status: r.status,
                headers: r.headers,
                body: r.body.map(Buffer::from),
                error: r.error,
            })
        }
    }
}

#[cfg(not(test))]
mod read_api {
    use super::community::{Community, ReadError};
    use napi::{Error, Result};
    use napi_derive::napi;
    use serde_json::{Value, json};
    use std::path::Path;
    #[napi(object)]
    pub struct CommunityRequest {
        pub root: String,
        pub path: String,
        pub now: f64,
        pub actor: Option<String>,
        pub admin: bool,
        pub checker: bool,
        pub locale: String,
        pub limits: Value,
    }
    #[napi]
    pub fn read_community(req: CommunityRequest) -> Result<Value> {
        let response = Community::new(
            Path::new(&req.root),
            req.now as i64,
            req.checker,
            &req.locale,
            req.limits,
        )
        .and_then(|store| store.read(&req.path, req.actor.as_deref(), req.admin));
        match response {
            Ok(body) => Ok(json!({"status":200,"body":body})),
            Err(ReadError::Http(status, error)) => {
                Ok(json!({"status":status,"body":{"error":error}}))
            }
            Err(ReadError::Invalid(e)) => Err(Error::from_reason(e)),
        }
    }
}

#[cfg(not(test))]
mod session_writer {
    use napi::{Error, Result};
    use napi_derive::napi;
    use std::{
        io::{BufRead, BufReader, Write},
        net::Shutdown,
        os::unix::net::UnixStream,
    };
    #[napi]
    pub struct WebSessionWriter {
        stream: BufReader<UnixStream>,
    }
    #[napi]
    impl WebSessionWriter {
        #[napi(constructor)]
        pub fn new(socket: String) -> Result<Self> {
            Ok(Self {
                stream: BufReader::new(
                    UnixStream::connect(socket).map_err(|e| Error::from_reason(e.to_string()))?,
                ),
            })
        }
        #[napi]
        pub fn update(&mut self, message: String) -> Result<String> {
            let mut send = || -> std::io::Result<String> {
                self.stream.get_mut().write_all(message.as_bytes())?;
                self.stream.get_mut().write_all(b"\n")?;
                let mut answer = String::new();
                if self.stream.read_line(&mut answer)? == 0 {
                    return Err(std::io::Error::other("Session service closed"));
                }
                Ok(answer)
            };
            send().map_err(|e| {
                let _ = self.stream.get_mut().shutdown(Shutdown::Both);
                Error::from_reason(e.to_string())
            })
        }
    }
}

#[cfg(not(test))]
mod community_admission;
#[cfg(not(test))]
mod community_admission_addon;
#[cfg(not(test))]
mod community_check;
#[cfg(not(test))]
mod community_lock;
#[cfg(not(test))]
mod record_file;
#[cfg(not(test))]
#[path = "bin/theoremos-web/run_archive.rs"]
mod run_archive;
#[cfg(not(test))]
mod run_archive_addon;
#[cfg(not(test))]
#[path = "bin/theoremos-web/run_observations.rs"]
mod run_observations;
#[cfg(not(test))]
mod run_share_lock;

#[cfg(not(test))]
mod shared_community_guard {
    use napi::{Error, Result};
    use napi_derive::napi;
    use std::{fs::File, path::Path};

    #[napi]
    pub struct CommunityWriteLock {
        lock: Option<File>,
    }
    #[napi]
    impl CommunityWriteLock {
        #[napi(constructor)]
        pub fn new(root: String) -> Result<Self> {
            Ok(Self {
                lock: Some(
                    super::community_lock::lock(Path::new(&root))
                        .map_err(|e| Error::from_reason(e.to_string()))?,
                ),
            })
        }
        #[napi]
        pub fn release(&mut self) {
            self.lock.take();
        }
    }

    #[napi]
    pub struct RunShareLock {
        lock: Option<File>,
    }
    #[napi]
    impl RunShareLock {
        #[napi(constructor)]
        pub fn new(root: String) -> Result<Self> {
            Ok(Self {
                lock: Some(
                    super::run_share_lock::lock(Path::new(&root))
                        .map_err(|e| Error::from_reason(e.to_string()))?,
                ),
            })
        }
        #[napi]
        pub fn release(&mut self) {
            self.lock.take();
        }
    }
}

#[cfg(not(test))]
mod run_admission;
#[cfg(not(test))]
mod run_execution;
#[cfg(not(test))]
mod run_lifecycle;
#[cfg(not(test))]
mod run_projection;
#[cfg(not(test))]
mod run_telemetry;

#[cfg(not(test))]
#[napi_derive::napi]
pub fn confirm_formalization(
    root: String,
    owner: String,
    task: String,
    expected: String,
) -> napi::Result<String> {
    let response = match formalization_confirmation::confirm(
        std::path::Path::new(&root),
        &owner,
        &task,
        &expected,
    ) {
        Ok(value) => value,
        Err(community::ReadError::Http(status, error)) => {
            serde_json::json!({"status":status,"error":error})
        }
        Err(community::ReadError::Invalid(error)) => return Err(napi::Error::from_reason(error)),
    };
    Ok(response.to_string())
}

#[cfg(not(test))]
mod run_addon {
    use super::{
        run_execution as execution, run_lifecycle as lifecycle, run_projection as projection,
    };
    use napi::{Error, Result};
    use napi_derive::napi;
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::{io, path::Path};
    use theoremos_lean::configuration::canonical_json;

    fn convert<T>(result: io::Result<T>) -> Result<T> {
        result.map_err(|error| Error::from_reason(error.to_string()))
    }

    #[napi]
    pub fn run_creation_identity(
        mut input: Value,
        provider: Value,
        request_id: String,
    ) -> Result<Value> {
        let fields = input
            .as_object_mut()
            .ok_or_else(|| Error::from_reason("Invalid run input"))?;
        fields.shift_remove("apiKey");
        fields.entry("environment").or_insert("standard".into());
        let digest = format!(
            "{:x}",
            Sha256::digest(canonical_json(&json!({"input":input,"provider":provider})).as_bytes())
        );
        Ok(json!({"schema":"theorem-os.web-creation.v1","requestId":request_id,"digest":digest}))
    }

    #[napi]
    pub fn queue_admission(
        closing: bool,
        statuses: Vec<String>,
        owner_count: u32,
        queue_limit: u32,
        owner_limit: u32,
    ) -> Option<String> {
        let active = statuses.iter().filter(|s| s.as_str() == "running").count();
        let waiting = statuses.iter().filter(|s| s.as_str() == "queued").count();
        crate::run_admission::queue_admission_error(
            closing,
            active,
            waiting,
            owner_count,
            queue_limit,
            owner_limit,
        )
    }

    #[napi]
    pub fn initial_run(visible: Value, now: String) -> Result<Value> {
        convert(lifecycle::initial_run(visible, now))
    }
    #[napi]
    pub fn cancel_run(run: Value, now: String, event_limit: u32) -> Result<Option<Value>> {
        convert(lifecycle::cancel_run(run, now, event_limit))
    }
    #[napi]
    // Exact continuation requests can select a source revision before it has a Lean receipt.
    pub fn stored_task_source(
        root: String,
        owner: String,
        id: String,
        task: String,
        version: Option<String>,
        commit: Option<String>,
    ) -> Result<Option<Value>> {
        let dir = lifecycle::owner_home(Path::new(&root), &owner)
            .join("runs")
            .join(convert(lifecycle::run_id(&Value::String(id)))?);
        let frames = crate::run_observations::observations(&dir, None)
            .map_err(|error| Error::from_reason(format!("{error:?}")))?;
        Ok(crate::run_observations::task_source(
            &frames,
            &task,
            version.as_deref(),
            commit.as_deref(),
        )
        .cloned())
    }

    #[napi]
    pub fn persist_run_action(
        root: String,
        owner: String,
        id: String,
        action: Value,
    ) -> Result<()> {
        convert(lifecycle::persist_run_action(
            Path::new(&root),
            &owner,
            &id,
            action,
        ))
    }
    #[napi]
    pub fn persist_run(
        root: String,
        owner: String,
        summary: Value,
        observation: Option<Value>,
        creation: Option<Value>,
    ) -> Result<()> {
        convert(lifecycle::persist_run(
            Path::new(&root),
            &owner,
            summary,
            observation.map_or(
                lifecycle::Observation::Clear,
                lifecycle::Observation::Replace,
            ),
            creation,
            false,
        ))
    }
    #[napi]
    /// Queue position is the stable insertion order in the job registry. Only available slots
    /// may be dispatched; the remaining jobs see the updated active-worker count.
    pub fn plan_web_queue(queued: Vec<String>, running: u32, slots: u32, dispatch: bool) -> Value {
        let count = if dispatch {
            (slots.saturating_sub(running) as usize).min(queued.len())
        } else {
            0
        };
        let assigned = running as usize + count;
        json!({"start":&queued[..count], "waiting":queued[count..].iter().enumerate().map(|(ahead,id)|json!({
        "id":id,"queue":{"position":ahead+1,"ahead":ahead,"running":assigned,"slots":slots}
    })).collect::<Vec<_>>()})
    }

    #[napi]
    pub fn project_run_event(
        run: Value,
        kind: String,
        message: String,
        now: String,
        details: Option<Value>,
    ) -> Value {
        execution::project_run_event(run, kind, message, now, details)
    }
    #[napi]
    pub fn project_run_worker_message(
        message: Value,
        has_result: bool,
        now: String,
    ) -> Result<Option<Value>> {
        convert(execution::project_run_worker_message(
            message, has_result, now,
        ))
    }
    #[napi]
    pub fn project_run_action(
        tally: Option<Value>,
        action: Value,
        now: String,
        limit: u32,
    ) -> Value {
        execution::project_run_action(tally, action, now, limit)
    }
    #[napi]
    pub fn project_run_end(state: Value, phase: String, now: String) -> Value {
        execution::project_run_end(state, phase, now)
    }
    #[napi]
    pub fn project_run_restart(run: Value, restart: Value) -> Option<Value> {
        projection::project_run_restart(run, restart)
    }
    #[napi]
    pub fn project_run_observation(run: Value, frame: Value) -> Result<Option<Value>> {
        convert(projection::project_run_observation(run, frame))
    }
}
