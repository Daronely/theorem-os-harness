use crate::{browser::Listener, markup_text::text};
use js_sys::{Function, Promise, Reflect};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{AbortController, Document, Element, HtmlElement, Window};

const POLL_INTERVAL_MS: i32 = 30_000;
const CATEGORIES: [&str; 3] = ["decision", "reply", "progress"];

pub(crate) struct CollaborationMessageSummary {
    _listeners: [Listener; 2],
    _state: Rc<State>,
}

struct State {
    document: Document,
    window: Window,
    request: Function,
    view: View,
    timer: Cell<Option<i32>>,
    tick: Closure<dyn FnMut()>,
    skipped: Cell<bool>,
    pending: RefCell<Option<AbortController>>,
}

struct View {
    english: bool,
    error: HtmlElement,
    retry: HtmlElement,
    loading: HtmlElement,
    categories: HtmlElement,
    counts: [HtmlElement; 3],
    all: HtmlElement,
}

impl CollaborationMessageSummary {
    pub(crate) fn mount(root: Element, english: bool, request: Function) -> Result<Self, JsValue> {
        let document = root.owner_document().ok_or("Missing browser document")?;
        let window = document.default_view().ok_or("Missing browser window")?;
        let view = View::mount(&root, english)?;
        let state = Rc::new_cyclic(|this: &Weak<State>| {
            let this = this.clone();
            State {
                document: document.clone(),
                window,
                request,
                view,
                timer: Cell::new(None),
                tick: Closure::new(move || {
                    if let Some(state) = this.upgrade() {
                        state.timer.take();
                        if state.document.hidden() {
                            state.skipped.set(true);
                        } else {
                            state.read();
                        }
                    }
                }),
                skipped: Cell::new(false),
                pending: RefCell::new(None),
            }
        });
        let visibility = Listener::new(document.into(), "visibilitychange", {
            let state = Rc::downgrade(&state);
            move |_| {
                if let Some(state) = state.upgrade()
                    && !state.document.hidden()
                    && state.skipped.get()
                {
                    state.read();
                }
            }
        })?;
        let retry = Listener::new(state.view.retry.clone().into(), "click", {
            let state = Rc::downgrade(&state);
            move |_| {
                if let Some(state) = state.upgrade() {
                    state.view.show_counts(false);
                    state.read();
                }
            }
        })?;
        state.read();
        Ok(Self {
            _listeners: [visibility, retry],
            _state: state,
        })
    }
}

impl State {
    fn clear_timer(&self) {
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }

    fn schedule(&self) {
        if self.document.hidden() {
            self.skipped.set(true);
        } else {
            self.timer.set(
                self.window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        self.tick.as_ref().unchecked_ref(),
                        POLL_INTERVAL_MS,
                    )
                    .ok(),
            );
        }
    }

    fn read(self: &Rc<Self>) {
        let Ok(controller) = AbortController::new() else {
            return;
        };
        self.clear_timer();
        self.skipped.set(false);
        let signal = controller.signal();
        let previous = self.pending.replace(Some(controller));
        if let Some(previous) = previous {
            previous.abort();
        }
        let state = Rc::downgrade(self);
        let request = self.request.clone();
        spawn_local(async move {
            if signal.aborted() {
                return;
            }
            let result = match request.call2(
                &JsValue::UNDEFINED,
                &"/api/research/collaboration/inbox".into(),
                signal.as_ref(),
            ) {
                Ok(promise) => JsFuture::from(Promise::resolve(&promise)).await,
                Err(error) => Err(error),
            };
            if signal.aborted() {
                return;
            }
            let Some(state) = state.upgrade() else { return };
            state.pending.take();
            state.view.loading.set_hidden(true);
            match result {
                Ok(data) => state.view.update(&data),
                Err(error) => {
                    let fallback = text(
                        state.view.english,
                        "请求失败，请重试。",
                        "Request failed. Please retry.",
                    );
                    state
                        .view
                        .show_error(error.as_string().as_deref().unwrap_or(fallback));
                }
            }
            state.schedule();
        });
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.clear_timer();
        if let Some(pending) = self.pending.get_mut().take() {
            pending.abort();
        }
    }
}

impl View {
    fn mount(root: &Element, english: bool) -> Result<Self, JsValue> {
        let decision = text(english, "待决定", "Decisions");
        let reply = text(english, "待回复", "Replies");
        let progress = text(english, "未读进展", "Unread progress");
        let loading = text(
            english,
            "正在读取待办与消息…",
            "Loading decisions and messages…",
        );
        let retry = text(english, "重新读取消息", "Reload messages");
        let links = CATEGORIES
            .into_iter()
            .zip([decision, reply, progress])
            .map(|(category, label)| {
                format!(
                    r#"<a href="workspace.html?tab=inbox&amp;inbox={category}#collaboration-inbox"><strong data-summary-count="{category}"></strong><span>{label}</span></a>"#
                )
            })
            .collect::<String>();
        root.set_class_name("collaboration-message-summary");
        root.set_attribute("data-inbox-summary", "")?;
        root.set_inner_html(&format!(
            r#"<p class="research-error" role="alert" hidden></p>
<button class="text-button" type="button" hidden>{retry}</button>
<p role="status">{loading}</p>
<div data-summary-categories hidden>{links}</div>
<a class="research-inline-link" href="workspace.html?tab=inbox&amp;inbox=unread#collaboration-inbox" hidden></a>"#
        ));
        let select = |selector: &str| -> Result<HtmlElement, JsValue> {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))?
                .dyn_into()
                .map_err(Into::into)
        };
        Ok(Self {
            english,
            error: select("[role=alert]")?,
            retry: select("button")?,
            loading: select("[role=status]")?,
            categories: select("[data-summary-categories]")?,
            counts: [
                select("[data-summary-count=decision]")?,
                select("[data-summary-count=reply]")?,
                select("[data-summary-count=progress]")?,
            ],
            all: select(".research-inline-link")?,
        })
    }

    fn show_error(&self, message: &str) {
        self.error.set_text_content(Some(message));
        self.error.set_hidden(message.is_empty());
        self.retry.set_hidden(message.is_empty());
    }

    fn show_counts(&self, show: bool) {
        self.categories.set_hidden(!show);
        self.all.set_hidden(!show);
    }

    fn update(&self, data: &JsValue) {
        let counts = Reflect::get(data, &"counts".into()).unwrap_or(JsValue::UNDEFINED);
        for (category, element) in CATEGORIES.into_iter().zip(&self.counts) {
            let count = number(&counts, category).map(|count| count.to_string());
            element.set_text_content(count.as_deref());
        }
        let unread = number(data, "unread").unwrap_or_default();
        let all = if self.english {
            format!("All messages · {unread} unread")
        } else {
            format!("查看全部消息 · {unread} 条未读")
        };
        self.all.set_text_content(Some(&all));
        self.show_error("");
        self.show_counts(true);
    }
}

fn number(data: &JsValue, key: &str) -> Option<f64> {
    Reflect::get(data, &key.into()).ok()?.as_f64()
}
