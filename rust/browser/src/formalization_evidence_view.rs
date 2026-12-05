use crate::browser_translate::translated;
use js_sys::{Function, JSON};
use serde_json::Value;
use wasm_bindgen::prelude::*;
use web_sys::{Document, Element};

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

fn names(value: &Value, key: &str) -> String {
    items(value, key)
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

struct View {
    document: Document,
    translate: Function,
    rich: Function,
    date: Function,
}

impl View {
    fn add(&self, parent: &Element, tag: &str, class: &str) -> Result<Element, JsValue> {
        let node = self.document.create_element(tag)?;
        if !class.is_empty() {
            node.set_class_name(class);
        }
        parent.append_child(&node)?;
        Ok(node)
    }

    fn write(
        &self,
        parent: &Element,
        tag: &str,
        class: &str,
        content: &str,
    ) -> Result<Element, JsValue> {
        let node = self.add(parent, tag, class)?;
        node.set_text_content(Some(content));
        Ok(node)
    }

    fn t(&self, key: &str, args: &[&str]) -> String {
        translated(&self.translate, key, args)
    }

    fn label(&self, parent: &Element, tag: &str, class: &str, key: &str) -> Result<(), JsValue> {
        self.write(parent, tag, class, &self.t(key, &[]))?;
        Ok(())
    }

    fn prose(&self, parent: &Element, tag: &str, content: &str) -> Result<(), JsValue> {
        let node = self.add(parent, tag, "explain-rich")?;
        self.rich
            .call2(&JsValue::UNDEFINED, &node, &content.into())?;
        Ok(())
    }

    fn code(&self, parent: &Element, class: &str, content: &str) -> Result<(), JsValue> {
        self.write(parent, "code", class, content)?
            .set_attribute("translate", "no")
    }

    fn name(&self, parent: &Element, name: &str) -> Result<(), JsValue> {
        let code = self.add(parent, "code", "")?;
        code.set_attribute("translate", "no")?;
        for (index, part) in name.split_inclusive(['.', '_']).enumerate() {
            if index > 0 {
                self.add(&code, "wbr", "")?;
            }
            code.append_child(&self.document.create_text_node(part))?;
        }
        Ok(())
    }

    fn section(&self, parent: &Element, id: &str) -> Result<(Element, Element), JsValue> {
        let section = self.add(parent, "section", "explain-section")?;
        section.set_attribute("aria-labelledby", id)?;
        let header = self.add(&section, "header", "explain-section-head")?;
        Ok((section, header))
    }

    fn heading(&self, header: &Element, id: &str, heading: &str) -> Result<(), JsValue> {
        self.write(header, "h3", "", heading)?.set_id(id);
        Ok(())
    }

    fn prose_list(&self, parent: &Element, class: &str, values: &[Value]) -> Result<(), JsValue> {
        if !values.is_empty() {
            let list = self.add(parent, "ul", class)?;
            for value in values.iter().filter_map(Value::as_str) {
                self.prose(&list, "li", value)?;
            }
        }
        Ok(())
    }

    fn backtranslation(&self, host: &Element, back: &Value) -> Result<(), JsValue> {
        if back.is_null() {
            return Ok(());
        }
        let id = "formal-back-heading";
        let (section, header) = self.section(host, id)?;
        self.heading(&header, id, &self.t("盲回译", &[]))?;
        self.label(
            &header, "p", "formal-lead",
            "另一个模型只看 Lean 陈述（看不到原题，也看不到写作模型的说明），写出这份陈述说的数学；审核模型拿它和原题对照。",
        )?;
        self.prose(&section, "p", text(back, "mathematics"))?;
        for target in items(back, "targets") {
            let item = self.add(&section, "div", "formal-item")?;
            self.name(&item, text(target, "name"))?;
            self.prose(&item, "p", text(target, "mathematics"))?;
        }
        for (key, label) in [("assumptions", "假设"), ("definitions", "用到的定义")] {
            let values = items(back, key);
            if !values.is_empty() {
                self.label(&section, "p", "formal-label", label)?;
                self.prose_list(&section, "formal-list", values)?;
            }
        }
        Ok(())
    }

    fn plan(&self, host: &Element, plan: &Value) -> Result<(), JsValue> {
        if plan.is_null() {
            return Ok(());
        }
        let id = "formal-plan-heading";
        let (section, header) = self.section(host, id)?;
        self.heading(&header, id, &self.t("形式化计划", &[]))?;
        self.label(
            &header,
            "p",
            "formal-lead",
            "写 Lean 之前，规划模型从原题列出要陈述的结论、假设和定义，每项引用原文。",
        )?;
        for (key, label, content, detail) in [
            ("conclusions", "结论", "mathematics", Some("targets")),
            ("assumptions", "假设", "mathematics", None),
            ("definitions", "用到的定义", "mathematics", Some("names")),
            ("unresolved", "未能确定", "description", None),
        ] {
            let entries = items(plan, key);
            if entries.is_empty() {
                continue;
            }
            self.label(&section, "p", "formal-label", label)?;
            let list = self.add(&section, "ul", "formal-list")?;
            for entry in entries {
                let item = self.add(&list, "li", "")?;
                self.prose(&item, "span", text(entry, content))?;
                if let Some(detail) = detail {
                    let value = names(entry, detail);
                    if !value.is_empty() {
                        self.code(&item, "formal-detail", &value)?;
                    }
                }
                self.prose_list(&item, "formal-quotes", items(entry, "quotes"))?;
            }
        }
        Ok(())
    }

    fn coverage(&self, host: &Element, report: &Value) -> Result<(), JsValue> {
        let coverage = items(report, "coverage");
        if coverage.is_empty() {
            return Ok(());
        }
        let id = "formal-coverage-heading";
        let (section, header) = self.section(host, id)?;
        self.heading(&header, id, &self.t("原文覆盖", &[]))?;
        self.label(
            &header,
            "p",
            "formal-lead",
            if text(report, "semanticReview") == "not-performed" {
                "写作模型逐段说明原文由哪个定理陈述。"
            } else {
                "写作模型逐段说明原文由哪个定理陈述；审核模型看不到这些说明。"
            },
        )?;
        let list = self.add(&section, "ul", "formal-list")?;
        for entry in coverage {
            let item = self.add(&list, "li", "")?;
            let quote = self.write(&item, "blockquote", "formal-quote explain-rich", "")?;
            self.rich
                .call2(&JsValue::UNDEFINED, &quote, &text(entry, "original").into())?;
            let targets = names(entry, "targets");
            if !targets.is_empty() {
                self.code(&item, "formal-detail", &targets)?;
            }
            self.prose(&item, "p", text(entry, "explanation"))?;
        }
        Ok(())
    }

    fn review(&self, host: &Element, review: &Value, index: usize) -> Result<(), JsValue> {
        let id = format!("formal-review-{index}");
        let (section, header) = self.section(host, &id)?;
        let meta = self.add(&header, "div", "explain-section-meta")?;
        let verdict = text(review, "verdict");
        let (label, tone) = match verdict {
            "approved" => (self.t("通过", &[]), "passed"),
            "changes_requested" => (self.t("要求修改", &[]), "warning"),
            "unknown" => (self.t("无法判断", &[]), "warning"),
            other => (other.to_owned(), "warning"),
        };
        self.write(&meta, "span", &format!("badge {tone}"), &label)?;
        self.code(&meta, "", text(review, "reviewer"))?;
        self.heading(
            &header,
            &id,
            &self.t("审核 {0}", &[&(index + 1).to_string()]),
        )?;
        self.prose(&section, "p", text(review, "summary"))?;
        let list = self.add(&section, "ul", "formal-checks")?;
        for check in items(review, "checks") {
            let item = self.add(&list, "li", "")?;
            let name = text(check, "name");
            let key = match name {
                "domains" => "对象与取值范围",
                "assumptions" => "假设",
                "conclusions" => "结论",
                "definitions" => "用到的定义",
                "quantifierScope" => "量词范围",
                "instanceCoherence" => "类型类实例",
                "equivalent" => "与原题等价",
                "complete" => "完整",
                _ => name,
            };
            self.label(&item, "span", "", key)?;
            let value = text(check, "value");
            let (key, tone) = match value {
                "faithful" => ("一致", "passed"),
                "mismatch" => ("不一致", "failed"),
                "uncertain" => ("不确定", "warning"),
                "true" => ("通过", "passed"),
                "false" => ("未通过", "failed"),
                _ => (value, "warning"),
            };
            self.label(&item, "span", &format!("badge {tone}"), key)?;
        }
        self.prose_list(&section, "formal-list", items(review, "issues"))?;
        let fidelity = items(review, "fidelity");
        if !fidelity.is_empty() {
            let details = self.add(&section, "details", "explain-reviews")?;
            self.write(
                &details,
                "summary",
                "",
                &self.t("逐个定理对照原题 ({0})", &[&fidelity.len().to_string()]),
            )?;
            let list = self.add(&details, "ul", "")?;
            for entry in fidelity {
                let item = self.add(&list, "li", "")?;
                self.name(&item, text(entry, "target"))?;
                for (label, key) in [("原题", "sourceClaim"), ("Lean", "candidateClaim")] {
                    let line = self.add(&item, "p", "explain-rich")?;
                    self.label(&line, "span", "formal-pair-label", label)?;
                    line.append_child(&self.document.create_text_node(" "))?;
                    let phrase = self.add(&line, "span", "")?;
                    self.rich
                        .call2(&JsValue::UNDEFINED, &phrase, &text(entry, key).into())?;
                }
            }
        }
        Ok(())
    }

    fn footer(&self, host: &Element, report: &Value) -> Result<(), JsValue> {
        let facts = self.add(host, "dl", "facts explain-facts explain-footer")?;
        let date = self
            .date
            .call1(&JsValue::UNDEFINED, &text(report, "approvedAt").into())?
            .as_string()
            .unwrap_or_default();
        let effort = self.t(
            match text(report, "effort") {
                "none" => "不设置",
                "low" => "低",
                "medium" => "中",
                "high" => "高",
                "xhigh" => "很高",
                "max" => "最高",
                other => other,
            },
            &[],
        );
        let environment = self.t(
            if text(report, "environment") == "mathlib" {
                "Mathlib"
            } else {
                "标准库"
            },
            &[],
        );
        let rounds = report["rounds"].to_string();
        for (label, value, mono, wide) in [
            ("题目", text(report, "problemId"), true, false),
            ("环境", &environment, false, false),
            ("模型", text(report, "model"), true, false),
            ("推理强度", &effort, false, false),
            ("写作轮次", &rounds, false, false),
            ("通过时间", &date, false, false),
            ("Lean 工具链", text(report, "toolchain"), true, true),
            ("Mathlib 版本", text(report, "mathlibRevision"), true, true),
            ("证据摘要", text(report, "evidenceSha256"), true, true),
        ] {
            if label == "Mathlib 版本" && value.is_empty() {
                continue;
            }
            let fact = self.add(&facts, "div", if wide { "explain-fact-wide" } else { "" })?;
            self.label(&fact, "dt", "", label)?;
            self.write(&fact, "dd", if mono { "mono" } else { "" }, value)?;
        }
        Ok(())
    }
}

/// The evidence markup is shared by the hosted page and the self-contained report.
#[wasm_bindgen]
pub fn render_formalization_evidence(
    host: &Element,
    report: &JsValue,
    translate: Function,
    rich: Function,
    date: Function,
) -> Result<(), JsValue> {
    let source = String::from(JSON::stringify(report)?);
    let report: Value =
        serde_json::from_str(&source).map_err(|error| JsValue::from_str(&error.to_string()))?;
    render_evidence(host, &report, translate, rich, date)
}

pub(crate) fn render_evidence(
    host: &Element,
    report: &Value,
    translate: Function,
    rich: Function,
    date: Function,
) -> Result<(), JsValue> {
    let document = host.owner_document().ok_or("Missing report document")?;
    let view = View {
        document,
        translate,
        rich,
        date,
    };
    host.set_text_content(None);
    view.backtranslation(host, &report["backtranslation"])?;
    view.plan(host, &report["plan"])?;
    view.coverage(host, report)?;
    for (index, review) in items(report, "reviews").iter().enumerate() {
        view.review(host, review, index)?;
    }
    view.footer(host, report)
}
