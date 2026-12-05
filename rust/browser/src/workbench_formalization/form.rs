use super::{FormalizationPage, client::FormalizationClient, field, present, string};
use crate::browser::Listener;
use js_sys::{Array, JsString, Number, encode_uri_component};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    HtmlAnchorElement, HtmlButtonElement, HtmlDetailsElement, HtmlElement, HtmlFormElement,
    HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement, KeyboardEvent, ScrollIntoViewOptions,
    ScrollLogicalPosition,
};

fn available(caps: &JsValue, embedded: bool) -> bool {
    let standalone = field(caps, "available").as_bool().unwrap_or(false);
    if embedded {
        field(caps, "solveAvailable")
            .as_bool()
            .unwrap_or(standalone)
    } else {
        standalone
    }
}

fn blank(value: &str) -> bool {
    JsString::from(value).trim().length() == 0
}

pub(super) fn enter_key(shell: &HtmlElement) -> Result<Listener, JsValue> {
    let field = shell
        .query_selector("#formalize-original")?
        .ok_or("Missing #formalize-original")?;
    let form: HtmlFormElement = shell
        .query_selector("#formalize-form")?
        .ok_or("Missing #formalize-form")?
        .unchecked_into();
    let start: HtmlButtonElement = shell
        .query_selector("#formalize-start")?
        .ok_or("Missing #formalize-start")?
        .unchecked_into();
    let window = web_sys::window().ok_or("Missing browser window")?;
    Listener::new(field.into(), "keydown", move |event| {
        let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if key.key() != "Enter"
            || key.shift_key()
            || key.is_composing()
            || key.alt_key()
            || window
                .match_media("(pointer:coarse)")
                .ok()
                .flatten()
                .is_some_and(|query| query.matches())
        {
            return;
        }
        key.prevent_default();
        if !start.disabled() {
            let _ = form.request_submit();
        }
    })
}

#[wasm_bindgen]
impl FormalizationPage {
    pub fn draw_form(
        &self,
        client: &FormalizationClient,
        caps: &JsValue,
        items: &Array,
        item: &JsValue,
        selected: &str,
        busy: bool,
    ) -> Result<(), JsValue> {
        let original: HtmlTextAreaElement = self.control("#formalize-original")?;
        let key: HtmlInputElement = self.control("#formalize-key")?;
        let environment: HtmlSelectElement = self.control("#formalize-environment")?;
        let checked: HtmlInputElement = self.control("#formalize-checked")?;
        let handoff: HtmlAnchorElement = self.control("#formalize-use")?;

        if self.embedded && self.shell.get_client_rects().length() > 0 {
            original.style().set_property("height", "auto")?;
            let height = original.scroll_height().clamp(116, 320);
            original
                .style()
                .set_property("height", &format!("{height}px"))?;
        }

        let retry = client.retrying_submission();
        let requires_key = !self.embedded && !retry && field(caps, "key") == "required";
        key.set_required(requires_key);
        let original_value = original.value();
        let original_text = JsValue::from_str(&original_value);
        let environment_value = environment.value();
        let changed = present(item)
            && !client.matches_input(item, &original_text, &environment_value, selected);
        self.html("#formalize-changed")?
            .set_hidden(self.embedded || !changed);
        checked.set_disabled(changed || busy);
        if changed {
            checked.set_checked(false);
        }

        let guided = field(item, "humanReview").as_bool().unwrap_or(false);
        let usable = field(item, "status") == "confirmed" && !changed && !busy;
        handoff.set_text_content(Some(&self.t(
            if guided {
                "返回对话"
            } else if self.embedded {
                "继续证明研究"
            } else {
                "带入研究草稿"
            },
            &[],
        )));
        self.text(
            "#formalize-confirmed .field-note",
            &self.t(
                if guided {
                    "返回原对话继续研究并审核初始路线。"
                } else {
                    "带入后可设置研究要求，不会自动启动证明。"
                },
                &[],
            ),
        )?;
        handoff.set_attribute("aria-disabled", if usable { "false" } else { "true" })?;
        if usable {
            if guided {
                handoff.set_href("/");
            } else {
                let id = String::from(encode_uri_component(&string(item, "id")));
                handoff.set_href(&format!("/?formalization={id}"));
            }
        } else {
            handoff.remove_attribute("href")?;
        }

        let has_caps = present(caps);
        let queue_full = has_caps && client.queue_full(items, caps);
        self.control::<HtmlButtonElement>("#formalize-start")?
            .set_disabled(
                busy || !has_caps
                    || (!available(caps, self.embedded) && !retry)
                    || blank(&original_value)
                    || queue_full
                    || (requires_key && blank(&key.value())),
            );
        let note = self.html("#formalize-send-status")?;
        note.set_hidden(!self.embedded || (has_caps && !queue_full && !busy));
        note.set_text_content(Some(&self.t(
            if !has_caps {
                "正在连接，连接后即可发送。"
            } else if busy {
                "正在发送…"
            } else {
                "当前账号的形式化队列已满，输入内容会保留。"
            },
            &[],
        )));
        self.control::<HtmlButtonElement>("#formalize-confirm")?
            .set_disabled(
                busy || !present(item)
                    || !client.can_confirm(
                        item,
                        &original_text,
                        &environment_value,
                        selected,
                        checked.checked(),
                    ),
            );
        let buttons = self.shell.query_selector_all("#formalize-actions button")?;
        for index in 0..buttons.length() {
            if let Some(button) = buttons.item(index) {
                button
                    .unchecked_into::<HtmlButtonElement>()
                    .set_disabled(busy);
            }
        }
        self.control::<HtmlButtonElement>("#formalize-refresh")?
            .set_disabled(busy);
        self.control::<HtmlSelectElement>("#formalize-example")?
            .set_disabled(busy);
        Ok(())
    }

    pub fn draw_capabilities(&self, caps: &JsValue) -> Result<(), JsValue> {
        let key_hint = match string(caps, "key").as_str() {
            "saved" => "留空使用已保存的 Key；填写则仅用于这次生成。",
            "server" => "留空使用服务器 Key；填写则仅用于这次生成。",
            _ => "填写当前服务商的 Key，仅用于这次生成。",
        };
        self.text("#formalize-key-note", &self.t(key_hint, &[]))?;
        let defaults = field(caps, "defaults");
        let mut budget = self.t(
            "模型 {0} · 时间：{1} · Token：{2} · 直接形式化",
            &[
                &string(caps, "model"),
                &self.minutes(&field(&defaults, "maxRunSeconds")),
                &self.tokens(&field(&defaults, "maxTotalTokens")),
            ],
        );
        if self.embedded {
            let research = field(&defaults, "research");
            let turns = field(&research, "maxTurns")
                .as_f64()
                .filter(|turns| *turns != 0.0)
                .map_or_else(|| self.t("不限", &[]), |turns| turns.to_string());
            budget.push(' ');
            budget.push_str(&self.t(
                "随后证明时间：{0}；轮次：{1}；Token：{2}，共用本次 Key。",
                &[
                    &self.minutes(&field(&research, "maxRunSeconds")),
                    &turns,
                    &self.tokens(&field(&research, "maxTotalTokens")),
                ],
            ));
        }
        self.text("#formalize-budget", &budget)?;
        let enabled = available(caps, self.embedded);
        let note = self.html("#formalize-unavailable")?;
        note.set_hidden(enabled);
        let reason = if field(caps, "reason") == "provider" {
            "当前未配置支持形式化的服务商，请联系管理员配置。"
        } else {
            "当前运行环境尚未支持在线形式化。已有结果仍可查看。"
        };
        note.set_text_content(Some(&self.t(reason, &[])));
        if self.embedded && !enabled {
            self.control::<HtmlDetailsElement>("#formalize-settings")?
                .set_open(true);
        }
        Ok(())
    }

    pub fn prepare_submission(
        &self,
        client: &FormalizationClient,
        caps: &JsValue,
    ) -> Result<bool, JsValue> {
        if !present(caps)
            || self
                .control::<HtmlButtonElement>("#formalize-start")?
                .disabled()
        {
            return Ok(false);
        }
        let key: HtmlInputElement = self.control("#formalize-key")?;
        if self.embedded
            && !client.retrying_submission()
            && field(caps, "key") == "required"
            && blank(&key.value())
        {
            self.control::<HtmlDetailsElement>("#formalize-settings")?
                .set_open(true);
            let _ = key.focus();
            let scroll = ScrollIntoViewOptions::new();
            scroll.set_block(ScrollLogicalPosition::Center);
            key.scroll_into_view_with_scroll_into_view_options(&scroll);
            return Ok(false);
        }
        let original: HtmlTextAreaElement = self.control("#formalize-original")?;
        if client.exceeds_original_limit(&original.value(), caps) {
            let limit = field(&field(caps, "limits"), "maxOriginalBytes")
                .as_f64()
                .unwrap_or_default();
            let error = self.html("#formalize-error")?;
            error.set_text_content(Some(
                &self.t("原题超过 {0} 字节，请缩短后重试。", &[&limit.to_string()]),
            ));
            error.set_hidden(false);
            return Ok(false);
        }
        let environment: HtmlSelectElement = self.control("#formalize-environment")?;
        environment.set_value(&client.submission_environment(&environment.value()));
        Ok(true)
    }
}

impl FormalizationPage {
    fn control<T: JsCast>(&self, selector: &str) -> Result<T, JsValue> {
        self.html(selector).map(JsCast::unchecked_into)
    }

    fn minutes(&self, seconds: &JsValue) -> String {
        match seconds.as_f64().filter(|seconds| *seconds != 0.0) {
            Some(seconds) => self.t("{0} 分钟", &[&(seconds / 60.0).ceil().to_string()]),
            None => self.t("不限", &[]),
        }
    }

    fn tokens(&self, count: &JsValue) -> String {
        match count.as_f64().filter(|count| *count != 0.0) {
            Some(count) => String::from(Number::from(count).to_locale_string(&self.locale)),
            None => self.t("不限", &[]),
        }
    }
}
