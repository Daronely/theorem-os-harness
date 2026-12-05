use js_sys::{Array, Date, Error, JSON, JsString, Object, Reflect, encode_uri_component};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Crypto, Storage};

const PREFIX: &str = "theoremos:human-draft:v1:";
const SCHEMA: &str = "theorem-os.human-draft.v1";

#[wasm_bindgen]
pub fn research_draft_key(scope: &JsValue) -> Result<String, JsValue> {
    let key = Array::new();
    key.push(&field(scope, "owner")?);
    key.push(&or_empty(field(scope, "projectId")?));
    key.push(&field(scope, "kind")?);
    for name in [
        "statementVersionId",
        "runId",
        "taskId",
        "taskVersion",
        "commit",
        "issueId",
        "issueRevision",
        "sourceFeedbackId",
    ] {
        key.push(&or_empty(field(scope, name)?));
    }
    let thread = field(scope, "threadId")?;
    let purpose = field(scope, "purpose")?;
    if thread.is_truthy() || purpose.is_truthy() {
        key.push(&or_empty(thread));
        key.push(&or_empty(purpose));
    }
    for name in ["localRevision", "draftKey"] {
        let value = field(scope, name)?;
        if value.is_truthy() {
            key.push(&value);
        }
    }
    // Use the browser's JSON encoding for compatibility with previously saved keys.
    let encoded = encode_uri_component(&String::from(JSON::stringify(&key)?));
    Ok(format!("{PREFIX}{}", String::from(encoded)))
}

#[wasm_bindgen]
pub struct ResearchDraftStore {
    storage: Storage,
}

#[wasm_bindgen]
impl ResearchDraftStore {
    #[wasm_bindgen(constructor)]
    pub fn new(storage: Storage) -> Self {
        Self { storage }
    }

    pub fn list(&self, owner: &str, project_id: &str, kind: &str) -> Result<Array, JsValue> {
        let mut result = Vec::new();
        for index in 0..self.storage.length()? {
            let Some(key) = self.storage.key(index)? else {
                continue;
            };
            if key.starts_with(PREFIX)
                && let Ok(Some(entry)) = self.read_matching(&key, owner, project_id, kind)
            {
                result.push(entry);
            }
        }
        let locales = Array::new();
        let options = Object::new();
        result.sort_by(|(left, _), (right, _)| {
            JsString::from(right.as_str())
                .locale_compare(left, &locales, &options)
                .cmp(&0)
        });
        Ok(result.into_iter().map(|(_, item)| item).collect())
    }

    pub fn save(
        &self,
        scope: &Object,
        value: &JsValue,
        summary: &JsValue,
        account_revision: &JsValue,
    ) -> Result<Object, JsValue> {
        if !field(scope, "owner")?.is_truthy()
            || !(field(scope, "projectId")?.is_truthy()
                || field(scope, "runId")?.is_truthy()
                || (field(scope, "kind")? == "problem" && field(scope, "draftKey")?.is_truthy()))
        {
            return Err(Error::new(
                "Draft owner and project, run or new problem identity are required.",
            )
            .into());
        }

        let item = Object::new();
        put(&item, "schema", &SCHEMA.into())?;
        put(&item, "scope", copy(scope)?.as_ref())?;
        put(&item, "value", value)?;
        put(&item, "summary", summary)?;
        put(&item, "updatedAt", &Date::new_0().to_iso_string())?;
        if !account_revision.is_undefined() {
            put(&item, "accountRevision", account_revision)?;
        }
        self.write(&research_draft_key(scope)?, &item)?;
        Ok(item)
    }

    pub fn restore(&self, item: &Object) -> Result<Object, JsValue> {
        let scope = copy(&field(item, "scope")?)?;
        Reflect::delete_property(&scope, &"localRevision".into())?;
        let key = research_draft_key(&scope)?;
        let value = field(item, "value")?;
        if let Some(saved) = self.storage.get_item(&key)?.filter(|text| !text.is_empty()) {
            let previous = JSON::parse(&saved)?;
            if JSON::stringify(&field(&previous, "value")?)? != JSON::stringify(&value)? {
                let backup = copy(&previous)?;
                let backup_scope = copy(&scope)?;
                let crypto = field(&js_sys::global(), "crypto")?;
                let crypto: Crypto = crypto.unchecked_into();
                put(&backup_scope, "localRevision", &crypto.random_uuid().into())?;
                put(&backup, "scope", &backup_scope)?;
                self.write(&research_draft_key(&backup_scope)?, &backup)?;
            }
        }
        self.save(
            &scope,
            &value,
            &field(item, "summary")?,
            &field(item, "accountRevision")?,
        )
    }

    pub fn mark_account_revision(
        &self,
        draft: &Object,
        revision: &JsValue,
    ) -> Result<Option<Object>, JsValue> {
        let key = research_draft_key(&field(draft, "scope")?)?;
        if !self.matches(&key, draft)? {
            return Ok(None);
        }
        let updated = copy(draft)?;
        put(&updated, "accountRevision", revision)?;
        self.write(&key, &updated)?;
        Ok(Some(updated))
    }

    pub fn remove(&self, scope: &Object) -> Result<(), JsValue> {
        self.storage.remove_item(&research_draft_key(scope)?)
    }

    pub fn remove_if_unchanged(&self, draft: &Object) -> Result<(), JsValue> {
        let key = research_draft_key(&field(draft, "scope")?)?;
        if self.matches(&key, draft)? {
            self.storage.remove_item(&key)?;
        }
        Ok(())
    }
}

impl ResearchDraftStore {
    fn read_matching(
        &self,
        key: &str,
        owner: &str,
        project_id: &str,
        kind: &str,
    ) -> Result<Option<(String, JsValue)>, JsValue> {
        let Some(saved) = self.storage.get_item(key)? else {
            return Ok(None);
        };
        let item = JSON::parse(&saved)?;
        if field(&item, "schema")? != SCHEMA {
            return Ok(None);
        }
        let scope = field(&item, "scope")?;
        if field(&scope, "owner")? != owner
            || or_empty(field(&scope, "projectId")?) != project_id
            || field(&scope, "kind")? != kind
            || research_draft_key(&scope)? != key
        {
            return Ok(None);
        }
        let updated = field(&item, "updatedAt")?;
        Ok(updated.as_string().map(|updated| (updated, item)))
    }

    fn write(&self, key: &str, item: &Object) -> Result<(), JsValue> {
        self.storage
            .set_item(key, &String::from(JSON::stringify(item)?))
    }

    fn matches(&self, key: &str, item: &Object) -> Result<bool, JsValue> {
        let saved = self.storage.get_item(key)?;
        let current = String::from(JSON::stringify(item)?);
        Ok(saved.as_deref() == Some(&current))
    }
}

fn field(object: &JsValue, name: &str) -> Result<JsValue, JsValue> {
    Reflect::get(object, &name.into())
}

fn put(object: &Object, name: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(object, &name.into(), value).map(|_| ())
}

fn copy(object: &JsValue) -> Result<Object, JsValue> {
    Object::from_entries(Object::entries(object.unchecked_ref()).as_ref())
}

fn or_empty(value: JsValue) -> JsValue {
    if value.is_null() || value.is_undefined() {
        "".into()
    } else {
        value
    }
}
