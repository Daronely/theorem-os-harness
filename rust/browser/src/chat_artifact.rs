use js_sys::{Array, Reflect};
use theoremos_lean_source::outline::headings;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{FocusOptions, HtmlElement};

fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

#[wasm_bindgen]
pub fn chat_artifact_task(run: &JsValue, task_id: &str) -> JsValue {
    if task_id.is_empty() {
        return JsValue::UNDEFINED;
    }
    let inspection = field(&field(run, "observation"), "inspection");
    field(&inspection, "tasks")
        .dyn_into::<Array>()
        .ok()
        .and_then(|tasks| tasks.iter().find(|task| field(task, "id") == task_id))
        .unwrap_or(JsValue::UNDEFINED)
}

#[wasm_bindgen]
pub fn chat_artifact_line(run: &JsValue, task_id: &str, source: &str) -> Option<usize> {
    let theorem = field(&chat_artifact_task(run, task_id), "theorem").as_string()?;
    let headings = headings(source);
    headings
        .iter()
        .find(|heading| heading.qualified_name == theorem)
        .or_else(|| headings.iter().find(|heading| heading.name == theorem))
        .map(|heading| heading.line)
}

const MESSAGE: &str = "[data-message-id]";

struct Origin {
    key: String,
    kind: String,
    top: f64,
    left: f64,
    anchor: Option<(String, f64)>,
    focus: Option<HtmlElement>,
}

#[wasm_bindgen]
pub struct ChatArtifactNavigation {
    thread: HtmlElement,
    origin: Option<Origin>,
}

#[wasm_bindgen]
impl ChatArtifactNavigation {
    #[wasm_bindgen(constructor)]
    pub fn new(thread: HtmlElement) -> Self {
        Self {
            thread,
            origin: None,
        }
    }

    pub fn clear(&mut self) {
        self.origin = None;
    }

    pub fn remember(&mut self, key: String, kind: String, message_id: Option<String>) {
        let focus = self
            .thread
            .owner_document()
            .and_then(|document| document.active_element())
            .and_then(|element| element.dyn_into::<HtmlElement>().ok())
            .filter(|element| self.thread.contains(Some(element.as_ref())));
        // Links inside an open artifact preserve the original return point.
        if self.thread.client_height() == 0
            || (self.origin.as_ref().is_some_and(|origin| origin.key == key)
                && focus.is_none()
                && message_id.as_deref().is_none_or(str::is_empty))
        {
            return;
        }
        let top = self.thread.get_bounding_client_rect().top();
        let messages = self.messages();
        let message = message_id
            .as_ref()
            .filter(|id| !id.is_empty())
            .and_then(|id| {
                messages
                    .iter()
                    .find(|node| node.get_attribute("data-message-id").as_ref() == Some(id))
                    .cloned()
            })
            .or_else(|| {
                focus
                    .as_ref()
                    .and_then(|node| node.closest(MESSAGE).ok().flatten())
            })
            .or_else(|| {
                messages
                    .into_iter()
                    .find(|node| node.get_bounding_client_rect().bottom() > top)
            });
        self.origin = Some(Origin {
            key,
            kind,
            top: scroll(&self.thread, "scrollTop"),
            left: scroll(&self.thread, "scrollLeft"),
            anchor: message.and_then(|node| {
                Some((
                    node.get_attribute("data-message-id")?,
                    node.get_bounding_client_rect().top() - top,
                ))
            }),
            focus,
        });
    }

    pub fn restore(&mut self, key: &str) -> bool {
        let Some(origin) = self.origin.take().filter(|origin| origin.key == key) else {
            return false;
        };
        let mut top = origin.top;
        let message = origin.anchor.and_then(|(id, offset)| {
            let message = self
                .messages()
                .into_iter()
                .find(|node| node.get_attribute("data-message-id").as_deref() == Some(&id))?;
            top = scroll(&self.thread, "scrollTop") + message.get_bounding_client_rect().top()
                - self.thread.get_bounding_client_rect().top()
                - offset;
            Some(message)
        });
        let _ = Reflect::set(self.thread.as_ref(), &"scrollTop".into(), &top.into());
        let _ = Reflect::set(
            self.thread.as_ref(),
            &"scrollLeft".into(),
            &origin.left.into(),
        );
        let focus = origin
            .focus
            .filter(|node| node.is_connected() && self.thread.contains(Some(node.as_ref())))
            .or_else(|| {
                let message = message?;
                let control = message
                    .query_selector(&format!("[data-research-artifact=\"{}\"]", origin.kind))
                    .ok()
                    .flatten();
                control.unwrap_or(message).dyn_into::<HtmlElement>().ok()
            });
        if let Some(focus) = focus {
            if !focus
                .matches("button,a,input,textarea,select,[tabindex]")
                .unwrap_or(false)
            {
                focus.set_tab_index(-1);
            }
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            let _ = focus.focus_with_options(&options);
        }
        true
    }
}

impl ChatArtifactNavigation {
    fn messages(&self) -> Vec<web_sys::Element> {
        let Ok(nodes) = self.thread.query_selector_all(MESSAGE) else {
            return Vec::new();
        };
        (0..nodes.length())
            .filter_map(|index| nodes.item(index)?.dyn_into().ok())
            .collect()
    }
}

fn scroll(thread: &HtmlElement, axis: &str) -> f64 {
    field(thread.as_ref(), axis).as_f64().unwrap_or_default()
}
