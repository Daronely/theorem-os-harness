mod archive;
mod budgets;
#[cfg(not(test))]
mod codex_stdio;
#[cfg(not(test))]
mod continuation_seed;
#[cfg(not(test))]
mod diagnostic_session;
mod environment;
mod evaluation;
mod evidence;
#[cfg(not(test))]
mod formalization_audit;
#[cfg(not(test))]
mod git;
#[cfg(not(test))]
mod informalization;
#[cfg(not(test))]
mod response_usage;
#[cfg(not(test))]
mod sub2api_auth;
#[cfg(not(test))]
mod sub2api_http;

#[cfg(not(test))]
mod formalization_compiler;
mod lean_diagnostics;
#[cfg(not(test))]
mod lean_sources;
#[cfg(not(test))]
mod lease;
#[cfg(not(test))]
mod library;
#[cfg(not(test))]
mod proof_projection;

#[cfg(not(test))]
mod image_cache;
mod research;
mod resume;
#[cfg(not(test))]
mod retrieval;
mod retry;
mod rpc;
mod run_options;
#[cfg(not(test))]
mod team_control;

mod turn;

#[cfg(not(test))]
mod addon {
    use napi::{Error, Result};
    use napi_derive::napi;
    use serde_json::Value;
    use theoremos_supervision::{group, namespace, session};

    #[napi]
    pub fn open_recovered_snapshot(
        output: String,
        env: std::collections::HashMap<String, String>,
    ) -> Result<Value> {
        theoremos_library::recovery::recheck::open(output.as_ref(), &env)
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    use std::collections::HashMap;
    use theoremos_library::recovery::recheck::{Check, Recheck};

    #[napi]
    pub struct RecoveryRecheck(Recheck);

    #[napi]
    impl RecoveryRecheck {
        #[napi(constructor)]
        pub fn new(opened: Value, git_env: HashMap<String, String>, env: Value) -> Result<Self> {
            Recheck::start(
                opened,
                &git_env,
                env.as_object()
                    .ok_or_else(|| Error::from_reason("math_recovery_environment_invalid"))?,
            )
            .map(Self)
            .map_err(recovery_error)
        }

        #[napi]
        pub fn context(&self) -> Value {
            self.0.context()
        }

        #[napi]
        pub fn next_batch(&mut self) -> Result<Option<Value>> {
            self.0.next_batch().map_err(recovery_error)
        }

        #[napi]
        pub fn checked(&mut self, checks: String) -> Result<Option<Value>> {
            let checks: Vec<Check> = serde_json::from_str(&checks)
                .map_err(|error| Error::from_reason(error.to_string()))?;
            self.0.checked(checks).map_err(recovery_error)
        }

        #[napi]
        pub fn rejected(&mut self, reason: String) -> Result<Option<Value>> {
            self.0.rejected(&reason).map_err(recovery_error)
        }

        #[napi]
        pub fn interrupt(&mut self) -> Result<()> {
            self.0.interrupt().map_err(recovery_error)
        }

        #[napi]
        pub fn result(&self) -> Value {
            self.0.result()
        }
    }

    fn recovery_error(error: Box<dyn std::error::Error>) -> Error {
        Error::from_reason(error.to_string())
    }

    #[napi]
    pub fn task_type_contract_error(task: Value) -> Option<String> {
        theoremos_solver::projection::assignment::type_contract_error(&task)
    }

    #[napi]
    pub fn recover_math_snapshot(
        snapshot: String,
        output: String,
        env: std::collections::HashMap<String, String>,
        source: Option<String>,
    ) -> Result<Value> {
        theoremos_library::recovery::recover(
            snapshot.as_ref(),
            output.as_ref(),
            source.as_deref().map(std::path::Path::new),
            &env,
        )
        .map_err(|e| Error::from_reason(e.to_string()))
    }

    #[napi]
    pub fn lean_toolchain_readiness(
        root: String,
        env: Value,
        timeout_ms: Option<u32>,
    ) -> Result<Value> {
        theoremos_lean::readiness(&root, &env, timeout_ms)
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    #[napi]
    pub fn identify(info: Value) -> Result<Value> {
        namespace::identify(info).map_err(Error::from_reason)
    }

    #[napi]
    pub fn confirm(identity: Value) -> Value {
        namespace::confirm(&identity)
    }

    #[napi]
    pub fn reap(identity: Value) {
        namespace::reap(&identity)
    }

    #[napi]
    pub fn exit_ticks() -> Option<f64> {
        session::exit_ticks().map(|n| n as f64)
    }

    #[napi]
    pub fn probe(pid: u32) -> String {
        group::probe(pid).into()
    }

    #[napi]
    pub fn signal(pid: u32, signal: String, ticks: Option<f64>) -> bool {
        group::signal(pid, &signal, ticks.map(|n| n as u64))
    }

    #[napi]
    pub fn sweep(sid: u32, ticks: f64) -> Option<u32> {
        if !ticks.is_finite()
            || ticks < 0.0
            || ticks.fract() != 0.0
            || ticks > ((1_u64 << 53) - 1) as f64
        {
            return None;
        }
        session::sweep(sid, ticks as u64).ok()?.try_into().ok()
    }
}
