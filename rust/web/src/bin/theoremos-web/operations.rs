//! Read-only administrative status from the current schedulers, disk, mail counters and worker image.
use super::{App, ErrBox, Resp, api_json, identity, product};
use hyper::{Request, body::Incoming};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Default, Deserialize)]
struct Queue {
    running: usize,
    waiting: Vec<String>,
}
impl Queue {
    fn report(&self, fifo: bool) -> Value {
        let mut report = json!({"running":self.running, "queued":self.waiting.len()});
        let oldest = if fifo {
            self.waiting.first()
        } else {
            self.waiting.iter().min()
        };
        if let Some(at) = oldest {
            report["oldestQueuedAt"] = json!(at);
        }
        report
    }
}
#[derive(Default, Deserialize)]
pub struct Queues {
    #[serde(default)]
    formalization: Queue,
    precheck: Queue,
    conversation: Queue,
    paper: Queue,
}
impl Queues {
    pub fn report(&self) -> Value {
        json!({
            "formalization": self.formalization.report(false),
            "precheck": self.precheck.report(true),
            "conversation": self.conversation.report(false),
            "paper": self.paper.report(false),
        })
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailFailures {
    smtp: u64,
    last_smtp_failure_at: Option<String>,
}
impl MailFailures {
    pub fn combined(&self, native: u64, native_at: Option<&str>) -> Value {
        let mut failures = json!({"smtp": self.smtp + native});
        if let Some(at) = self.last_smtp_failure_at.as_deref().max(native_at) {
            failures["lastSmtpFailureAt"] = json!(at);
        }
        failures
    }
}

pub async fn read(app: &Arc<App>, req: &Request<Incoming>, accept: &str) -> Result<Resp, ErrBox> {
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|h| h.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let service = app.clone();
    let auth = tokio::task::spawn_blocking(move || {
        service.sessions.lock().unwrap().begin_request(
            &service.data,
            &cookies,
            "",
            service.secure,
            identity::RequestScope::AdminRead,
        )
    })
    .await?;
    let (mut reply, _) = match auth {
        Ok(access) => access,
        Err(e) => return api_json(Err(e), accept),
    };
    if reply.status == 200 {
        let runtime = app.readiness.probe(&app.worker_image).await;
        let service = app.clone();
        let result = tokio::task::spawn_blocking(move || {
            let mut body = service.sessions.lock().unwrap().operations()?;
            body["queues"]["precheck"] = service.prechecks.counts();
            if let Some(queue) = &service.formalizations {
                body["queues"]["formalization"] = queue.counts();
            }
            let maintenance = identity::record(&service.data.join("operations/maintenance.json"))?
                .is_some_and(|v| v["enabled"] == true);
            body["maintenance"] = maintenance.into();
            let disk = product::disk(&service.data);
            if let Some((available, total)) = disk {
                body["disk"] = json!({"availableBytes":available,"totalBytes":total});
            }
            body["ready"] = json!(
                disk.is_some_and(|(available, _)| available >= 1024u64.pow(3))
                    && runtime["ready"] == true
                    && runtime["nativeTeam"] == true
            );
            Ok(body)
        })
        .await?;
        match result {
            Ok(body) => reply.body = body,
            Err(e) => return api_json(Err(e), accept),
        }
    }
    app.finish_reply(reply, accept).await
}
