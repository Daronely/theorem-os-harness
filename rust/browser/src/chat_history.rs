use js_sys::{Array, Function, JSON, JsString, Object, Promise, Reflect, encode_uri_component};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise};

const CONVERSATIONS: &str = "/api/conversations";
const FORMALIZATIONS: &str = "/api/formalizations";

struct History {
    request: Function,
    items: RefCell<Array>,
    loaded: Cell<bool>,
    failed: Cell<bool>,
    revision: Cell<u64>,
    owner: Cell<u64>,
}

impl History {
    fn invalidate(&self) -> u64 {
        let revision = self.revision.get().wrapping_add(1);
        self.revision.set(revision);
        revision
    }

    fn request(
        &self,
        url: &str,
        method: Option<&str>,
        body: Option<JsString>,
    ) -> Result<Promise, JsValue> {
        let url: JsValue = url.into();
        let response = if let Some(method) = method {
            let init = Object::new();
            Reflect::set(&init, &"method".into(), &method.into())?;
            if let Some(body) = body {
                Reflect::set(&init, &"body".into(), &body)?;
            }
            self.request.call2(&JsValue::UNDEFINED, &url, &init)?
        } else {
            self.request.call1(&JsValue::UNDEFINED, &url)?
        };
        Ok(Promise::resolve(&response))
    }
}

async fn response(request: Result<Promise, JsValue>) -> Result<JsValue, JsValue> {
    JsFuture::from(request?).await
}

async fn list(request: Result<Promise, JsValue>) -> Result<Array, JsValue> {
    let value = response(request).await?;
    Reflect::get(&value, &"conversations".into())?
        .dyn_into()
        .map_err(|_| js_sys::Error::new("The conversation list response is invalid").into())
}

fn item_is(item: &JsValue, id: &str) -> bool {
    Reflect::get(item, &"id".into()).is_ok_and(|value| value == id)
}

fn conversation_url(id: &str) -> String {
    format!("{CONVERSATIONS}/{}", String::from(encode_uri_component(id)))
}

#[wasm_bindgen]
pub struct ChatHistory(Rc<History>);

#[wasm_bindgen]
impl ChatHistory {
    #[wasm_bindgen(constructor)]
    pub fn new(request: Function) -> Self {
        Self(Rc::new(History {
            request,
            items: RefCell::new(Array::new()),
            loaded: Cell::new(false),
            failed: Cell::new(false),
            revision: Cell::new(0),
            owner: Cell::new(0),
        }))
    }

    #[wasm_bindgen(getter)]
    pub fn items(&self) -> Array {
        self.0.items.borrow().clone()
    }

    #[wasm_bindgen(getter)]
    pub fn loaded(&self) -> bool {
        self.0.loaded.get()
    }

    #[wasm_bindgen(getter)]
    pub fn failed(&self) -> bool {
        self.0.failed.get()
    }

    pub fn clear(&self) {
        self.0.owner.set(self.0.owner.get().wrapping_add(1));
        self.0.invalidate();
        self.0.items.replace(Array::new());
        self.0.loaded.set(false);
        self.0.failed.set(false);
    }

    pub fn refresh(&self) -> Promise {
        let history = Rc::clone(&self.0);
        let revision = history.invalidate();
        let request = history.request(CONVERSATIONS, None, None);
        future_to_promise(async move {
            let result = list(request).await;
            if revision != history.revision.get() {
                return Ok(JsValue::UNDEFINED);
            }
            match result {
                Ok(items) => {
                    history.items.replace(items);
                    history.loaded.set(true);
                    history.failed.set(false);
                    Ok("loaded".into())
                }
                Err(_) if !history.loaded.get() => {
                    history.failed.set(true);
                    Ok("failed".into())
                }
                Err(_) => Ok(JsValue::UNDEFINED),
            }
        })
    }

    pub fn rename(&self, id: String, title: JsString) -> Promise {
        let history = Rc::clone(&self.0);
        let owner = history.owner.get();
        let body = Object::new();
        let request = Reflect::set(&body, &"title".into(), &title)
            .and_then(|_| JSON::stringify(&body))
            .and_then(|body| history.request(&conversation_url(&id), Some("PATCH"), Some(body)));
        future_to_promise(async move {
            let result = response(request).await;
            if owner != history.owner.get() {
                return Ok(JsValue::UNDEFINED);
            }
            let conversation = Reflect::get(&result?, &"conversation".into())?;
            let items = Array::<JsValue>::new();
            for mut item in history.items.borrow().iter() {
                if item_is(&item, &id) {
                    let updated = Object::from_entries(&Object::entries(item.unchecked_ref()))?;
                    for field in ["title", "updatedAt"] {
                        let key: JsValue = field.into();
                        Reflect::set(&updated, &key, &Reflect::get(&conversation, &key)?)?;
                    }
                    item = updated.into();
                }
                items.push(&item);
            }
            history.invalidate();
            history.items.replace(items);
            Ok(conversation)
        })
    }

    pub fn remove(&self, id: String) -> Promise {
        let history = Rc::clone(&self.0);
        let owner = history.owner.get();
        let request = history.request(&conversation_url(&id), Some("DELETE"), None);
        future_to_promise(async move {
            let result = response(request).await;
            if owner != history.owner.get() {
                return Ok(false.into());
            }
            if let Err(error) = result {
                // Resolve a lost DELETE response by checking whether the row still exists.
                let revision = history.revision.get();
                let receipt = list(history.request(CONVERSATIONS, None, None)).await;
                if owner != history.owner.get() {
                    return Ok(false.into());
                }
                let receipt = receipt?;
                let remains = receipt.iter().any(|item| item_is(&item, &id));
                if revision == history.revision.get() {
                    history.items.replace(receipt);
                }
                if remains {
                    return Err(error);
                }
            }
            history.invalidate();
            let remaining = history
                .items
                .borrow()
                .iter()
                .filter(|item| !item_is(item, &id))
                .collect();
            history.items.replace(remaining);
            Ok(true.into())
        })
    }

    pub fn remove_record(&self, id: String) -> Promise {
        let history = Rc::clone(&self.0);
        let owner = history.owner.get();
        let url = format!(
            "{FORMALIZATIONS}/{}",
            String::from(encode_uri_component(&id))
        );
        let request = history.request(&url, Some("DELETE"), None);
        future_to_promise(async move {
            let result = response(request).await;
            if owner != history.owner.get() {
                return Ok(JsValue::UNDEFINED);
            }
            let outcome = Object::new();
            if let Err(error) = result {
                let receipt = response(history.request(FORMALIZATIONS, None, None)).await;
                if owner != history.owner.get() {
                    return Ok(JsValue::UNDEFINED);
                }
                let records: Array = Reflect::get(&receipt?, &"formalizations".into())?
                    .dyn_into()
                    .map_err(|_| js_sys::Error::new("The statement list response is invalid"))?;
                if records.iter().any(|item| item_is(&item, &id)) {
                    Reflect::set(&outcome, &"error".into(), &error)?;
                }
                Reflect::set(&outcome, &"records".into(), &records)?;
            }
            Ok(outcome.into())
        })
    }
}
