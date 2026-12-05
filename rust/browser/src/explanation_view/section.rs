use super::{Context, count, list, string, title};
use serde_json::Value;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;
use web_sys::Element;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Selection {
    pub(super) folded: bool,
    pub(super) active: bool,
    pub(super) statement: bool,
    pub(super) step: Option<usize>,
    pub(super) gap: Option<usize>,
}

pub(super) struct Section {
    root: Element,
    statement: Element,
    full: Vec<Element>,
    summary: Option<Element>,
    unfold: Option<Element>,
    gap: Element,
    steps: Option<Element>,
    next: Option<Element>,
    current: Option<Selection>,
}

impl Section {
    pub(super) fn mount(
        cx: &Context,
        parent: &Element,
        declaration: &Value,
        position: usize,
        total: usize,
    ) -> Result<Self, JsValue> {
        let target = declaration["target"].as_bool().unwrap_or_default();
        let root = cx.add(
            parent,
            "section",
            if target {
                "explain-section is-target"
            } else {
                "explain-section"
            },
        )?;
        let index = position.to_string();
        let heading_id = format!("explain-section-{index}");
        root.set_attribute("data-reading-section", &index)?;
        root.set_attribute("aria-labelledby", &heading_id)?;
        let statement = cx.add(&root, "div", "explain-statement-block")?;
        statement.set_attribute("data-anchor", &index)?;
        let header = cx.add(&statement, "header", "explain-section-head")?;
        let heading = cx.add(&header, "h2", "")?;
        heading.set_attribute("id", &heading_id)?;
        heading.set_attribute("tabindex", "-1")?;
        cx.rich(&heading, title(declaration))?;
        if total > 1 {
            let location = cx.add(&header, "span", "explain-section-position")?;
            let visible = cx.add(&location, "span", "")?;
            visible.set_attribute("aria-hidden", "true")?;
            visible.set_text_content(Some(&format!("{} / {total}", position + 1)));
            cx.add(&location, "span", "sr-only")?
                .set_text_content(Some(&cx.t(
                    "第 {0} 节，共 {1} 节",
                    &[&(position + 1).to_string(), &total.to_string()],
                )));
        }
        let meta = cx.add(&header, "div", "explain-section-meta")?;
        let kind = if target {
            "主定理"
        } else {
            match string(&declaration["kind"]) {
                "theorem" => "引理",
                "definition" | "opaque" => "定义",
                "instance" => "实例",
                "axiom" => "公理",
                "inductive" => "归纳类型",
                "structure" => "结构",
                "class" => "类型类",
                value => value,
            }
        };
        cx.add(&meta, "span", "explain-section-kind")?
            .set_text_content(Some(&cx.t(kind, &[])));
        let name = cx.add(&meta, "code", "")?;
        name.set_attribute("translate", "no")?;
        let mut pieces = string(&declaration["name"])
            .split_inclusive(['.', '_'])
            .peekable();
        while let Some(part) = pieces.next() {
            cx.label(&name, part)?;
            if pieces.peek().is_some() {
                cx.add(&name, "wbr", "")?;
            }
        }
        lines_button(
            cx,
            &meta,
            &index,
            None,
            false,
            std::slice::from_ref(&declaration["lines"]),
        )?;

        let content = if target {
            let details = cx.add(
                &statement,
                "details",
                "explain-reviews explain-statement-details",
            )?;
            cx.add(&details, "summary", "")?
                .set_text_content(Some(&cx.t("定理陈述", &[])));
            cx.add(&details, "div", "explain-evidence-body")?
        } else {
            statement.clone()
        };
        let prose = cx.add(&content, "p", "explain-rich explain-statement")?;
        cx.linked(
            &prose,
            string(&declaration["statement"]),
            list(&declaration["statementLinks"]),
            position,
            None,
        )?;
        let mut full = Vec::new();
        if target {
            full.extend(content.parent_element());
        } else {
            full.push(prose);
        }
        if declaration["lines"] != declaration["signature"] {
            let signature = cx.add(&content, "div", "explain-step-meta")?;
            lines_button(
                cx,
                &signature,
                &index,
                None,
                true,
                std::slice::from_ref(&declaration["signature"]),
            )?;
            if !target {
                full.push(signature);
            }
        }
        let reviews = list(&declaration["statementReviews"]);
        if target {
            review_notes(cx, &content, reviews, true)?;
        } else {
            full.extend(evidence(cx, &statement, reviews, None, None)?);
        }

        let summary = declaration["summary"]
            .as_str()
            .filter(|text| !text.is_empty())
            .map(|text| {
                let node = cx.add(&statement, "p", "explain-rich explain-summary")?;
                cx.rich(&node, text)?;
                Ok::<_, JsValue>(node)
            })
            .transpose()?;

        let gap = cx.node("p", "explain-gap-note")?;
        gap.set_attribute("role", "status")?;

        let steps = list(&declaration["steps"]).len();
        let unfold = if steps > 0 || summary.is_some() {
            let button = cx.action(&root, "text-button explain-unfold", "unfold")?;
            button.set_attribute("data-section", &index)?;
            cx.icon(&button, "chevron-down")?;
            let label = if steps > 0 {
                cx.t("{0}展开 {1} 步", &["", &steps.to_string()])
            } else {
                cx.t("{0}展开完整陈述", &[""])
            };
            cx.label(&button, &label)?;
            Some(button)
        } else {
            None
        };

        Ok(Self {
            root,
            statement,
            full,
            summary,
            unfold,
            gap,
            steps: None,
            next: None,
            current: None,
        })
    }

    pub(super) fn update(
        &mut self,
        cx: &Context,
        position: usize,
        selection: Selection,
        declarations: &[Value],
        owned: &HashMap<&str, usize>,
    ) -> Result<(), JsValue> {
        if self.current == Some(selection) {
            return Ok(());
        }
        let declaration = &declarations[position];
        let previous = self.current;
        if !selection.folded && self.steps.is_none() && self.next.is_none() {
            self.mount_body(
                cx,
                position,
                declaration,
                declarations.get(position + 1),
                owned,
            )?;
        }
        self.root.class_list().toggle_with_force(
            "is-active",
            selection.active && !selection.statement && selection.step.is_none(),
        )?;
        self.statement
            .class_list()
            .toggle_with_force("is-active", selection.statement)?;
        let show_summary = selection.folded && !selection.statement && self.summary.is_some();
        if let Some(summary) = &self.summary {
            place(&self.statement, summary, show_summary)?;
            for node in &self.full {
                place(&self.statement, node, !show_summary)?;
            }
        }
        if previous.is_none() || selection.gap != previous.and_then(|value| value.gap) {
            place(&self.root, &self.gap, selection.gap.is_some())?;
            if let Some(body) = self.steps.as_ref().or(self.next.as_ref())
                && self.gap.is_connected()
                && body.is_connected()
            {
                self.root.insert_before(&self.gap, Some(body))?;
            }
            self.gap.set_text_content(None);
            if let Some(line) = selection.gap {
                cx.icon(&self.gap, "circle-help")?;
                cx.add(&self.gap, "span", "")?.set_text_content(Some(&cx.t(
                    "第 {0} 行没有单独的讲解步骤。可对照本声明的前后推导和 Lean 源码；现有记录无法确认这一行是否已被充分解释。",
                    &[&line.to_string()],
                )));
            }
        }
        for node in self.steps.iter().chain(self.next.iter()) {
            place(&self.root, node, !selection.folded)?;
        }
        if let Some(button) = &self.unfold {
            place(&self.root, button, selection.folded)?;
        }
        if selection.step != previous.and_then(|value| value.step)
            && let Some(steps) = &self.steps
        {
            if let Some(old) = previous
                .and_then(|value| value.step)
                .and_then(|i| steps.children().item(i as u32))
            {
                old.class_list().remove_1("is-active")?;
            }
            if let Some(active) = selection.step.and_then(|i| steps.children().item(i as u32)) {
                active.class_list().add_1("is-active")?;
            }
        }
        self.current = Some(selection);
        Ok(())
    }

    fn mount_body(
        &mut self,
        cx: &Context,
        position: usize,
        declaration: &Value,
        next: Option<&Value>,
        owned: &HashMap<&str, usize>,
    ) -> Result<(), JsValue> {
        let index = position.to_string();
        let steps = list(&declaration["steps"]);
        if !steps.is_empty() {
            let group = cx.add(&self.root, "ol", "explain-steps")?;
            for (step_index, step) in steps.iter().enumerate() {
                let step_attr = step_index.to_string();
                let item = cx.add(&group, "li", "")?;
                item.set_attribute("data-anchor", &index)?;
                item.set_attribute("data-step", &step_attr)?;
                let prose = cx.add(&item, "p", "explain-rich")?;
                cx.linked(
                    &prose,
                    string(&step["text"]),
                    list(&step["links"]),
                    position,
                    Some(step_index),
                )?;
                let meta = cx.add(&item, "div", "explain-step-meta")?;
                lines_button(
                    cx,
                    &meta,
                    &index,
                    Some(&step_attr),
                    false,
                    list(&step["lines"]),
                )?;
                uses(cx, &meta, list(&step["uses"]), owned, &index, &step_attr)?;
                evidence(
                    cx,
                    &item,
                    list(&step["reviews"]),
                    step.get("goals").filter(|goals| !goals.is_null()),
                    step["goalsChecked"].as_u64(),
                )?;
            }
            self.steps = Some(group);
        }
        if let Some(next) = next {
            let button = cx.action(&self.root, "explain-section-next", "section-next")?;
            button.set_attribute("data-section", &index)?;
            button.set_attribute("data-target", &(position + 1).to_string())?;
            cx.add(&button, "span", "explain-next-label")?
                .set_text_content(Some(&cx.t("下一节", &[])));
            let heading = cx.add(&button, "span", "explain-next-title")?;
            cx.rich(&heading, title(next))?;
            cx.icon(&button, "arrow-down")?;
            self.next = Some(button);
        }
        Ok(())
    }
}

fn place(parent: &Element, node: &Element, visible: bool) -> Result<(), JsValue> {
    if visible {
        if node.parent_element().is_none() {
            parent.append_child(node)?;
        }
    } else {
        node.remove();
    }
    Ok(())
}

fn lines_button(
    cx: &Context,
    parent: &Element,
    section: &str,
    step: Option<&str>,
    statement: bool,
    lines: &[Value],
) -> Result<(), JsValue> {
    let button = cx.action(parent, "explain-lines", "lines")?;
    button.set_attribute("data-section", section)?;
    let label = if statement {
        button.set_attribute("data-statement", "")?;
        button.set_attribute("title", &cx.t("在 Lean 中定位定理的陈述", &[]))?;
        cx.t("陈述 · {0}", &[&cx.lines(lines)])
    } else {
        button.set_attribute("title", &cx.t("在 Lean 中定位", &[]))?;
        if let Some(step) = step {
            button.set_attribute("data-step", step)?;
        }
        if lines.is_empty() {
            cx.t("整个声明", &[])
        } else {
            cx.lines(lines)
        }
    };
    button.set_text_content(Some(&label));
    Ok(())
}

fn review_notes(
    cx: &Context,
    parent: &Element,
    notes: &[Value],
    label: bool,
) -> Result<(), JsValue> {
    if notes.is_empty() {
        return Ok(());
    }
    let group = cx.add(parent, "div", "explain-review-notes")?;
    if label {
        cx.add(&group, "p", "explain-evidence-label")?
            .set_text_content(Some(&cx.t("审核说明", &[])));
    }
    let items = cx.add(&group, "ul", "")?;
    for note in notes {
        let item = cx.add(&items, "li", "explain-rich")?;
        cx.rich(&item, string(note))?;
    }
    Ok(())
}

fn evidence(
    cx: &Context,
    parent: &Element,
    notes: &[Value],
    goals: Option<&Value>,
    checked: Option<u64>,
) -> Result<Option<Element>, JsValue> {
    if notes.is_empty() && goals.is_none() {
        return Ok(None);
    }
    let details = cx.add(parent, "details", "explain-reviews")?;
    let label = if goals.is_some() {
        "核对这一步"
    } else {
        "审核说明"
    };
    cx.add(&details, "summary", "")?
        .set_text_content(Some(&cx.t(label, &[])));
    let body = cx.add(&details, "div", "explain-evidence-body")?;
    if let Some(goals) = goals {
        let box_ = cx.add(&body, "div", "explain-goals")?;
        let caption = cx.add(&box_, "p", "explain-evidence-label")?;
        cx.label(
            &caption,
            &cx.t(
                "Lean 目标 · {0}",
                &[&cx.lines(std::slice::from_ref(&goals["lines"]))],
            ),
        )?;
        if let Some(n) = checked.filter(|&n| n > 0) {
            let reviewers = cx.add(&caption, "span", "explain-goal-checked")?;
            reviewers.set_attribute(
                "title",
                &cx.t("审核模型把这一步的讲解和这些目标逐个对照过，判断一致", &[]),
            )?;
            cx.icon(&reviewers, "check")?;
            cx.label(
                &reviewers,
                &cx.t("{0}{1} 个审核模型对照过", &["", &n.to_string()]),
            )?;
        }
        for (label, side, total) in [
            ("之前", "before", "beforeCount"),
            ("之后", "after", "afterCount"),
        ] {
            cx.add(&box_, "p", "explain-goal-label")?
                .set_text_content(Some(&cx.t(label, &[])));
            let items = list(&goals[side]);
            let total = count(&goals[total]);
            if total == 0 {
                cx.add(&box_, "p", "explain-goal-none")?
                    .set_text_content(Some(&cx.t("没有剩余目标", &[])));
                continue;
            }
            for goal in items {
                let pre = cx.add(&box_, "pre", "explain-goal")?;
                pre.set_attribute("tabindex", "0")?;
                pre.set_attribute("translate", "no")?;
                pre.set_text_content(Some(string(goal)));
            }
            if total > items.len() {
                cx.add(&box_, "p", "explain-goal-none")?
                    .set_text_content(Some(&cx.t(
                        "另有 {0} 个目标没有显示",
                        &[&(total - items.len()).to_string()],
                    )));
            }
        }
    }
    review_notes(cx, &body, notes, goals.is_some())?;
    Ok(Some(details))
}

fn uses(
    cx: &Context,
    parent: &Element,
    entries: &[Value],
    owned: &HashMap<&str, usize>,
    section: &str,
    step: &str,
) -> Result<(), JsValue> {
    if entries.is_empty() {
        return Ok(());
    }
    let group = cx.add(parent, "span", "explain-uses")?;
    cx.add(&group, "span", "")?
        .set_text_content(Some(&cx.t("用到", &[])));
    for (index, entry) in entries.iter().enumerate() {
        let name = string(&entry["name"]);
        let target = owned.get(name);
        let (place, hint) = match string(&entry["place"]) {
            "step" => ("step", "写在这一步引用的 Lean 里"),
            "declaration" => ("declaration", "写在这个声明的其他行里"),
            _ => (
                "implicit",
                "Lean 源码里没有直接写出这个名字，通过记号或自动化（如 simp）用到",
            ),
        };
        let hint = cx.t(hint, &[]);
        let class = format!(
            "explain-use place-{place}{}",
            if target.is_none() { " external" } else { "" }
        );
        let action = if target.is_some() {
            Some(("use", "跳到这个声明的讲解"))
        } else if !list(&entry["spans"]).is_empty() {
            Some(("use-lean", "在 Lean 中标出"))
        } else {
            None
        };
        let node = if let Some((action, description)) = action {
            let button = cx.action(&group, &class, action)?;
            button.set_attribute("data-section", section)?;
            button.set_attribute("data-step", step)?;
            button.set_attribute("data-use", &index.to_string())?;
            if let Some(target) = target {
                button.set_attribute("data-target", &target.to_string())?;
            }
            button.set_attribute("title", &format!("{} · {hint}", cx.t(description, &[])))?;
            button
        } else {
            let code = cx.add(&group, "code", &class)?;
            code.set_attribute("title", &hint)?;
            code
        };
        node.set_attribute("translate", "no")?;
        cx.label(&node, name)?;
        cx.add(&node, "span", "sr-only")?
            .set_text_content(Some(&cx.t("（{0}）", &[&hint])));
    }
    Ok(())
}
