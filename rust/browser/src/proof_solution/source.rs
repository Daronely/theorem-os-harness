use super::{AcceptedProof, Process, escape_html, focused_href, number, text};
use serde::Deserialize;
use std::fmt::Write;
use wasm_bindgen::JsValue;

#[derive(Deserialize)]
pub(super) struct SourceRoute {
    files: Vec<File>,
}

impl SourceRoute {
    fn proof_file(&self, digest: &str) -> Option<&File> {
        self.files.iter().find(|file| file.sha256 == digest)
    }

    pub(super) fn names(&self, digest: &str) -> Vec<&str> {
        self.proof_file(digest)
            .into_iter()
            .flat_map(|file| file.declarations.iter().map(|item| item.name.as_str()))
            .collect()
    }
}

#[derive(Deserialize)]
struct File {
    sha256: String,
    declarations: Vec<Declaration>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Declaration {
    id: String,
    name: String,
    kind: String,
    line: usize,
    end_line: usize,
    references: Vec<String>,
}

impl Declaration {
    fn short_name(&self) -> String {
        escape_html(self.name.rsplit('.').next().unwrap_or(&self.name))
    }

    fn source_code(&self, lines: &[&str]) -> String {
        let start = self.line.saturating_sub(1).min(lines.len());
        let end = self.end_line.min(lines.len());
        escape_html(&lines.get(start..end).unwrap_or_default().join("\n"))
    }

    fn body(
        &self,
        lines: &[&str],
        id: &str,
        english: bool,
        research_href: &str,
    ) -> Result<String, JsValue> {
        let research = if research_href.is_empty() {
            String::new()
        } else {
            format!(
                r#"<a class="proof-reading-research" data-proof-position-research="{id}" href="{}">{} ↗</a>"#,
                escape_html(&focused_href(research_href, id)?),
                text(english, "围绕此处研究", "Research this declaration")
            )
        };
        Ok(format!(
            r#"<p class="process-code-meta">Submission.lean:{line}–{end}</p><pre class="process-code" tabindex="0"><code data-proof-source-code>{code}</code></pre><div class="process-targets"><code>{name}</code></div><div class="proof-walkthrough-links"><button type="button" data-action="copy-link" data-proof-copy-reading="{id}">{copy}</button>{research}</div>"#,
            line = self.line,
            end = self.end_line,
            code = self.source_code(lines),
            name = escape_html(&self.name),
            copy = text(english, "复制此处链接", "Copy link here"),
        ))
    }
}

fn declaration_id(group: &str, index: usize) -> String {
    format!("proof-source-{group}-{}", index + 1)
}

fn index_links(output: &mut String, group: &str, items: &[&Declaration]) {
    output.push_str("<ul>");
    for (index, declaration) in items.iter().enumerate() {
        write!(output, r#"<li><button type="button" data-global-scroll="{}"><code>{}</code><span>{}–{}</span></button></li>"#,
            declaration_id(group, index), declaration.short_name(), declaration.line, declaration.end_line).unwrap();
    }
    output.push_str("</ul>");
}

fn definitions(
    output: &mut String,
    target: &Declaration,
    helpers: &[&Declaration],
    lines: &[&str],
    english: bool,
) {
    let used: Vec<_> = helpers
        .iter()
        .enumerate()
        .filter(|(_, helper)| helper.kind == "definition" && target.references.contains(&helper.id))
        .collect();
    if used.is_empty() {
        return;
    }
    write!(
        output,
        r#"<div class="proof-used-definitions" data-proof-used-definitions><p>{}</p>"#,
        text(english, "此处用到的定义", "Definitions used here")
    )
    .unwrap();
    for (index, item) in used {
        write!(output, r#"<details data-proof-used-definition="{name}"><summary><code>{short}</code></summary><pre class="process-code" tabindex="0"><code>{code}</code></pre><button type="button" data-proof-definition-jump data-global-scroll="{id}">{jump} ↗</button></details>"#,
            name = escape_html(&item.name),
            short = item.short_name(),
            code = item.source_code(lines),
            id = declaration_id("helper", index),
            jump = text(english, "转到完整定义", "Go to the definition"),
        ).unwrap();
    }
    output.push_str("</div>");
}

pub(super) fn render(
    process: &Process<'_>,
    proof: &AcceptedProof<'_>,
    english: bool,
    href: &str,
    mathematics_html: &str,
) -> Result<String, JsValue> {
    let file = process
        .source_route
        .as_ref()
        .and_then(|route| route.proof_file(&proof.campaign.proof_sha256));
    let (targets, helpers): (Vec<_>, Vec<_>) = file
        .into_iter()
        .flat_map(|file| &file.declarations)
        .partition(|declaration| proof.campaign.targets.contains(&declaration.name));
    let lines: Vec<_> = proof.source.code.split('\n').collect();
    let note = if mathematics_html.is_empty() {
        text(
            english,
            "以下直接阅读已验收 Lean 源码中的目标声明及证明，按源码顺序排列；此题尚无逐步数学讲解。",
            "Read the target declarations and proofs from the accepted Lean source, in source order. A step-by-step mathematical explanation is not yet available.",
        )
    } else {
        text(
            english,
            "以下按源码顺序阅读已验收 Lean 目标声明及证明。",
            "Read the accepted Lean target declarations and proofs below, in source order.",
        )
    };
    let mut output = format!(
        r#"{mathematics_html}<section class="proof-reading-content" data-proof-source-reading><p class="workflow-prose">{note}</p>"#
    );
    if !targets.is_empty() || !helpers.is_empty() {
        write!(output, r#"<details class="proof-source-index"><summary>{index_label} <span>{targets} / {helpers}</span></summary><nav aria-label="{aria}"><h5>{targets_label}</h5>"#,
            index_label = text(english, "目标与辅助定义索引", "Target and definition index"),
            targets = targets.len(),
            helpers = helpers.len(),
            aria = text(english, "已验收源码声明", "Accepted source declarations"),
            targets_label = text(english, "证明目标", "Proof targets"),
        ).unwrap();
        index_links(&mut output, "target", &targets);
        if !helpers.is_empty() {
            write!(
                output,
                "<h5>{}</h5>",
                text(
                    english,
                    "辅助声明与定义",
                    "Supporting declarations and definitions"
                )
            )
            .unwrap();
            index_links(&mut output, "helper", &helpers);
        }
        output.push_str("</nav></details>");
    }
    if targets.is_empty() {
        write!(output, r#"<pre class="process-code" tabindex="0"><code data-proof-source-code>{}</code></pre>"#, escape_html(&proof.source.code)).unwrap();
    } else {
        output.push_str(r#"<ol class="proof-walkthrough-steps">"#);
        for (index, item) in targets.iter().enumerate() {
            let id = declaration_id("target", index);
            write!(output, r#"<li class="proof-walkthrough-step" id="{id}" data-proof-source-declaration="{name}" data-proof-source-lines="{line}:{end}"><header><span>{number}</span><h5 tabindex="-1">{short}</h5></header>{body}"#,
                name = escape_html(&item.name),
                line = item.line,
                end = item.end_line,
                number = number(index),
                short = item.short_name(),
                body = item.body(&lines, &id, english, href)?,
            ).unwrap();
            definitions(&mut output, item, &helpers, &lines, english);
            output.push_str("</li>");
        }
        output.push_str("</ol>");
    }
    if !helpers.is_empty() {
        let count = helpers.len();
        let label = text(
            english,
            "辅助声明与定义",
            "Supporting declarations and definitions",
        );
        let label = if english {
            format!("{label} ({count})")
        } else {
            format!("{label}（{count}）")
        };
        write!(
            output,
            r#"<details class="workflow-full-text"><summary>{label}</summary>"#
        )
        .unwrap();
        for (index, item) in helpers.iter().enumerate() {
            let id = declaration_id("helper", index);
            write!(output, r#"<details class="proof-walkthrough-source" id="{id}"><summary><code>{short}</code><span>Submission.lean:{line}–{end}</span></summary><div class="proof-walkthrough-links"><button type="button" data-proof-definition-return="{id}" hidden>← {back}</button></div>{body}</details>"#,
                short = item.short_name(),
                line = item.line,
                end = item.end_line,
                back = text(english, "返回刚才的目标", "Return to the previous target"),
                body = item.body(&lines, &id, english, href)?,
            ).unwrap();
        }
        output.push_str("</details>");
    }
    output.push_str("</section>");
    Ok(output)
}
