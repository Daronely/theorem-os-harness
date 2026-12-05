use crate::{
    archive_markup::{escape_html, text},
    archive_research_evidence::items,
};
use serde::Deserialize;
use serde_json::Value;
use std::fmt::Write;
use wasm_bindgen::JsValue;

#[derive(Deserialize)]
struct Explanation {
    target: String,
    language: String,
    overview: String,
    auditors: usize,
    route: Vec<Stage>,
    sections: Vec<Section>,
}

#[derive(Deserialize)]
struct Stage {
    claim: String,
    declarations: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Section {
    name: String,
    title: String,
    statement: String,
    summary: Option<String>,
    file: String,
    sha256: String,
    line: usize,
    end_line: usize,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    text: String,
    uses: Vec<String>,
    lean: Vec<String>,
}

pub(crate) fn render_selected(
    record: &Value,
    process: &Value,
    english: bool,
) -> Result<String, JsValue> {
    let campaign = &record["campaign"];
    let (Some(run), Some(commit), Some(proof)) = (
        campaign["runId"].as_str(),
        campaign["proofCommit"].as_str(),
        campaign["proofSha256"].as_str(),
    ) else {
        return Ok(String::new());
    };
    let indexed_sources = items(record, "sources");
    let sources = &process["sources"];
    let valid: Vec<_> = items(process, "explanations")
        .iter()
        .filter(|item| {
            let (Some(files), Some(sections)) =
                (item["sources"].as_array(), item["sections"].as_array())
            else {
                return false;
            };
            item["runId"] == run
                && item["proofCommit"] == commit
                && item["proofSha256"] == proof
                && files.iter().all(|file| {
                    let (Some(name), Some(digest)) =
                        (file["name"].as_str(), file["sha256"].as_str())
                    else {
                        return false;
                    };
                    indexed_sources
                        .iter()
                        .any(|source| source["name"] == name && source["sha256"] == digest)
                        && sources[digest]["sha256"] == digest
                })
                && sections.iter().all(|section| {
                    files.iter().any(|file| {
                        file["name"] == section["file"] && file["sha256"] == section["sha256"]
                    })
                })
        })
        .collect();
    let language = text(english, "zh", "en");
    let selected = items(campaign, "targets")
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|target| {
            valid
                .iter()
                .find(|item| item["target"] == target && item["language"] == language)
                .or_else(|| valid.iter().find(|item| item["target"] == target))
                .copied()
        })
        .map(Explanation::deserialize)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| JsValue::from_str(&error.to_string()))?;
    render(
        &selected,
        |digest| sources[digest]["code"].as_str(),
        english,
    )
}

fn render<'a>(
    items: &[Explanation],
    source: impl Fn(&str) -> Option<&'a str>,
    english: bool,
) -> Result<String, JsValue> {
    let mut output = String::new();
    for (target_index, item) in items.iter().enumerate() {
        let section_id = |index| format!("proof-generated-{}-{}", target_index + 1, index + 1);
        let anchor = |name: &str| {
            if let Some((index, section)) = item
                .sections
                .iter()
                .enumerate()
                .find(|(_, section)| section.name == name)
            {
                format!(
                    r#"<button type="button" data-global-scroll="{}">{}</button>"#,
                    section_id(index),
                    escape_html(&section.title)
                )
            } else {
                format!("<code>{}</code>", escape_html(name))
            }
        };
        let links = |names: &[String]| {
            names
                .iter()
                .map(|name| anchor(name))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let title = item
            .sections
            .iter()
            .find(|section| section.name == item.target)
            .map_or(item.target.as_str(), |section| &section.title);
        let note = if english {
            format!(
                "Automatically generated and checked against the Lean proof by {} auditors; not reviewed by a person.",
                item.auditors
            )
        } else {
            format!(
                "自动生成，{} 个审核模型对照过 Lean 证明；未经人工审核。",
                item.auditors
            )
        };
        write!(output,
            r#"<section class="proof-walkthrough" data-proof-generated="{}" lang="{}">
           <header class="proof-walkthrough-heading"><h5>{}</h5></header><p class="process-note">{note}</p>
           <p class="proof-walkthrough-strategy">{}</p>"#,
            escape_html(&item.target), escape_html(&item.language), escape_html(title), escape_html(&item.overview),
        ).unwrap();
        if !item.route.is_empty() {
            output.push_str(r#"<ol class="proof-overview">"#);
            for stage in &item.route {
                write!(output, r#"<li><p class="workflow-prose">{}</p><div class="proof-walkthrough-links">{}</div></li>"#,
                    escape_html(&stage.claim), links(&stage.declarations)).unwrap();
            }
            output.push_str("</ol>");
        }
        output.push_str(r#"<ol class="proof-walkthrough-steps">"#);
        for (index, section) in item.sections.iter().enumerate() {
            let code = source(&section.sha256).ok_or("Missing generated explanation source")?;
            let start = section.line.saturating_sub(1);
            let excerpt = code
                .split('\n')
                .skip(start)
                .take(section.end_line.saturating_sub(start))
                .collect::<Vec<_>>()
                .join("\n");
            let id = section_id(index);
            let ordinal = index + 1;
            let name = escape_html(&section.name);
            let path = format!(
                "{}:{}–{}",
                escape_html(&section.file),
                section.line,
                section.end_line
            );
            write!(output,
                r#"<li class="proof-walkthrough-step" id="{id}" data-proof-generated-declaration="{name}">
                <header><span>{ordinal:02}</span><h5 tabindex="-1">{}</h5></header><p class="process-code-meta"><code>{name}</code> · {path}</p>"#,
                escape_html(&section.title),
            ).unwrap();
            if let Some(summary) = section
                .summary
                .as_deref()
                .filter(|summary| !summary.is_empty())
            {
                write!(
                    output,
                    r#"<p class="workflow-prose">{}</p>"#,
                    escape_html(summary)
                )
                .unwrap();
            }
            write!(
                output,
                r#"<p class="proof-walkthrough-goal">{}</p>"#,
                escape_html(&section.statement)
            )
            .unwrap();
            if !section.steps.is_empty() {
                output.push_str(r#"<ol class="proof-walkthrough-calculation">"#);
                for (index, step) in section.steps.iter().enumerate() {
                    write!(output,
                        r#"<li><span>{ordinal}.{}</span><div><p class="proof-walkthrough-statement">{}</p>"#,
                        index + 1, escape_html(&step.text)).unwrap();
                    if !step.uses.is_empty() {
                        write!(
                            output,
                            r#"<div class="proof-walkthrough-links">{}: {}</div>"#,
                            text(english, "用到", "Uses"),
                            links(&step.uses)
                        )
                        .unwrap();
                    }
                    write!(
                        output,
                        r#"<details class="proof-walkthrough-source"><summary>{}</summary>"#,
                        text(english, "对照 Lean", "Compare with Lean")
                    )
                    .unwrap();
                    for snippet in &step.lean {
                        write!(
                            output,
                            r#"<pre class="process-code"><code>{}</code></pre>"#,
                            escape_html(snippet)
                        )
                        .unwrap();
                    }
                    output.push_str("</details></div></li>");
                }
                output.push_str("</ol>");
            }
            write!(output, r#"<details class="proof-walkthrough-source"><summary>{} · {path}</summary><pre class="process-code"><code>{}</code></pre></details></li>"#,
                text(english, "完整声明与证明", "Complete declaration and proof"), escape_html(&excerpt)).unwrap();
        }
        output.push_str("</ol></section>");
    }
    Ok(output)
}
