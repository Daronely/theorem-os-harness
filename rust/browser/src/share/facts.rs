use super::{Fact, Formalization, Page, Share};
use js_sys::{Date, Math, Number, Object, Reflect};
use wasm_bindgen::JsValue;

impl Page {
    pub(super) fn show_confirmation(&self, form: &Formalization) {
        let label = if form.review_mode.as_deref() == Some("direct") {
            "Lean 编译通过"
        } else {
            match form.confirmation.as_deref() {
                Some("manual") => "原题含义：分享者已确认 Lean 陈述。",
                Some("pending") => "原题含义：后台审核中；代码与已有 Lean 验收结果可继续使用。",
                Some("rejected") => "原题含义：审核要求修改陈述；已有代码与证明对应此候选。",
                Some("interrupted") => {
                    "原题含义：审核已停止，尚未审核通过；已有代码与 Lean 验收结果已保留。"
                }
                Some("superseded") => "原题含义：此陈述已被新版本替代；已有代码与证明对应旧候选。",
                Some("automatic") => "原题含义：模型审核通过，未经人工确认。",
                _ => "原题含义：未记录确认方式，请核对 Lean 陈述。",
            }
        };
        self.el("share-confirmation")
            .set_text_content(Some(&self.t(label, &[])));
    }

    pub(super) fn show_facts(&self, share: &Share) -> Result<(), JsValue> {
        let locale = if self.english { "en-US" } else { "zh-CN" };
        let time = Object::new();
        for (key, value) in [
            ("year", "numeric"),
            ("month", "long"),
            ("day", "numeric"),
            ("hour", "2-digit"),
            ("minute", "2-digit"),
        ] {
            Reflect::set(&time, &key.into(), &value.into())?;
        }
        Reflect::set(&time, &"hour12".into(), &JsValue::FALSE)?;
        let date_time = |value: &str| {
            let date = Date::new(&value.into());
            if date.get_time().is_finite() {
                String::from(date.to_locale_string(locale, &time))
            } else {
                value.to_owned()
            }
        };
        let effort = match share.effort.as_str() {
            "none" => "不设置",
            "low" => "低",
            "medium" => "中",
            "high" => "高",
            "xhigh" => "很高",
            "max" => "最高",
            _ => "",
        };
        let environment = if share.environment == "mathlib" {
            "Mathlib".to_owned()
        } else {
            self.t("Lean 标准库", &[])
        };
        let facts = self.el("share-facts");
        let row = |label: String, value: &str, class: &str| {
            let entry = self.tagged("div", "", "");
            self.append(&entry, &self.tagged("dt", "", &label));
            self.append(&entry, &self.tagged("dd", class, value));
            self.append(&facts, &entry);
        };
        row(self.t("证明环境", &[]), &environment, "");
        row(self.t("模型", &[]), &share.model, "mono");
        let effort = if effort.is_empty() {
            share.effort.clone()
        } else {
            self.t(effort, &[])
        };
        row(self.t("推理强度", &[]), &effort, "");
        row(self.t("Agent 数量", &[]), &share.workers.to_string(), "");
        for fact in &share.metrics {
            let (label, value) = self.metric(fact);
            row(label, &value, "");
        }
        row(
            self.t("完成时间", &[]),
            &date_time(share.finished_at.as_deref().unwrap_or(&share.created_at)),
            "",
        );
        row(self.t("分享时间", &[]), &date_time(&share.shared_at), "");
        Ok(())
    }

    fn metric(&self, fact: &Fact) -> (String, String) {
        let label = super::localize_text(self.english, &fact.label).into_owned();
        let value = Number::parse_float(&fact.value);
        let text = if value.is_finite() && label == self.t("求解耗时", &[]) {
            let seconds = ((value * 1000.0).max(0.0) / 1000.0).floor();
            let minutes = (seconds / 60.0).floor();
            let hours = (minutes / 60.0).floor();
            if seconds < 60.0 {
                self.t("{0} 秒", &[&number(seconds)])
            } else if minutes < 60.0 {
                if seconds % 60.0 == 0.0 {
                    self.t("{0} 分钟", &[&number(minutes)])
                } else {
                    self.t(
                        "{0} 分 {1} 秒",
                        &[&number(minutes), &number(seconds % 60.0)],
                    )
                }
            } else if minutes % 60.0 == 0.0 {
                self.t("{0} 小时", &[&number(hours)])
            } else {
                self.t(
                    "{0} 小时 {1} 分",
                    &[&number(hours), &number(minutes % 60.0)],
                )
            }
        } else if value.is_finite() && label == self.t("总 Token", &[]) {
            tokens(value, self.english)
        } else {
            fact.value.clone()
        };
        (label, text)
    }
}

fn number(value: f64) -> String {
    Number::from(value)
        .to_string_with_radix(10)
        .map(String::from)
        .unwrap_or_default()
}

fn decimal(value: f64) -> String {
    Number::from(value)
        .to_fixed(1)
        .map(String::from)
        .unwrap_or_default()
}

fn tokens(value: f64, english: bool) -> String {
    if english {
        if value >= 1e6 {
            format!("{}M", decimal(value / 1e6))
        } else if value >= 1e4 {
            format!("{}K", number(Math::round(value / 1e3)))
        } else {
            number(value)
        }
    } else if value >= 1e8 {
        format!("{} 亿", decimal(value / 1e8))
    } else if value >= 1e6 {
        format!("{} 万", number(Math::round(value / 1e4)))
    } else if value >= 1e4 {
        format!("{} 万", decimal(value / 1e4).trim_end_matches(".0"))
    } else {
        number(value)
    }
}
