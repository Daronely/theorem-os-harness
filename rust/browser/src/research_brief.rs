mod display;
mod fonts;
mod markdown;
mod model;
mod offline;

use crate::{
    archive_export::download_archive_text, browser::Listener, markup_text::text as translate,
};
use display::{Labels, markup, project};
use js_sys::{Array, Function, JSON};
use model::Brief;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Element, Event, FocusOptions, HtmlButtonElement, HtmlDetailsElement, HtmlElement, Window,
};

struct View {
    root: Element,
    window: Window,
    labels: Labels,
    mount: Function,
    load_math: Function,
    brief: RefCell<Option<Brief>>,
    markup: RefCell<String>,
    rich: RefCell<Vec<Element>>,
    bookmark: RefCell<Option<Element>>,
    downloading: Cell<bool>,
    error: RefCell<String>,
}

#[wasm_bindgen]
pub struct ResearchBriefView {
    _click: Listener,
    view: Rc<View>,
}

#[wasm_bindgen]
impl ResearchBriefView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        format: Function,
        mount: Function,
        load_math: Function,
    ) -> Result<Self, JsValue> {
        let window = root
            .owner_document()
            .and_then(|document| document.default_view())
            .ok_or("Missing brief window")?;
        let view = Rc::new(View {
            root: root.clone(),
            window,
            labels: Labels { english, format },
            mount,
            load_math,
            brief: RefCell::new(None),
            markup: RefCell::new(String::new()),
            rich: RefCell::new(Vec::new()),
            bookmark: RefCell::new(None),
            downloading: Cell::new(false),
            error: RefCell::new(String::new()),
        });
        let weak = Rc::downgrade(&view);
        let click = Listener::new(root.into(), "click", move |event| {
            if let Some(view) = weak.upgrade()
                && let Err(error) = action(&view, &event)
            {
                view.fail(&error);
            }
        })?;
        Ok(Self {
            _click: click,
            view,
        })
    }

    pub fn update(&self, data: &JsValue) -> Result<(), JsValue> {
        let brief: Brief = serde_json::from_str(&String::from(JSON::stringify(data)?))
            .map_err(|error| JsValue::from_str(&format!("Invalid research brief: {error}")))?;
        let view = &self.view;
        let base = view.window.location().href()?;
        let next = markup(&brief, &view.labels, &base)?;
        let generated = view
            .labels
            .display("date", &brief.generated_at.as_str().into())?;
        if *view.markup.borrow() == next {
            view.brief.replace(Some(brief));
            return view.set_generated(&generated);
        }
        let same_run = view
            .brief
            .borrow()
            .as_ref()
            .is_some_and(|saved| saved.selected_run_id == brief.selected_run_id);
        let mut opened = HashSet::new();
        if same_run {
            let details = view
                .root
                .query_selector_all("details[open][data-brief-details]")?;
            for index in 0..details.length() {
                if let Some(key) = details
                    .get(index)
                    .and_then(|node| node.dyn_into::<Element>().ok())
                    .and_then(|node| node.get_attribute("data-brief-details"))
                {
                    opened.insert(key);
                }
            }
        }
        let selected_project = project(&brief, &base)?;
        let previous_project = match view.brief.borrow().as_ref().filter(|_| same_run) {
            Some(previous) => project(previous, &base)?,
            None => None,
        };
        let keep_bookmark = same_run && previous_project == selected_project;
        let focused_bookmark = if keep_bookmark {
            view.root
                .owner_document()
                .and_then(|doc| doc.active_element())
                .filter(|active| {
                    view.bookmark
                        .borrow()
                        .as_ref()
                        .is_some_and(|bookmark| bookmark.contains(Some(active)))
                })
        } else {
            None
        };
        view.clear_rich()?;
        if !keep_bookmark {
            view.clear_bookmark()?;
        }
        view.root.set_inner_html(&next);
        view.set_generated(&generated)?;

        let details = view.root.query_selector_all("[data-brief-details]")?;
        for index in 0..details.length() {
            if let Some(detail) = details
                .get(index)
                .and_then(|node| node.dyn_into::<HtmlDetailsElement>().ok())
                && detail
                    .get_attribute("data-brief-details")
                    .is_some_and(|key| opened.contains(&key))
            {
                detail.set_open(true);
            }
        }

        let rich = view.root.query_selector_all("[data-brief-rich]")?;
        for index in 0..rich.length() {
            if let Some(node) = rich
                .get(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                let kind = node.get_attribute("data-brief-rich").unwrap_or_default();
                let value = JsValue::from_str(&node.text_content().unwrap_or_default());
                node.set_text_content(None);
                view.mount(&node, &kind, &value)?;
                view.rich.borrow_mut().push(node);
            }
        }
        let bookmark = view
            .root
            .query_selector("[data-brief-bookmark]")?
            .ok_or("Missing brief bookmark slot")?;
        let saved_bookmark = view.bookmark.borrow().as_ref().cloned();
        if let Some(saved) = saved_bookmark {
            bookmark.replace_with_with_node_1(&saved)?;
            if let Some(active) =
                focused_bookmark.and_then(|node| node.dyn_into::<HtmlElement>().ok())
            {
                let options = FocusOptions::new();
                options.set_prevent_scroll(true);
                let _ = active.focus_with_options(&options);
            }
        } else {
            let run = Array::of2(
                &brief.selected_run_id.as_str().into(),
                &selected_project.into(),
            );
            view.mount(&bookmark, "bookmark", &run.into())?;
            view.bookmark.replace(Some(bookmark));
        }
        view.brief.replace(Some(brief));
        view.markup.replace(next);
        view.update_export_state()
    }
}

impl Drop for ResearchBriefView {
    fn drop(&mut self) {
        let _ = self.view.clear_rich();
        let _ = self.view.clear_bookmark();
        self.view.root.set_text_content(None);
    }
}

impl View {
    fn mount(&self, node: &Element, kind: &str, value: &JsValue) -> Result<(), JsValue> {
        self.mount
            .call3(&JsValue::UNDEFINED, node, &kind.into(), value)?;
        Ok(())
    }

    fn clear_rich(&self) -> Result<(), JsValue> {
        for node in self.rich.take() {
            self.mount(&node, "clear", &JsValue::UNDEFINED)?;
        }
        Ok(())
    }

    fn clear_bookmark(&self) -> Result<(), JsValue> {
        if let Some(bookmark) = self.bookmark.take() {
            self.mount(&bookmark, "clear", &JsValue::UNDEFINED)?;
        }
        Ok(())
    }

    fn set_generated(&self, generated: &str) -> Result<(), JsValue> {
        if let Some(node) = self.root.query_selector("[data-brief-generated]")?
            && node.text_content().as_deref() != Some(generated)
        {
            node.set_text_content(Some(generated));
        }
        Ok(())
    }

    fn fail(&self, value: &JsValue) {
        let message = value
            .as_string()
            .or_else(|| {
                value
                    .dyn_ref::<js_sys::Error>()
                    .map(|error| String::from(error.message()))
            })
            .unwrap_or_else(|| {
                translate(
                    self.labels.english,
                    "导出未完成，请重试。",
                    "The export did not finish. Please retry.",
                )
                .into()
            });
        self.error.replace(message);
        let _ = self.update_export_state();
    }

    fn update_export_state(&self) -> Result<(), JsValue> {
        if let Some(button) = self.root.query_selector("[data-brief-action=html]")? {
            let button = button.unchecked_into::<HtmlButtonElement>();
            let busy = self.downloading.get();
            let message = if busy {
                translate(self.labels.english, "正在导出…", "Exporting…")
            } else {
                "HTML"
            };
            button.set_disabled(busy);
            button.set_text_content(Some(message));
        }
        if let Some(alert) = self.root.query_selector("[data-brief-error]")? {
            let error = self.error.borrow();
            alert.set_text_content(Some(&error));
            alert
                .unchecked_into::<HtmlElement>()
                .set_hidden(error.is_empty());
        }
        Ok(())
    }
}

fn action(view: &Rc<View>, event: &Event) -> Result<(), JsValue> {
    let Some(target) = event
        .target()
        .and_then(|target| target.dyn_into::<Element>().ok())
    else {
        return Ok(());
    };
    let Some(command) = target
        .closest("[data-brief-action]")?
        .and_then(|node| node.get_attribute("data-brief-action"))
    else {
        return Ok(());
    };
    let brief = view.brief.borrow();
    let Some(brief) = brief.as_ref() else {
        return Ok(());
    };
    match command.as_str() {
        "markdown" => {
            let origin = view.window.location().origin()?;
            download_archive_text(
                &format!("theoremos-brief-{}.md", brief.selected_run_id),
                &markdown::markdown(brief, &view.labels, &origin)?,
                "text/markdown;charset=utf-8",
            )?;
        }
        "html" if !view.downloading.get() => {
            view.error.borrow_mut().clear();
            let export = offline::Export::capture(
                &view.root,
                &view.window,
                &brief.title,
                &brief.selected_run_id,
                view.labels.english,
            )?;
            let load_math = view.load_math.clone();
            view.downloading.set(true);
            view.update_export_state()?;
            let weak = Rc::downgrade(view);
            spawn_local(async move {
                let result = export.download(load_math).await;
                if let Some(view) = weak.upgrade() {
                    view.downloading.set(false);
                    if let Err(error) = result {
                        view.fail(&error);
                    } else {
                        let _ = view.update_export_state();
                    }
                }
            });
        }
        "print" => view.window.print()?,
        _ => {}
    }
    Ok(())
}

fn nonempty(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}
