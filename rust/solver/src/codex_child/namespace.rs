//! Read Bubblewrap's report before stopping a launcher that may still be creating PID 1.
use serde_json::Value;
use std::{
    io::{self, Read},
    os::unix::net::UnixStream,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use theoremos_supervision::namespace;

pub type Report = Result<Value, String>;
const UNAVAILABLE: &str = "math_harness_process_identity_unavailable";

#[derive(Default)]
struct State {
    report: Option<Report>,
    exited: bool,
}
#[derive(Default, Clone)]
pub(super) struct Watch(Arc<(Mutex<State>, Condvar)>);

fn read(mut pipe: UnixStream) -> Report {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut data = Vec::new();
    let mut chunk = [0; 4097];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || pipe.set_read_timeout(Some(left)).is_err() {
            return Err(UNAVAILABLE.into());
        }
        match pipe.read(&mut chunk) {
            Ok(0) => return Err(UNAVAILABLE.into()),
            Ok(n) => data.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(UNAVAILABLE.into()),
        }
        if data.len() > 4096 {
            return Err("math_harness_process_identity_invalid".into());
        }
        if let Ok(value) = serde_json::from_slice(&data) {
            return namespace::identify(value);
        }
    }
}

impl Watch {
    pub(super) fn open(
        reader: UnixStream,
        notify: impl FnOnce(Report) + Send + 'static,
    ) -> io::Result<Self> {
        let watch = Self::default();
        let worker = watch.clone();
        thread::Builder::new()
            .name("codex-namespace".into())
            .spawn(move || {
                let report = read(reader);
                {
                    let mut state = worker.0.0.lock().unwrap();
                    if state.exited
                        && let Ok(identity) = &report
                    {
                        namespace::reap(identity);
                    }
                    state.report = Some(report.clone());
                    worker.0.1.notify_all();
                }
                notify(report);
            })?;
        Ok(watch)
    }
    pub(super) fn before_stop(&self) {
        drop(
            self.0
                .1
                .wait_timeout_while(self.0.0.lock().unwrap(), Duration::from_secs(2), |state| {
                    !state.exited && state.report.is_none()
                })
                .unwrap(),
        );
    }
    pub(super) fn reap(&self, exited: bool) {
        let mut state = self.0.0.lock().unwrap();
        if exited {
            state.exited = true;
            self.0.1.notify_all();
        }
        if let Some(Ok(identity)) = &state.report {
            namespace::reap(identity);
        }
    }
    pub(super) fn stopped(&self) -> Result<bool, &'static str> {
        let state = self.0.0.lock().unwrap();
        let Some(Ok(identity)) = &state.report else {
            return Err("process-identity-unavailable");
        };
        match namespace::confirm(identity) {
            v if v["status"] == "stopped" => Ok(true),
            v if v["reason"] == "process-group-active" => Ok(false),
            _ => Err("process-identity-unavailable"),
        }
    }
}
