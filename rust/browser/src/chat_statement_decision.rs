use crate::{
    archive_chrome::render_archive_icons, archive_markup::icon, browser::translated,
    markup_text::escape_html,
};
use js_sys::{Array, Function, Reflect};
use wasm_bindgen::prelude::*;
use web_sys::Element;

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}

#[wasm_bindgen]
pub fn show_chat_statement_decision(item: &JsValue, has_run: bool) -> bool {
    !has_run
        && field(item, "humanReview").as_bool() == Some(true)
        && field(item, "report").is_truthy()
        && matches!(
            field(item, "status").as_string().as_deref(),
            Some("review" | "confirmed")
        )
}

#[wasm_bindgen]
pub struct ChatStatementDecisionView {
    translate: Function,
    mathematics: Element,
    assumptions: Element,
    heading: Element,
    edit: Element,
    confirm: Element,
    last_mathematics: Option<String>,
    last_assumptions: Option<Vec<String>>,
}

#[wasm_bindgen]
impl ChatStatementDecisionView {
    #[wasm_bindgen(constructor)]
    pub fn new(root: &Element, translate: Function) -> Result<Self, JsValue> {
        let t = |key| escape_html(&translated(&translate, key, &[]));
        root.set_inner_html(&format!(
            r#"<header>{language_icon}<h3 id="chat-statement-decision-heading"></h3></header>
<div class="chat-decision-mathematics" translate="no"></div>
<ul class="chat-decision-assumptions" hidden></ul>
<p class="chat-decision-next">{next}</p>
<div class="chat-task-actions">
<button type="button" class="button" data-research-artifact="original" data-statement-action="original">{language_icon}{original}</button>
<button type="button" class="text-button" data-statement-action="edit" hidden>{edit}</button>
<button type="button" class="button button-primary" data-chat-confirm-statement></button>
</div>"#,
            language_icon = icon("languages"),
            next = t("确认题意后，团队会拟定路线，等你批准再开始证明。"),
            original = t("核对原题与 Lean"),
            edit = t("修改题目"),
        ));
        render_archive_icons()?;
        let element = |selector| {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        Ok(Self {
            translate,
            mathematics: element(".chat-decision-mathematics")?,
            assumptions: element(".chat-decision-assumptions")?,
            heading: element("#chat-statement-decision-heading")?,
            edit: element("[data-statement-action=edit]")?,
            confirm: element("[data-chat-confirm-statement]")?,
            last_mathematics: None,
            last_assumptions: None,
        })
    }

    pub fn update(
        &mut self,
        item: &JsValue,
        starting: bool,
        can_edit: bool,
        render_mathematics: &Function,
        render_assumptions: &Function,
    ) -> Result<(), JsValue> {
        let review = field(item, "status").as_string().as_deref() == Some("review");
        let t = |key| translated(&self.translate, key, &[]);
        self.heading.set_text_content(Some(&t(if review {
            "先确认：这是不是你要证明的题目？"
        } else {
            "题意已由你确认"
        })));
        self.edit.toggle_attribute_with_force("hidden", !can_edit)?;
        self.edit
            .toggle_attribute_with_force("disabled", starting)?;
        self.confirm
            .toggle_attribute_with_force("disabled", starting)?;
        self.confirm.set_attribute(
            "data-statement-action",
            if review { "confirm" } else { "continue" },
        )?;
        self.confirm.set_text_content(Some(&t(if starting {
            "正在拟定计划…"
        } else if review {
            "题意正确，拟定计划"
        } else {
            "继续拟定研究计划"
        })));

        let report = field(item, "report");
        let backtranslation = field(&report, "backtranslation");
        let mathematics = field(&backtranslation, "mathematics")
            .as_string()
            .or_else(|| field(&report, "original").as_string())
            .unwrap_or_default();
        if self.last_mathematics.as_ref() != Some(&mathematics) {
            render_mathematics.call2(
                &JsValue::UNDEFINED,
                &self.mathematics,
                &JsValue::from_str(&mathematics),
            )?;
            self.last_mathematics = Some(mathematics);
        }
        let assumptions = field(&backtranslation, "assumptions");
        let assumptions: Vec<_> = if Array::is_array(&assumptions) {
            Array::from(&assumptions)
                .iter()
                .filter_map(|assumption| assumption.as_string())
                .collect()
        } else {
            Vec::new()
        };
        if self.last_assumptions.as_ref() != Some(&assumptions) {
            let values: Array = assumptions
                .iter()
                .map(|text| JsValue::from_str(text))
                .collect();
            render_assumptions.call2(&JsValue::UNDEFINED, &self.assumptions, &values)?;
            self.assumptions
                .toggle_attribute_with_force("hidden", assumptions.is_empty())?;
            self.last_assumptions = Some(assumptions);
        }
        Ok(())
    }
}

/// Shows the last formalization stage, retained Lean evidence and the available recovery path.
#[wasm_bindgen]
pub fn render_chat_formalization_failure(
    item: &JsValue,
    code: &str,
    stage: &str,
    reason: &str,
    next_step: &str,
    translate: &Function,
) -> String {
    let t = |key| escape_html(&translated(translate, key, &[]));
    let stage = if field(item, "researchError").is_truthy() {
        t("启动证明研究")
    } else {
        escape_html(stage)
    };
    let kept = if field(item, "report").is_truthy() || field(item, "compiled").is_truthy() {
        format!(
            r#"<button type="button" class="text-button" data-research-artifact="original">{}</button>"#,
            t("查看原题与 Lean 陈述")
        )
    } else {
        t("没有保存可用的 Lean 陈述。")
    };
    format!(
        r#"<p>{reason}</p>
<dl><dt>{error}</dt><dd><code translate="no">{code}</code></dd>
<dt>{stopped}</dt><dd>{stage}</dd><dt>{retained}</dt><dd>{kept}</dd></dl>
<p class="chat-failure-next">{next_step}</p>"#,
        reason = escape_html(reason),
        error = t("错误代码"),
        code = escape_html(code),
        stopped = t("停止阶段"),
        retained = t("保留成果"),
        next_step = escape_html(next_step),
    )
}
