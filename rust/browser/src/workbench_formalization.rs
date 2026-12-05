use crate::{
    background_review::background_review_pending,
    browser::{Listener, translated},
    workbench_messages,
};
use js_sys::{Array, Date, Function, Number, Object, Reflect, encode_uri_component};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, HtmlAnchorElement, HtmlButtonElement, HtmlDetailsElement, HtmlElement};

mod client;
mod controller;
mod form;
mod reason;

#[derive(Clone)]
enum Labels {
    Native(bool),
    Callback(Function),
}

impl Labels {
    fn text(&self, key: &str, args: &[&str]) -> String {
        match self {
            Self::Native(english) => workbench_messages::translate(*english, key, args),
            Self::Callback(callback) => translated(callback, key, args),
        }
    }
}

struct Record<'a>(&'a JsValue);

fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn string(value: &JsValue, name: &str) -> String {
    field(value, name).as_string().unwrap_or_default()
}

fn present(value: &JsValue) -> bool {
    !value.is_null() && !value.is_undefined()
}

impl Record<'_> {
    fn automatic(&self) -> bool {
        string(self.0, "workflow") == "solve"
            && field(self.0, "humanReview").as_bool() != Some(true)
    }

    fn active(&self, status: &str) -> bool {
        matches!(status, "queued" | "running")
            || (status == "confirmed"
                && self.automatic()
                && string(self.0, "runId").is_empty()
                && string(self.0, "researchError").is_empty())
    }

    fn status_label(&self, status: &str) -> &'static str {
        let has_run = !string(self.0, "runId").is_empty();
        if present(&field(self.0, "compiled")) && matches!(status, "queued" | "running") {
            return if has_run {
                "证明与后台审核同时进行"
            } else {
                "Lean 陈述已编译，原题含义审核中"
            };
        }
        if self.automatic() && !failed(status) {
            if !string(self.0, "researchError").is_empty() {
                return "证明研究未启动";
            }
            if has_run {
                return "已进入证明研究";
            }
            match status {
                "confirmed" => return "正在启动证明研究",
                "review" => return "检查原题一致性",
                _ => {}
            }
        }
        match status {
            "queued" => "等待执行",
            "running" => "生成中",
            "review" => "待你确认",
            "confirmed" => "已确认陈述",
            "exhausted" => "未在预算内完成",
            "cancelled" => "已取消",
            "error" => "生成失败",
            _ => "",
        }
    }
}

fn failed(status: &str) -> bool {
    matches!(status, "error" | "exhausted" | "cancelled")
}

#[wasm_bindgen]
pub fn formalization_is_active(item: &JsValue) -> bool {
    Record(item).active(&string(item, "status"))
}

#[wasm_bindgen]
pub fn formalization_needs_poll(item: &JsValue) -> bool {
    if formalization_is_active(item) {
        return true;
    }
    let mut review = field(item, "backgroundReview");
    if !present(&review) {
        review = field(&field(item, "report"), "backgroundReview");
    }
    background_review_pending(&review)
}

#[wasm_bindgen]
pub struct FormalizationPage {
    shell: HtmlElement,
    embedded: bool,
    labels: Labels,
    locale: String,
    date_options: Object,
    _click: Listener,
    _submit_key: Option<Listener>,
}

#[wasm_bindgen]
impl FormalizationPage {
    #[wasm_bindgen(constructor)]
    pub fn new(
        shell: HtmlElement,
        embedded: bool,
        translator: Function,
        locale: String,
        select: Function,
        act: Function,
        error: Function,
    ) -> Result<FormalizationPage, JsValue> {
        Self::with_labels(
            shell,
            embedded,
            Labels::Callback(translator),
            locale,
            select,
            act,
            error,
        )
    }
}

impl FormalizationPage {
    fn with_labels(
        shell: HtmlElement,
        embedded: bool,
        labels: Labels,
        locale: String,
        select: Function,
        act: Function,
        error: Function,
    ) -> Result<Self, JsValue> {
        let date_options = Object::new();
        for (part, format) in [
            ("month", "short"),
            ("day", "numeric"),
            ("hour", "2-digit"),
            ("minute", "2-digit"),
        ] {
            Reflect::set(&date_options, &part.into(), &format.into())?;
        }
        let scope = shell.clone();
        let copy_labels = labels.clone();
        let click = Listener::new(shell.clone().into(), "click", move |event| {
            let Some(target) = event
                .target()
                .and_then(|node| node.dyn_into::<Element>().ok())
            else {
                return;
            };
            if let Ok(Some(button)) = target.closest("#formalize-list button[data-id]") {
                let id = button.get_attribute("data-id").unwrap_or_default();
                let _ = select.call1(&JsValue::UNDEFINED, &id.into());
            } else if let Ok(Some(button)) =
                target.closest("#formalize-actions button[data-action]")
            {
                let action = button.get_attribute("data-action").unwrap_or_default();
                let _ = act.call1(&JsValue::UNDEFINED, &action.into());
            } else if let Ok(Some(button)) = target.closest("[data-compiled-copy]") {
                let Some(source) = scope
                    .query_selector("#formalize-compiled:not([hidden]) pre")
                    .ok()
                    .flatten()
                    .and_then(|code| code.text_content())
                else {
                    return;
                };
                let labels = copy_labels.clone();
                let error = error.clone();
                spawn_local(async move {
                    let clipboard = web_sys::window().map(|window| window.navigator().clipboard());
                    let mut copied = false;
                    if let Some(clipboard) = clipboard.filter(|clipboard| !clipboard.is_undefined())
                    {
                        copied = JsFuture::from(clipboard.write_text(&source)).await.is_ok();
                    }
                    if copied {
                        button.set_text_content(Some(&labels.text("代码已复制", &[])));
                    } else {
                        let message = labels.text("复制失败，请选择代码复制。", &[]);
                        let _ = error.call1(&JsValue::UNDEFINED, &message.into());
                    }
                });
            }
        })?;
        let keyboard = if embedded {
            Some(form::enter_key(&shell)?)
        } else {
            None
        };
        Ok(Self {
            shell,
            embedded,
            labels,
            locale,
            date_options,
            _click: click,
            _submit_key: keyboard,
        })
    }

    fn draw_list_with(
        &self,
        items: &Array,
        selected: &str,
        render_title: impl Fn(&Element, &str) -> Result<(), JsValue>,
    ) -> Result<(), JsValue> {
        if self.embedded {
            self.html(".formalize-history")?
                .set_hidden(items.length() == 0);
        }
        let list = self.html("#formalize-list")?;
        list.set_text_content(None);
        if items.length() == 0 {
            let empty = self.element("p", "field-note")?;
            empty.set_text_content(Some(&self.t("还没有形式化记录。", &[])));
            list.append_child(&empty)?;
        }
        for item in items.iter() {
            let id = string(&item, "id");
            let button = self.button("formalize-record")?;
            button.set_attribute("data-id", &id)?;
            button.set_attribute(
                "aria-pressed",
                if id == selected { "true" } else { "false" },
            )?;
            let title = self.element("span", "formalize-record-title")?;
            title.set_attribute("translate", "no")?;
            let meta = self.element("span", "formalize-record-meta")?;
            let status = Record(&item).status_label(&string(&item, "status"));
            let date = Date::new(&field(&item, "createdAt"));
            let date =
                String::from(date.to_locale_string(&self.locale, self.date_options.as_ref()));
            meta.set_text_content(Some(&format!("{} · {date}", self.t(status, &[]))));
            button.append_child(&title)?;
            button.append_child(&meta)?;
            list.append_child(&button)?;
            render_title(&title, &string(&item, "original"))?;
        }
        Ok(())
    }
}

#[wasm_bindgen]
impl FormalizationPage {
    pub fn draw_list(
        &self,
        items: &Array,
        selected: &str,
        render_title: &Function,
    ) -> Result<(), JsValue> {
        self.draw_list_with(items, selected, |node, title| {
            render_title.call2(&JsValue::UNDEFINED, node.as_ref(), &title.into())?;
            Ok(())
        })
    }

    pub fn draw_current(&self, value: &JsValue, reason_text: &str) -> Result<(), JsValue> {
        self.html("#formalize-current")?.set_hidden(!present(value));
        if !present(value) {
            return Ok(());
        }
        let item = Record(value);
        let status = string(value, "status");
        let run = string(value, "runId");
        let reason = string(value, "reason");
        let direct = string(value, "reviewMode") == "direct";
        let automatic = item.automatic();
        let progress = field(value, "progress");
        let phase = string(&progress, "phase");
        let active = item.active(&status);
        let mut parts = vec![self.t(item.status_label(&status), &[])];
        let queue = field(value, "queue");
        if present(&queue) {
            let position = number(&queue, "position");
            let ahead = number(&queue, "ahead");
            let running = number(&queue, "running");
            parts.push(self.t(
                "排队第 {0} 位 · 前方 {1} 项等待 · {2} 项执行中",
                &[&position, &ahead, &running],
            ));
        }
        if active {
            let label = match phase.as_str() {
                "queued" => "等待执行",
                "preparing" => "准备环境",
                "planning" => "规划陈述",
                "generating" => "编写 Lean",
                "compiling" => "检查 Lean 编译",
                "translating" => "独立回译",
                "reviewing" => "审核原题一致性",
                "finishing" => "整理形式化结果",
                _ => "",
            };
            if !label.is_empty() {
                parts.push(self.t(label, &[]));
            }
        }
        if let Some(round) = field(&progress, "round")
            .as_f64()
            .filter(|round| *round != 0.)
        {
            parts.push(self.t("第 {0} 轮", &[&round.to_string()]));
        }
        if let Some(tokens) = field(&progress, "tokens").as_f64() {
            let tokens = String::from(Number::from(tokens).to_locale_string(&self.locale));
            parts.push(self.t("已用 {0} Token", &[&tokens]));
        }
        self.text("#formalize-progress", &parts.join(" · "))?;
        self.text("#formalize-source-text", &string(value, "original"))?;
        if self.embedded {
            self.html("#formalize-source")?
                .unchecked_into::<HtmlDetailsElement>()
                .set_open(true);
        }

        self.html("#formalize-stages")?.set_hidden(!automatic);
        let stage = if !run.is_empty() || status == "confirmed" {
            "research"
        } else if phase == "finishing"
            || (direct && phase == "compiling")
            || (!direct && matches!(phase.as_str(), "translating" | "reviewing"))
        {
            "review"
        } else {
            "formalize"
        };
        self.text(
            "[data-stage=review]",
            &self.t(
                if direct {
                    "检查 Lean 编译"
                } else {
                    "检查原题一致性"
                },
                &[],
            ),
        )?;
        for name in ["formalize", "review", "research"] {
            let step = self.html(&format!("[data-stage={name}]"))?;
            if name == stage {
                step.set_attribute("aria-current", "step")?;
            } else {
                step.remove_attribute("aria-current")?;
            }
        }
        let research = match (failed(&status), !run.is_empty(), status.as_str(), direct) {
            (true, true, _, _) => "原题含义审核已停止，候选陈述与已有证明记录已保留。",
            (true, false, _, _) => "形式化尚未完成，未启动证明研究。",
            _ if !string(value, "researchError").is_empty() => {
                "原题形式化已完成，但证明研究未能启动。没有生成证明结果，可重新发起解题。"
            }
            (_, true, "queued" | "running", _) => {
                "证明与原题含义审核同时进行，已有代码可以立即使用。"
            }
            (_, true, _, true) => "Lean 编译通过，已进入证明研究。是否完成证明以最终独立验收为准。",
            (_, true, _, false) => {
                "原题检查已通过，已进入证明研究。是否完成证明以最终 Lean 验证结果为准。"
            }
            (_, false, "confirmed", true) => "Lean 编译通过，正在创建证明研究。",
            (_, false, "confirmed", false) => "原题检查已通过，正在创建证明研究。",
            (_, false, _, true) => "正在生成并编译 Lean 陈述，通过后自动开始证明。",
            (_, false, _, false) => {
                "正在生成 Lean 陈述，编译完成后开始证明，原题含义审核在后台继续。"
            }
        };
        self.html("#formalize-research-status")?
            .set_hidden(!automatic);
        self.text("#formalize-research-status", &self.t(research, &[]))?;
        self.html("#formalize-result")?.set_hidden(run.is_empty());
        let result = self.html("#formalize-result-link")?;
        if run.is_empty() {
            result.remove_attribute("href")?;
        } else {
            result.set_attribute(
                "href",
                &format!("/?run={}", String::from(encode_uri_component(&run))),
            )?;
        }

        self.html("#formalize-reason")?
            .set_hidden(reason.is_empty());
        self.text("#formalize-reason", reason_text)?;
        self.html("#formalize-failure")?
            .set_hidden(reason.is_empty());
        self.text("#formalize-failure-code", &reason)?;
        let actions = self.html("#formalize-actions")?;
        actions.set_text_content(None);
        if matches!(status.as_str(), "queued" | "running") {
            self.action(
                &actions,
                "cancel",
                if run.is_empty() {
                    "取消生成"
                } else {
                    "停止解题与审核"
                },
            )?;
        } else {
            self.action(&actions, "reuse", "复制原题到输入框")?;
        }
        if !active {
            self.action(&actions, "delete", "删除记录")?;
        }
        let has_report = present(&field(value, "report"));
        self.draw_compiled(&field(value, "compiled"), has_report)?;
        self.html("#formalize-review")?.set_hidden(!has_report);
        let review_note = if direct {
            "Lean 编译通过。证明仍需独立验收。"
        } else if automatic {
            "下方保留原题形式化与一致性检查记录。陈述通过检查不等于证明完成，请查看研究中的最终 Lean 验证结果。"
        } else {
            "请核对原题、Lean 陈述与独立回译。模型审核通过仅表示陈述待你确认，证明仍需研究与独立验收。"
        };
        self.text(".formalize-review-note", &self.t(review_note, &[]))?;
        self.html("#formalize-confirmation")?
            .set_hidden(automatic || status != "review");
        self.html("#formalize-confirmed")?
            .set_hidden(automatic || status != "confirmed");
        Ok(())
    }
}

impl FormalizationPage {
    fn t(&self, key: &str, args: &[&str]) -> String {
        self.labels.text(key, args)
    }

    fn html(&self, selector: &str) -> Result<HtmlElement, JsValue> {
        self.shell
            .query_selector(selector)?
            .and_then(|element| element.dyn_into().ok())
            .ok_or_else(|| JsValue::from_str(&format!("Missing {selector}")))
    }

    fn text(&self, selector: &str, text: &str) -> Result<(), JsValue> {
        self.html(selector)?.set_text_content(Some(text));
        Ok(())
    }

    fn element(&self, tag: &str, class: &str) -> Result<Element, JsValue> {
        let document = self
            .shell
            .owner_document()
            .ok_or_else(|| JsValue::from_str("Missing document"))?;
        let element = document.create_element(tag)?;
        if !class.is_empty() {
            element.set_class_name(class);
        }
        Ok(element)
    }

    fn button(&self, class: &str) -> Result<HtmlButtonElement, JsValue> {
        let button = self
            .element("button", class)?
            .unchecked_into::<HtmlButtonElement>();
        button.set_type("button");
        Ok(button)
    }

    fn action(&self, actions: &HtmlElement, action: &str, label: &str) -> Result<(), JsValue> {
        let button = self.button("button")?;
        button.set_attribute("data-action", action)?;
        button.set_text_content(Some(&self.t(label, &[])));
        actions.append_child(&button)?;
        Ok(())
    }

    fn draw_compiled(&self, compiled: &JsValue, has_report: bool) -> Result<(), JsValue> {
        let section = match self.shell.query_selector("#formalize-compiled")? {
            Some(section) => section.unchecked_into::<HtmlDetailsElement>(),
            None if !present(compiled) => return Ok(()),
            None => {
                let section = self
                    .element("details", "")?
                    .unchecked_into::<HtmlDetailsElement>();
                section.set_id("formalize-compiled");
                section.set_open(true);
                let heading = self.element("summary", "")?;
                heading.set_text_content(Some(&self.t("已编译的候选 Lean 陈述", &[])));
                let actions = self.element("div", "formalize-actions")?;
                let copy = self.button("text-button")?;
                copy.set_attribute("data-compiled-copy", "")?;
                copy.set_text_content(Some(&self.t("复制代码", &[])));
                let download = self
                    .element("a", "text-button")?
                    .unchecked_into::<HtmlAnchorElement>();
                download.set_attribute("data-compiled-download", "")?;
                download.set_text_content(Some(&self.t("下载 Lean", &[])));
                download.set_download("Formalization.lean");
                let code = self.element("pre", "")?;
                code.set_attribute("tabindex", "0")?;
                code.set_attribute("translate", "no")?;
                actions.append_child(&copy)?;
                actions.append_child(&download)?;
                section.append_child(&heading)?;
                section.append_child(&actions)?;
                section.append_child(&code)?;
                self.html("#formalize-review")?
                    .before_with_node_1(&section)?;
                section
            }
        };
        section.set_hidden(!present(compiled) || has_report);
        if present(compiled) {
            let digest = string(compiled, "digest");
            if section.get_attribute("data-digest").as_deref() != Some(&digest) {
                section.set_attribute("data-digest", &digest)?;
                let source = string(compiled, "source");
                self.text("#formalize-compiled pre", &source)?;
                let href = format!(
                    "data:text/plain;charset=utf-8,{}",
                    String::from(encode_uri_component(&source))
                );
                self.html("[data-compiled-download]")?
                    .set_attribute("href", &href)?;
                self.text("[data-compiled-copy]", &self.t("复制代码", &[]))?;
            }
        }
        Ok(())
    }
}

fn number(value: &JsValue, name: &str) -> String {
    field(value, name).as_f64().unwrap_or_default().to_string()
}
