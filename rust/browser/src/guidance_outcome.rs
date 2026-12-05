use js_sys::{Array, JsString, Map, Object, Reflect, Set};
use wasm_bindgen::{JsCast, prelude::*};

mod view;

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn array_field(value: &JsValue, key: &str) -> Array {
    field(value, key).dyn_into().unwrap_or_default()
}

fn object(fields: &[(&str, JsValue)]) -> Result<JsValue, JsValue> {
    let result = Object::new();
    for (key, value) in fields {
        Reflect::set(&result, &(*key).into(), value)?;
    }
    Ok(result.into())
}

/// Match a saved receipt by its binding and request, never by the guidance text.
#[wasm_bindgen]
pub fn find_guidance_feedback(records: &Array, key: &JsValue) -> JsValue {
    let project = field(key, "projectId");
    let run = field(key, "runId");
    let request = field(key, "requestId");
    let statement = field(key, "statementVersionId");
    records
        .iter()
        .find(|item| {
            let target = field(item, "target");
            field(item, "kind") == JsValue::from_str("guidance")
                && (project.is_undefined() || field(item, "projectId") == project)
                && field(&target, "runId") == run
                && (field(item, "requestId") == request || field(item, "id") == request)
                && (!statement.is_truthy() || field(&target, "statementVersionId") == statement)
        })
        .unwrap_or(JsValue::UNDEFINED)
}

fn task_refs(refs: &Array) -> JsValue {
    // Keep the first position and latest copy of each exact task version.
    let unique = Map::new();
    let separator = JsValue::from_str("\0");
    for task in refs.iter() {
        let id = JsString::from(field(&task, "id"));
        let key = id.concat(&separator).concat(&field(&task, "version"));
        unique.set(&key.into(), &task);
    }
    Array::from(unique.values().as_ref()).into()
}

fn unrecorded() -> Result<JsValue, JsValue> {
    object(&[
        ("recorded", false.into()),
        ("taskRefs", Array::new().into()),
        ("decisionTaskRefs", Array::new().into()),
        ("evidenceRefs", Array::new().into()),
    ])
}

fn runtime_outcome(guidance: &JsValue) -> Result<JsValue, JsValue> {
    let decision = field(guidance, "decision");
    if !decision.is_truthy() || field(&decision, "guidanceId") != field(guidance, "id") {
        return unrecorded();
    }
    let tasks = Array::new();
    let evidence = Array::new();
    for item in array_field(&decision, "evidenceRefs").iter() {
        let id = field(&item, "id");
        let version = field(&item, "version");
        let reference = match field(&item, "kind").as_string().as_deref() {
            Some("task") => {
                tasks.push(&object(&[
                    ("id", id.clone()),
                    ("version", version.clone()),
                ])?);
                JsString::from("task:")
                    .concat(&id)
                    .concat(&"@".into())
                    .concat(&version)
            }
            Some("edit") => JsString::from("edit:").concat(&id),
            _ => JsString::from("plan:").concat(&version),
        };
        evidence.push(reference.as_ref());
    }
    let worker = field(&decision, "workerId");
    let actor = object(&[
        ("id", worker.clone()),
        ("displayName", worker),
        ("kind", "agent".into()),
    ])?;
    let delivery = object(&[
        ("status", field(guidance, "status")),
        ("reason", field(guidance, "reason")),
    ])?;
    let recorded = object(&[
        ("status", field(&decision, "status")),
        ("reason", field(&decision, "reason")),
        ("actor", actor),
        ("decidedAt", field(&decision, "decidedAt")),
        ("evidenceRefs", Array::new().into()),
        ("sourceTaskRef", field(&decision, "sourceTaskRef")),
        ("sourcePlanVersion", field(&decision, "sourcePlanVersion")),
    ])?;
    object(&[
        ("recorded", true.into()),
        ("delivery", delivery),
        ("decision", recorded),
        ("taskRefs", Array::new().into()),
        ("decisionTaskRefs", task_refs(&tasks)),
        ("evidenceRefs", evidence.into()),
    ])
}

#[wasm_bindgen]
pub fn guidance_outcome(feedback: &JsValue, guidance: &JsValue) -> Result<JsValue, JsValue> {
    if field(feedback, "kind") != JsValue::from_str("guidance") {
        return runtime_outcome(guidance);
    }
    let decision = field(feedback, "decision");
    let execution = field(feedback, "execution");
    let evidence =
        array_field(&decision, "evidenceRefs").concat(&array_field(&execution, "resultRefs"));
    object(&[
        ("recorded", true.into()),
        ("projectId", field(feedback, "projectId")),
        ("target", field(feedback, "target")),
        ("delivery", field(feedback, "delivery")),
        ("decision", decision),
        ("taskRefs", task_refs(&array_field(&execution, "taskRefs"))),
        ("execution", execution),
        ("decisionTaskRefs", Array::new().into()),
        (
            "evidenceRefs",
            Array::from(Set::new(&evidence).as_ref()).into(),
        ),
    ])
}
