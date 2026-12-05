use crate::{browser::translated, markup_text::escape_html};
use js_sys::{Function, Reflect};
use wasm_bindgen::prelude::*;
use web_sys::Element;

fn field(value: &JsValue, key: &str) -> JsValue {
    if !value.is_object() {
        return JsValue::UNDEFINED;
    }
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

#[wasm_bindgen]
pub struct ChatGuidanceReceiptView {
    root: Element,
    translate: Function,
    localize: Function,
    recipient: Element,
    status: Element,
    reason: Element,
    withdraw: Element,
    withdrawal_note: Element,
    recover: Element,
    followup_error: Element,
    followup_reason: Element,
}

#[wasm_bindgen]
impl ChatGuidanceReceiptView {
    #[wasm_bindgen(constructor)]
    pub fn new(root: Element, translate: Function, localize: Function) -> Result<Self, JsValue> {
        let t = |key| escape_html(&translated(&translate, key, &[]));
        root.set_inner_html(&format!(
            r#"<p><strong>{guidance}</strong> · <span data-guidance-recipient></span> · <span data-guidance-receipt-status></span></p>
<p data-guidance-receipt-reason hidden></p>
<button class="text-button" type="button" data-chat-guidance-withdraw title="{withdraw_title}" hidden></button>
<p class="chat-guidance-withdrawal-note" data-chat-withdrawal-note hidden></p>
<button class="text-button" type="button" data-chat-guidance-recover hidden>{recover}</button>
<div data-guidance-outcome-slot></div>
<details data-guidance-followup-error hidden>
  <summary>{followup_error}</summary>
  <p role="alert"><span></span> <button type="button" class="text-button" data-guidance-followup-retry>{retry}</button></p>
</details>"#,
            guidance = t("研究指导"),
            withdraw_title = t("还没有 Agent 收到时可以撤回"),
            recover = t("核对并重试原提交"),
            followup_error = t("后续记录读取失败"),
            retry = t("重新读取"),
        ));
        let element = |selector| {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        Ok(Self {
            root: root.clone(),
            translate,
            localize,
            recipient: element("[data-guidance-recipient]")?,
            status: element("[data-guidance-receipt-status]")?,
            reason: element("[data-guidance-receipt-reason]")?,
            withdraw: element("[data-chat-guidance-withdraw]")?,
            withdrawal_note: element("[data-chat-withdrawal-note]")?,
            recover: element("[data-chat-guidance-recover]")?,
            followup_error: element("[data-guidance-followup-error]")?,
            followup_reason: element("[data-guidance-followup-error] [role=alert] span")?,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &self,
        guidance: &JsValue,
        can_recover: bool,
        can_withdraw: bool,
        withdrawing: bool,
        withdrawal_note: Option<String>,
        followup_error: Option<String>,
    ) -> Result<bool, JsValue> {
        let t = |key| translated(&self.translate, key, &[]);
        let receipt = field(guidance, "receipt");
        let input = field(guidance, "input");
        let status = field(&receipt, "status").as_string();
        let reason = field(&receipt, "reason")
            .as_string()
            .filter(|s| !s.is_empty());
        let withdrawn = status.as_deref() == Some("failed")
            && reason.as_deref() == Some("math_guidance_withdrawn");
        let status_key = match (withdrawn, status.as_deref()) {
            (true, _) => "已撤回",
            (false, Some("queued")) => "排队中",
            (false, Some("deferred")) => "暂缓",
            (false, Some("delivered")) => "已送达",
            (false, Some("failed")) => "失败",
            (false, Some("rejected")) => "已拒绝",
            (false, Some("unknown")) => "结果尚未确认",
            (false, Some(status)) => status,
            (false, None) => "正在核对回执…",
        };
        self.root.set_attribute(
            "data-chat-guidance-receipt",
            &field(&input, "id").as_string().unwrap_or_default(),
        )?;
        self.root.set_attribute(
            "data-guidance-status",
            if withdrawn {
                "withdrawn"
            } else {
                status.as_deref().unwrap_or("pending")
            },
        )?;
        let recipient = field(&input, "recipient");
        let recipient_name = if field(&recipient, "kind").as_string().as_deref() == Some("lead") {
            t("证明任务负责人")
        } else {
            field(&recipient, "id").as_string().unwrap_or_default()
        };
        self.recipient.set_text_content(Some(&recipient_name));
        self.status.set_text_content(Some(&t(status_key)));
        let description = if withdrawn {
            Some(t("Agent 不会收到这条指导。"))
        } else if let Some(reason) = reason {
            Some(translated(&self.localize, &reason, &[]))
        } else {
            None
        };
        set_detail(&self.reason, description.as_deref())?;
        set_detail(&self.withdrawal_note, withdrawal_note.as_deref())?;
        self.withdraw.toggle_attribute_with_force(
            "hidden",
            !can_withdraw || !matches!(status.as_deref(), Some("queued" | "deferred")),
        )?;
        self.withdraw
            .toggle_attribute_with_force("disabled", withdrawing)?;
        self.withdraw.set_text_content(Some(&t(if withdrawing {
            "正在撤回…"
        } else {
            "撤回"
        })));
        self.recover.toggle_attribute_with_force(
            "hidden",
            !can_recover || !matches!(status.as_deref(), None | Some("unknown")),
        )?;
        self.followup_reason
            .set_text_content(followup_error.as_deref());
        self.followup_error.toggle_attribute_with_force(
            "hidden",
            followup_error.as_deref().is_none_or(str::is_empty),
        )?;
        Ok(!withdrawn)
    }
}

fn set_detail(element: &Element, text: Option<&str>) -> Result<(), JsValue> {
    element.set_text_content(text);
    element.toggle_attribute_with_force("hidden", text.is_none_or(str::is_empty))?;
    Ok(())
}
