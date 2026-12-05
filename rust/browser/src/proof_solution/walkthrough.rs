use super::{
    AcceptedProof, Check, Step, Walkthrough, anchor, escape_html, focused_href, number, route, text,
};
use std::{collections::HashMap, fmt::Write};
use wasm_bindgen::JsValue;

struct Reader<'a> {
    walkthrough: &'a Walkthrough,
    proof: &'a AcceptedProof<'a>,
    task_labels: &'a HashMap<String, String>,
    english: bool,
    research_href: &'a str,
    positions: HashMap<&'a str, usize>,
    stages: HashMap<&'a str, usize>,
    lines: Vec<&'a str>,
}

pub(super) fn render(
    walkthrough: &Walkthrough,
    proof: &AcceptedProof<'_>,
    task_labels: &HashMap<String, String>,
    english: bool,
    research_href: &str,
) -> Result<String, JsValue> {
    let reader = Reader {
        walkthrough,
        proof,
        task_labels,
        english,
        research_href,
        positions: walkthrough
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| (step.id.as_str(), index))
            .collect(),
        stages: walkthrough
            .stages
            .iter()
            .enumerate()
            .flat_map(|(index, stage)| stage.step_ids.iter().map(move |id| (id.as_str(), index)))
            .collect(),
        lines: proof.source.code.split('\n').collect(),
    };
    let mut out = String::new();
    reader.header(&mut out);
    reader.controls(&mut out);
    for (index, step) in walkthrough.steps.iter().enumerate() {
        reader.step(&mut out, index, step)?;
    }
    out.push_str("</ol></div></div></div>");
    Ok(out)
}

impl Reader<'_> {
    fn header(&self, out: &mut String) {
        let english = self.english;
        let walkthrough = self.walkthrough;
        let count = walkthrough.steps.len();
        let lines: usize = walkthrough
            .steps
            .iter()
            .map(|step| step.derivation.len())
            .sum();
        let amount = if english {
            format!("{count} steps · {lines} lines")
        } else {
            format!("{count} 步 · {lines} 行推导")
        };
        let notation = walkthrough
            .notation
            .as_ref()
            .map_or_else(String::new, |notation| {
                format!(
                    r#"<p class="proof-walkthrough-notation">{}</p>"#,
                    notation.html(english)
                )
            });
        write!(out, r#"<div class="proof-walkthrough" data-proof-walkthrough="{record}" data-proof-sha="{digest}" data-proof-reading="linear">
    <header class="proof-walkthrough-intro"><div class="proof-walkthrough-heading workflow-section-heading"><h5 tabindex="-1">{title}</h5></div>
      <p class="proof-walkthrough-strategy">{strategy}</p>
      <div class="proof-walkthrough-meta"><span>{amount}</span><section class="proof-walkthrough-problem"><p class="proof-walkthrough-goal">{goal}</p>{notation}</section></div>
      <ol class="proof-overview" aria-label="{outline}">"#,
            record = escape_html(&walkthrough.record_id),
            digest = escape_html(&walkthrough.proof_sha256),
            title = walkthrough.title.html(english),
            strategy = walkthrough.strategy.html(english),
            goal = walkthrough.goal.html(english),
            outline = text(english, "证明主线", "Proof outline"),
        ).unwrap();
        for (index, stage) in walkthrough.stages.iter().enumerate() {
            let (Some(first), Some(last)) = (stage.step_ids.first(), stage.step_ids.last()) else {
                continue;
            };
            let (Some(&start), Some(&end)) = (
                self.positions.get(first.as_str()),
                self.positions.get(last.as_str()),
            ) else {
                continue;
            };
            let range = if start == end {
                number(start)
            } else {
                format!("{}–{}", number(start), number(end))
            };
            write!(out, r#"<li><button type="button" data-proof-overview-stage="{index}" data-proof-overview-steps="{ids}" data-global-scroll="{target}" aria-controls="{target}"{current}><span class="proof-overview-range">{range}</span><span class="proof-overview-copy"><strong>{title}</strong><span>{summary}</span></span><span class="proof-overview-link" aria-hidden="true">↗</span></button></li>"#,
                ids = escape_html(&stage.step_ids.join(" ")),
                target = anchor(first),
                current = if index == 0 { r#" aria-current="step""# } else { "" },
                title = stage.title.html(english),
                summary = stage.summary.html(english),
            ).unwrap();
        }
        out.push_str("</ol></header>");
    }

    fn controls(&self, out: &mut String) {
        let english = self.english;
        let walkthrough = self.walkthrough;
        let first = &walkthrough.steps[0];
        let next = walkthrough.steps.get(1).unwrap_or(first);
        write!(out, r#"<div class="proof-reading-layout"><aside class="proof-route-sidebar">{route}</aside><div class="proof-reading-content">
    <nav class="proof-reading-bar" aria-label="{aria}"><button type="button" data-proof-reader="previous" data-global-scroll="" aria-label="{previous}" disabled>←</button><span data-proof-reading-count>01 / {count}</span><span data-proof-reading-title>{title}</span><button type="button" data-proof-reader="next" data-global-scroll="{target}" data-next-label="{next_label}" data-acceptance-label="{acceptance}" aria-label="{next_label}">→</button></nav>
    <ol class="proof-walkthrough-steps">"#,
            route = route::render(walkthrough, english, false),
            aria = text(english, "阅读位置", "Reading position"),
            previous = text(english, "上一步", "Previous step"),
            count = number(walkthrough.steps.len() - 1),
            title = first.title.html(english),
            target = anchor(&next.id),
            next_label = text(english, "下一步", "Next step"),
            acceptance = text(english, "查看原题验收", "Inspect original-problem acceptance"),
        ).unwrap();
    }

    fn step(&self, out: &mut String, index: usize, step: &Step) -> Result<(), JsValue> {
        let english = self.english;
        let id = escape_html(&step.id);
        let target = anchor(&step.id);
        let mut stage_label = String::new();
        let stage_index = self
            .stages
            .get(step.id.as_str())
            .copied()
            .unwrap_or_default();
        if let Some(stage) = self.walkthrough.stages.get(stage_index)
            && stage.step_ids.first() == Some(&step.id)
        {
            write!(
                stage_label,
                r#"<p class="proof-walkthrough-stage-label">{} {} · {}</p>"#,
                text(english, "阶段", "Part"),
                stage_index + 1,
                stage.title.html(english)
            )
            .unwrap();
        }
        write!(out, r#"<li class="proof-walkthrough-step" id="{target}" data-proof-derivation="{id}" data-proof-reading-stage="{stage_index}">{stage_label}<header><span>{number}</span><h5 tabindex="-1">{title}</h5></header>"#,
            number = number(index), title = step.title.html(english)).unwrap();
        self.neighbors(out, step, true);
        write!(out, r#"<p class="proof-walkthrough-given"><span>{given_label}</span>{given}</p>
        <div class="proof-walkthrough-claim"><span>{claim_label}</span><p>{claim}</p></div>
        {figure}
        <div class="proof-walkthrough-reason"><h6>{derivation}</h6><ol class="proof-walkthrough-calculation" aria-label="{lines}">"#,
            given_label = text(english, "已知", "Given"),
            given = step.given.html(english),
            claim_label = text(english, "这一步推出", "This step establishes"),
            claim = step.claim.html(english),
            figure = step.figure_html.as_ref().map_or("", |figure| figure.get(english)),
            derivation = text(english, "怎样推出", "Derivation"),
            lines = text(english, "逐行推导", "Derivation line by line"),
        ).unwrap();
        for (line_index, line) in step.derivation.iter().enumerate() {
            let step_num = index + 1;
            let line_num = line_index + 1;
            write!(out, r#"<li data-proof-calculation="{id}:{line_num}"><span aria-hidden="true">{step_num}.{line_num}</span><div><p class="proof-walkthrough-statement">{}</p><p class="proof-walkthrough-justification">{}</p></div></li>"#,
                line.statement.html(english), line.reason.html(english)).unwrap();
        }
        let next = if let Some(next) = self.walkthrough.steps.get(index + 1) {
            format!(
                r#"<button data-global-scroll="{}">{} {} →</button>"#,
                anchor(&next.id),
                text(english, "接着读", "Continue"),
                number(index + 1)
            )
        } else {
            format!(
                r#"<button data-global-scroll="global-review">{} →</button>"#,
                text(english, "原题验收", "Original-problem acceptance")
            )
        };
        write!(out, r#"</ol><details class="proof-walkthrough-explanation"><summary>{reason}</summary><p>{because}</p></details></div>
        <div class="proof-walkthrough-next"><span aria-hidden="true">↓</span><p>{next_text}</p>{next}</div>"#,
            reason = text(english, "连起来看", "How these lines fit together"),
            because = step.because.html(english), next_text = step.next.html(english)).unwrap();
        self.neighbors(out, step, false);
        self.evidence(out, step);
        write!(out, r#"<footer class="proof-walkthrough-links"><button type="button" data-action="copy-link" data-proof-copy-reading="{target}">{}</button>"#,
            text(english, "复制此处链接", "Copy link here")).unwrap();
        if !self.research_href.is_empty() {
            let step_anchor = format!("proof-derivation-{}", step.id);
            write!(out, r#"<a class="proof-reading-research" data-proof-position-research="{target}" href="{}">{} ↗</a>"#,
                escape_html(&focused_href(self.research_href, &step_anchor)?),
                text(english, "围绕这一步研究", "Research this step"),
            ).unwrap();
        }
        out.push_str("</footer></li>");
        Ok(())
    }

    fn neighbors(&self, out: &mut String, step: &Step, inputs: bool) {
        let steps = &self.walkthrough.steps;
        let (neighbors, class, aria, caption, attribute, arrow): (_, _, _, _, _, _) = if inputs {
            let nodes: Vec<_> = step
                .depends_on
                .iter()
                .filter_map(|id| self.positions.get(id.as_str()))
                .map(|&index| (index, &steps[index]))
                .collect();
            (
                nodes,
                "inputs",
                text(
                    self.english,
                    "这一步用到的结论",
                    "Earlier results used in this step",
                ),
                text(self.english, "用到", "Uses"),
                "dependency",
                '↑',
            )
        } else {
            let nodes: Vec<_> = steps
                .iter()
                .enumerate()
                .filter(|(_, peer)| peer.depends_on.contains(&step.id))
                .collect();
            (
                nodes,
                "outputs",
                text(
                    self.english,
                    "使用本步结论的后续步骤",
                    "Later steps that use this result",
                ),
                text(self.english, "此结论用于", "This result is used in"),
                "consumer",
                '↗',
            )
        };
        if neighbors.is_empty() {
            return;
        }
        write!(
            out,
            r#"<nav class="proof-walkthrough-{class}" aria-label="{aria}"><span>{caption}</span>"#
        )
        .unwrap();
        for (index, peer) in neighbors {
            write!(out, r#"<button data-proof-{attribute}="{id}" data-global-scroll="{target}"><span>{number}</span>{title} {arrow}</button>"#,
                id = escape_html(&peer.id), target = anchor(&peer.id), number = number(index),
                title = peer.title.html(self.english),
            ).unwrap();
        }
        out.push_str("</nav>");
    }

    fn destination(&self, node: &str, step: Option<&str>) -> String {
        let mut output = format!(
            r#"data-global-run="{}" data-global-node="{}""#,
            escape_html(&self.proof.run.run_id),
            escape_html(node)
        );
        if let Some(step) = step {
            write!(output, r#" data-global-step="{}""#, escape_html(step)).unwrap();
        }
        output
    }

    fn evidence(&self, out: &mut String, step: &Step) {
        let english = self.english;
        let evidence = &step.evidence;
        let excerpt = &evidence.source;
        write!(out, r#"<details class="proof-walkthrough-source" data-proof-source-lines="{start}:{end}"><summary>{label}<span>{file}:{start}–{end}</span></summary><div class="proof-walkthrough-declarations">"#,
            start = excerpt.line, end = excerpt.end_line,
            file = escape_html(&excerpt.name), label = text(english, "证明依据", "Proof evidence")).unwrap();
        for theorem in &evidence.theorems {
            write!(out, "<code>{}</code>", escape_html(theorem)).unwrap();
        }
        write!(out, r#"</div><ol start="{}">"#, excerpt.line).unwrap();
        let start = excerpt.line.saturating_sub(1).min(self.lines.len());
        let end = excerpt.end_line.min(self.lines.len());
        for line in self.lines.get(start..end).unwrap_or_default() {
            write!(
                out,
                "<li><code>{}</code></li>",
                if line.is_empty() {
                    " ".to_owned()
                } else {
                    escape_html(line)
                }
            )
            .unwrap();
        }
        let original_id = &self.proof.original.id;
        write!(out, r#"</ol><footer class="proof-walkthrough-links"><button class="proof-walkthrough-source-open" {destination} data-global-code="source" data-walkthrough-source-check="{original}">{label} ↗</button>"#,
            destination = self.destination("original", Some(&format!("check:{original_id}"))),
            original = escape_html(original_id),
            label = text(english, "打开已检查的完整源码", "Open the complete checked source")).unwrap();
        for task in &evidence.task_ids {
            let label = self.task_labels.get(task).unwrap_or(task);
            write!(
                out,
                "<button {}>{} ↗</button>",
                self.destination(&format!("task:{task}"), None),
                escape_html(label)
            )
            .unwrap();
        }
        let deliveries = self.proof.run.deliveries.as_deref().unwrap_or_default();
        for (index, id) in evidence.delivery_ids.iter().enumerate() {
            let Some(delivery) = deliveries.iter().find(|value| value.id == *id) else {
                continue;
            };
            let node = delivery
                .task_id
                .as_ref()
                .map(|id| format!("task:{id}"))
                .unwrap_or_else(|| {
                    if delivery.kind == "review" {
                        "review"
                    } else {
                        "problem"
                    }
                    .to_owned()
                });
            let ordinal = if evidence.delivery_ids.len() > 1 {
                format!(" {}", index + 1)
            } else {
                String::new()
            };
            write!(
                out,
                "<button {}>{}{ordinal} ↗</button>",
                self.destination(&node, Some(&format!("delivery:{id}"))),
                text(english, "研究记录", "Research record")
            )
            .unwrap();
        }
        let checks = self.proof.run.checks.as_deref().unwrap_or_default();
        for id in evidence.check_ids.iter().filter(|id| *id != original_id) {
            let Some(Check { scope, task_id, .. }) = checks.iter().find(|value| value.id == *id)
            else {
                continue;
            };
            let node = if scope == "original" {
                "original".to_owned()
            } else if let Some(task) = task_id {
                format!("task:{task}")
            } else {
                "problem".to_owned()
            };
            write!(
                out,
                "<button {}>{}</button>",
                self.destination(&node, Some(&format!("check:{id}"))),
                text(english, "相关检查", "Related check")
            )
            .unwrap();
        }
        out.push_str("</footer></details>");
    }
}
