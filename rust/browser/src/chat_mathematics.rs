use js_sys::{Array, JsString, Object, Reflect, Set};
use wasm_bindgen::{JsCast, prelude::*};

fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn is(value: &JsValue, name: &str, expected: &str) -> bool {
    field(value, name) == JsValue::from_str(expected)
}

fn array(value: JsValue) -> Array {
    value.dyn_into().unwrap_or_else(|_| Array::new())
}

fn object(fields: &[(&str, JsValue)]) -> Object {
    let object = Object::new();
    for (name, value) in fields {
        set(&object, name, value);
    }
    object
}

fn set(object: &Object, name: &str, value: &JsValue) {
    Reflect::set(object, &name.into(), value).expect("setting a plain object field");
}

fn prefer(record: &JsValue, names: &[&str], fallback: &str) -> JsValue {
    names
        .iter()
        .map(|name| field(record, name))
        .find(JsValue::is_truthy)
        .unwrap_or_else(|| field(record, fallback))
}

fn describe(task: &JsValue) -> Object {
    object(&[
        ("id", field(task, "id")),
        ("name", prefer(task, &["theorem"], "id")),
        (
            "statement",
            prefer(
                task,
                &["informalStatement", "objective", "type", "theorem"],
                "id",
            ),
        ),
    ])
}

fn statement(entry: JsValue) -> Option<Object> {
    if !is(&entry, "type", "step") {
        return None;
    }
    let step = field(&entry, "step");
    if !is(&step, "step", "role")
        || !is(&step, "state", "finished")
        || !matches!(
            field(&step, "role").as_string().as_deref(),
            Some("plan" | "backtranslate")
        )
    {
        return None;
    }
    let summary = field(&step, "summary");
    let selected = Array::<JsValue>::new();
    for section in array(field(&summary, "sections")).iter() {
        if matches!(
            field(&section, "kind").as_string().as_deref(),
            Some("conclusions" | "targets" | "definitions")
        ) {
            for item in array(field(&section, "items")).iter() {
                selected.push(&item);
            }
        }
    }
    let joined = selected.join("\n\n");
    let text = if joined.length() > 0 {
        joined.into()
    } else {
        field(&summary, "text")
    };
    text.is_truthy().then(|| {
        object(&[
            ("text", text),
            ("at", field(&entry, "at")),
            ("kind", "statement".into()),
        ])
    })
}

#[wasm_bindgen]
pub fn chat_mathematics(run: &JsValue, activity: Array) -> Object {
    let inspection = field(&field(run, "observation"), "inspection");
    let tasks: Vec<_> = array(field(&inspection, "tasks"))
        .iter()
        .filter(|task| is(task, "control", "active"))
        .collect();
    let checked = Array::<Object>::new_typed();
    let checked_ids = Set::new(&JsValue::UNDEFINED);
    for task in &tasks {
        let proof = field(task, "proof");
        if is(&proof, "status", "checked")
            && !field(&field(&proof, "conditions"), "length").is_truthy()
            && matches!(
                field(task, "kind").as_string().as_deref(),
                Some("lemma" | "goal")
            )
        {
            checked.push(&describe(task));
            checked_ids.add(&field(task, "id"));
        }
    }

    let working = Array::<Object>::new_typed();
    let blockers = Array::<Object>::new_typed();
    let mut finding = None;
    for task in &tasks {
        let status = field(task, "status");
        match status.as_string().as_deref() {
            Some("running" | "delivered" | "conditional")
                if !checked_ids.has(&field(task, "id")) =>
            {
                let description = describe(task);
                set(&description, "status", &status);
                working.push(&description);
            }
            Some("blocked" | "failed") => {
                blockers.push(&object(&[
                    ("id", field(task, "id")),
                    (
                        "text",
                        prefer(
                            task,
                            &["finding", "feedback", "informalStatement"],
                            "objective",
                        ),
                    ),
                ]));
            }
            _ => {}
        }
        let text = field(task, "finding");
        if text.is_truthy() {
            finding = Some(text);
        }
    }
    let work = object(&[
        ("checked", checked.into()),
        ("working", working.into()),
        ("blockers", blockers.into()),
    ]);
    // Task snapshots do not timestamp findings.
    let latest = match finding {
        Some(text) => Some(object(&[("text", text), ("kind", "finding".into())])),
        None => activity.iter().rev().find_map(statement),
    };
    if let Some(latest) = latest {
        set(&work, "latest", &latest);
    }
    work
}

#[wasm_bindgen]
pub fn chat_mathematics_summary(work: JsValue, statements: Array) -> JsValue {
    if !work.is_truthy() {
        return JsValue::UNDEFINED;
    }
    let latest = field(&work, "latest");
    let repeated = is(&latest, "kind", "statement")
        && field(&latest, "text")
            .dyn_ref::<JsString>()
            .is_some_and(|text| {
                let text = text.trim();
                statements.iter().any(|statement| {
                    statement
                        .dyn_ref::<JsString>()
                        .is_some_and(|statement| statement.trim() == text)
                })
            });
    let has_tasks = ["checked", "working", "blockers"]
        .iter()
        .any(|name| field(&field(&work, name), "length").is_truthy());
    if !has_tasks && (repeated || !latest.is_truthy()) {
        return JsValue::UNDEFINED;
    }
    if repeated {
        let summary = Object::assign(&Object::new(), work.unchecked_ref());
        set(&summary, "latest", &JsValue::UNDEFINED);
        return summary.into();
    }
    work
}
