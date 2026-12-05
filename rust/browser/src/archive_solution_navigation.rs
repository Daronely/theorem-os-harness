use crate::archive_navigation::Selection;
use js_sys::{Array, Object, Reflect};
use wasm_bindgen::{JsCast, JsValue};

pub(crate) enum Destination {
    Process {
        selection: Selection,
        location: JsValue,
    },
    Source {
        name: String,
        location: JsValue,
    },
}

pub(crate) fn destination(
    detail: &JsValue,
    record: &JsValue,
    process: &JsValue,
) -> Option<Destination> {
    let record_id = text(record, "id")?;
    let name = text(detail, "sourceName").filter(|name| !name.is_empty());
    let digest = text(detail, "sourceDigest").filter(|digest| !digest.is_empty());
    let node = text(detail, "node");
    let step = text(detail, "step");
    let line = field(detail, "sourceLine").and_then(|line| line.as_f64());
    let end_line = match field(detail, "sourceEndLine") {
        Some(end) if !end.is_null() && !end.is_undefined() => end.as_f64(),
        _ => line,
    };

    let location = |selection: Option<&Selection>| {
        let (Some(name), Some(digest), Some(line), Some(end_line)) =
            (name.as_deref(), digest.as_deref(), line, end_line)
        else {
            return JsValue::UNDEFINED;
        };
        let object = Object::new();
        let set = |key: &str, value: JsValue| {
            let _ = Reflect::set(&object, &key.into(), &value);
        };
        set("recordId", record_id.as_str().into());
        set("name", name.into());
        set("sha256", digest.into());
        set("line", line.into());
        set("endLine", end_line.into());
        if let Some(selection) = selection {
            set("tab", "process".into());
            set("run", selection.run.as_str().into());
            set("step", selection.step.as_str().into());
        } else {
            set("tab", "source".into());
        }
        object.into()
    };

    let run_and_check = array(process, "runs").and_then(|runs| {
        if let Some(run) = text(detail, "run").and_then(|id| {
            runs.iter()
                .find(|run| text(run, "runId").as_deref() == Some(id.as_str()))
        }) {
            let check = step
                .as_deref()
                .and_then(|step| step.strip_prefix("check:"))
                .and_then(|id| find_check(&run, "id", id));
            return Some((run, check));
        }
        // Resolve a digest across runs only when the requested run was not found.
        let digest = digest.as_deref()?;
        runs.iter().find_map(|run| {
            let check = find_check(&run, "sourceDigest", digest)?;
            Some((run, Some(check)))
        })
    });
    if let Some((run, check)) = run_and_check
        && (node.as_ref().is_some_and(|node| !node.is_empty()) || check.is_some())
    {
        let code = match text(detail, "code").as_deref() {
            Some("source") => "source",
            _ if check.is_some() && digest.is_some() => "source",
            _ => "closed",
        };
        let selection = Selection {
            view: "roadmap".into(),
            run: text(&run, "runId")?,
            node: node
                .or_else(|| check.as_ref().map(check_node))
                .unwrap_or_default(),
            step: step.unwrap_or_else(|| {
                check
                    .as_ref()
                    .and_then(|check| text(check, "id"))
                    .map(|id| format!("check:{id}"))
                    .unwrap_or_default()
            }),
            code: code.into(),
            ..Selection::default()
        };
        return Some(Destination::Process {
            location: location(Some(&selection)),
            selection,
        });
    }

    let source_name = name.as_deref()?;
    array(record, "sources")?
        .iter()
        .any(|source| {
            text(&source, "name").as_deref() == Some(source_name)
                && digest
                    .as_deref()
                    .is_none_or(|digest| text(&source, "sha256").as_deref() == Some(digest))
        })
        .then(|| Destination::Source {
            name: source_name.to_owned(),
            location: location(None),
        })
}

fn field(object: &JsValue, key: &str) -> Option<JsValue> {
    Reflect::get(object, &key.into()).ok()
}

fn text(object: &JsValue, key: &str) -> Option<String> {
    field(object, key)?.as_string()
}

fn array(object: &JsValue, key: &str) -> Option<Array> {
    field(object, key)?.dyn_into().ok()
}

fn find_check(run: &JsValue, key: &str, value: &str) -> Option<JsValue> {
    array(run, "checks")?
        .iter()
        .find(|check| text(check, key).as_deref() == Some(value))
}

fn check_node(check: &JsValue) -> String {
    if text(check, "scope").as_deref() == Some("original") {
        "original".into()
    } else if let Some(task) = text(check, "taskId").filter(|task| !task.is_empty()) {
        format!("task:{task}")
    } else {
        "problem".into()
    }
}
