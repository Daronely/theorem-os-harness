use super::*;
use crate::archive_roadmap::{Node, NodeKind, build_model, render_model};
use crate::archive_roadmap_controls::archive_roadmap_mode;

fn prose<'a>(value: &'a Value, browser: &Browser) -> &'a str {
    string(value, if browser.english { "en" } else { "zh" })
}

fn leaf(name: &str) -> &str {
    name.rsplit('.')
        .find(|part| !part.is_empty())
        .unwrap_or(name)
}

fn contains(values: &[Value], expected: &str) -> bool {
    values.iter().any(|value| value.as_str() == Some(expected))
}

fn accepted_walkthrough<'a>(record: &Value, process: &'a Value, run: &Value) -> Option<&'a Value> {
    let walkthrough = &process["walkthrough"];
    let digest = walkthrough["proofSha256"].as_str()?;
    (walkthrough["recordId"] == record["id"]
        && walkthrough["runId"] == run["runId"]
        && walkthrough["runId"] == record["campaign"]["runId"]
        && walkthrough["proofSha256"] == record["campaign"]["proofSha256"]
        && !process["sources"][digest].is_null())
    .then_some(walkthrough)
}

fn task_context(
    browser: &Browser,
    task: &Value,
    run: &Value,
    walkthrough: Option<&Value>,
) -> Result<String, JsValue> {
    let t = |zh, en| browser.text(zh, en);
    let mut dependency_links = String::new();
    for id in items(task, "dependencies").iter().filter_map(Value::as_str) {
        if let Some(dependency) = items(run, "tasks")
            .iter()
            .find(|task| string(task, "id") == id)
        {
            write!(
                dependency_links,
                r#"<button data-process-node="task:{}">{}</button>"#,
                html(id),
                html(&browser.task_name(dependency))
            )
            .unwrap();
        }
    }
    let dependencies = if items(task, "dependencies").is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="process-dependencies"><span>{}</span>{dependency_links}</div>"#,
            t("依赖", "Depends on")
        )
    };
    let brief = format!(
        r#"<details class="process-map-objective"><summary>{}</summary><p>{}</p></details>"#,
        t("当时交给 Agent 的任务说明", "Task brief given to the agent"),
        browser.readable(string(task, "objective"), 1600)
    );
    if let Some(walkthrough) = walkthrough {
        let steps = items(walkthrough, "steps");
        let id = string(task, "id");
        let theorem = task["theorem"]
            .as_str()
            .map(leaf)
            .filter(|name| !name.is_empty());
        let found = steps
            .iter()
            .position(|step| contains(items(&step["evidence"], "taskIds"), id))
            .or_else(|| {
                theorem.and_then(|name| {
                    steps.iter().position(|step| {
                        items(&step["evidence"], "theorems")
                            .iter()
                            .filter_map(Value::as_str)
                            .any(|theorem| leaf(theorem) == name)
                    })
                })
            });
        if let Some(index) = found {
            let step = &steps[index];
            let stages = items(walkthrough, "stages");
            let stage_index = stages
                .iter()
                .position(|stage| contains(items(stage, "stepIds"), string(step, "id")))
                .unwrap_or(0);
            let stage_title = stages
                .get(stage_index)
                .map(|stage| prose(&stage["title"], browser))
                .unwrap_or("");
            let step_num = index + 1;
            let part = stage_index + 1;
            let (number, read) = if browser.english {
                (
                    format!("Step {step_num:02} · Part {part}"),
                    format!("Read the line-by-line derivation of step {step_num:02}"),
                )
            } else {
                (
                    format!("第 {step_num:02} 步 · 阶段 {part}"),
                    format!("在阅读页读第 {step_num:02} 步的逐行推导"),
                )
            };
            let because = &step["because"];
            let why = if string(because, "zh").is_empty() && string(because, "en").is_empty() {
                String::new()
            } else {
                format!(
                    r#"<details class="process-map-why"><summary>{}</summary><p>{}</p></details>"#,
                    t("为什么这一步成立", "Why this step holds"),
                    html(prose(because, browser))
                )
            };
            return Ok(format!(
                r#"<p class="process-map-step-note">{number}<i>{}</i></p>
    <div class="process-map-claim"><span>{}</span><p>{}</p></div>
    <p class="process-map-given"><span>{}</span>{}</p>{why}
    <button class="process-map-read" data-open-reading-step="proof-derivation-{}" data-open-reading-sha="{}">{}{read}{}</button>
    {dependencies}{brief}"#,
                html(stage_title),
                t("这一步推出", "This step establishes"),
                html(prose(&step["claim"], browser)),
                t("已知", "Given"),
                html(prose(&step["given"], browser)),
                html(string(step, "id")),
                html(string(walkthrough, "proofSha256")),
                icon("book-open"),
                icon("arrow-right")
            ));
        }
    }
    let outcome = match string(task, "status") {
        "integrated" => t(
            "它的结论已经并入最终证明。",
            "Its result is part of the accepted proof.",
        ),
        "blocked" => t(
            "这条路线中途受阻，没有进入最终证明。",
            "This route was blocked and is not part of the final proof.",
        ),
        _ => t(
            "本轮结束时这项工作尚未完成，因此没有并入最终证明。",
            "This work was unfinished when the run ended, so it is not part of the final proof.",
        ),
    };
    let id = string(task, "id");
    let nature = if id.starts_with("initial_research_") {
        t(
            "这是一项研究工作：它查证可用的库引理与证明路线，本身不产生一条定理。",
            "This is a research task: it checks available library lemmas and routes rather than proving a theorem itself.",
        )
    } else if id.starts_with("capacity_") {
        t(
            "这是一条探索性的备选路线。",
            "This is an exploratory alternative route.",
        )
    } else {
        t(
            "归档没有为这条任务单列推导段落。",
            "The record has no separate derivation section for this task.",
        )
    };
    Ok(format!("<p>{outcome}{nature}</p>{dependencies}{brief}"))
}

fn problem_context(browser: &Browser, record: &Value, walkthrough: Option<&Value>) -> String {
    let summary = html(string(record, "summary"));
    let goal = walkthrough.map(|walkthrough| {
        let stages = items(walkthrough, "stages").len();
        let steps = items(walkthrough, "steps").len();
        let note = if browser.english {
            format!("The proof reads in {stages} parts and {steps} steps; open any task node to read what it establishes.")
        } else {
            format!("证明的阅读按 {stages} 个阶段、{steps} 步展开；点开任一任务节点可以读这一步推出的结论。")
        };
        format!(r#"<p class="process-map-goal">{}</p><p class="process-map-note">{note}</p>"#, html(prose(&walkthrough["goal"], browser)))
    }).unwrap_or_default();
    let targets = items(&record["campaign"], "targets")
        .iter()
        .filter_map(Value::as_str)
        .map(|target| format!("<code>{}</code>", html(target)))
        .collect::<String>();
    format!(r#"<p>{summary}</p>{goal}<div class="process-targets">{targets}</div>"#)
}

fn plan_context(browser: &Browser, run: &Value, walkthrough: Option<&Value>) -> String {
    if let Some(walkthrough) = walkthrough {
        let stages = items(walkthrough, "stages")
            .iter()
            .enumerate()
            .map(|(index, stage)| {
                format!(
                    "<li><span>{:02}</span><strong>{}</strong><p>{}</p></li>",
                    index + 1,
                    html(prose(&stage["title"], browser)),
                    html(prose(&stage["summary"], browser))
                )
            })
            .collect::<String>();
        format!(
            r#"<p class="process-map-strategy">{}</p><ol class="process-map-stages">{stages}</ol>"#,
            html(prose(&walkthrough["strategy"], browser))
        )
    } else {
        let count = items(run, "tasks").len();
        if browser.english {
            format!(
                "<p>{count} tasks in this run. Solid arrows preserve the recorded lemma dependencies.</p>"
            )
        } else {
            format!("<p>本轮有 {count} 项任务。图中的实线保留归档中的引理依赖。</p>")
        }
    }
}

fn related(node: &Node, step: &Value) -> bool {
    node.step_id.as_deref() == step["id"].as_str()
        || node
            .check_ids
            .iter()
            .any(|id| id == string(&step["check"], "id"))
        || node
            .delivery_ids
            .iter()
            .any(|id| id == string(&step["delivery"], "id"))
}

pub(super) fn render(
    browser: &Browser,
    record: &Value,
    process: &Value,
    run: &Value,
    steps: &[Value],
    selection: &Selection,
) -> Result<Pane, JsValue> {
    let t = |zh, en| browser.text(zh, en);
    let model = build_model(run, record["campaign"]["runId"].as_str(), browser.english)?;
    let nodes = &model.nodes;
    let requested = steps
        .iter()
        .find(|step| string(step, "id") == selection.step);
    let node_id = if selection.node.is_empty() && !selection.task.is_empty() {
        format!("task:{}", selection.task)
    } else {
        selection.node.clone()
    };
    let node = nodes
        .iter()
        .find(|node| node.id == node_id)
        .or_else(|| {
            nodes
                .iter()
                .find(|node| requested.is_some_and(|step| related(node, step)))
        })
        .or_else(|| nodes.first())
        .ok_or_else(|| JsValue::from_str("Archive roadmap has no nodes"))?;
    let task = node.task_id.as_deref().and_then(|id| {
        items(run, "tasks")
            .iter()
            .find(|task| string(task, "id") == id)
    });
    let related: Vec<_> = steps
        .iter()
        .filter(|step| {
            if let Some(task) = task {
                step["taskId"].as_str() == task["id"].as_str()
            } else if node.kind == NodeKind::Plan {
                string(step, "kind") == "plan"
            } else {
                related(node, step)
            }
        })
        .collect();
    let selected = related
        .iter()
        .position(|step| string(step, "id") == selection.step)
        .or_else(|| related.len().checked_sub(1));
    let walkthrough = accepted_walkthrough(record, process, run);
    let context = match (node.kind, task) {
        (NodeKind::Problem, _) => problem_context(browser, record, walkthrough),
        (_, Some(task)) => task_context(browser, task, run, walkthrough)?,
        (NodeKind::Plan, None) => plan_context(browser, run, walkthrough),
        (NodeKind::Review, None)
            if related.is_empty() && !string(&run["review"], "summary").is_empty() =>
        {
            format!(
                r#"<p class="process-message">{}</p>"#,
                browser.readable(string(&run["review"], "summary"), 1600)
            )
        }
        _ => String::new(),
    };
    let records = if related.is_empty() {
        String::new()
    } else {
        let mut buttons = String::new();
        for (index, step) in related.iter().enumerate() {
            let status = if string(step, "status").is_empty() {
                String::new()
            } else {
                format!("<span>{}</span>", html(browser.status(&step["status"])))
            };
            write!(buttons, r#"<button data-process-step="{}" aria-pressed="{}" data-tone="{}"><time>{}</time><strong>{}</strong>{status}</button>"#,
                html(string(step, "id")), Some(index) == selected, tone(step["status"].as_str()),
                html(&browser.time(&step["at"], true)?), html(string(step, "title"))).unwrap();
        }
        format!(
            r#"<div class="process-map-task-records" aria-label="{}">{buttons}</div>"#,
            t("这个节点的记录", "Records for this node")
        )
    };
    let detail = if let Some(index) = selected {
        let detail = detail(
            record,
            process,
            run,
            related[index],
            selection,
            browser.english,
        )?;
        format!(
            r#"<article class="process-step-detail" id="process-step-detail" tabindex="-1" aria-live="polite">{detail}</article>"#
        )
    } else {
        String::new()
    };
    let map = render_model(
        &model,
        run,
        &node.id,
        browser.english,
        Some("process-map-inspector"),
        &archive_roadmap_mode(),
    )?;
    let label = t("路线节点详情", "Roadmap node details");
    let title = html(&node.title);
    let status = browser.status_badge(&Value::String(node.status.clone()), "")?;
    Ok(Pane {
        node: node.id.clone(),
        html: format!(
            r#"{map}
    <section class="process-map-inspector" id="process-map-inspector" aria-label="{label}">
      <div class="process-map-context"><div class="process-map-context-heading"><h4>{title}</h4>{status}</div>{context}{records}</div>
      {detail}
    </section>"#
        ),
    })
}
