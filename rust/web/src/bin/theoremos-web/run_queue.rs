//! The hosted service owns FIFO order and holds a slot until worker cleanup completes.
use crate::run_admission::queue_admission_error;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    concurrency: usize,
    queue_limit: u32,
    owner_limit: u32,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            concurrency: 1,
            queue_limit: 8,
            owner_limit: 40,
        }
    }
}
impl Limits {
    pub(crate) fn from_env(concurrency: usize, queue_limit: u32) -> Self {
        Self {
            concurrency,
            queue_limit,
            ..Self::default()
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub owner: String,
    pub created_at: String,
    #[serde(skip)]
    pub native: bool,
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Action {
    Admit {
        owner_count: u32,
    },
    Enqueue(Job),
    Position {
        id: String,
    },
    Claim,
    #[serde(skip)]
    ClaimNative,
    Cancel {
        id: String,
    },
    Finish {
        id: String,
    },
    Close,
}

#[derive(Default)]
pub struct Queue {
    limits: Limits,
    waiting: VecDeque<Job>,
    running: HashSet<String>,
    closing: bool,
    revision: u64,
}

impl Queue {
    pub fn compatibility_ready(&self) -> bool {
        !self.closing
            && self.running.len() < self.limits.concurrency
            && self.waiting.front().is_some_and(|job| !job.native)
    }

    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    pub fn apply(&mut self, action: Action) -> (Value, Option<u64>) {
        let (result, changed) = match action {
            Action::Admit { owner_count } => {
                let error = queue_admission_error(
                    self.closing,
                    self.running.len(),
                    self.waiting.len(),
                    owner_count,
                    self.limits.queue_limit,
                    self.limits.owner_limit,
                );
                (json!({"error":error}), false)
            }
            Action::Enqueue(job) => {
                let position = self.position(self.waiting.len());
                self.waiting.push_back(job);
                (json!({"position":position}), true)
            }
            Action::Position { id } => {
                let position = self.waiting.iter().position(|job| job.id == id);
                (
                    json!({"position":position.map(|ahead| self.position(ahead))}),
                    false,
                )
            }
            Action::Claim | Action::ClaimNative => {
                if !self.closing
                    && self.running.len() < self.limits.concurrency
                    && self
                        .waiting
                        .front()
                        .is_some_and(|job| job.native == matches!(action, Action::ClaimNative))
                    && let Some(job) = self.waiting.pop_front()
                {
                    self.running.insert(job.id.clone());
                    (json!({"id":job.id}), true)
                } else {
                    (Value::Null, false)
                }
            }
            Action::Cancel { id } => {
                let previous = self.waiting.len();
                self.waiting.retain(|job| job.id != id);
                (Value::Null, previous != self.waiting.len())
            }
            Action::Finish { id } => (Value::Null, self.running.remove(&id)),
            Action::Close => {
                self.closing = true;
                (Value::Null, false)
            }
        };
        let revision = changed.then(|| {
            self.revision += 1;
            self.revision
        });
        (result, revision)
    }

    pub fn waiting_owners(&self) -> HashSet<String> {
        self.waiting.iter().map(|job| job.owner.clone()).collect()
    }

    fn position(&self, ahead: usize) -> Value {
        json!({"position":ahead+1,"ahead":ahead,"running":self.running.len(),"slots":self.limits.concurrency})
    }

    pub fn positions(&self, owner: &str) -> HashMap<String, Value> {
        self.waiting
            .iter()
            .enumerate()
            .filter(|(_, job)| job.owner == owner)
            .map(|(ahead, job)| (job.id.clone(), self.position(ahead)))
            .collect()
    }

    pub fn counts(&self) -> Value {
        let mut counts = json!({"running":self.running.len(),"queued":self.waiting.len()});
        if let Some(at) = self.waiting.front() {
            counts["oldestQueuedAt"] = json!(at.created_at);
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_and_compatibility_runs_share_fifo_order_and_slots() {
        let mut queue = Queue::default();
        for (id, native) in [
            ("rust-first", true),
            ("compatibility", false),
            ("rust-last", true),
        ] {
            queue.apply(Action::Enqueue(Job {
                id: id.into(),
                owner: "owner".into(),
                created_at: "2026-12-04T00:00:00.000Z".into(),
                native,
            }));
        }
        assert!(queue.apply(Action::Claim).0.is_null());
        assert_eq!(queue.apply(Action::ClaimNative).0["id"], "rust-first");
        assert!(queue.apply(Action::Claim).0.is_null());
        queue.apply(Action::Finish {
            id: "rust-first".into(),
        });
        assert!(queue.apply(Action::ClaimNative).0.is_null());
        assert!(queue.compatibility_ready());
        assert_eq!(queue.apply(Action::Claim).0["id"], "compatibility");
        assert!(queue.apply(Action::ClaimNative).0.is_null());
        queue.apply(Action::Finish {
            id: "compatibility".into(),
        });
        assert_eq!(queue.apply(Action::ClaimNative).0["id"], "rust-last");
    }
}
