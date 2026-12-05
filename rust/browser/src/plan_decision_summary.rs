mod view;

use js_sys::{Array, JSON, JsString, Object, Reflect, Set};
use std::collections::HashMap;
use wasm_bindgen::{JsCast, prelude::*};

const TASK_FIELDS: &[&str] = &[
    "kind",
    "objective",
    "dependsOn",
    "proofPath",
    "theoremName",
    "type",
    "groupId",
    "sharing",
    "status",
    "ownerId",
    "premises",
    "conditional",
    "statementReview",
    "informalStatement",
    "informalProof",
    "citations",
    "consumerGoalIds",
    "reviewScope",
    "declaration",
];

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn array_field(value: &JsValue, key: &str) -> Array {
    field(value, key).dyn_into().unwrap_or_default()
}

fn object(fields: &[(&str, JsValue)]) -> Result<Object, JsValue> {
    let object = Object::new();
    for (key, value) in fields {
        Reflect::set(&object, &(*key).into(), value)?;
    }
    Ok(object)
}

fn null_if_missing(value: JsValue) -> JsValue {
    if value.is_undefined() {
        JsValue::NULL
    } else {
        value
    }
}

fn string_array(value: &JsValue) -> bool {
    value
        .dyn_ref::<Array>()
        .is_some_and(|items| items.iter().all(|item| item.is_string()))
}

fn optional_array(value: &JsValue, valid: impl Fn(&JsValue) -> bool) -> bool {
    value.is_undefined()
        || value
            .dyn_ref::<Array>()
            .is_some_and(|items| items.iter().all(|item| valid(&item)))
}

/// The advanced JSON editor can hold an incomplete draft between keystrokes.
#[wasm_bindgen]
pub fn has_plan_summary_content(plan: &JsValue) -> bool {
    field(plan, "tasks")
        .dyn_ref::<Array>()
        .is_some_and(|tasks| {
            tasks.iter().all(|task| {
                field(&task, "id").is_string()
                    && field(&task, "objective").is_string()
                    && matches!(
                        field(&task, "kind").as_string().as_deref(),
                        Some("goal" | "lemma" | "research" | "sketch")
                    )
                    && string_array(&field(&task, "dependsOn"))
                    && ["theoremName", "informalStatement", "type"]
                        .iter()
                        .all(|key| {
                            let value = field(&task, key);
                            value.is_undefined() || value.is_string()
                        })
            })
        })
        && optional_array(&field(plan, "groups"), |group| {
            field(group, "id").is_string()
        })
        && optional_array(&field(plan, "proofRoutes"), |route| {
            ["id", "closingTaskId", "targetTaskId"]
                .iter()
                .all(|key| field(route, key).is_string())
                && string_array(&field(route, "prerequisiteTaskIds"))
        })
}

fn sorted_values(items: &Array) -> Array {
    items.iter().collect::<Array>().sort()
}

fn comparable_task_field(task: &JsValue, key: &str) -> JsValue {
    let value = field(task, key);
    // Dependencies and goal consumers are sets for comparison. Leave the displayed order alone.
    if matches!(key, "dependsOn" | "consumerGoalIds")
        && let Some(items) = value.dyn_ref::<Array>()
    {
        return sorted_values(items).into();
    }
    null_if_missing(value)
}

fn comparable_records(
    plan: &JsValue,
    key: &str,
    project: impl Fn(&JsValue) -> Result<Object, JsValue>,
) -> Result<JsString, JsValue> {
    let mut records = array_field(plan, key)
        .iter()
        .map(|record| (field(&record, "id").as_string().unwrap_or_default(), record))
        .collect::<Vec<_>>();
    records.sort_by(|(a, _), (b, _)| a.cmp(b));
    let mapped = Array::new();
    for (_, record) in records {
        mapped.push(project(&record)?.as_ref());
    }
    JSON::stringify(&mapped)
}

fn comparable_routes(plan: &JsValue) -> Result<JsString, JsValue> {
    comparable_records(plan, "proofRoutes", |route| {
        object(&[
            ("id", field(route, "id")),
            ("targetTaskId", field(route, "targetTaskId")),
            ("closingTaskId", field(route, "closingTaskId")),
            (
                "prerequisiteTaskIds",
                sorted_values(&array_field(route, "prerequisiteTaskIds")).into(),
            ),
        ])
    })
}

fn comparable_groups(plan: &JsValue) -> Result<JsString, JsValue> {
    comparable_records(plan, "groups", |group| {
        object(&[
            ("id", field(group, "id")),
            ("objective", field(group, "objective")),
            ("status", field(group, "status")),
            ("engineerId", null_if_missing(field(group, "engineerId"))),
            ("maxTurns", null_if_missing(field(group, "maxTurns"))),
            (
                "maxConcurrent",
                null_if_missing(field(group, "maxConcurrent")),
            ),
        ])
    })
}

fn change(
    task_id: &str,
    kind: &str,
    fields: Array,
    before: Option<JsValue>,
    after: Option<JsValue>,
) -> Result<Object, JsValue> {
    let result = object(&[
        ("taskId", task_id.into()),
        ("kind", kind.into()),
        ("fields", fields.into()),
    ])?;
    if let Some(before) = before {
        Reflect::set(&result, &"before".into(), &before)?;
    }
    if let Some(after) = after {
        Reflect::set(&result, &"after".into(), &after)?;
    }
    Ok(result)
}

fn task_id(task: &JsValue) -> String {
    field(task, "id").as_string().unwrap_or_default()
}

fn compare_plans(plan: &JsValue, previous: &JsValue, tasks: &Array) -> Result<Object, JsValue> {
    let previous_tasks = array_field(previous, "tasks");
    let before: HashMap<_, _> = previous_tasks
        .iter()
        .map(|task| (task_id(&task), task))
        .collect();
    let mut after_ids = std::collections::HashSet::new();
    let changes = Array::new();
    for task in tasks.iter() {
        let id = task_id(&task);
        if let Some(original) = before.get(&id) {
            let fields = Array::new();
            for key in TASK_FIELDS {
                if JSON::stringify(&comparable_task_field(original, key))?
                    != JSON::stringify(&comparable_task_field(&task, key))?
                {
                    fields.push(&(*key).into());
                }
            }
            if fields.length() > 0 {
                changes.push(
                    change(&id, "changed", fields, Some(original.clone()), Some(task))?.as_ref(),
                );
            }
        } else {
            changes.push(change(&id, "added", Array::new(), None, Some(task))?.as_ref());
        }
        after_ids.insert(id);
    }
    for original in previous_tasks.iter() {
        let id = task_id(&original);
        if !after_ids.contains(&id) {
            changes.push(change(&id, "removed", Array::new(), Some(original), None)?.as_ref());
        }
    }
    object(&[
        ("version", field(previous, "baseVersion")),
        ("changes", changes.into()),
        (
            "routesChanged",
            (comparable_routes(plan)? != comparable_routes(previous)?).into(),
        ),
        (
            "groupsChanged",
            (comparable_groups(plan)? != comparable_groups(previous)?).into(),
        ),
    ])
}

fn summarize_impact(impact: &JsValue, version: &JsValue) -> Result<Object, JsValue> {
    let receipt = field(impact, "receipt");
    let base = field(&receipt, "baseVersion");
    if !field(impact, "current").is_truthy() || (base.is_truthy() && base != *version) {
        return object(&[("status", "stale".into())]);
    }
    let state = field(&receipt, "status").as_string();
    let status = match state.as_deref() {
        Some("validated" | "previewed" | "ready") => "preview",
        Some(status @ ("applied" | "received" | "rejected")) => status,
        _ => "unknown",
    };
    let result = object(&[("status", status.into())])?;
    if let Some(affected) = field(&receipt, "affectedTaskIds").dyn_ref::<Array>() {
        let unique = Array::from(Set::new(affected).as_ref());
        Reflect::set(&result, &"affectedTaskIds".into(), &unique)?;
    }
    let recheck = field(&field(&receipt, "edit"), "recheck");
    if recheck.is_truthy() {
        Reflect::set(&result, &"recheck".into(), &recheck)?;
    }
    Ok(result)
}

/// Describe the saved plan and preview without inferring why the Lead chose them.
#[wasm_bindgen]
pub fn summarize_plan_decision(
    plan: &JsValue,
    previous_plan: &JsValue,
    impact: &JsValue,
    reason: &JsValue,
) -> Result<JsValue, JsValue> {
    let version = field(plan, "baseVersion");
    let tasks = array_field(plan, "tasks");
    let goals = Array::new();
    let support = Array::new();
    let entries = Array::new();
    let mut dependencies = 0;
    for task in tasks.iter() {
        if field(&task, "kind") == JsValue::from_str("goal") {
            goals.push(&task);
        } else {
            support.push(&task);
        }
        let inputs = array_field(&task, "dependsOn");
        if inputs.length() == 0 {
            entries.push(&task);
        }
        dependencies += Set::new(&inputs).size();
    }
    let result = object(&[
        ("version", version.clone()),
        ("goals", goals.into()),
        ("supportTasks", support.into()),
        ("entryTasks", entries.into()),
        ("dependencies", dependencies.into()),
        ("routes", array_field(plan, "proofRoutes").into()),
    ])?;
    if previous_plan.is_truthy() {
        Reflect::set(
            &result,
            &"comparison".into(),
            compare_plans(plan, previous_plan, &tasks)?.as_ref(),
        )?;
    }
    if impact.is_truthy() {
        Reflect::set(
            &result,
            &"impact".into(),
            summarize_impact(impact, &version)?.as_ref(),
        )?;
    }
    if field(reason, "text")
        .dyn_ref::<JsString>()
        .is_some_and(|text| text.trim().length() > 0)
    {
        Reflect::set(&result, &"reason".into(), reason)?;
    }
    Ok(result.into())
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = structuredClone)]
    fn clone_plan(plan: &JsValue) -> JsValue;
}

/// Retain a copy of the last plan actually viewed in the same context.
#[wasm_bindgen]
pub struct ViewedDecisionPlans {
    scope: String,
    current: JsValue,
    previous: JsValue,
}

#[wasm_bindgen]
impl ViewedDecisionPlans {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            scope: String::new(),
            current: JsValue::UNDEFINED,
            previous: JsValue::UNDEFINED,
        }
    }

    pub fn view(&mut self, plan: &JsValue, scope: &str) -> JsValue {
        if self.scope != scope {
            self.scope = scope.into();
            self.current = JsValue::UNDEFINED;
            self.previous = JsValue::UNDEFINED;
        }
        if plan.is_truthy()
            && (!self.current.is_truthy()
                || field(&self.current, "baseVersion") != field(plan, "baseVersion"))
        {
            self.previous = std::mem::replace(&mut self.current, clone_plan(plan));
        }
        self.previous.clone()
    }
}
