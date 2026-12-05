use crate::task_draft::{decode, envelope, get, matches, own, put, record, snapshot};
use js_sys::{Array, Function, JSON, Object, Reflect};
use wasm_bindgen::{JsCast, prelude::*};

const KEY: &str = "theorem-os.web-draft-recovery.v1";
const REASONS: &[&str] = &[
    "template", "reset", "reuse", "import", "source", "edit", "paste",
];

struct Recovery {
    draft: Object,
    libraries: Option<Array>,
    reason: String,
    persisted: bool,
}

#[wasm_bindgen]
pub struct DraftRecovery {
    storage: Function,
    current: Option<Recovery>,
}

#[wasm_bindgen]
impl DraftRecovery {
    #[wasm_bindgen(constructor)]
    pub fn new(storage: Function) -> Self {
        Self {
            storage,
            current: None,
        }
    }

    #[wasm_bindgen(getter)]
    pub fn current(&self) -> Result<JsValue, JsValue> {
        let Some(recovery) = self.current.as_ref() else {
            return Ok(JsValue::UNDEFINED);
        };
        let output = Object::new();
        put(
            &output,
            "draft",
            snapshot(recovery.draft.clone().into())?.as_ref(),
        )?;
        put(&output, "reason", &recovery.reason.clone().into())?;
        put(&output, "persisted", &recovery.persisted.into())?;
        if let Some(libraries) = &recovery.libraries {
            put(
                &output,
                "libraries",
                library_refs(libraries.clone().into())?.as_ref(),
            )?;
        }
        Ok(output.into())
    }

    pub fn load(&mut self) {
        self.current = None;
        match self.read() {
            Ok(value) => self.current = value,
            Err(_) => self.remove_stored(),
        }
    }

    pub fn remember(
        &mut self,
        before: JsValue,
        after: JsValue,
        reason: String,
        libraries: JsValue,
    ) -> Result<(), JsValue> {
        let draft = snapshot(before)?;
        if JSON::stringify(draft.as_ref())? == JSON::stringify(snapshot(after)?.as_ref())? {
            return Ok(());
        }
        let recovery = Recovery {
            draft,
            reason,
            persisted: false,
            libraries: (!libraries.is_undefined())
                .then(|| library_refs(libraries))
                .transpose()?,
        };
        self.current = Some(recovery);
        let persisted = self.write(self.current.as_ref().unwrap()).is_ok();
        self.current.as_mut().unwrap().persisted = persisted;
        if !persisted {
            self.remove_stored();
        }
        Ok(())
    }

    pub fn clear(&mut self) {
        self.current = None;
        self.remove_stored();
    }
}

impl DraftRecovery {
    fn storage_method(&self, method: &str, value: Option<&JsValue>) -> Result<JsValue, JsValue> {
        let storage = self.storage.call0(&JsValue::UNDEFINED)?;
        let call: Function = Reflect::get(&storage, &method.into())?.dyn_into()?;
        if let Some(value) = value {
            call.call2(&storage, &KEY.into(), value)
        } else {
            call.call1(&storage, &KEY.into())
        }
    }

    fn remove_stored(&self) {
        let _ = self.storage_method("removeItem", None);
    }

    fn read(&self) -> Result<Option<Recovery>, JsValue> {
        let raw = self.storage_method("getItem", None)?;
        let Some(raw) = raw.as_string().filter(|raw| !raw.is_empty()) else {
            return Ok(None);
        };
        let input = record(JSON::parse(&raw)?)?;
        if own(&input, "schema")? != KEY {
            return Err(JsValue::UNDEFINED);
        }
        let reason = own(&input, "reason")?
            .as_string()
            .filter(|reason| REASONS.contains(&reason.as_str()))
            .ok_or(JsValue::UNDEFINED)?;
        let draft = decode(own(&input, "task")?)?;
        let libraries = get(&input, "libraries")?.map(library_refs).transpose()?;
        Ok(Some(Recovery {
            draft,
            libraries,
            reason,
            persisted: true,
        }))
    }

    fn write(&self, recovery: &Recovery) -> Result<(), JsValue> {
        let output = Object::new();
        put(&output, "schema", &KEY.into())?;
        put(&output, "reason", &recovery.reason.clone().into())?;
        put(
            &output,
            "task",
            envelope(recovery.draft.clone().into())?.as_ref(),
        )?;
        if let Some(libraries) = &recovery.libraries {
            put(&output, "libraries", libraries.as_ref())?;
        }
        self.storage_method("setItem", Some(JSON::stringify(output.as_ref())?.as_ref()))?;
        Ok(())
    }
}

fn library_refs(value: JsValue) -> Result<Array, JsValue> {
    let input: Array = value.dyn_into()?;
    if input.length() > 32 {
        return Err(js_sys::Error::new("Invalid recovery libraries").into());
    }
    let output = Array::new();
    for item in input.iter() {
        let item = record(item)?;
        let reference = Object::new();
        for (key, pattern) in [
            ("assetId", r"^[A-Za-z0-9_-]{1,128}$"),
            ("version", r"^[A-Za-z0-9._-]{1,64}$"),
            ("digest", r"^[a-f0-9]{64}$"),
        ] {
            let Some(value) =
                get(&item, key)?.filter(|value| key != "digest" || !value.is_undefined())
            else {
                if key == "digest" {
                    continue;
                }
                return Err(js_sys::Error::new("Invalid recovery libraries").into());
            };
            if !matches(&value, pattern) {
                return Err(js_sys::Error::new("Invalid recovery libraries").into());
            }
            put(&reference, key, &value)?;
        }
        output.push(reference.as_ref());
    }
    Ok(output)
}
