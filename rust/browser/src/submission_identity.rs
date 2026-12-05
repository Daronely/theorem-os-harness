use js_sys::{Array, Function, JSON, JsString, Object, Promise, Reflect, Uint8Array};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::Crypto;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pending {
    request_id: String,
    digest: String,
}

impl Pending {
    fn valid(&self) -> bool {
        self.request_id.len() == 36
            && self.request_id.bytes().all(|b| b == b'-' || lower_hex(b))
            && self.digest.len() == 64
            && self.digest.bytes().all(lower_hex)
    }
}

fn lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

/// The saved digest uses JavaScript object enumeration and JSON number/string serialization.
fn canonical(value: &JsValue) -> Result<JsValue, JsValue> {
    if Array::is_array(value) {
        return value
            .unchecked_ref::<Array>()
            .iter()
            .map(|item| canonical(&item))
            .collect::<Result<Array, _>>()
            .map(Into::into);
    }
    if value.is_null() || !value.is_object() {
        return Ok(value.clone());
    }

    let mut fields: Vec<_> = Object::entries(value.unchecked_ref::<Object>())
        .iter()
        .map(|entry| {
            let field: Array = entry.unchecked_into();
            let key: JsString = field.get(0).unchecked_into();
            let units: Vec<_> = (0..key.length())
                .map(|index| key.char_code_at(index) as u16)
                .collect();
            (units, key, field.get(1))
        })
        .collect();
    fields.sort_unstable_by(|left, right| left.0.cmp(&right.0));

    let entries = Array::new();
    for (_, key, item) in fields {
        let entry = Array::of2(&key, &canonical(&item)?);
        entries.push(&entry);
    }
    Object::from_entries(&entries).map(Into::into)
}

fn platform_crypto() -> Result<Crypto, JsValue> {
    let crypto = Reflect::get(&js_sys::global(), &JsValue::from_str("crypto"))?;
    if crypto.is_null() || crypto.is_undefined() {
        return Err(js_sys::Error::new("Web Crypto is unavailable").into());
    }
    Ok(crypto.unchecked_into())
}

fn start_digest(crypto: &Crypto, value: &JsValue) -> Result<Promise, JsValue> {
    let text = String::from(JSON::stringify(value)?);
    crypto
        .subtle()
        .digest_with_str_and_u8_array("SHA-256", text.as_bytes())
}

async fn finish_digest(promise: Promise) -> Result<String, JsValue> {
    let bytes = JsFuture::from(promise).await?;
    let mut hex = String::with_capacity(64);
    for byte in Uint8Array::new(&bytes).to_vec() {
        write!(hex, "{byte:02x}").expect("writing to a string succeeds");
    }
    Ok(hex)
}

#[wasm_bindgen]
pub struct SubmissionIdentity {
    state: Rc<State>,
}

struct State {
    storage: JsValue,
    storage_key: JsValue,
    pending: RefCell<Option<Pending>>,
    generation: Cell<u64>,
}

#[wasm_bindgen]
impl SubmissionIdentity {
    #[wasm_bindgen(constructor)]
    pub fn new(storage: JsValue, storage_key: &str) -> Self {
        Self {
            state: Rc::new(State {
                storage,
                storage_key: JsValue::from_str(storage_key),
                pending: RefCell::new(None),
                generation: Cell::new(0),
            }),
        }
    }

    #[wasm_bindgen(getter)]
    pub fn unresolved(&self) -> bool {
        self.state.restore();
        self.state.pending.borrow().is_some()
    }

    pub fn prepare(&self, visible: JsValue) -> Result<Promise, JsValue> {
        // Capture the generation on the calling turn, before a caller can clear it.
        let state = Rc::clone(&self.state);
        let generation = state.generation.get();
        let crypto = platform_crypto()?;
        let hash = start_digest(&crypto, &canonical(&visible)?)?;
        Ok(future_to_promise(async move {
            let current_digest = finish_digest(hash).await?;
            state.check_generation(generation)?;
            state.restore();
            // Older Lean submissions used the browser's original property order.
            let previous = state.pending.borrow().clone();
            let saved_id = match previous {
                Some(previous) if previous.digest == current_digest => Some(previous.request_id),
                Some(previous)
                    if previous.digest
                        == finish_digest(start_digest(&crypto, &visible)?).await? =>
                {
                    Some(previous.request_id)
                }
                _ => None,
            };
            state.check_generation(generation)?;
            let request_id = saved_id.unwrap_or_else(|| crypto.random_uuid());
            let pending = Pending {
                request_id: request_id.clone(),
                digest: current_digest,
            };
            let saved = serde_json::to_string(&pending).expect("pending identity is serializable");
            state.pending.replace(Some(pending));
            let _ = state.storage_call("setItem", Some(&JsValue::from_str(&saved)));
            Ok(JsValue::from_str(&request_id))
        }))
    }

    pub fn clear(&self, request_id: Option<String>) {
        if let Some(request_id) = request_id.filter(|id| !id.is_empty())
            && self
                .state
                .pending
                .borrow()
                .as_ref()
                .map(|pending| &pending.request_id)
                != Some(&request_id)
        {
            return;
        }
        self.state
            .generation
            .set(self.state.generation.get().wrapping_add(1));
        self.state.pending.replace(None);
        let _ = self.state.storage_call("removeItem", None);
    }
}

impl State {
    fn check_generation(&self, generation: u64) -> Result<(), JsValue> {
        if self.generation.get() == generation {
            Ok(())
        } else {
            Err(js_sys::Error::new("Submission identity changed").into())
        }
    }

    fn restore(&self) {
        if self.pending.borrow().is_some() {
            return;
        }
        let saved = self
            .storage_call("getItem", None)
            .and_then(|value| value.as_string())
            .and_then(|text| serde_json::from_str::<Pending>(&text).ok())
            .filter(Pending::valid);
        if saved.is_some() {
            self.pending.replace(saved);
        }
    }

    fn storage_call(&self, method: &str, value: Option<&JsValue>) -> Option<JsValue> {
        let method: Function = Reflect::get(&self.storage, &JsValue::from_str(method))
            .ok()?
            .dyn_into()
            .ok()?;
        match value {
            Some(value) => method.call2(&self.storage, &self.storage_key, value).ok(),
            None => method.call1(&self.storage, &self.storage_key).ok(),
        }
    }
}
