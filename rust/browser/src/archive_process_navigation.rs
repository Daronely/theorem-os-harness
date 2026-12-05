use crate::archive_navigation::Selection;
use crate::archive_process::select_run;
use crate::archive_roadmap::{Model, build_model};
use serde_json::Value;
use wasm_bindgen::JsValue;
use web_sys::Element;

fn selected_roadmap(
    process: &Value,
    record: &Value,
    selected: &str,
    english: bool,
) -> Result<Option<Model>, JsValue> {
    process["runs"]
        .as_array()
        .and_then(|runs| select_run(record, runs, selected))
        .map(|(_, run)| build_model(run, record["campaign"]["runId"].as_str(), english))
        .transpose()
}

pub(crate) fn apply(
    selection: &mut Selection,
    target: &Element,
    process: &Value,
    record: &Value,
    english: bool,
) -> Result<(), JsValue> {
    if let Some(run) = target.get_attribute("data-process-run") {
        let view = if selection.view == "global" {
            "roadmap".to_owned()
        } else {
            std::mem::take(&mut selection.view)
        };
        *selection = Selection {
            run,
            view,
            ..Selection::default()
        };
    }
    if let Some(view) = target
        .get_attribute("data-process-view")
        .filter(|value| !value.is_empty())
    {
        selection.view = view;
    }
    if let Some(id) = target.get_attribute("data-process-node") {
        if selection.view == "global" {
            selection.view = "roadmap".to_owned();
        }
        if let Some(node) = selected_roadmap(process, record, &selection.run, english)?
            .and_then(|model| model.nodes.into_iter().find(|node| node.id == id))
        {
            selection.node = id;
            selection.task = node.task_id.unwrap_or_default();
            selection.step = node.step_id.unwrap_or_default();
            selection.code = "closed".to_owned();
        }
    }
    if let Some(task) = target.get_attribute("data-process-task") {
        selection.node = if task.is_empty() {
            "problem".to_owned()
        } else {
            format!("task:{task}")
        };
        selection.task = task;
        selection.step.clear();
        selection.code = "closed".to_owned();
    }
    if let Some(step) = target.get_attribute("data-process-step") {
        selection.step = step;
        selection.code = "closed".to_owned();
        let step = selection.step.as_str();
        if let Some(node) =
            selected_roadmap(process, record, &selection.run, english)?.and_then(|model| {
                model.nodes.into_iter().find(|node| {
                    node.step_id.as_deref() == Some(step)
                        || step
                            .strip_prefix("check:")
                            .is_some_and(|id| node.check_ids.iter().any(|check| check == id))
                        || step.strip_prefix("delivery:").is_some_and(|id| {
                            node.delivery_ids.iter().any(|delivery| delivery == id)
                        })
                })
            })
        {
            selection.node = node.id;
        }
    }
    if let Some(filter) = target.get_attribute("data-process-filter") {
        selection.filter = filter;
        selection.step.clear();
        selection.code = "closed".to_owned();
    }
    if let Some(code) = target.get_attribute("data-process-code") {
        selection.code = code;
    }
    Ok(())
}
