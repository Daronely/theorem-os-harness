use super::{Questions, ThreadRef, field, string};
use crate::{
    archive_chrome::lucide_icon, browser::Listener, browser_prose::Prose,
    workbench_messages::translate, workbench_trajectory_markup::workbench_trajectory_answer_markup,
};
use js_sys::{Function, Number};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, FocusOptions, HtmlButtonElement, HtmlElement, HtmlFormElement, HtmlInputElement,
    HtmlTextAreaElement, KeyboardEvent,
};

struct Panel {
    questions: Rc<Questions>,
    run: RefCell<JsValue>,
    reference: JsValue,
    provider: String,
    key_source: RefCell<Option<String>>,
    thread: ThreadRef,
    ask: Function,
    key_for: Function,
    prose: Rc<Prose>,
    cost: Element,
    turns: HtmlElement,
    pending: HtmlElement,
    pending_question: Element,
    error: HtmlElement,
    form: HtmlFormElement,
    label: Element,
    question: HtmlTextAreaElement,
    key_row: HtmlElement,
    key_label: Element,
    key: HtmlInputElement,
    footer: Element,
    foot_row: Element,
    submit: HtmlButtonElement,
    rendered: Cell<usize>,
    busy: Cell<Option<bool>>,
    english: bool,
}

impl Panel {
    fn text(&self, key: &str, args: &[&str]) -> String {
        translate(self.english, key, args)
    }

    fn show_key(&self, config: &JsValue) -> Result<(), JsValue> {
        let source = string(config, "source")?;
        if self.key_source.borrow().as_deref() != Some(&source) {
            if source == "none" {
                self.key
                    .set_value(&self.questions.provider_key(&self.provider));
            } else {
                self.key.set_value("");
            }
            self.key_source.replace(Some(source.clone()));
        }
        if source == "none" && self.key_row.parent_node().is_none() {
            self.form
                .insert_before(&self.key_row, Some(&self.foot_row))?;
        } else if source != "none" {
            self.key_row.remove();
        }
        let ending = string(config, "ending")?;
        let note = match source.as_str() {
            "saved" => self.text("使用这个账号保存的 Key（末四位 {0}）", &[&ending]),
            "server" => self.text("使用服务器保存的 Key", &[]),
            "remembered" => self.text("使用这个标签页记住的 Key", &[]),
            _ => self.text("Ctrl / ⌘ + Enter 发送", &[]),
        };
        self.footer.set_text_content(Some(&note));
        Ok(())
    }

    fn draw(&self) -> Result<(), JsValue> {
        let thread = self.thread.borrow();
        let doc = self
            .form
            .owner_document()
            .ok_or("Missing question document")?;
        if thread.turns.len() > self.rendered.get() {
            for turn in &thread.turns[self.rendered.get()..] {
                let row = doc.create_element("li")?;
                row.set_class_name("trajectory-ask-turn");
                let question = doc.create_element("p")?;
                question.set_class_name("trajectory-ask-question");
                question.set_text_content(Some(&turn.question));
                row.append_child(&question)?;
                let answer = doc.create_element("div")?;
                answer.set_class_name("trajectory-ask-answer");
                answer.set_inner_html(&workbench_trajectory_answer_markup(&turn.answer.answer));
                row.append_child(&answer)?;
                let note = doc.create_element("p")?;
                note.set_class_name("trajectory-note");
                let mut details = Vec::new();
                if turn.answer.truncated {
                    details.push(self.text("回答过长，只显示前一部分", &[]));
                }
                if let Some(tokens) = turn.answer.usage.as_ref().and_then(|usage| {
                    usage
                        .total_tokens
                        .or_else(|| Some(usage.input_tokens? + usage.output_tokens?))
                }) {
                    details.push(self.text("约 {0} Token", &[&token_label(tokens, self.english)]));
                }
                details.push(self.text("这是解释，没有经过 Lean 检查", &[]));
                note.set_text_content(Some(&details.join(" · ")));
                row.append_child(&note)?;
                if self.pending.parent_node().is_some() {
                    self.turns.insert_before(&row, Some(&self.pending))?;
                } else {
                    self.turns.append_child(&row)?;
                }
                let _ = self.prose.typeset(&answer)?;
            }
            self.rendered.set(thread.turns.len());
        }
        let pending = thread.pending.as_ref();
        self.turns
            .set_hidden(thread.turns.is_empty() && pending.is_none());
        if pending.is_some() && self.pending.parent_node().is_none() {
            self.turns.append_child(&self.pending)?;
        } else if pending.is_none() {
            self.pending.remove();
        }
        self.pending_question
            .set_text_content(pending.map(|pending| pending.question.as_str()));
        if let Some(error) = &thread.error {
            self.error.set_text_content(Some(error));
            if self.error.parent_node().is_none()
                && let Some(root) = self.form.parent_node()
            {
                root.insert_before(&self.error, Some(&self.form))?;
            }
        } else {
            self.error.remove();
        }
        self.label.set_text_content(Some(&self.text(
            if thread.turns.is_empty() {
                "问题"
            } else {
                "继续问"
            },
            &[],
        )));
        if self.question.value() != thread.draft {
            self.question.set_value(&thread.draft);
        }
        let busy = pending.is_some();
        self.question.set_read_only(busy);
        if self.busy.replace(Some(busy)) != Some(busy) {
            self.submit.set_class_name(if busy {
                "button"
            } else {
                "button button-primary"
            });
            self.submit.set_text_content(None);
            if let Some(icon) = lucide_icon(&doc, if busy { "square" } else { "send" })? {
                self.submit.append_child(&icon)?;
            }
            self.submit.append_child(
                &doc.create_text_node(&self.text(if busy { "停止" } else { "提问" }, &[])),
            )?;
        }
        Ok(())
    }

    fn submit(&self) -> Result<(), JsValue> {
        let run = self.run.borrow();
        let key = self.key_for.call1(&JsValue::UNDEFINED, &run)?;
        self.show_key(&key)?;
        if self.questions.submit(
            &run,
            &self.reference,
            string(&key, "source")? == "none",
            &self.ask,
        )? {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            self.key.focus_with_options(&options)?;
        }
        Ok(())
    }
}

fn token_label(tokens: f64, english: bool) -> String {
    let fixed = |value, precision| {
        Number::from(value)
            .to_fixed(precision)
            .map(String::from)
            .unwrap_or_default()
    };
    if english && tokens >= 1e6 {
        format!(
            "{}M",
            fixed(
                tokens / 1e6,
                if tokens >= 1e8 {
                    0
                } else if tokens >= 1e7 {
                    1
                } else {
                    2
                }
            )
        )
    } else if english && tokens >= 1e3 {
        format!("{}K", (tokens / 1e3).round())
    } else if tokens >= 1e8 {
        format!("{} 亿", fixed(tokens / 1e8, 1))
    } else if tokens >= 1e6 {
        format!("{} 万", (tokens / 1e4).round())
    } else if tokens >= 1e4 {
        format!("{} 万", fixed(tokens / 1e4, 1).trim_end_matches(".0"))
    } else {
        tokens.to_string()
    }
}

#[wasm_bindgen]
pub struct TrajectoryQuestionPanel {
    panel: Rc<Panel>,
    _listeners: Vec<Listener>,
}

impl TrajectoryQuestionPanel {
    pub(super) fn mount(
        questions: Rc<Questions>,
        root: Element,
        settings: &JsValue,
        ask: Function,
        key_for: Function,
    ) -> Result<Self, JsValue> {
        let run = field(settings, "run")?;
        let reference = field(settings, "reference")?;
        let focus = string(settings, "focus")?;
        let id = string(settings, "id")?;
        let english = field(settings, "english")?.as_bool().unwrap_or_default();
        let question_limit = field(settings, "questionLimit")?.as_f64().unwrap_or(2000.0) as i32;
        let provider = string(&run, "providerId")?;
        let thread = questions.thread(&string(&run, "id")?, &reference)?;
        let doc = root.owner_document().ok_or("Missing question document")?;
        let window = doc.default_view().ok_or("Missing question window")?;
        root.set_inner_html(r#"
<p class="trajectory-ask-cost"><span></span></p>
<ol class="trajectory-ask-thread" hidden>
  <li class="trajectory-ask-turn" data-ask-pending>
    <p class="trajectory-ask-question"></p>
    <p class="trajectory-loading" role="status"><span class="spinner" aria-hidden="true"></span><span></span></p>
  </li>
</ol>
<p class="trajectory-error" role="alert"></p>
<form class="trajectory-ask-form">
  <label class="sr-only"></label>
  <textarea data-ask-question rows="3"></textarea>
  <label class="trajectory-ask-key">
    <span></span>
    <input type="password" data-ask-key autocomplete="off" spellcheck="false">
  </label>
  <div class="trajectory-ask-footer"><span class="trajectory-note"></span><button type="submit" data-ask-submit></button></div>
</form>"#);
        let query = |selector: &str| {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        let cost = query(".trajectory-ask-cost > span")?;
        if let Some(icon) = lucide_icon(&doc, "circle-help")?
            && let Some(row) = cost.parent_element()
        {
            row.insert_before(&icon, Some(&cost))?;
        }
        let panel = Rc::new(Panel {
            questions,
            run: RefCell::new(run),
            reference,
            provider,
            key_source: RefCell::new(None),
            thread,
            ask,
            key_for,
            prose: Prose::workbench(window, doc)?,
            cost,
            turns: query(".trajectory-ask-thread")?.unchecked_into(),
            pending: query("[data-ask-pending]")?.unchecked_into(),
            pending_question: query(".trajectory-ask-question")?,
            error: query(".trajectory-error")?.unchecked_into(),
            form: query("form")?.unchecked_into(),
            label: query("label.sr-only")?,
            question: query("[data-ask-question]")?.unchecked_into(),
            key_row: query(".trajectory-ask-key")?.unchecked_into(),
            key_label: query(".trajectory-ask-key > span")?,
            key: query("[data-ask-key]")?.unchecked_into(),
            footer: query(".trajectory-ask-footer > span")?,
            foot_row: query(".trajectory-ask-footer")?,
            submit: query("[data-ask-submit]")?.unchecked_into(),
            rendered: Cell::default(),
            busy: Cell::default(),
            english,
        });
        panel.question.set_id(&id);
        panel.question.set_max_length(question_limit);
        panel
            .question
            .set_placeholder(&panel.text("继续问，例如：换成哪个引理？", &[]));
        panel.label.set_attribute("for", &id)?;
        for (element, suffix) in [
            (panel.question.unchecked_ref::<Element>(), "question"),
            (panel.key.unchecked_ref(), "key"),
            (panel.submit.unchecked_ref(), "submit"),
        ] {
            element.set_attribute("data-focus-key", &format!("{focus}-ask-{suffix}"))?;
        }
        panel
            .key_label
            .set_text_content(Some(&panel.text("API Key（只用于这些问题，不保存）", &[])));
        query(".trajectory-loading > span:last-child")?
            .set_text_content(Some(&panel.text("正在回答…", &[])));
        let weak = Rc::downgrade(&panel);
        panel.thread.borrow_mut().redraw = Some(Rc::new(move || {
            if let Some(panel) = weak.upgrade()
                && let Err(error) = panel.draw()
            {
                web_sys::console::error_1(&error);
            }
        }));
        let mut listeners = Vec::new();
        let weak = Rc::downgrade(&panel);
        listeners.push(Listener::new(
            panel.question.clone().into(),
            "input",
            move |_| {
                if let Some(panel) = weak.upgrade() {
                    let mut thread = panel.thread.borrow_mut();
                    if thread.pending.is_none() {
                        thread.draft = panel.question.value();
                    }
                }
            },
        )?);
        let weak = Rc::downgrade(&panel);
        listeners.push(Listener::new(
            panel.key.clone().into(),
            "input",
            move |_| {
                if let Some(panel) = weak.upgrade() {
                    panel
                        .questions
                        .set_provider_key(panel.provider.clone(), &panel.key.value());
                }
            },
        )?);
        let weak = Rc::downgrade(&panel);
        listeners.push(Listener::new(
            panel.question.clone().into(),
            "keydown",
            move |event| {
                let key = event.unchecked_ref::<KeyboardEvent>();
                if key.key() == "Enter"
                    && (key.meta_key() || key.ctrl_key())
                    && !key.is_composing()
                    && let Some(panel) = weak.upgrade()
                {
                    key.prevent_default();
                    let _ = panel.form.request_submit();
                }
            },
        )?);
        let weak = Rc::downgrade(&panel);
        listeners.push(Listener::new(
            panel.form.clone().into(),
            "submit",
            move |event| {
                event.prevent_default();
                if let Some(panel) = weak.upgrade()
                    && let Err(error) = panel.submit()
                {
                    web_sys::console::error_1(&error);
                }
            },
        )?);
        Ok(Self {
            panel,
            _listeners: listeners,
        })
    }
}

#[wasm_bindgen]
impl TrajectoryQuestionPanel {
    pub fn update(&self, run: JsValue, key: &JsValue) -> Result<(), JsValue> {
        let model = string(&run, "model")?;
        self.panel.cost.set_text_content(Some(&self.panel.text(
            "每个问题会用这次运行的模型（{0}）调用一次模型服务，按服务商计费，不计入运行预算；回答只作解释，不会改动运行。",
            &[&model],
        )));
        self.panel.run.replace(run);
        self.panel.show_key(key)?;
        self.panel.draw()
    }
}
