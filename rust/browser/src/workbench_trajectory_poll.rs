use crate::workbench_trajectory_page::{field, set, workbench_trajectory_merge};
use js_sys::{Array, Date, Function, Object, Promise, encode_uri_component};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::{UrlSearchParams, Window};

const POLL_MS: f64 = 1_500.0;
const MAX_PAGES: usize = 50;
const MAX_VERSION_DETAILS: usize = 24;

#[derive(PartialEq, serde::Serialize)]
struct VersionKey(String, Option<String>, Option<f64>, Option<String>);

impl VersionKey {
    fn read(version: &JsValue, check: &JsValue) -> Result<Self, JsValue> {
        let key = field(version, "key")?.as_string().unwrap_or_default();
        if check.is_undefined() || check.is_null() {
            return Ok(Self(key, None, None, None));
        }
        let task_version = field(check, "taskVersion")?.as_string();
        let at = field(check, "at")?.as_f64();
        let receipts: Array = field(check, "receiptIds")?.unchecked_into();
        Ok(Self(key, task_version, at, receipts.get(0).as_string()))
    }
}

#[wasm_bindgen]
pub fn workbench_trajectory_version_key(reference: &JsValue) -> Result<String, JsValue> {
    let key = VersionKey::read(&field(reference, "version")?, &field(reference, "check")?)?;
    Ok(serde_json::to_string(&key).expect("a version key contains only strings and numbers"))
}

enum VersionDetail {
    Loading,
    Ready { revision: f64, detail: JsValue },
    Failed(JsValue),
}

impl VersionDetail {
    fn view(&self) -> Result<JsValue, JsValue> {
        let result: JsValue = Object::new().into();
        let status = match self {
            Self::Loading => "loading",
            Self::Ready { detail, .. } => {
                set(&result, "detail", detail)?;
                "ready"
            }
            Self::Failed(error) => {
                set(&result, "error", error)?;
                "failed"
            }
        };
        set(&result, "status", &status.into())?;
        Ok(result)
    }
}

type CachedVersion = Rc<RefCell<VersionDetail>>;

struct Reader {
    window: Window,
    path: String,
    data: RefCell<JsValue>,
    request: Function,
    format_error: Function,
    changed: RefCell<Option<Function>>,
    timer: Cell<Option<i32>>,
    wake: Closure<dyn Fn()>,
    pending: RefCell<Option<Promise>>,
    loaded: Cell<bool>,
    last_fetch: Cell<f64>,
    fetched_for: RefCell<Option<String>>,
    retry_at: Cell<Option<f64>>,
    error: RefCell<Option<String>>,
    versions: RefCell<VecDeque<(VersionKey, CachedVersion)>>,
}

#[wasm_bindgen]
pub struct TrajectoryPages(Rc<Reader>);

#[wasm_bindgen]
impl TrajectoryPages {
    #[wasm_bindgen(constructor)]
    pub fn new(
        window: Window,
        id: &str,
        data: JsValue,
        request: Function,
        format_error: Function,
        changed: Function,
    ) -> Self {
        let path = format!(
            "/api/runs/{}/trajectory",
            String::from(encode_uri_component(id))
        );
        Self(Rc::new_cyclic(|weak: &std::rc::Weak<Reader>| {
            let owner = weak.clone();
            Reader {
                window,
                path,
                data: RefCell::new(data),
                request,
                format_error,
                changed: RefCell::new(Some(changed)),
                timer: Cell::default(),
                wake: Closure::new(move || {
                    if let Some(reader) = owner.upgrade() {
                        reader.timer.take();
                        reader.notify("wake");
                    }
                }),
                pending: RefCell::default(),
                loaded: Cell::default(),
                last_fetch: Cell::default(),
                fetched_for: RefCell::default(),
                retry_at: Cell::default(),
                error: RefCell::default(),
                versions: RefCell::default(),
            }
        }))
    }

    #[wasm_bindgen(getter)]
    pub fn data(&self) -> JsValue {
        self.0.data.borrow().clone()
    }

    #[wasm_bindgen(getter)]
    pub fn pending(&self) -> Option<Promise> {
        self.0.pending.borrow().clone()
    }

    #[wasm_bindgen(getter)]
    pub fn loaded(&self) -> bool {
        self.0.loaded.get()
    }

    #[wasm_bindgen(getter)]
    pub fn fetched_for(&self) -> Option<String> {
        self.0.fetched_for.borrow().clone()
    }

    #[wasm_bindgen(getter)]
    pub fn retry_at(&self) -> Option<f64> {
        self.0.retry_at.get()
    }

    #[wasm_bindgen(getter)]
    pub fn error(&self) -> Option<String> {
        self.0.error.borrow().clone()
    }

    pub fn schedule(&self, wanted: String, can_retry: bool) -> Result<(), JsValue> {
        let reader = &self.0;
        if reader.pending.borrow().is_some() {
            return Ok(());
        }
        let retry_at = reader.retry_at.get();
        if retry_at.is_some() && !can_retry {
            self.suspend();
            return Ok(());
        }
        if reader.timer.get().is_some()
            || (retry_at.is_none()
                && reader.fetched_for.borrow().as_deref() == Some(wanted.as_str()))
        {
            return Ok(());
        }
        let wait =
            (reader.last_fetch.get() + POLL_MS).max(retry_at.unwrap_or_default()) - Date::now();
        if wait <= 0.0 {
            let _ = self.fetch(wanted);
        } else {
            let timer = reader
                .window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    reader.wake.as_ref().unchecked_ref(),
                    wait.min(f64::from(i32::MAX)) as i32,
                )?;
            reader.timer.set(Some(timer));
        }
        Ok(())
    }

    pub fn fetch(&self, wanted: String) -> Promise {
        let reader = &self.0;
        if let Some(promise) = reader.pending.borrow().as_ref() {
            return promise.clone();
        }
        let now = Date::now();
        if reader.retry_at.get().is_some_and(|deadline| deadline > now) {
            return Promise::resolve(&JsValue::UNDEFINED);
        }
        let recovering = reader.retry_at.take().is_some();
        reader.last_fetch.set(now);
        let read = Rc::clone(reader);
        let promise = future_to_promise(async move {
            let complete = match read.pages().await {
                Ok(complete) => complete,
                Err(error) => {
                    read.error.replace(
                        read.format_error
                            .call1(&JsValue::UNDEFINED, &error)
                            .ok()
                            .and_then(|message| message.as_string()),
                    );
                    if !recovering
                        && let Some(deadline) = field(&error, "retryAt")
                            .ok()
                            .and_then(|value| value.as_f64())
                        && deadline > Date::now()
                    {
                        read.retry_at.set(Some(deadline));
                    }
                    true
                }
            };
            if complete {
                read.fetched_for.replace(Some(wanted));
            }
            read.pending.take();
            read.notify("done");
            Ok(JsValue::UNDEFINED)
        });
        reader.pending.replace(Some(promise.clone()));
        promise
    }

    /// Read the saved source and Lean receipts for this specific check of the commit.
    pub fn version_detail(&self, reference: &JsValue) -> Result<JsValue, JsValue> {
        let reader = &self.0;
        let version = field(reference, "version")?;
        let key = VersionKey::read(&version, &field(reference, "check")?)?;
        let revision = field(&version, "revision")?.as_f64().unwrap_or_default();
        let mut versions = reader.versions.borrow_mut();
        let old = versions.iter().position(|(cached, _)| *cached == key);
        if let Some(index) = old {
            let cached = versions[index].1.borrow();
            if !matches!(*cached, VersionDetail::Ready { revision: seen, .. } if seen < revision) {
                return cached.view();
            }
        }
        let url = reader.version_url(&version, &key)?;
        if let Some(index) = old {
            versions.remove(index);
        }
        let slot = Rc::new(RefCell::new(VersionDetail::Loading));
        let waiting = Rc::downgrade(&slot);
        versions.push_back((key, slot));
        if versions.len() > MAX_VERSION_DETAILS {
            versions.pop_front();
        }
        let read = Rc::clone(reader);
        wasm_bindgen_futures::spawn_local(async move {
            let detail = match read
                .request(&url)
                .await
                .and_then(|response| field(&response, "version"))
            {
                Ok(detail) => VersionDetail::Ready { revision, detail },
                Err(error) => VersionDetail::Failed(
                    read.format_error
                        .call1(&JsValue::UNDEFINED, &error)
                        .unwrap_or(error),
                ),
            };
            if let Some(slot) = waiting.upgrade() {
                slot.replace(detail);
                read.notify("version");
            }
        });
        VersionDetail::Loading.view()
    }

    pub fn retry_version(&self, reference: &JsValue) -> Result<(), JsValue> {
        let key = VersionKey::read(&field(reference, "version")?, &field(reference, "check")?)?;
        self.0
            .versions
            .borrow_mut()
            .retain(|(cached, _)| *cached != key);
        Ok(())
    }

    pub fn reset(&self) {
        self.0.fetched_for.take();
        self.0.last_fetch.set(0.0);
        self.0.error.take();
    }

    pub fn suspend(&self) {
        self.0.cancel_timer();
    }

    pub fn dispose(&self) {
        self.suspend();
        self.0.changed.take();
        self.0.versions.borrow_mut().clear();
    }
}

impl Reader {
    fn cancel_timer(&self) {
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }

    fn notify(&self, change: &str) {
        let changed = self.changed.borrow().clone();
        if let Some(callback) = changed {
            let _ = callback.call1(&JsValue::UNDEFINED, &change.into());
        }
    }

    fn url(&self, data: &JsValue) -> Result<String, JsValue> {
        let query = UrlSearchParams::new()?;
        for (parameter, name) in [("after", "cursor"), ("since", "revision")] {
            let value = field(data, name)?.as_f64().unwrap_or_default();
            query.append(parameter, &value.to_string());
        }
        if let Some(instance) = field(data, "instance")?
            .as_string()
            .filter(|value| !value.is_empty())
        {
            query.append("instance", &instance);
        }
        Ok(format!("{}?{}", self.path, String::from(query.to_string())))
    }

    fn version_url(&self, version: &JsValue, key: &VersionKey) -> Result<String, JsValue> {
        let VersionKey(_, task_version, at, receipt_id) = key;
        let query = UrlSearchParams::new()?;
        for (parameter, name) in [("task", "taskId"), ("commit", "commit")] {
            query.append(
                parameter,
                &field(version, name)?.as_string().unwrap_or_default(),
            );
        }
        if let Some(value) = task_version.as_deref().filter(|value| !value.is_empty()) {
            query.append("taskVersion", value);
        }
        if let (Some(id), Some(at)) = (receipt_id.as_deref().filter(|id| !id.is_empty()), at) {
            query.append("receiptId", id);
            query.append("checkAt", &at.to_string());
        }
        Ok(format!(
            "{}/version?{}",
            self.path,
            String::from(query.to_string())
        ))
    }

    async fn request(&self, url: &str) -> Result<JsValue, JsValue> {
        let result = self.request.call1(&JsValue::UNDEFINED, &url.into())?;
        JsFuture::from(Promise::resolve(&result)).await
    }

    async fn pages(&self) -> Result<bool, JsValue> {
        for _ in 0..MAX_PAGES {
            let previous = self.data.borrow().clone();
            let reply = self.request(&self.url(&previous)?).await?;
            let page = field(&reply, "trajectory")?;
            let more = field(&page, "more")?.as_bool().unwrap_or(false);
            self.data
                .replace(workbench_trajectory_merge(previous, &page)?);
            self.loaded.set(true);
            self.error.take();
            if !more {
                return Ok(true);
            }
            self.notify("page");
        }
        Ok(false)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.cancel_timer();
    }
}
