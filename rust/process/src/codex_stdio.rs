use napi::{
    Env, Error, JsFunction, Result,
    threadsafe_function::{ErrorStrategy, ThreadsafeFunction, ThreadsafeFunctionCallMode},
};
use napi_derive::napi;

#[napi]
pub struct CodexStdin(theoremos_solver::codex_stdio::CodexStdin);

#[napi]
impl CodexStdin {
    #[napi(constructor)]
    pub fn new(env: Env, on_error: JsFunction) -> Result<Self> {
        let mut notify: ThreadsafeFunction<i32, ErrorStrategy::Fatal> =
            on_error.create_threadsafe_function(0, |ctx| Ok(vec![ctx.value]))?;
        notify.unref(&env)?;
        theoremos_solver::codex_stdio::CodexStdin::open(move |errno| {
            notify.call(errno, ThreadsafeFunctionCallMode::NonBlocking);
        })
        .map(Self)
        .map_err(|e| Error::from_reason(e.to_string()))
    }

    #[napi]
    pub fn child_fd(&self) -> Result<i32> {
        self.0
            .child_fd()
            .ok_or_else(|| Error::from_reason("math_codex_stdin_already_bound"))
    }
    #[napi]
    pub fn spawned(&mut self) {
        self.0.spawned();
    }
    #[napi]
    pub fn write(&self, json: String) -> Result<()> {
        self.0
            .write(json)
            .map_err(|_| Error::from_reason("math_codex_transport_closed:stdin_error:code=EPIPE"))
    }
    #[napi]
    pub fn close(&mut self) {
        self.0.close();
    }
}

type ReceivedFrames = (Vec<Vec<u8>>, bool, bool, i32);

#[napi]
pub struct CodexStdout(theoremos_solver::codex_stdio::CodexStdout);

#[napi]
impl CodexStdout {
    #[napi(constructor)]
    pub fn new(env: Env, on_data: JsFunction) -> Result<Self> {
        use napi::Status;
        // Each callback reports complete frames and then a terminal event, in wire order.
        // A two-batch queue applies backpressure while JavaScript is handling a prior event.
        let mut notify: ThreadsafeFunction<ReceivedFrames, ErrorStrategy::Fatal> = on_data
            .create_threadsafe_function(2, |ctx| {
                let (frames, eof, too_large, errno): ReceivedFrames = ctx.value;
                let mut list = ctx.env.create_array_with_length(frames.len())?;
                for (index, bytes) in frames.into_iter().enumerate() {
                    list.set_element(
                        index as u32,
                        ctx.env.create_buffer_with_data(bytes)?.into_raw(),
                    )?;
                }
                Ok(vec![
                    list.into_unknown(),
                    ctx.env.get_boolean(eof)?.into_unknown(),
                    ctx.env.get_boolean(too_large)?.into_unknown(),
                    ctx.env.create_int32(errno)?.into_unknown(),
                ])
            })?;
        notify.unref(&env)?;
        let mut decoder = theoremos_solver::codex_frames::Decoder::default();
        theoremos_solver::codex_stdio::CodexStdout::open(move |chunk| {
            let entry = match chunk {
                Ok(bytes) if bytes.is_empty() => (vec![], true, false, 0),
                Ok(bytes) => {
                    let (frames, too_large) = decoder.push(&bytes);
                    if frames.is_empty() && !too_large {
                        return true;
                    }
                    (frames, too_large, too_large, 0)
                }
                Err(e) => (vec![], true, false, e.raw_os_error().unwrap_or(libc::EIO)),
            };
            let eof = entry.1;
            notify.call(entry, ThreadsafeFunctionCallMode::Blocking) == Status::Ok && !eof
        })
        .map(Self)
        .map_err(|e| Error::from_reason(e.to_string()))
    }
    #[napi]
    pub fn child_fd(&self) -> Result<i32> {
        self.0
            .child_fd()
            .ok_or_else(|| Error::from_reason("math_codex_stdout_already_bound"))
    }
    #[napi]
    pub fn spawned(&mut self) {
        self.0.spawned();
    }
    #[napi]
    pub fn close(&mut self) {
        self.0.close();
    }
}

type ChildExit = (Option<i32>, Option<i32>);

#[napi(object)]
pub struct ChildLaunch {
    pub args: Vec<String>,
    pub descriptors: Vec<i32>,
    pub info_descriptor: Option<i32>,
}

#[napi]
pub struct CodexChild(std::sync::Arc<theoremos_solver::codex_child::CodexChild>);

#[napi]
impl CodexChild {
    #[napi(constructor)]
    pub fn new(
        program: String,
        environment: std::collections::HashMap<String, String>,
        input: &CodexStdin,
        output: &CodexStdout,
        on_exit: JsFunction,
        launch: Option<ChildLaunch>,
        on_identity: Option<JsFunction>,
    ) -> Result<Self> {
        use std::os::fd::BorrowedFd;
        let exited: ThreadsafeFunction<ChildExit, ErrorStrategy::Fatal> = on_exit
            .create_threadsafe_function(0, |ctx| {
                let (code, signal) = ctx.value;
                Ok(vec![code, signal])
            })?;
        let stdin = input
            .0
            .child_fd()
            .ok_or_else(|| Error::from_reason("math_codex_stdin_already_bound"))?;
        let stdout = output
            .0
            .child_fd()
            .ok_or_else(|| Error::from_reason("math_codex_stdout_already_bound"))?;
        let report = if let Some(callback) = on_identity {
            let callback: ThreadsafeFunction<serde_json::Value, ErrorStrategy::Fatal> = callback
                .create_threadsafe_function(0, |ctx| Ok(vec![ctx.env.to_js_value(&ctx.value)?]))?;
            Some(Box::new(
                move |result: std::result::Result<serde_json::Value, String>| {
                    let message = match result {
                        Ok(identity) => serde_json::json!({"identity":identity}),
                        Err(reason) => serde_json::json!({"error":reason}),
                    };
                    callback.call(message, ThreadsafeFunctionCallMode::NonBlocking);
                },
            )
                as Box<
                    dyn FnOnce(std::result::Result<serde_json::Value, String>) + Send,
                >)
        } else {
            None
        };
        if let Some(launch) = &launch
            && (launch.info_descriptor.is_some() != report.is_some()
                || launch
                    .info_descriptor
                    .is_some_and(|fd| fd != 3 + launch.descriptors.len() as i32))
        {
            return Err(Error::from_reason("math_harness_info_descriptor_invalid"));
        }
        let launch = launch
            .as_ref()
            .map(|spec| theoremos_solver::codex_child::Launch {
                args: &spec.args,
                descriptors: &spec.descriptors,
                namespace: report,
            });
        // The sockets remain owned by the N-API wrappers throughout this synchronous call.
        let child = theoremos_solver::codex_child::CodexChild::launch(
            &program,
            &environment,
            unsafe { BorrowedFd::borrow_raw(stdin) },
            unsafe { BorrowedFd::borrow_raw(stdout) },
            launch,
            move |code, signal| {
                exited.call((code, signal), ThreadsafeFunctionCallMode::NonBlocking);
            },
        )
        .map_err(|e| {
            Error::from_reason(format!(
                "math_codex_spawn_errno:{}",
                e.raw_os_error().unwrap_or(libc::EIO)
            ))
        })?;
        Ok(Self(std::sync::Arc::new(child)))
    }

    #[napi]
    pub fn stop(&self) -> napi::bindgen_prelude::AsyncTask<ChildStop> {
        napi::bindgen_prelude::AsyncTask::new(ChildStop {
            child: self.0.clone(),
            confirm: false,
        })
    }
    #[napi]
    pub fn confirm(&self) -> napi::bindgen_prelude::AsyncTask<ChildStop> {
        napi::bindgen_prelude::AsyncTask::new(ChildStop {
            child: self.0.clone(),
            confirm: true,
        })
    }
}
pub struct ChildStop {
    child: std::sync::Arc<theoremos_solver::codex_child::CodexChild>,
    confirm: bool,
}
impl napi::Task for ChildStop {
    type Output = serde_json::Value;
    type JsValue = napi::JsUnknown;
    fn compute(&mut self) -> Result<Self::Output> {
        if !self.confirm {
            self.child.stop();
            return Ok(serde_json::Value::Null);
        }
        Ok(match self.child.confirm() {
            Ok(()) => serde_json::json!({"status":"stopped"}),
            Err(reason) => serde_json::json!({"status":"unconfirmed","reason":reason}),
        })
    }
    fn resolve(&mut self, env: Env, output: Self::Output) -> Result<Self::JsValue> {
        env.to_js_value(&output)
    }
}
