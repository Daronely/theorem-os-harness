use super::{Labels, field, formalization_is_active, present, string};
use crate::{
    formalization_draft::FormalizationDraft, submission_identity::SubmissionIdentity,
    workbench_messages::localize,
};
use js_sys::{Array, Error, Function, JSON, Object, Reflect, encode_uri_component};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Headers, RequestCache, RequestCredentials, RequestInit, Response, Window};

const FORMALIZATIONS: &str = "/api/formalizations";

fn endpoint(id: &str) -> String {
    format!(
        "{FORMALIZATIONS}/{}",
        String::from(encode_uri_component(id))
    )
}

fn set(target: &Object, key: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(target, &key.into(), value).map(|_| ())
}

#[wasm_bindgen]
pub struct FormalizationClient {
    window: Window,
    embedded: bool,
    default_environment: String,
    labels: Labels,
    localize_error: Option<Function>,
    csrf: RefCell<String>,
    identity: RefCell<Option<Rc<SubmissionIdentity>>>,
    recovering_submission: Cell<bool>,
    generation: Cell<u64>,
}

#[wasm_bindgen]
impl FormalizationClient {
    #[wasm_bindgen(constructor)]
    pub fn new(
        embedded: bool,
        default_environment: String,
        translator: Function,
        localize_error: Function,
    ) -> Result<Self, JsValue> {
        Self::with_labels(
            embedded,
            default_environment,
            Labels::Callback(translator),
            Some(localize_error),
        )
    }
}

impl FormalizationClient {
    pub(super) fn with_labels(
        embedded: bool,
        default_environment: String,
        labels: Labels,
        localize_error: Option<Function>,
    ) -> Result<Self, JsValue> {
        Ok(Self {
            window: web_sys::window().ok_or("Missing browser window")?,
            embedded,
            default_environment,
            labels,
            localize_error,
            csrf: RefCell::new(String::new()),
            identity: RefCell::new(None),
            recovering_submission: Cell::new(false),
            generation: Cell::new(0),
        })
    }
}

#[wasm_bindgen]
impl FormalizationClient {
    pub async fn load_session(&self) -> Result<JsValue, JsValue> {
        let session = self.request("/api/session", "GET", None).await?;
        self.csrf.replace(string(&session, "csrfToken"));
        Ok(session)
    }

    pub fn restore_draft(
        &self,
        draft: &mut FormalizationDraft,
        owner: &str,
        snapshot: &Object,
    ) -> Option<Object> {
        let storage = self
            .window
            .session_storage()
            .ok()
            .flatten()
            .map_or(JsValue::UNDEFINED, JsValue::from);
        let identity = Rc::new(SubmissionIdentity::new(
            storage,
            &draft.submission_key(owner),
        ));
        let saved = draft.restore_with(owner, snapshot, || Some(identity.unresolved()));
        self.identity.replace(Some(identity));
        self.recovering_submission.set(
            saved
                .as_ref()
                .is_some_and(|snapshot| field(snapshot, "pending") == JsValue::TRUE),
        );
        saved
    }

    pub fn retrying_submission(&self) -> bool {
        self.recovering_submission.get()
            && self
                .identity
                .borrow()
                .as_ref()
                .is_some_and(|id| id.unresolved())
    }

    pub fn clear_submission(&self) {
        self.recovering_submission.set(false);
        if let Some(identity) = self.identity.borrow().as_ref() {
            identity.clear(None);
        }
    }

    pub fn reset(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.clear_submission();
    }

    pub fn submission_environment(&self, saved: &str) -> String {
        if self.retrying_submission() {
            saved.to_owned()
        } else {
            self.default_environment.clone()
        }
    }

    pub fn matches_input(
        &self,
        record: &JsValue,
        original: &JsValue,
        environment: &str,
        selected: &str,
    ) -> bool {
        field(record, "environment") == environment
            && (field(record, "original") == *original
                || (self.embedded && *original == "" && field(record, "id") == selected))
    }

    pub fn queue_full(&self, items: &Array, capabilities: &JsValue) -> bool {
        !self.retrying_submission()
            && field(&field(capabilities, "limits"), "perOwner")
                .as_f64()
                .is_some_and(|limit| {
                    items.iter().filter(formalization_is_active).count() as f64 >= limit
                })
    }

    pub fn exceeds_original_limit(&self, original: &str, capabilities: &JsValue) -> bool {
        field(&field(capabilities, "limits"), "maxOriginalBytes")
            .as_f64()
            .is_some_and(|limit| original.len() as f64 > limit)
    }

    pub async fn list(&self) -> Result<JsValue, JsValue> {
        self.request(FORMALIZATIONS, "GET", None).await
    }

    pub async fn record(&self, id: String) -> Result<JsValue, JsValue> {
        let result = self.request(&endpoint(&id), "GET", None).await?;
        Ok(field(&result, "formalization"))
    }

    pub async fn remove(&self, id: String) -> Result<(), JsValue> {
        self.request(&endpoint(&id), "DELETE", None).await?;
        Ok(())
    }

    pub async fn cancel(&self, id: String) -> Result<JsValue, JsValue> {
        self.change(&id, "cancel", Object::new()).await
    }

    pub fn can_confirm(
        &self,
        record: &JsValue,
        original: &JsValue,
        environment: &str,
        selected: &str,
        checked: bool,
    ) -> bool {
        checked
            && field(record, "status") == "review"
            && present(&field(record, "report"))
            && self.matches_input(record, original, environment, selected)
    }

    pub async fn confirm(
        &self,
        record: JsValue,
        original: JsValue,
        environment: String,
        selected: String,
        checked: bool,
    ) -> Result<JsValue, JsValue> {
        if !self.can_confirm(&record, &original, &environment, &selected, checked) {
            return Ok(JsValue::UNDEFINED);
        }
        let body = Object::new();
        set(
            &body,
            "evidenceSha256",
            &field(&field(&record, "report"), "evidenceSha256"),
        )?;
        self.change(&string(&record, "id"), "confirm", body).await
    }

    pub async fn conversation(&self, id: String) -> Result<JsValue, JsValue> {
        let body = Object::new();
        set(&body, "formalizationId", &id.into())?;
        let result = self
            .request("/api/conversations", "POST", Some(&body))
            .await?;
        Ok(field(&result, "conversation"))
    }

    pub async fn submit(&self, draft: Object, api_key: JsValue) -> Result<JsValue, JsValue> {
        let generation = self.generation.get();
        let identity = self
            .identity
            .borrow()
            .clone()
            .ok_or_else(|| Error::new("The submission identity runtime is unavailable"))?;
        let visible = Object::new();
        // Preserve the original property order for older pending submission digests.
        set(&visible, "original", &field(&draft, "original"))?;
        let environment = if field(&draft, "environment") == "mathlib" {
            "mathlib"
        } else {
            "standard"
        };
        set(&visible, "environment", &environment.into())?;
        for key in ["autoExplain", "explanationLanguage", "effort"] {
            set(&visible, key, &field(&draft, key))?;
        }
        let research_effort = field(&draft, "researchEffort");
        if research_effort != field(&draft, "effort") {
            set(&visible, "researchEffort", &research_effort)?;
        }
        if self.embedded {
            set(&visible, "solve", &JsValue::TRUE)?;
        }
        let request_id = JsFuture::from(identity.prepare(visible.clone().into())?).await;
        if self.generation.get() != generation {
            return Ok(JsValue::UNDEFINED);
        }
        let request_id = request_id?;
        self.recovering_submission.set(true);
        set(&visible, "requestId", &request_id)?;
        set(&visible, "apiKey", &api_key)?;
        let response = self.request(FORMALIZATIONS, "POST", Some(&visible)).await;
        let stale = self.generation.get() != generation;
        if stale && response.is_err() {
            return Ok(JsValue::UNDEFINED);
        }
        let response = response?;
        identity.clear(request_id.as_string());
        let result = Object::new();
        set(&result, "formalization", &field(&response, "formalization"))?;
        set(&result, "stale", &JsValue::from_bool(stale))?;
        Ok(result.into())
    }
}

impl FormalizationClient {
    async fn change(&self, id: &str, action: &str, body: Object) -> Result<JsValue, JsValue> {
        let response = self
            .request(&format!("{}/{action}", endpoint(id)), "POST", Some(&body))
            .await?;
        Ok(field(&response, "formalization"))
    }

    async fn request(
        &self,
        url: &str,
        method: &str,
        body: Option<&Object>,
    ) -> Result<JsValue, JsValue> {
        let headers = Headers::new()?;
        headers.set("Accept", "application/json")?;
        if method != "GET" {
            headers.set("X-CSRF-Token", &self.csrf.borrow())?;
        }
        let options = RequestInit::new();
        options.set_method(method);
        options.set_cache(RequestCache::NoStore);
        options.set_credentials(RequestCredentials::SameOrigin);
        if let Some(body) = body {
            headers.set("Content-Type", "application/json")?;
            options.set_body(&JSON::stringify(body)?.into());
        }
        options.set_headers_headers(&headers);
        let response: Response = JsFuture::from(self.window.fetch_with_str_and_init(url, &options))
            .await?
            .dyn_into()?;
        let payload = JsFuture::from(response.json()?)
            .await
            .unwrap_or(JsValue::UNDEFINED);
        if response.ok() {
            return Ok(payload);
        }
        let message = field(&payload, "error").as_string().unwrap_or_else(|| {
            self.labels
                .text("请求失败 ({0})", &[&response.status().to_string()])
        });
        let localized = match &self.labels {
            Labels::Native(english) => localize(*english, &message).into_owned(),
            Labels::Callback(_) => self
                .localize_error
                .as_ref()
                .and_then(|callback| {
                    callback
                        .call1(&JsValue::UNDEFINED, &JsValue::from_str(&message))
                        .ok()
                })
                .and_then(|value| value.as_string())
                .unwrap_or(message),
        };
        Err(Error::new(&localized).into())
    }
}
