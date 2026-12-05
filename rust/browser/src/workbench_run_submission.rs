use crate::{
    submission_identity::SubmissionIdentity,
    task_draft::{own, put},
};
use js_sys::{Function, JSON, JsString, Number, Object, Promise, Reflect};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::JsFuture;

fn field(object: &JsValue, key: &str) -> Result<JsValue, JsValue> {
    Reflect::get(object, &key.into())
}

fn run_request(draft: &Object, options: &Object) -> Result<Object, JsValue> {
    let visible = Object::new();
    let copy = |key: &str| put(&visible, key, &field(draft, key)?);
    let number = |key: &str| {
        let raw: String = own(draft, key)?.as_string().unwrap_or_default();
        let number = raw.parse::<Number>().expect("JavaScript Number conversion");
        put(&visible, key, &number.value_of().into())
    };

    // Browsers before canonical digests hashed these fields in insertion order.
    copy("providerId")?;
    let model: JsString = own(draft, "model")?.dyn_into()?;
    put(&visible, "model", model.trim().as_ref())?;
    for key in [
        "effort",
        "environment",
        "source",
        "task",
        "autoExplain",
        "explanationLanguage",
    ] {
        copy(key)?;
    }
    number("maxTurns")?;
    number("maxRunSeconds")?;
    let token_cap = field(options, "maxTotalTokens")?;
    if token_cap.is_truthy() {
        put(&visible, "maxTotalTokens", &token_cap)?;
    }
    number("workers")?;
    copy("coordination")?;
    for key in ["nativeTeamCapacity", "nativeTeamPreferredProfiles"] {
        let value = field(draft, key)?;
        if value.is_truthy() {
            put(&visible, key, &value)?;
        }
    }
    if field(draft, "researchMode")?.is_truthy() {
        copy("researchMode")?;
        copy("skillLoading")?;
    }
    for key in [
        "planApproval",
        "modulePlan",
        "knowledgeDigest",
        "continueFrom",
    ] {
        // A null knowledge digest explicitly disables catalog reuse.
        let value = field(draft, key)?;
        if !value.is_undefined() {
            put(&visible, key, &value)?;
        }
    }
    let budget = field(draft, "problemBudget")?;
    if !budget.is_undefined() {
        let project = field(&budget, "projectId")?;
        if project.is_truthy() {
            let origin = Object::new();
            put(&origin, "runId", &field(&budget, "runId")?)?;
            put(&origin, "projectId", &project)?;
            put(&visible, "budgetOrigin", origin.as_ref())?;
        }
    }
    if field(draft, "libraryProposalOrigin")?.is_truthy() {
        copy("libraryProposalOrigin")?;
    }
    let formalization = field(draft, "formalization")?;
    if formalization.is_truthy() {
        put(&visible, "formalizationId", &field(&formalization, "id")?)?;
    }
    let selection = field(options, "researchSelection")?;
    if selection.is_truthy() {
        put(&visible, "researchSelection", &selection)?;
    }
    Ok(visible)
}

#[wasm_bindgen]
pub async fn submit_lean_run(
    identity: &SubmissionIdentity,
    draft: Object,
    options: Object,
    before_send: Function,
    request: Function,
) -> Result<JsValue, JsValue> {
    let body = run_request(&draft, &options)?;
    let request_id = JsFuture::from(identity.prepare(body.clone().into())?).await?;
    if !before_send
        .call1(&JsValue::UNDEFINED, &request_id)?
        .is_truthy()
    {
        return Ok(JsValue::UNDEFINED);
    }

    put(&body, "apiKey", &field(&options, "apiKey")?)?;
    if field(&options, "saveKey")?.is_truthy() {
        put(&body, "saveKey", &JsValue::TRUE)?;
    }
    put(&body, "requestId", &request_id)?;
    let init = Object::new();
    put(&init, "method", &"POST".into())?;
    put(&init, "body", JSON::stringify(&body)?.as_ref())?;
    let response = request.call2(&JsValue::UNDEFINED, &"/api/runs".into(), init.as_ref())?;
    JsFuture::from(Promise::resolve(&response)).await
}
