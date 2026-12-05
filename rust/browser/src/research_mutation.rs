use js_sys::{Array, JSON, Object, Reflect};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::Window;

struct Pending {
    signature: js_sys::JsString,
    request: ResearchMutationRequest,
}

#[wasm_bindgen(getter_with_clone)]
#[derive(Clone)]
pub struct ResearchMutationRequest {
    pub method: String,
    pub url: String,
    pub body: String,
}

#[wasm_bindgen]
#[derive(Default)]
pub struct ResearchMutation {
    pending: Option<Pending>,
    busy: bool,
}

#[wasm_bindgen]
impl ResearchMutation {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin(
        &mut self,
        method: String,
        url: String,
        input: &Object,
    ) -> Result<Option<ResearchMutationRequest>, JsValue> {
        if self.busy {
            return Ok(None);
        }
        let entries = Object::entries(input);
        let intent = Object::from_entries(&entries)?;
        Reflect::delete_property(&intent, &"expectedRevision".into())?;
        let signature = JSON::stringify(&Array::of3(
            &method.as_str().into(),
            &url.as_str().into(),
            &intent,
        ))?;
        if self
            .pending
            .as_ref()
            .is_none_or(|current| current.signature != signature)
        {
            let body = Object::from_entries(&entries)?;
            let window: Window = js_sys::global().unchecked_into();
            Reflect::set(
                &body,
                &"requestId".into(),
                &window.crypto()?.random_uuid().into(),
            )?;
            let body = String::from(JSON::stringify(&body)?);
            self.pending = Some(Pending {
                signature,
                request: ResearchMutationRequest { method, url, body },
            });
        }
        Ok(self.retry())
    }

    pub fn retry(&mut self) -> Option<ResearchMutationRequest> {
        if self.busy {
            return None;
        }
        let pending = self.pending.as_ref()?;
        self.busy = true;
        Some(pending.request.clone())
    }

    pub fn finish(&mut self, received: bool, error_status: Option<u16>) {
        if received || error_status.is_some_and(|status| status < 500) {
            self.pending = None;
        }
        self.busy = false;
    }

    pub fn reset(&mut self) {
        self.pending = None;
    }

    pub fn can_retry(&self) -> bool {
        !self.busy && self.pending.is_some()
    }
}
