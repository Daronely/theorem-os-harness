use crate::{
    archive_chrome::render_archive_icons, archive_markup::icon, browser::translated,
    markup_text::escape_html,
};
use js_sys::{Function, Reflect};
use wasm_bindgen::prelude::*;
use web_sys::Element;

fn field(value: &JsValue, key: &str) -> JsValue {
    if !value.is_object() {
        return JsValue::UNDEFINED;
    }
    Reflect::get(value, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}

#[wasm_bindgen]
pub fn show_chat_plan_decision(run: &JsValue, decision: &JsValue, simple: bool) -> bool {
    if !run.is_truthy() || !decision.is_truthy() {
        return false;
    }
    let plan = field(&field(run, "observation"), "plan");
    !simple
        || field(decision, "approval").is_truthy()
        || (!plan.is_truthy() && field(run, "planApproval").is_truthy())
}

struct PlanAction {
    button: Element,
    label: Element,
}

impl PlanAction {
    fn update(&self, disabled: bool, label: &str) -> Result<(), JsValue> {
        self.button
            .toggle_attribute_with_force("disabled", disabled)?;
        self.label.set_text_content(Some(label));
        Ok(())
    }
}

// Detach unavailable controls without moving the buttons that remain in the card.
fn place(
    parent: &Element,
    child: &Element,
    shown: bool,
    next: Option<&Element>,
) -> Result<(), JsValue> {
    if shown && child.parent_element().is_none() {
        parent.insert_before(child, next.map(|node| node.as_ref()))?;
    } else if !shown {
        child.remove();
    }
    Ok(())
}

#[wasm_bindgen]
pub struct ChatPlanDecisionView {
    root: Element,
    translate: Function,
    heading: Element,
    next: Element,
    error: Element,
    original: Element,
    original_version: Element,
    changed: Element,
    receipt: Element,
    receipt_status: Element,
    actions: Element,
    review: PlanAction,
    edit: PlanAction,
    guide: Element,
    approve: PlanAction,
    check: PlanAction,
    reviewed: PlanAction,
}

#[wasm_bindgen]
impl ChatPlanDecisionView {
    #[wasm_bindgen(constructor)]
    pub fn new(root: &Element, translate: Function) -> Result<Self, JsValue> {
        let t = |key| escape_html(&translated(&translate, key, &[]));
        root.set_inner_html(&format!(
            r#"<header>{branch}<h3 id="chat-plan-decision-heading"></h3></header>
<p class="chat-decision-next"></p>
<div data-chat-plan-summary></div>
<p class="chat-error" role="alert"></p>
<div class="chat-send-status">
  <p>{original}<code translate="no"></code></p>
  <p data-chat-plan-changed>{changed}</p>
  <p data-chat-plan-receipt>{receipt}<span></span></p>
</div>
<div class="chat-task-actions">
  <button type="button" class="button" data-chat-review-plan data-research-artifact="plan">{network}<span></span></button>
  <button type="button" class="button" data-chat-edit-plan>{edit_icon}<span></span></button>
  <button type="button" class="text-button" data-research-guidance>{guide}</button>
  <button type="button" class="button button-primary" data-chat-approve-plan><span></span></button>
  <button type="button" class="button" data-chat-check-plan-approval><span></span></button>
  <button type="button" class="button" data-chat-review-current-plan><span></span></button>
</div>"#,
            branch = icon("git-branch"),
            network = icon("network"),
            edit_icon = icon("square-pen"),
            original = t("原批准版本："),
            changed = t("当前计划已有变化，先核对原决定；这不会批准新版本。"),
            receipt = t("原提交回执："),
            guide = t("调整研究方向"),
        ));
        render_archive_icons()?;
        let element = |selector| {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        let action = |selector| -> Result<PlanAction, JsValue> {
            let button = element(selector)?;
            let label = button
                .query_selector("span")?
                .ok_or_else(|| JsValue::from_str(selector))?;
            Ok(PlanAction { button, label })
        };
        let edit = action("[data-chat-edit-plan]")?;
        edit.label
            .set_text_content(Some(&translated(&translate, "修改任务与依赖", &[])));
        let reviewed = action("[data-chat-review-current-plan]")?;
        reviewed
            .label
            .set_text_content(Some(&translated(&translate, "已重新核对当前计划", &[])));
        Ok(Self {
            root: root.clone(),
            translate,
            heading: element("#chat-plan-decision-heading")?,
            next: element(".chat-decision-next")?,
            error: element(".chat-error")?,
            original: element(".chat-send-status")?,
            original_version: element(".chat-send-status code")?,
            changed: element("[data-chat-plan-changed]")?,
            receipt: element("[data-chat-plan-receipt]")?,
            receipt_status: element("[data-chat-plan-receipt] span")?,
            actions: element(".chat-task-actions")?,
            review: action("[data-chat-review-plan]")?,
            edit,
            guide: element("[data-research-guidance]")?,
            approve: action("[data-chat-approve-plan]")?,
            check: action("[data-chat-check-plan-approval]")?,
            reviewed,
        })
    }

    pub fn update(
        &self,
        run: &JsValue,
        decision: &JsValue,
        can_guide: bool,
    ) -> Result<(), JsValue> {
        let observation = field(run, "observation");
        let plan = field(&observation, "plan");
        let current_approval = field(&field(&observation, "inspection"), "planApproval");
        let approval = field(decision, "approval");
        let waiting = approval.is_truthy();
        let revising = field(&approval, "revising").is_truthy();
        let busy = field(&approval, "busy").is_truthy();
        let approved = field(run, "initialPlanApproval").is_truthy()
            || field(&current_approval, "status").as_string().as_deref() == Some("approved");
        let drafting = !plan.is_truthy() && field(run, "planApproval").is_truthy();
        let team = field(run, "nativeTeamCapacity").is_truthy();
        let t = |key| translated(&self.translate, key, &[]);
        self.root
            .set_attribute("data-waiting", if waiting { "true" } else { "false" })?;
        self.heading
            .set_text_content(Some(&t(match (waiting, revising, drafting, approved) {
                (true, true, _, _) => "正在按你的意见修改计划",
                (true, false, _, _) => "研究计划，等你决定",
                (false, _, true, false) => "正在拟定研究计划",
                _ => "你可以调整这次研究",
            })));
        self.next.set_text_content(Some(&t(
            match (waiting, revising, approved, team, drafting) {
                (true, true, _, _, _) => {
                    "正在按你的指导修改计划，修改期间计入执行预算。完成后等你确认。"
                }
                (true, false, _, true, _) => "请核对 Lead 的初始路线，批准后团队开始证明。",
                (true, false, _, false, _) => {
                    "先核对任务与依赖。等待确认不计入证明预算，批准后继续本次研究。"
                }
                (false, _, true, true, _) => "初始路线已批准，团队将继续证明。",
                (false, _, true, false, _) => {
                    "初始计划已由你批准。后续仍可修改任务、依赖和研究方向。"
                }
                (false, _, false, _, true) => "计划拟好后会停下来，等你确认。",
                _ => "修改任务会更新研究计划；指导意见会发送给研究组。",
            },
        )));
        let original = field(&approval, "original");
        let original_id = field(&original, "id").as_string();
        if let Some(id) = &original_id {
            let version = field(&original, "planVersion").as_string();
            self.original
                .set_attribute("data-chat-original-plan-approval", id)?;
            self.original_version.set_text_content(version.as_deref());
            self.changed.toggle_attribute_with_force(
                "hidden",
                version == field(&current_approval, "planVersion").as_string(),
            )?;
            let status = field(&original, "status")
                .as_string()
                .filter(|s| !s.is_empty());
            self.receipt
                .toggle_attribute_with_force("hidden", status.is_none())?;
            self.receipt_status.set_text_content(status.as_deref());
        }
        place(
            &self.root,
            &self.original,
            original_id.is_some(),
            Some(&self.actions),
        )?;
        let error = field(&approval, "error")
            .as_string()
            .filter(|s| !s.is_empty());
        self.error.set_text_content(error.as_deref());
        let after_error = if original_id.is_some() {
            &self.original
        } else {
            &self.actions
        };
        place(&self.root, &self.error, error.is_some(), Some(after_error))?;

        let connected = field(decision, "connected").is_truthy();
        let checking = field(&approval, "checking").is_truthy();
        let can_check = field(&approval, "onCheck").is_function();
        let needs_review = field(&approval, "onReviewCurrent").is_function();
        let can_edit = plan.is_truthy() && field(decision, "onEdit").is_function();
        let tasks = field(&field(&plan, "tasks"), "length")
            .as_f64()
            .unwrap_or(0.0);
        self.review.label.set_text_content(Some(&translated(
            &self.translate,
            "查看全部 {0} 项任务",
            &[&tasks.to_string()],
        )));
        self.edit
            .button
            .toggle_attribute_with_force("disabled", !connected || busy || revising)?;
        self.approve.update(
            !connected
                || busy
                || revising
                || field(&approval, "reviewable").as_bool() == Some(false)
                || !plan.is_truthy(),
            &t(if original_id.is_some() {
                "原批准待核对"
            } else if needs_review {
                "先重新核对计划"
            } else if busy {
                "正在批准"
            } else if revising {
                "等待修改完成"
            } else {
                "批准计划，开始证明"
            }),
        )?;
        self.check.update(
            !connected || checking,
            &t(if checking {
                "正在核对…"
            } else if original_id.is_some() {
                "核对并重试原提交"
            } else {
                "重新读取批准记录"
            }),
        )?;
        self.reviewed.button.toggle_attribute_with_force(
            "disabled",
            !connected || checking || revising || !plan.is_truthy(),
        )?;
        let mut next = None;
        for (button, shown) in [
            (&self.reviewed.button, needs_review),
            (&self.check.button, can_check),
            (&self.approve.button, waiting),
            (&self.guide, can_guide),
            (&self.edit.button, can_edit),
            (&self.review.button, plan.is_truthy()),
        ] {
            place(&self.actions, button, shown, next)?;
            if shown {
                next = Some(button);
            }
        }
        Ok(())
    }
}
