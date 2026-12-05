//! Read persisted run records and overlay queue positions from the active scheduler.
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
    pub session_id: String,
    pub cookie: Option<String>,
    pub view: Value,
    projection: Option<Projection>,
    changes: Option<(watch::Receiver<String>, oneshot::Receiver<()>)>,
}

struct Projection {
    owner: String,
    queue: HashMap<String, Value>,
    actions: HashMap<String, Value>,
}

#[derive(Clone, Copy)]
pub(crate) enum Selection<'a> {
    Owner,
    Single(&'a str),
    List,
    Stream,
}

fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn read_run(dir: &Path, owner: &str, id: &str) -> Result<Option<Value>, ReadError> {
    let dir = dir.join(id);
    let Some(mut saved) = record(&dir.join("run.json"))? else {
        return Ok(None);
    };
    if saved["owner"] != owner || saved["run"]["id"] != id {
        return Ok(None);
    }
    let mut run = saved["run"].take();
    if let Some(sequence) = saved["observationSequence"].as_u64()
        && let Some(frame) = record(&dir.join("observations").join(format!("{sequence}.json")))?
    {
        run["observation"] = crate::run_observations::hydrate(&dir, vec![frame])?.remove(0);
    }
    Ok(Some(run))
}

pub(crate) fn read_owned(root: &Path, owner: &str, id: &str) -> Result<Option<Value>, ReadError> {
    if !valid_id(id) {
        return Ok(None);
    }
    read_run(
        &root.join("owners").join(digest(owner)).join("runs"),
        owner,
        id,
    )
}

pub(crate) fn read_owned_runs(root: &Path, owner: &str) -> Result<Vec<Value>, ReadError> {
    let dir = root.join("owners").join(digest(owner)).join("runs");
    let mut runs = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                if let Some(id) = entry.file_name().to_str().filter(|id| valid_id(id))
                    && let Some(run) = read_run(&dir, owner, id)?
                {
                    runs.push(run);
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    runs.sort_by(|a, b| {
        b["createdAt"]
            .as_str()
            .cmp(&a["createdAt"].as_str())
            .then_with(|| b["id"].as_str().cmp(&a["id"].as_str()))
    });
    Ok(runs)
}

impl Projection {
    fn read(&self, root: &Path, selection: &Selection<'_>) -> Result<Value, ReadError> {
        let owner = &self.owner;
        let mut runs = match selection {
            Selection::Owner => return Ok(Value::Null),
            Selection::Single(id) => read_owned(root, owner, id)?.into_iter().collect(),
            Selection::List | Selection::Stream => read_owned_runs(root, owner)?,
        };
        for run in &mut runs {
            let id = run["id"].as_str().unwrap_or_default();
            if run["status"] == "queued"
                && let Some(position) = self.queue.get(id)
            {
                run["queue"] = position.clone();
            }
            let id = run["id"].as_str().unwrap_or_default();
            if let Some(actions) = self.actions.get(id)
                && actions["count"].as_u64() >= run["actions"]["count"].as_u64()
                && actions["dropped"].as_u64() >= run["actions"]["dropped"].as_u64()
            {
                run["actions"] = actions.clone();
            }
        }
        let version = match selection {
            Selection::List | Selection::Stream => format!(
                "\"{}\"",
                digest(&format!("{owner}/{}", serde_json::to_string(&runs)?))
            ),
            _ => String::new(),
        };
        Ok(json!({"runs":runs,"version":version}))
    }
}

impl Sessions {
    pub(crate) fn forget_run_projection(&mut self, owner: &str) {
        self.run_actions.remove(owner);
        self.run_changes.remove(owner);
    }

    pub(crate) fn retire_run(&mut self, owner: String, id: &str) {
        if let Some(actions) = self.run_actions.get_mut(&owner) {
            actions.remove(id);
        }
        self.wake_runs(&owner, &format!("deleted/{id}"));
    }

    pub(crate) fn archive_run(&mut self, owner: String, id: &str, summary: &Value) {
        self.wake_runs(&owner, &format!("archive/{id}/{}", summary["id"]));
    }

    fn projection(&self, owner: &str) -> Projection {
        Projection {
            owner: owner.into(),
            queue: self.research.positions(owner),
            actions: self.run_actions.get(owner).cloned().unwrap_or_default(),
        }
    }

    pub(super) fn run_view(&self, root: &Path, owner: &str) -> Result<Value, ReadError> {
        self.projection(owner).read(root, &Selection::List)
    }

    pub(crate) fn wake_runs(&mut self, owner: &str, version: &str) {
        if let Some(watch) = self.run_changes.get(owner) {
            if watch.receiver_count() == 0 {
                self.run_changes.remove(owner);
            } else {
                watch.send_if_modified(|last| {
                    if last == version {
                        return false;
                    }
                    *last = version.into();
                    true
                });
            }
        }
    }
    pub(crate) fn run_list(
        &mut self,
        root: &Path,
        cookies: &str,
        secure: bool,
        selection: Selection<'_>,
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
        let projection = (!matches!(selection, Selection::Owner)).then(|| self.projection(&owner));
        let changes = if matches!(selection, Selection::Stream) {
            self.run_changes
                .retain(|_, watch| watch.receiver_count() > 0);
            let watch = self
                .run_changes
                .entry(owner.clone())
                .or_insert_with(|| watch::channel(String::new()).0);
            let changes = watch.subscribe();
            let (close, revoked) = oneshot::channel();
            let streams = self.streams.entry(session.id.clone()).or_default();
            streams.retain(|tx| !tx.is_closed());
            streams.push(close);
            Some((changes, revoked))
        } else {
            None
        };
        Ok(Some(Access {
            owner: digest(&owner),
            session_id: session.id,
            cookie,
            view: Value::Null,
            projection,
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
    pub(crate) fn load(&mut self, root: &Path, selection: Selection<'_>) -> Result<(), ReadError> {
        if let Some(projection) = &self.projection {
            self.view = projection.read(root, &selection)?;
        }
        Ok(())
    }

    pub(crate) fn response(
        self,
        tag: &str,
        encoding: &str,
        root: PathBuf,
        sessions: Arc<Mutex<Sessions>>,
    ) -> Result<crate::Resp, crate::ErrBox> {
        let version = self.view["version"]
            .as_str()
            .ok_or_else(|| io::Error::other("invalid run version"))?;
        let mut response = if let Some((mut changes, revoked)) = self.changes {
            let (tx, rx) = mpsc::channel(4);
            let mut version = version.to_owned();
            let owner = self.projection.unwrap().owner;
            tx.try_send(Bytes::from_static(b"retry: 5000\n\n")).unwrap();
            tx.try_send(event(&version)).unwrap();
            tokio::spawn(async move {
                let interval = std::time::Duration::from_secs(20);
                let mut heartbeat =
                    tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
                loop {
                    let frame = tokio::select! {biased;
                        _=tx.closed()=>break,
                        result=changes.changed()=>{
                            if result.is_err(){break;}
                            let projection = sessions.lock().unwrap().projection(&owner);
                            let root = root.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                projection.read(&root, &Selection::List)
                            }).await;
                            let Ok(Ok(view)) = result else { break };
                            let next = view["version"].as_str().unwrap_or_default();
                            if next == version {
                                continue;
                            }
                            version = next.to_owned();
                            event(&version)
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
            settings: serde_json::from_value(json!({"ttl":60000,"locale":"en","context":{}}))
                .unwrap(),
            sessions: vec![Session {
                id: "visit".to_owned(),
                csrf: "unused".to_owned(),
                touched_at: now,
                account: None,
                password_reset_until: None,
            }],
        });
        let mut list = sessions
            .run_list(
                directory.path(),
                "theoremos_session=visit",
                false,
                Selection::Stream,
            )
            .unwrap()
            .unwrap();
        list.load(directory.path(), Selection::Stream).unwrap();
        let view = list.view.clone();
        let sessions = Arc::new(Mutex::new(sessions));
        let mut response = list
            .response("", "", directory.path().into(), sessions.clone())
            .unwrap()
            .into_body();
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
        let run = directory
            .path()
            .join("owners")
            .join(digest("visit"))
            .join("runs")
            .join("disposable");
        crate::record_file::write_record(
            &run.join("run.json"),
            &json!({"owner":"visit","run":{"id":"disposable"}}),
        )
        .unwrap();
        let version = {
            let mut sessions = sessions.lock().unwrap();
            sessions.wake_runs("another", "unrelated");
            sessions.wake_runs("visit", "second");
            sessions.run_view(directory.path(), "visit").unwrap()["version"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let changed = tokio::time::timeout(std::time::Duration::from_secs(2), response.frame())
            .await
            .unwrap();
        assert_eq!(
            changed.unwrap().unwrap().into_data().unwrap(),
            event(&version)
        );
        sessions.lock().unwrap().wake_runs("visit", "third");
        tokio::task::yield_now().await;
        sessions.lock().unwrap().forget("visit");
        assert!(response.frame().await.is_none());
    }
}
