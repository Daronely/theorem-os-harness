use crate::task_draft::put;
use js_sys::{Function, Object, Promise, Reflect, encode_uri_component};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    pub type RunWriteHooks;

    #[wasm_bindgen(method, structural, catch)]
    fn request(this: &RunWriteHooks, url: &str, options: &Object) -> Result<Promise, JsValue>;

    #[wasm_bindgen(method, structural, js_name = errorStatus)]
    fn error_status(this: &RunWriteHooks, error: &JsValue) -> JsValue;

    #[wasm_bindgen(method, structural, js_name = sessionFailure)]
    fn session_failure(this: &RunWriteHooks, error: &JsValue) -> bool;
}

fn outcome(kind: &str, fields: &[(&str, &JsValue)]) -> Result<Object, JsValue> {
    let result = Object::new();
    put(&result, "kind", &kind.into())?;
    for (key, value) in fields {
        put(&result, key, value)?;
    }
    Ok(result)
}

fn read(callback: &Function) -> Result<JsValue, JsValue> {
    callback.call0(&JsValue::UNDEFINED)
}

#[wasm_bindgen]
pub struct WorkbenchRunWrites {
    hooks: RunWriteHooks,
}

#[wasm_bindgen]
impl WorkbenchRunWrites {
    #[wasm_bindgen(constructor)]
    pub fn new(hooks: RunWriteHooks) -> Self {
        Self { hooks }
    }

    pub async fn cancel(
        &self,
        id: String,
        same_session: Function,
        connected: Function,
        latest_status: Function,
    ) -> Result<Object, JsValue> {
        let reply = self.write("POST", &id, "/cancel").await;
        if reply.is_err() && !read(&same_session)?.is_truthy() {
            return outcome("ignore", &[]);
        }
        // A newer run-list response can finish the run before the cancel receipt arrives.
        let terminal = read(&latest_status)?;
        if terminal.is_string() && terminal != "queued" && terminal != "running" {
            return outcome("settled", &[("status", &terminal)]);
        }
        let current = read(&connected)?.is_truthy();
        match reply {
            Ok(_) if !current => outcome("refresh", &[]),
            Ok(reply) => {
                let run = Reflect::get(&reply, &"run".into()).unwrap_or(JsValue::UNDEFINED);
                if !run.is_object() {
                    return self.failed(
                        &js_sys::Error::new("The cancellation response did not include the run").into(),
                        current,
                    );
                }
                outcome("updated", &[("run", &run)])
            }
            Err(error) => self.failed(&error, current),
        }
    }

    pub async fn remove(&self, id: String, connected: Function) -> Result<Object, JsValue> {
        let reply = self.write("DELETE", &id, "").await;
        let current = read(&connected)?.is_truthy();
        match reply {
            Ok(_) if current => outcome("removed", &[]),
            Ok(_) => outcome("refresh", &[]),
            Err(error) if current && self.hooks.error_status(&error).as_f64() == Some(404.0) => {
                outcome("missing", &[])
            }
            Err(error) => self.failed(&error, current),
        }
    }
}

impl WorkbenchRunWrites {
    async fn write(&self, method: &str, id: &str, suffix: &str) -> Result<JsValue, JsValue> {
        let options = Object::new();
        put(&options, "method", &method.into())?;
        let id = String::from(encode_uri_component(id));
        self.hooks
            .request(&format!("/api/runs/{id}{suffix}"), &options)?
            .await
    }

    fn failed(&self, error: &JsValue, current: bool) -> Result<Object, JsValue> {
        let uncertain = self
            .hooks
            .error_status(error)
            .as_f64()
            .is_none_or(|status| status >= 500.0);
        outcome(
            "failed",
            &[
                ("error", error),
                ("current", &current.into()),
                ("uncertain", &uncertain.into()),
                (
                    "reconnect",
                    &(uncertain || self.hooks.session_failure(error)).into(),
                ),
            ],
        )
    }
}
