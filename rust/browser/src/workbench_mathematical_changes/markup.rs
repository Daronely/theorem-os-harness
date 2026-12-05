use super::model::{
    ADVISORY_LABELS, BLOCKER_LABELS, OBLIGATION_LABELS, Observation, Receipt, array, flag, label,
    named_pairs, pairs, text,
};
use crate::{browser_translate::translated, markup_text::escape_html as escape};
use js_sys::{Date, Function};
use serde_json::Value;
use std::fmt::Write;
use wasm_bindgen::JsValue;

pub(super) struct Markup<'a> {
    pub translate: &'a Function,
    pub observed_time: &'a Function,
}

impl Markup<'_> {
    pub fn t(&self, key: &str, args: &[&str]) -> String {
        translated(self.translate, key, args)
    }

    fn label(&self, key: &str) -> String {
        escape(&self.t(key, &[]))
    }

    pub fn time(&self, at: i64) -> String {
        self.observed_time
            .call1(&JsValue::UNDEFINED, &(at as f64).into())
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_else(|| at.to_string())
    }

    pub fn help(&self, label: &str) -> String {
        format!(r#"<p class="collab-help">{}</p>"#, self.label(label))
    }

    pub fn row(&self, receipt: &Receipt) -> String {
        let kind = if receipt.baseline() {
            "观察基线"
        } else {
            "记录变化"
        };
        let tasks = if receipt.tasks.is_empty() {
            self.t("未记录具体任务", &[])
        } else {
            receipt.tasks.join(", ")
        };
        format!(
            r#"<span class="collab-math-meta"><time datetime="{}">{}</time><span>{}</span></span><strong>{}</strong><small>{}</small>"#,
            escape(&iso_time(receipt.at)),
            escape(&self.time(receipt.at)),
            self.label(kind),
            escape(&receipt.summary),
            escape(&tasks),
        )
    }

    pub fn details(&self, observation: &Observation, receipt: &Receipt) -> String {
        let raw = &receipt.raw;
        let mut html = format!("<h4>{}</h4>", escape(&receipt.summary));
        html.push_str(&self.help(
            "局部闭合、研究完成和路线就绪均不代替完整原题的独立验收。任务入口打开所保留的合同。",
        ));
        let kind = if receipt.baseline() {
            "观察基线"
        } else {
            "快照差异"
        };
        let environment = if flag(raw, "environmentChanged") {
            "已记录变化，未保存两侧环境摘要"
        } else {
            "未记录环境变化"
        };
        html.push_str(&self.facts(&[
            ("记录时间", self.time(receipt.at)),
            ("记录性质", self.t(kind, &[])),
            ("变化前快照", self.fact(raw, "beforeDigest")),
            ("变化后快照", self.fact(raw, "afterDigest")),
            ("环境变化", self.t(environment, &[])),
        ]));
        if receipt.baseline() {
            write!(
                html,
                r#"<p class="collab-notice">{}</p>"#,
                self.label("此条建立观察基线，不将当时已有的证明计为新闭合。")
            )
            .unwrap();
        } else {
            let key = &receipt.key;
            self.render_pairs(
                &mut html,
                "证明义务",
                &format!("{key}-obligations"),
                pairs(&raw["obligations"]),
                &OBLIGATION_LABELS,
                |item, key| self.obligation(observation, item, key),
            );
            self.render_pairs(
                &mut html,
                "原始目标前沿",
                &format!("{key}-frontiers"),
                named_pairs(&raw["goalFrontiers"], "goalId"),
                &[],
                |item, key| self.frontier(observation, item, key),
            );
            self.render_pairs(
                &mut html,
                "数学阻塞",
                &format!("{key}-blockers"),
                pairs(&raw["blockers"]),
                &BLOCKER_LABELS,
                |item, key| self.blocker(observation, item, key),
            );
            self.render_pairs(
                &mut html,
                "OR 路线",
                &format!("{key}-routes"),
                named_pairs(&raw["routes"], "routeId"),
                &[],
                |item, _| self.route(item),
            );
            self.render_pairs(
                &mut html,
                "提示性研究",
                &format!("{key}-advisory"),
                pairs(&raw["advisory"]),
                &ADVISORY_LABELS,
                |item, key| self.advisory(observation, item, key),
            );
        }
        html.push_str(&self.detail("原始变化记录", raw, &format!("math-raw-{}", receipt.key)));
        html
    }

    fn render_pairs<'a>(
        &self,
        output: &mut String,
        section: &str,
        key: &str,
        pairs: impl Iterator<Item = (&'a str, &'a Value, &'a Value)>,
        labels: &[(&str, &str)],
        render: impl Fn(&Value, &str) -> String,
    ) {
        for (index, (kind, before, after)) in pairs.enumerate() {
            if index == 0 {
                write!(output, "<h5>{}</h5>", self.label(section)).unwrap();
            }
            let title = label(kind, labels).map_or_else(|| escape(kind), |label| self.label(label));
            write!(output, r#"<article class="collab-math-delta"><strong>{title}</strong><div class="collab-math-sides">"#).unwrap();
            for (item, heading, suffix) in
                [(before, "变化前", "before"), (after, "变化后", "after")]
            {
                let rendered = if item.is_null() {
                    self.help("本侧无记录")
                } else {
                    render(item, &format!("{key}-{index}-{suffix}"))
                };
                write!(
                    output,
                    "<div><h6>{}</h6>{rendered}</div>",
                    self.label(heading)
                )
                .unwrap();
            }
            output.push_str("</div></article>");
        }
    }

    fn fact(&self, item: &Value, key: &str) -> String {
        item[key]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| self.t("未记录", &[]))
    }

    fn facts(&self, values: &[(&str, String)]) -> String {
        let mut result = String::from(r#"<dl class="collab-facts">"#);
        for (label, value) in values {
            write!(
                result,
                "<div><dt>{}</dt><dd>{}</dd></div>",
                self.label(label),
                escape(value)
            )
            .unwrap();
        }
        result.push_str("</dl>");
        result
    }

    fn detail(&self, label: &str, raw: &Value, key: &str) -> String {
        let value = raw
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| serde_json::to_string_pretty(raw).unwrap_or_default());
        format!(
            r#"<details class="collab-detail" data-detail-key="{}"><summary>{}</summary><pre class="collab-code" tabindex="0">{}</pre></details>"#,
            escape(key),
            self.label(label),
            escape(&value),
        )
    }

    fn yes(&self, yes: bool) -> String {
        self.t(if yes { "是" } else { "否" }, &[])
    }

    fn status(&self, key: &str) -> String {
        let label = match key {
            "none" => "尚无证明",
            "conditional" => "有条件结果",
            "checked" => "记录为已检查",
            "stale" => "旧版本证据",
            "unverified" => "未验证",
            "open" => "待解决",
            "parked" => "已停放",
            "reopened" => "已重开",
            "superseded" => "已被替代",
            "advisory" => "提示性材料",
            _ => return key.to_owned(),
        };
        self.t(label, &[])
    }

    fn listed(&self, items: &Value, empty: &str) -> String {
        let values = array(items)
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        if values.is_empty() {
            self.t(empty, &[])
        } else {
            values
        }
    }

    fn task_link(&self, observation: &Observation, item: &Value, key: &str) -> String {
        let task = text(item, "taskId");
        let digest = item["taskDigest"].as_str();
        let link = match digest
            .filter(|value| !value.is_empty())
            .and_then(|digest| observation.matches(task, digest))
        {
            Some(historical) => format!(
                r#"<button type="button" class="text-button collab-reference" data-collab-task="{}" data-task-version="{}" data-focus-key="math-task-{}">{}{}</button>"#,
                escape(task),
                escape(digest.unwrap_or_default()),
                escape(key),
                escape(task),
                self.label(if historical {
                    " · 历史合同"
                } else {
                    " · 任务合同"
                }),
            ),
            None => format!(
                "<span>{} · {}</span>",
                escape(task),
                self.label(if digest.is_some_and(|digest| !digest.is_empty()) {
                    "合同未保留"
                } else {
                    "版本未记录"
                }),
            ),
        };
        let digest = digest
            .map(escape)
            .unwrap_or_else(|| self.label("未记录版本"));
        format!(r#"<div class="collab-math-reference">{link}<code>{digest}</code></div>"#)
    }

    fn links(&self, observation: &Observation, items: &[Value], key: &str) -> String {
        let mut result = String::from(r#"<div class="collab-reference-list">"#);
        for (index, item) in items.iter().enumerate() {
            result.push_str(&self.task_link(observation, item, &format!("{key}-{index}")));
        }
        result.push_str("</div>");
        result
    }

    fn obligation(&self, observation: &Observation, item: &Value, key: &str) -> String {
        let mut html = self.task_link(observation, item, key);
        let coverage = match text(item, "referenceCoverage") {
            "available" => self.t("引用齐全", &[]),
            "missing" => self.t("引用缺失", &[]),
            _ => self.fact(item, "referenceCoverage"),
        };
        html.push_str(&self.facts(&[
            ("记录证明", self.status(text(item, "recordedProof"))),
            ("局部闭合", self.yes(flag(item, "closed"))),
            ("分组", self.fact(item, "groupId")),
            ("引用覆盖", coverage),
            ("数学证据摘要", self.fact(item, "evidenceDigest")),
        ]));
        let conditions = array(&item["conditions"]);
        if !conditions.is_empty() {
            write!(html, "<p>{}</p>", self.label("未完成条件")).unwrap();
            html.push_str(&self.links(observation, conditions, &format!("{key}-conditions")));
        }
        html
    }

    fn frontier(&self, observation: &Observation, item: &Value, key: &str) -> String {
        let mut html = self.task_link(observation, item, key);
        html.push_str(&self.help(if flag(item, "closed") {
            "记录中局部闭合"
        } else {
            "目标尚未闭合"
        }));
        let refs = |items: &[Value], suffix: &str| {
            if items.is_empty() {
                self.help("未记录开放前沿")
            } else {
                self.links(observation, items, &format!("{key}-{suffix}"))
            }
        };
        let dependencies = |item: &Value| {
            escape(&self.t(
                "缺失依赖：{0}",
                &[&self.listed(&item["missingDependencies"], "未记录")],
            ))
        };
        let alternatives = array(&item["alternatives"]);
        if item["routeCombination"] == "any" && !alternatives.is_empty() {
            write!(html, "<p>{}</p>", self.label("OR：路线择一")).unwrap();
            for (index, route) in alternatives.iter().enumerate() {
                let parked = self.t(
                    "停放依据：{0}",
                    &[&self.listed(&route["parkedBy"], "未记录")],
                );
                write!(
                    html, r#"<div class="collab-frontier-route"><strong>{}</strong>{}<p>{}</p><p>{}</p></div>"#,
                    escape(text(route, "routeId")), refs(array(&route["frontier"]), &format!("alternative-{index}")),
                    dependencies(route), escape(&parked),
                ).unwrap();
            }
        } else {
            html.push_str(&refs(array(&item["frontier"]), "frontier"));
        }
        write!(html, r#"<p class="collab-help">{}</p>"#, dependencies(item)).unwrap();
        html
    }

    fn blocker(&self, observation: &Observation, item: &Value, key: &str) -> String {
        let mut html = self.task_link(observation, item, key);
        write!(html, "<p>{}</p>", escape(text(item, "mechanism"))).unwrap();
        html.push_str(&self.facts(&[
            ("阻塞 ID", self.fact(item, "id")),
            ("状态", self.status(text(item, "status"))),
            ("作用范围", self.fact(item, "scope")),
            ("路线", self.fact(item, "routeId")),
            ("证据性质", self.status(text(item, "evidenceStatus"))),
        ]));
        html.push_str(&self.detail("重开条件", &item["reopenOn"], &format!("{key}-reopen")));
        if let Some(reason) = item["reopenedReason"].as_str().filter(|s| !s.is_empty()) {
            write!(html, "<p>{}</p>", escape(reason)).unwrap();
        }
        let empty = Value::Array(Vec::new());
        let references = item
            .get("evidenceRefs")
            .filter(|value| !value.is_null())
            .unwrap_or(&empty);
        html.push_str(&self.detail("原始提示引用", references, &format!("{key}-refs")));
        html
    }

    fn route(&self, item: &Value) -> String {
        let mut html = self.facts(&[
            ("路线", self.fact(item, "routeId")),
            ("目标 ID", self.fact(item, "targetTaskId")),
            ("收尾引理 ID", self.fact(item, "closingTaskId")),
            ("前提 AND", self.listed(&item["prerequisiteTaskIds"], "无")),
            (
                "剩余前提",
                self.listed(&item["remainingPrerequisiteTaskIds"], "无"),
            ),
            ("记录就绪", self.yes(flag(item, "ready"))),
            ("收尾记录", self.status(text(item, "closingStatus"))),
            ("目标记录", self.status(text(item, "targetStatus"))),
            ("连接记录", self.fact(item, "connection")),
            (
                "引用覆盖缺失",
                self.listed(&item["referenceCoverageMissing"], "无"),
            ),
            ("停放依据", self.listed(&item["parkedBy"], "无")),
        ]);
        html.push_str(&self.help("本路线记录只保存任务 ID，未据此推定历史合同版本。"));
        html
    }

    fn advisory(&self, observation: &Observation, item: &Value, key: &str) -> String {
        let kind = match text(item, "kind") {
            "sketch" => self.t("草图", &[]),
            "research" => self.t("研究", &[]),
            _ => self.fact(item, "kind"),
        };
        let mut html = self.task_link(observation, item, key);
        html.push_str(&self.facts(&[
            ("类型", kind),
            ("研究记录完成", self.yes(flag(item, "completed"))),
            ("发现文字摘要", self.fact(item, "findingDigest")),
        ]));
        html.push_str(&self.help("本记录保存文字摘要，发现全文请另查交付材料。"));
        html
    }
}

pub(super) fn iso_time(at: i64) -> String {
    let date = Date::new(&(at as f64).into());
    if date.get_time().is_finite() {
        String::from(date.to_iso_string())
    } else {
        at.to_string()
    }
}
