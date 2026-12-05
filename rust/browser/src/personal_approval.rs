use js_sys::{Array, Error, Function, JSON, Object, Promise, Reflect, encode_uri_component};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::Storage;

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn set(value: &Object, key: &str, field: &JsValue) -> Result<(), JsValue> {
    Reflect::set(value, &key.into(), field).map(|_| ())
}

fn storage_key(prefix: &str, owner: &str, run: &str) -> Result<String, JsValue> {
    let identity = Array::of2(&owner.into(), &run.into());
    let json = String::from(JSON::stringify(identity.as_ref())?);
    Ok(format!("theoremos:{prefix}:v1:{}", encoded(&json)))
}

fn encoded(value: &str) -> String {
    String::from(encode_uri_component(value))
}

fn read_attempt(storage: &Storage, key: &str) -> Result<Option<Object>, JsValue> {
    let Some(raw) = storage.get_item(key)? else {
        return Ok(None);
    };
    let value = JSON::parse(&raw)?;
    let attempt = Object::new();
    for key in ["id", "planVersion"] {
        let field = field(&value, key);
        if field.as_string().is_none_or(|value| value.is_empty()) {
            return Err(Error::new("Invalid saved approval identity").into());
        }
        set(&attempt, key, &field)?;
    }
    Ok(Some(attempt))
}

fn settled(attempt: &Object, receipt: &Object) -> Result<bool, JsValue> {
    if field(receipt.as_ref(), "id") != field(attempt.as_ref(), "id") {
        return Err(Error::new("Approval receipt does not match the original submission").into());
    }
    Ok(matches!(
        field(receipt.as_ref(), "status").as_string().as_deref(),
        Some("approved" | "rejected" | "failed")
    ))
}

async fn request_receipt(
    url: &str,
    request: &Function,
    init: Option<Object>,
) -> Result<Object, JsValue> {
    let reply = match init {
        Some(options) => request.call2(&JsValue::UNDEFINED, &url.into(), options.as_ref())?,
        None => request.call1(&JsValue::UNDEFINED, &url.into())?,
    };
    let reply = Promise::resolve(&reply).await?;
    field(&reply, "receipt")
        .dyn_into::<Object>()
        .map_err(|_| Error::new("The approval response did not include a receipt").into())
}

#[wasm_bindgen]
pub struct PersonalApproval;

#[wasm_bindgen]
impl PersonalApproval {
    pub fn read(storage: &Storage, owner: &str, run: &str) -> Result<Option<Object>, JsValue> {
        read_attempt(storage, &storage_key("personal-approval", owner, run)?)
    }

    pub fn save(
        storage: &Storage,
        owner: &str,
        run: &str,
        attempt: &Object,
    ) -> Result<(), JsValue> {
        storage.set_item(
            &storage_key("personal-approval", owner, run)?,
            &String::from(JSON::stringify(attempt.as_ref())?),
        )
    }

    pub fn needs_review(storage: &Storage, owner: &str, run: &str) -> Result<bool, JsValue> {
        Ok(storage
            .get_item(&storage_key("personal-approval-review", owner, run)?)?
            .is_some())
    }

    pub fn complete_review(storage: &Storage, owner: &str, run: &str) -> Result<(), JsValue> {
        storage.remove_item(&storage_key("personal-approval-review", owner, run)?)
    }

    pub fn record(
        storage: &Storage,
        owner: &str,
        run: &str,
        attempt: &Object,
        receipt: &Object,
    ) -> Result<bool, JsValue> {
        if !settled(attempt, receipt)? {
            return Ok(false);
        }
        let key = storage_key("personal-approval", owner, run)?;
        if read_attempt(storage, &key)?.is_some_and(|saved| {
            field(saved.as_ref(), "id") == field(attempt.as_ref(), "id")
                && field(saved.as_ref(), "planVersion") == field(attempt.as_ref(), "planVersion")
        }) {
            // A failed approval must stay recoverable if saving the required review fails.
            if field(receipt.as_ref(), "status") != "approved" {
                storage.set_item(
                    &storage_key("personal-approval-review", owner, run)?,
                    "required",
                )?;
            }
            storage.remove_item(&key)?;
        }
        Ok(true)
    }

    pub fn observed(attempt: &Object, observation: JsValue) -> Result<Option<Object>, JsValue> {
        let approval = field(&field(&observation, "inspection"), "planApproval");
        let id = field(attempt.as_ref(), "id");
        let receipt = Object::new();
        if field(&approval, "approvedId") == id {
            set(&receipt, "status", &"approved".into())?;
            set(
                &receipt,
                "planVersion",
                &field(&approval, "approvedVersion"),
            )?;
        } else if let Some(rejection) = field(&approval, "rejections")
            .dyn_into::<Array>()
            .ok()
            .and_then(|items| items.iter().find(|item| field(item, "id") == id))
        {
            set(&receipt, "status", &"rejected".into())?;
            set(&receipt, "reason", &field(&rejection, "reason"))?;
            set(&receipt, "planVersion", &field(&rejection, "planVersion"))?;
        } else {
            return Ok(None);
        }
        set(&receipt, "id", &id)?;
        Ok(Some(receipt))
    }

    pub async fn send(root: String, attempt: Object, request: Function) -> Result<Object, JsValue> {
        let options = Object::new();
        set(&options, "method", &"POST".into())?;
        set(
            &options,
            "body",
            JSON::stringify(attempt.as_ref())?.as_ref(),
        )?;
        request_receipt(&format!("{root}/plan-approval"), &request, Some(options)).await
    }

    pub async fn check(
        root: String,
        attempt: Object,
        request: Function,
        missing: Function,
        retry: bool,
        current_plan_version: Option<String>,
    ) -> Result<Option<Object>, JsValue> {
        let id = field(attempt.as_ref(), "id")
            .as_string()
            .unwrap_or_default();
        let receipt =
            match request_receipt(&format!("{root}/commands/{}", encoded(&id)), &request, None)
                .await
            {
                Ok(receipt) => receipt,
                Err(error) => {
                    if !missing.call1(&JsValue::UNDEFINED, &error)?.is_truthy() {
                        return Err(error);
                    }
                    if !retry
                        || current_plan_version
                            != field(attempt.as_ref(), "planVersion").as_string()
                    {
                        return Ok(None);
                    }
                    Self::send(root, attempt.clone(), request).await?
                }
            };
        settled(&attempt, &receipt)?;
        Ok(Some(receipt))
    }
}
