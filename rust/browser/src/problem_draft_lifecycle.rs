use js_sys::{
    Array, Date, Error, Function, JSON, JsString, Object, Promise, Reflect, encode_uri_component,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::{Crypto, Storage};

const API: &str = "/api/research/personal/drafts";

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch, js_name = structuredClone)]
    fn structured_clone(value: &JsValue) -> Result<JsValue, JsValue>;
}

struct State {
    session_storage: Function,
    local_storage: Function,
    announce: Function,
    memory: RefCell<HashMap<String, String>>,
    syncing: RefCell<HashMap<String, Promise>>,
}

#[wasm_bindgen]
pub struct ProblemDraftLifecycle(Rc<State>);

#[wasm_bindgen]
impl ProblemDraftLifecycle {
    #[wasm_bindgen(constructor)]
    pub fn new(session_storage: Function, local_storage: Function, announce: Function) -> Self {
        Self(Rc::new(State {
            session_storage,
            local_storage,
            announce,
            memory: RefCell::default(),
            syncing: RefCell::default(),
        }))
    }

    pub fn clear_memory(&self) {
        self.0.memory.borrow_mut().clear();
    }

    pub fn signature(&self, value: &JsValue, title: &JsValue) -> Result<JsString, JsValue> {
        signature(value, title)
    }

    pub fn read_binding(&self, owner: &str, mode: &str) -> Result<JsValue, JsValue> {
        self.0.read_binding(owner, mode)
    }

    pub fn remember_binding(
        &self,
        owner: &str,
        mode: &str,
        binding: &JsValue,
        announce: bool,
    ) -> Result<(), JsValue> {
        self.0.remember_binding(owner, mode, binding, announce)
    }

    pub fn reset_binding(&self, owner: &str, mode: &str) -> Result<(), JsValue> {
        self.0.reset_binding(owner, mode)
    }

    pub fn device_id(&self) -> Result<String, JsValue> {
        self.0.device_id()
    }

    pub fn capture(&self, owner: &str, value: &JsValue) -> Result<JsValue, JsValue> {
        let mode = text(value, "mode")?;
        let binding = self.0.read_binding(owner, &mode)?;
        if field(&binding, "revision")?.as_f64().unwrap_or_default() > 0.0 {
            return Ok(object([
                ("owner", owner.into()),
                ("binding", structured_clone(&binding)?),
                ("value", structured_clone(value)?),
            ])?
            .into());
        }
        Ok(JsValue::UNDEFINED)
    }

    pub fn pending(&self, owner: &str) -> bool {
        self.0.pending(owner).length() > 0
    }

    pub fn sync(&self, owner: &str, request: Function) -> Promise {
        self.0.sync(owner, request)
    }

    pub fn complete(
        &self,
        snapshot: &JsValue,
        submission: &JsValue,
        request: Function,
    ) -> Result<Promise, JsValue> {
        if snapshot.is_undefined() {
            return Ok(Promise::resolve(&JsValue::TRUE));
        }
        let owner = text(snapshot, "owner")?;
        let pending = self.0.pending(&owner);
        if !pending.iter().any(|item| {
            matches_submission(&field(&item, "submission").unwrap_or_default(), submission)
        }) {
            let completion = object([
                ("snapshot", snapshot.clone()),
                ("submission", submission.clone()),
                ("requestId", random_uuid()?.into()),
                ("deviceId", self.0.device_id()?.into()),
                ("clientUpdatedAt", Date::new_0().to_iso_string().into()),
            ])?;
            pending.push(completion.as_ref());
            self.0.write(&pending_key(&owner), &pending)?;
        }
        Ok(self.0.sync(&owner, request))
    }
}

impl State {
    fn read(&self, key: &str) -> Option<String> {
        storage(&self.session_storage)
            .and_then(|storage| storage.get_item(key))
            .unwrap_or_else(|_| self.memory.borrow().get(key).cloned())
    }

    fn write(&self, key: &str, value: &JsValue) -> Result<(), JsValue> {
        let encoded = String::from(JSON::stringify(value)?);
        self.memory
            .borrow_mut()
            .insert(key.to_owned(), encoded.clone());
        let _ = storage(&self.session_storage).and_then(|storage| storage.set_item(key, &encoded));
        Ok(())
    }

    fn read_binding(&self, owner: &str, mode: &str) -> Result<JsValue, JsValue> {
        let key = binding_key(owner, mode);
        if let Some(value) = self.read(&key).and_then(|saved| JSON::parse(&saved).ok())
            && valid_binding(&value)
        {
            return Ok(value);
        }
        let binding = fresh_binding()?;
        self.write(&key, &binding)?;
        Ok(binding)
    }

    fn remember_binding(
        &self,
        owner: &str,
        mode: &str,
        binding: &JsValue,
        announce: bool,
    ) -> Result<(), JsValue> {
        self.write(&binding_key(owner, mode), binding)?;
        if announce {
            self.announce
                .call3(&JsValue::UNDEFINED, &owner.into(), &mode.into(), binding)?;
        }
        Ok(())
    }

    fn reset_binding(&self, owner: &str, mode: &str) -> Result<(), JsValue> {
        self.remember_binding(owner, mode, &fresh_binding()?, true)
    }

    fn device_id(&self) -> Result<String, JsValue> {
        const KEY: &str = "theoremos:research-draft-device";
        let stored = (|| {
            let storage = storage(&self.local_storage)?;
            let id = match storage.get_item(KEY)? {
                Some(id) => id,
                None => random_uuid()?,
            };
            storage.set_item(KEY, &id)?;
            Ok::<_, JsValue>(id)
        })();
        stored.or_else(|_| random_uuid())
    }

    fn pending(&self, owner: &str) -> Array {
        self.read(&pending_key(owner))
            .and_then(|saved| JSON::parse(&saved).ok()?.dyn_into().ok())
            .unwrap_or_default()
    }

    fn sync(self: &Rc<Self>, owner: &str, request: Function) -> Promise {
        if let Some(current) = self.syncing.borrow().get(owner) {
            return current.clone();
        }
        let owner = owner.to_owned();
        let active_owner = owner.clone();
        let state = self.clone();
        // The future starts after this turn, with the owner already registered.
        let work = future_to_promise(async move {
            let result = state.drain(&active_owner, &request).await.is_ok();
            state.syncing.borrow_mut().remove(&active_owner);
            Ok(result.into())
        });
        self.syncing.borrow_mut().insert(owner, work.clone());
        work
    }

    async fn drain(&self, owner: &str, request: &Function) -> Result<(), JsValue> {
        loop {
            let pending = self.pending(owner);
            if pending.length() == 0 {
                return Ok(());
            }
            let item = pending.get(0);
            let snapshot = field(&item, "snapshot")?;
            let binding = field(&snapshot, "binding")?;
            let value = field(&snapshot, "value")?;
            let submission = field(&item, "submission")?;
            let request_id = text(&item, "requestId")?;
            let (draft_id, mut version_id) = resolve_version(request, &binding).await?;
            let path = format!("{API}/{}", escaped(&draft_id));
            let response = call(
                request,
                &format!("{path}?version={}", escaped(&version_id)),
                None,
            )
            .await?;
            let saved = field(&field(&response, "item")?, "version")?;
            let title = string(&binding, "title")?.trim();
            let matches = signature(&field(&saved, "value")?, &field(&saved, "summary")?)?
                == signature(&value, &title)?;
            if !matches
                || (field(&saved, "status")? == "submitted"
                    && !matches_submission(&field(&saved, "submission")?, &submission))
            {
                let scope = object([
                    ("kind", "problem".into()),
                    ("draftKey", field(&binding, "draftKey")?),
                ])?;
                let summary = if title.length() == 0 {
                    field(&saved, "summary")?
                } else {
                    title.into()
                };
                let response = call(
                    request,
                    API,
                    Some((
                        "POST",
                        object([
                            ("requestId", request_id.as_str().into()),
                            ("expectedRevision", field(&binding, "revision")?),
                            ("scope", scope.into()),
                            ("value", value.clone()),
                            ("summary", summary),
                            ("deviceId", field(&item, "deviceId")?),
                            ("deviceName", field(&saved, "deviceName")?),
                            ("clientUpdatedAt", field(&item, "clientUpdatedAt")?),
                        ])?,
                    )),
                )
                .await?;
                version_id = text(&field(&field(&response, "item")?, "version")?, "id")?;
            }
            call(
                request,
                &path,
                Some((
                    "PATCH",
                    object([
                        ("requestId", format!("{request_id}-archive").into()),
                        ("versionId", version_id.into()),
                        ("action", "submitted".into()),
                        ("submission", submission),
                    ])?,
                )),
            )
            .await?;

            let remaining: Array = self
                .pending(owner)
                .iter()
                .filter(|item| field(item, "requestId").is_ok_and(|id| id != request_id))
                .collect();
            self.write(&pending_key(owner), &remaining)?;
            let mode = text(&value, "mode")?;
            let active = self.read_binding(owner, &mode)?;
            if JSON::stringify(&active)? == JSON::stringify(&binding)? {
                self.reset_binding(owner, &mode)?;
            }
        }
    }
}

async fn resolve_version(
    request: &Function,
    binding: &JsValue,
) -> Result<(String, String), JsValue> {
    let draft_id = field(binding, "draftId")?;
    let version_id = field(binding, "versionId")?;
    if draft_id.is_truthy() && version_id.is_truthy() {
        return Ok((text(binding, "draftId")?, text(binding, "versionId")?));
    }
    let response = call(request, &format!("{API}?kind=problem&status=all"), None).await?;
    let items: Array = field(&response, "items")?.dyn_into()?;
    let key = field(binding, "draftKey")?;
    let revision = field(binding, "revision")?;
    for draft in items.iter() {
        if field(&field(&draft, "scope")?, "draftKey")? != key {
            continue;
        }
        let versions: Array = field(&draft, "versions")?.dyn_into()?;
        for version in versions.iter() {
            if field(&version, "revision")? == revision {
                return Ok((text(&draft, "id")?, text(&version, "id")?));
            }
        }
        break;
    }
    Err(Error::new("Saved problem draft version is unavailable.").into())
}

async fn call(
    request: &Function,
    url: &str,
    write: Option<(&str, Object)>,
) -> Result<JsValue, JsValue> {
    let response = if let Some((method, body)) = write {
        let init = object([
            ("method", method.into()),
            ("body", JSON::stringify(&body)?.into()),
        ])?;
        request.call2(&JsValue::UNDEFINED, &url.into(), &init)?
    } else {
        request.call1(&JsValue::UNDEFINED, &url.into())?
    };
    JsFuture::from(Promise::resolve(&response)).await
}

fn matches_submission(left: &JsValue, right: &JsValue) -> bool {
    field(left, "kind")
        .ok()
        .zip(field(right, "kind").ok())
        .is_some_and(|(a, b)| a == b)
        && field(left, "id")
            .ok()
            .zip(field(right, "id").ok())
            .is_some_and(|(a, b)| a == b)
}

fn signature(value: &JsValue, title: &JsValue) -> Result<JsString, JsValue> {
    // Old saved signatures use JavaScript property enumeration and localeCompare.
    let locales = Array::new();
    let options = Object::new();
    let replacer =
        Closure::<dyn FnMut(JsValue, JsValue) -> JsValue>::new(move |_, item: JsValue| {
            if item.is_object() && !item.is_null() && !Array::is_array(&item) {
                let mut entries: Vec<_> = Object::entries(item.unchecked_ref())
                    .iter()
                    .map(|entry| {
                        let key = String::from(
                            entry
                                .unchecked_ref::<Array>()
                                .get(0)
                                .unchecked_into::<JsString>(),
                        );
                        (key, entry)
                    })
                    .collect();
                entries.sort_by(|(left, _), (right, _)| {
                    JsString::from(left.as_str())
                        .locale_compare(right, &locales, &options)
                        .cmp(&0)
                });
                let ordered: Array = entries.into_iter().map(|(_, entry)| entry).collect();
                return Object::from_entries(&ordered)
                    .map(JsValue::from)
                    .unwrap_or(item);
            }
            item
        });
    JSON::stringify_with_replacer(&Array::of2(title, value), replacer.as_ref())
}

fn valid_binding(value: &JsValue) -> bool {
    let Ok(key) = text(value, "draftKey") else {
        return false;
    };
    !key.is_empty()
        && key.len() <= 128
        && key.as_bytes()[0].is_ascii_alphanumeric()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        && field(value, "revision")
            .ok()
            .and_then(|revision| revision.as_f64())
            .is_some_and(|revision| {
                (0.0..=9_007_199_254_740_991.0).contains(&revision) && revision.fract() == 0.0
            })
        && field(value, "title").is_ok_and(|title| title.is_string())
}

fn fresh_binding() -> Result<JsValue, JsValue> {
    Ok(object([
        ("draftKey", random_uuid()?.into()),
        ("revision", 0.into()),
        ("title", "".into()),
    ])?
    .into())
}

fn binding_key(owner: &str, mode: &str) -> String {
    format!("theorem-os.problem-draft.{owner}.{mode}")
}

fn pending_key(owner: &str) -> String {
    format!("theorem-os.problem-draft-pending.{owner}")
}

fn escaped(value: &str) -> String {
    String::from(encode_uri_component(value))
}

fn random_uuid() -> Result<String, JsValue> {
    let value = field(&js_sys::global(), "crypto")?;
    let crypto: Crypto = value.unchecked_into();
    Ok(crypto.random_uuid())
}

fn storage(get: &Function) -> Result<Storage, JsValue> {
    get.call0(&JsValue::UNDEFINED).map(JsCast::unchecked_into)
}

fn field(value: &JsValue, name: &str) -> Result<JsValue, JsValue> {
    Reflect::get(value, &name.into())
}

fn text(value: &JsValue, name: &str) -> Result<String, JsValue> {
    string(value, name).map(String::from)
}

fn string(value: &JsValue, name: &str) -> Result<JsString, JsValue> {
    let field = field(value, name)?;
    if field.is_string() {
        Ok(field.unchecked_into())
    } else {
        Err(Error::new(&format!("Missing draft field {name}")).into())
    }
}

fn object<const N: usize>(fields: [(&str, JsValue); N]) -> Result<Object, JsValue> {
    let object = Object::new();
    for (name, value) in fields {
        Reflect::set(&object, &name.into(), &value)?;
    }
    Ok(object)
}
