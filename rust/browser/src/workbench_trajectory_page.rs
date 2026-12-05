use js_sys::{Array, Map, Object, Reflect};
use serde::Deserialize;
use std::sync::OnceLock;
use wasm_bindgen::{JsCast, prelude::*};

#[derive(Deserialize)]
struct Settings {
    limits: Limits,
}

#[derive(Deserialize)]
struct Limits {
    events: u32,
    versions: u32,
    plans: u32,
    deliveries: u32,
    guidance: u32,
    edits: u32,
}

fn limits() -> &'static Limits {
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    &SETTINGS
        .get_or_init(|| {
            serde_json::from_str(include_str!("../../web/trajectory.json"))
                .expect("the packaged trajectory limits are valid")
        })
        .limits
}

pub(super) fn field(object: &JsValue, name: &str) -> Result<JsValue, JsValue> {
    Reflect::get(object, &JsValue::from_str(name))
}

pub(super) fn set(object: &JsValue, name: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(object, &JsValue::from_str(name), value).map(|_| ())
}

/// Merge into the browser's existing arrays and maps without copying retained records through JSON.
#[wasm_bindgen]
pub fn workbench_trajectory_merge(current: JsValue, page: &JsValue) -> Result<JsValue, JsValue> {
    let limits = limits();
    let instance = field(page, "instance")?;
    let fresh = instance != field(&current, "instance")?;
    let data: JsValue = if fresh { Object::new().into() } else { current };
    let events: Array = if fresh {
        Array::new()
    } else {
        field(&data, "events")?.unchecked_into()
    };
    let last = if events.length() > 0 {
        field(&events.get(events.length() - 1), "sequence")?
            .as_f64()
            .unwrap_or_default()
    } else {
        0.0
    };
    let incoming: Array = field(page, "events")?.unchecked_into();
    for event in incoming.iter() {
        if field(&event, "sequence")?
            .as_f64()
            .is_some_and(|sequence| sequence > last)
        {
            events.push(&event);
        }
    }
    if events.length() > limits.events {
        events.splice_many(0, events.length() - limits.events, &[]);
    }

    for (name, key_name, limit) in [
        ("versions", "key", limits.versions),
        ("plans", "observation", limits.plans),
        ("deliveries", "id", limits.deliveries),
        ("guidance", "id", limits.guidance),
        ("edits", "id", limits.edits),
    ] {
        let records: Map = if fresh {
            Map::new()
        } else {
            field(&data, name)?.unchecked_into()
        };
        let items: Array = field(page, name)?.unchecked_into();
        let keep_opening_plan = name == "plans";
        for item in items.iter() {
            let key = field(&item, key_name)?;
            if !keep_opening_plan {
                records.delete(&key);
            }
            records.set(&key, &item);
        }
        let excess = records.size().saturating_sub(limit) as usize;
        if excess > 0 {
            // The opening plan gives later revisions their context.
            for key in records
                .keys()
                .into_iter()
                .skip(usize::from(keep_opening_plan))
                .take(excess)
            {
                records.delete(&key?);
            }
        }
        if fresh {
            set(&data, name, &records)?;
        }
    }

    if fresh {
        set(&data, "events", &events)?;
    }
    let context = field(page, "context")?;
    if !context.is_undefined() {
        set(&data, "context", &context)?;
    } else if fresh {
        let empty = Object::new();
        set(&empty, "workers", &Array::new())?;
        set(&empty, "targets", &Array::new())?;
        set(&data, "context", &empty)?;
    }
    set(&data, "instance", &instance)?;
    for name in ["revision", "cursor", "dropped"] {
        set(&data, name, &field(page, name)?)?;
    }
    Ok(data)
}
