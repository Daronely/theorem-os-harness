//! Live run lists use the job revisions already published to the session registry.
use super::*;
use http_body_util::BodyExt;
use hyper::body::{Bytes, Frame};
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::sync::{mpsc, oneshot, watch};

pub(crate) struct Access {
    pub owner: String,
    pub cookie: Option<String>,
    pub view: Value,
    changes: Option<(watch::Receiver<String>, oneshot::Receiver<()>)>,
}
impl Sessions {
    pub(super) fn run_view(&self, owner: &str) -> Value {
        self.runs.get(owner).cloned().unwrap_or_else(|| {
            let generation = self
                .settings
                .as_ref()
                .and_then(|s| s.context["runVersionId"].as_str())
                .unwrap_or("");
            let version = digest(&format!("{generation}/{owner}/0"));
            json!({"runs":[],"version":format!("\"{version}\"")})
        })
    }
    pub(super) fn publish_runs(&mut self, owner: String, version: String, runs: Value) {
        if let Some(watch) = self.run_changes.get(&owner) {
            if watch.receiver_count() == 0 {
                self.run_changes.remove(&owner);
            } else {
                watch.send_if_modified(|last| {
                    if *last == version {
                        return false;
                    }
                    last.clone_from(&version);
                    true
                });
            }
        }
        self.runs
            .insert(owner, json!({"runs":runs,"version":version}));
    }
    pub(crate) fn run_list(
        &mut self,
        root: &Path,
        cookies: &str,
        secure: bool,
        stream: bool,
    ) -> Result<Option<Access>, ReadError> {
        let Some(settings) = &self.settings else {
            return Ok(None);
        };
        let now = chrono::Utc::now().timestamp_millis();
        let auth = settings.auth.is_some();
        let expired = self.expired(now);
        if !auth && !expired.is_empty() {
            return Ok(None);
        }
        for id in expired {
            self.revoke(root, &id)?;
        }
        let Some(mut session) = self.cookie_identity(root, cookies)? else {
            return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
        };
        session.touched_at = now;
        crate::session_http::save(root, &session.id, &session)?;
        self.active.insert(session.id.clone(), session.clone());
        let settings = self.settings.as_ref().unwrap();
        let owner = if auth {
            let account = session
                .account
                .as_ref()
                .ok_or(ReadError::Http(401, "请先登录。"))?;
            if let Some(version) = settings.context["base"]["termsVersion"].as_str() {
                let stored = record(&challenges::at(root, "accounts", account.login()))?
                    .unwrap_or(Value::Null);
                if stored["termsVersion"] != version {
                    return Err(ReadError::Http(428, "使用条款已更新，请先确认后继续。"));
                }
            }
            format!("account:{}", account.id)
        } else {
            session.id.clone()
        };
        let cookie = (!auth).then(|| browser::session_cookie(&session, settings, secure));
        let view = self.run_view(&owner);
        let changes = if stream {
            self.run_changes
                .retain(|_, watch| watch.receiver_count() > 0);
            let watch = self
                .run_changes
                .entry(owner.clone())
                .or_insert_with(|| watch::channel(view["version"].as_str().unwrap_or("").into()).0);
            let changes = watch.subscribe();
            let (close, revoked) = oneshot::channel();
            let streams = self.streams.entry(session.id).or_default();
            streams.retain(|tx| !tx.is_closed());
            streams.push(close);
            Some((changes, revoked))
        } else {
            None
        };
        Ok(Some(Access {
            owner: digest(&owner),
            cookie,
            view,
            changes,
        }))
    }
}

struct Events {
    frames: mpsc::Receiver<Bytes>,
    revoked: oneshot::Receiver<()>,
}
impl hyper::body::Body for Events {
    type Data = Bytes;
    type Error = hyper::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        use std::future::Future;
        if Pin::new(&mut self.revoked).poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        self.frames
            .poll_recv(cx)
            .map(|value| value.map(|bytes| Ok(Frame::data(bytes))))
    }
}
fn event(version: &str) -> Bytes {
    Bytes::from(format!(
        "event: runs-changed\ndata: {}\n\n",
        json!({"version":version})
    ))
}
impl Access {
    pub(crate) fn response(self, tag: &str, encoding: &str) -> Result<crate::Resp, crate::ErrBox> {
        let version = self.view["version"]
            .as_str()
            .ok_or_else(|| io::Error::other("invalid run version"))?;
        let mut response = if let Some((mut changes, revoked)) = self.changes {
            let (tx, rx) = mpsc::channel(4);
            tx.try_send(Bytes::from_static(b"retry: 5000\n\n")).unwrap();
            tx.try_send(event(version)).unwrap();
            tokio::spawn(async move {
                let interval = std::time::Duration::from_secs(20);
                let mut heartbeat =
                    tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
                loop {
                    let frame = tokio::select! {biased;
                        _=tx.closed()=>break,
                        result=changes.changed()=>{
                            if result.is_err(){break;}
                            event(changes.borrow_and_update().as_str())
                        },
                        _=heartbeat.tick()=>Bytes::from_static(b": keep-alive\n\n"),
                    };
                    if tx.send(frame).await.is_err() {
                        break;
                    }
                }
            });
            hyper::Response::builder()
                .header("content-type", "text/event-stream; charset=utf-8")
                .header("connection", "keep-alive")
                .header("x-accel-buffering", "no")
                .body(
                    Events {
                        frames: rx,
                        revoked,
                    }
                    .boxed_unsync(),
                )?
        } else {
            let mut response = if tag == version {
                hyper::Response::builder()
                    .status(304)
                    .body(crate::full(Bytes::new()))?
            } else {
                crate::community_json(json!({"runs":self.view["runs"]}), encoding)?
            };
            response.headers_mut().insert("etag", version.parse()?);
            response
        };
        response
            .headers_mut()
            .insert("x-theoremos-owner", self.owner.parse()?);
        if let Some(cookie) = self.cookie {
            response.headers_mut().append("set-cookie", cookie.parse()?);
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn revisions_are_private_and_revocation_discards_queued_events() {
        let directory = tempfile::tempdir().unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let mut sessions = Sessions::default();
        sessions.update(Update::Start {
            settings: serde_json::from_value(
                json!({"ttl":60000,"locale":"en","context":{"runVersionId":"fixture"}}),
            )
            .unwrap(),
            sessions: vec![Session {
                id: "visit".to_owned(),
                csrf: "unused".to_owned(),
                touched_at: now,
                account: None,
                password_reset_until: None,
            }],
        });
        let list = sessions
            .run_list(directory.path(), "theoremos_session=visit", false, true)
            .unwrap()
            .unwrap();
        let view = list.view.clone();
        let mut response = list.response("", "").unwrap().into_body();
        assert_eq!(
            response
                .frame()
                .await
                .unwrap()
                .unwrap()
                .into_data()
                .unwrap(),
            "retry: 5000\n\n"
        );
        assert_eq!(
            response
                .frame()
                .await
                .unwrap()
                .unwrap()
                .into_data()
                .unwrap(),
            event(view["version"].as_str().unwrap())
        );
        sessions.publish_runs("another".into(), "unrelated".into(), json!([]));
        sessions.publish_runs("visit".into(), "second".into(), json!([]));
        let changed = tokio::time::timeout(std::time::Duration::from_secs(2), response.frame())
            .await
            .unwrap();
        assert_eq!(
            changed.unwrap().unwrap().into_data().unwrap(),
            event("second")
        );
        sessions.publish_runs("visit".into(), "third".into(), json!([]));
        tokio::task::yield_now().await;
        sessions.forget("visit");
        assert!(response.frame().await.is_none());
    }
}
