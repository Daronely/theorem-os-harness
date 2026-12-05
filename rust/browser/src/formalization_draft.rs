use js_sys::{Function, JSON, Object, Reflect, encode_uri_component};
use wasm_bindgen::prelude::*;

const DRAFT_KEY_PREFIX: &str = "theorem-os.natural-research-draft.v2:";
const SUBMISSION_KEY_PREFIX: &str = "theorem-os.formalization-submission.";

#[wasm_bindgen]
pub struct FormalizationDraft {
    window: web_sys::Window,
    embedded: bool,
    edited: bool,
    language: String,
    default_environment: String,
    key: Option<String>,
}

#[wasm_bindgen]
impl FormalizationDraft {
    #[wasm_bindgen(constructor)]
    pub fn new(
        embedded: bool,
        edited: bool,
        language: String,
        default_environment: String,
    ) -> Result<FormalizationDraft, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        Ok(Self {
            window,
            embedded,
            edited,
            language,
            default_environment,
            key: None,
        })
    }

    pub fn submission_key(&self, owner: &str) -> String {
        format!("{SUBMISSION_KEY_PREFIX}{owner}.{}", self.embedded)
    }

    pub fn save(&mut self, snapshot: &Object) {
        self.edited = true;
        let _ = self.save_in_tab(snapshot);
    }

    pub fn remember_selection(&mut self, snapshot: &Object) -> Result<(), JsValue> {
        self.save(snapshot);
        if !self.embedded {
            let selected = field(snapshot, "selected").as_string().unwrap_or_default();
            let url = if selected.is_empty() {
                "formalize.html".to_owned()
            } else {
                format!(
                    "formalize.html?id={}",
                    String::from(encode_uri_component(&selected))
                )
            };
            self.window
                .history()?
                .replace_state_with_url(&JsValue::NULL, "", Some(&url))?;
        }
        Ok(())
    }

    pub fn allow_default_record(&self, example_selected: bool) -> bool {
        !self.embedded && !self.edited && !example_selected
    }

    /// Bind the tab storage after the session identifies its owner.
    pub fn restore(
        &mut self,
        owner: &str,
        current: &Object,
        pending_submission: &Function,
    ) -> Option<Object> {
        self.restore_with(owner, current, || {
            pending_submission
                .call0(&JsValue::UNDEFINED)
                .ok()?
                .as_bool()
        })
    }
}

impl FormalizationDraft {
    pub(crate) fn restore_with(
        &mut self,
        owner: &str,
        current: &Object,
        pending_submission: impl FnOnce() -> Option<bool>,
    ) -> Option<Object> {
        let key = format!("{DRAFT_KEY_PREFIX}{owner}.{}", self.embedded);
        self.key = Some(key.clone());
        if self.edited {
            self.save(current);
            return None;
        }
        // An explicit link takes priority even during recovery of an uncertain request.
        if !self.embedded && (has_text(current, "selected") || has_text(current, "example")) {
            return None;
        }

        let storage = self.window.session_storage().ok()??;
        let saved = JSON::parse(&storage.get_item(&key).ok()??).ok()?;
        let original = field(&saved, "original");
        if !original.is_string() {
            return None;
        }

        let pending = pending_submission()?;
        let selected = string_field(&saved, "selected");
        let environment = if field(&saved, "environment") == "standard"
            && (pending || has_text(&saved, "selected"))
        {
            "standard"
        } else {
            &self.default_environment
        };
        let effort = saved_effort(&saved, "effort").unwrap_or_else(|| "high".into());
        let research_effort =
            saved_effort(&saved, "researchEffort").unwrap_or_else(|| effort.clone());
        let auto_explain = field(&saved, "autoExplain")
            .as_bool()
            .or_else(|| (!pending).then_some(true))
            .map(JsValue::from)
            .unwrap_or(JsValue::UNDEFINED);
        let language = match field(&saved, "explanationLanguage") {
            value if value == "en" || value == "zh" => value,
            _ if pending => JsValue::UNDEFINED,
            _ => JsValue::from_str(&self.language),
        };

        let restored = Object::new();
        for (name, value) in [
            ("original", original),
            ("environment", JsValue::from_str(environment)),
            ("effort", effort),
            ("researchEffort", research_effort),
            ("autoExplain", auto_explain),
            ("explanationLanguage", language),
            ("selected", selected),
            ("example", string_field(&saved, "example")),
            ("pending", JsValue::from(pending)),
        ] {
            Reflect::set(&restored, &name.into(), &value).ok()?;
        }
        self.edited = true;
        Some(restored)
    }
    fn save_in_tab(&self, snapshot: &Object) -> Result<(), JsValue> {
        let Some(key) = &self.key else {
            return Ok(());
        };
        let Some(storage) = self.window.session_storage()? else {
            return Ok(());
        };
        // Older drafts omitted the second effort when both effective efforts were equal.
        if field(snapshot, "researchEffort") == field(snapshot, "effort") {
            Reflect::delete_property(snapshot, &"researchEffort".into())?;
        }
        storage.set_item(key, &String::from(JSON::stringify(snapshot)?))
    }
}

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn has_text(value: &JsValue, key: &str) -> bool {
    let value = field(value, key);
    value.is_string() && value != ""
}

fn string_field(value: &JsValue, key: &str) -> JsValue {
    let value = field(value, key);
    if value.is_string() { value } else { "".into() }
}

fn saved_effort(saved: &JsValue, key: &str) -> Option<JsValue> {
    let value = field(saved, key);
    (value == "low" || value == "high" || value == "max").then_some(value)
}
