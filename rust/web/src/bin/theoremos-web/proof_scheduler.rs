//! Dispatch native submissions from the same FIFO as the remaining compatibility jobs.
use super::{App, ReadError, proof_execution, run_queue::Action, run_write};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{Notify, watch};

#[derive(Default)]
pub(super) struct Scheduler {
    jobs: Mutex<HashMap<String, Job>>,
    changed: Notify,
}

struct Job {
    owner: String,
    request: Option<Value>,
    key: String,
    cancel: watch::Sender<()>,
}

impl Scheduler {
    pub(super) fn register(&self, id: &str, owner: String, request: Value) {
        self.jobs.lock().unwrap().insert(
            id.into(),
            Job {
                owner,
                key: request["input"]["apiKey"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
                request: Some(request),
                cancel: watch::channel(()).0,
            },
        );
    }

    pub(super) fn key(&self, owner: &str, id: &str) -> Option<String> {
        self.jobs
            .lock()
            .unwrap()
            .get(id)
            .filter(|job| job.owner == owner && job.request.is_none())
            .map(|job| job.key.clone())
    }

    pub(super) async fn drive(app: Arc<App>, mut stop: watch::Receiver<()>) {
        let changed = app.sessions.lock().unwrap().proof_queue_changed.clone();
        let Some(proof) = app.proof_socket.as_ref() else {
            return;
        };
        let compatibility = app
            .upstream
            .as_ref()
            .map(|socket| socket.with_file_name("jobs.sock"));
        loop {
            tokio::select! {
                biased;
                _ = stop.changed() => break,
                _ = changed.notified() => {},
            }
            let legacy_ready = {
                let mut sessions = app.sessions.lock().unwrap();
                while let Some(id) = sessions.proof_queue(Action::ClaimNative)["id"].as_str() {
                    let id = id.to_owned();
                    let next = {
                        let mut jobs = app.proof_scheduler.jobs.lock().unwrap();
                        jobs.get_mut(&id).and_then(|job| {
                            Some((
                                job.owner.clone(),
                                job.request.take()?,
                                job.cancel.subscribe(),
                            ))
                        })
                    };
                    let Some((owner, request, cancel)) = next else {
                        sessions.proof_queue(Action::Finish { id });
                        continue;
                    };
                    let app = app.clone();
                    let proof = proof.clone();
                    tokio::spawn(async move {
                        proof_execution::execute(
                            app.clone(),
                            owner,
                            id.clone(),
                            request,
                            proof,
                            cancel,
                        )
                        .await;
                        let mut sessions = app.sessions.lock().unwrap();
                        app.proof_scheduler.jobs.lock().unwrap().remove(&id);
                        sessions.proof_queue(Action::Finish { id });
                        app.proof_scheduler.changed.notify_waiters();
                    });
                }
                sessions.compatibility_ready()
            };
            if legacy_ready && let Some(compatibility) = &compatibility {
                let _ = tokio::time::timeout(
                    Duration::from_secs(3),
                    run_write::dispatch(compatibility, "/pump", json!({})),
                )
                .await;
            }
        }
    }

    pub(super) fn cancel(app: &App, owner: &str, id: &str) -> Result<Value, ReadError> {
        let run = proof_execution::cancel(app, owner, id)?;
        if run["status"] == "cancelled" {
            let mut sessions = app.sessions.lock().unwrap();
            let mut jobs = app.proof_scheduler.jobs.lock().unwrap();
            if let Some(job) = jobs.get(id).filter(|job| job.owner == owner) {
                if job.request.is_some() {
                    jobs.remove(id);
                    sessions.proof_queue(Action::Cancel { id: id.into() });
                    app.proof_scheduler.changed.notify_waiters();
                } else {
                    job.cancel.send_replace(());
                }
            }
        }
        Ok(run)
    }

    pub(super) async fn stop_owner(app: &App, owner: &str) -> Result<(), ReadError> {
        let ids = app
            .proof_scheduler
            .jobs
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, job)| job.owner == owner)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in ids {
            Self::cancel(app, owner, &id)?;
        }
        app.proof_scheduler.wait(Some(owner)).await;
        Ok(())
    }

    pub(super) async fn close(app: &App) {
        let ids = {
            app.sessions.lock().unwrap().proof_queue(Action::Close);
            app.proof_scheduler
                .jobs
                .lock()
                .unwrap()
                .iter()
                .map(|(id, job)| (id.clone(), job.owner.clone()))
                .collect::<Vec<_>>()
        };
        for (id, owner) in ids {
            if let Err(error) = Self::cancel(app, &owner, &id) {
                eprintln!("[web_proof_shutdown] {id}: {error:?}");
                let mut sessions = app.sessions.lock().unwrap();
                let mut jobs = app.proof_scheduler.jobs.lock().unwrap();
                if let Some(job) = jobs.get(&id) {
                    if job.request.is_some() {
                        jobs.remove(&id);
                        sessions.proof_queue(Action::Cancel { id });
                    } else {
                        job.cancel.send_replace(());
                    }
                }
            }
        }
        app.proof_scheduler.wait(None).await;
    }

    async fn wait(&self, owner: Option<&str>) {
        loop {
            let changed = self.changed.notified();
            if !self
                .jobs
                .lock()
                .unwrap()
                .values()
                .any(|job| owner.is_none_or(|owner| job.owner == owner))
            {
                return;
            }
            changed.await;
        }
    }
}
