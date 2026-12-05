use super::*;

fn task_browser(browser: &Browser, run: &Value, selected_id: &str) -> Result<String, JsValue> {
    let t = |zh, en| browser.text(zh, en);
    let tasks = items(run, "tasks");
    let selected = tasks.iter().find(|task| string(task, "id") == selected_id);
    let mut grid = String::new();
    for task in tasks {
        let id = string(task, "id");
        let attempts = task["attempts"].as_u64().unwrap_or_default();
        let status = html(browser.status(&task["status"]));
        write!(grid, r#"<button data-process-task="{}" aria-pressed="{}" data-tone="{}"><strong>{}</strong><span>{status} · {attempts} {}</span></button>"#,
            html(id), id == selected_id, tone(task["status"].as_str()), html(&browser.task_name(task)),
            t("次任务尝试", "task attempts")).unwrap();
    }
    let mut heading = String::new();
    let mut detail = String::new();
    if let Some(task) = selected {
        write!(heading, "<span>{}</span>", html(&browser.task_name(task))).unwrap();
        let mut dependencies = String::new();
        for id in items(task, "dependencies").iter().filter_map(Value::as_str) {
            if let Some(dependency) = tasks.iter().find(|task| string(task, "id") == id) {
                write!(
                    dependencies,
                    r#"<button data-process-task="{}">{}{}</button>"#,
                    html(id),
                    icon("git-branch"),
                    html(&browser.task_name(dependency))
                )
                .unwrap();
            } else {
                write!(dependencies, "<code>{}</code>", html(id)).unwrap();
            }
        }
        let dependencies = if dependencies.is_empty() {
            format!(
                "<p>{}</p>",
                t("没有记录任务依赖。", "No task dependencies were recorded.")
            )
        } else {
            format!(
                r#"<div class="process-dependencies"><span>{}</span>{dependencies}</div>"#,
                t("依赖", "Depends on")
            )
        };
        let receipts = Value::String(
            items(task, "receiptIds")
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n"),
        );
        let raw = raw(
            browser,
            &[
                ("Task ID", &task["id"]),
                ("Proof commit", &task["proofCommit"]),
                ("Lean status", &task["checkStatus"]),
                ("Lean receipts", &receipts),
            ],
        )?;
        detail = format!(
            r#"<section class="process-task-detail"><div class="process-task-heading"><h4>{}</h4><button data-process-task="">{}</button></div>
            <p class="process-message">{}</p>{dependencies}{raw}</section>"#,
            html(
                task["theorem"]
                    .as_str()
                    .unwrap_or_else(|| string(task, "id"))
            ),
            t("显示全部任务", "Show all tasks"),
            browser.readable(string(task, "objective"), 1000)
        );
    }
    Ok(format!(
        r#"<details class="process-task-browser" {}><summary>{}<span>{}</span><b>{}</b>{heading}</summary>
      <div class="process-task-grid">{grid}</div>{detail}<p class="process-task-footnote">{}</p></details>"#,
        if selected.is_some() { "open" } else { "" },
        icon("git-branch"),
        t("任务与依赖", "Tasks and dependencies"),
        tasks.len(),
        t(
            "任务状态来自本轮结束时的记录。原题的最终验收见轨迹终点。",
            "Task statuses are recorded at the end of this run. Final acceptance of the original problem appears at the end of the trajectory."
        )
    ))
}

fn filtered(step: &Value, selection: &Selection) -> bool {
    let kind = string(step, "kind");
    (selection.task.is_empty()
        || step["taskId"].as_str() == Some(&selection.task)
        || matches!(kind, "acceptance" | "start" | "end"))
        && match selection.filter.as_str() {
            "all" => true,
            "checks" => matches!(kind, "check" | "acceptance"),
            "decisions" => matches!(kind, "plan" | "delivery" | "progress"),
            _ => false,
        }
}

pub(super) fn render(
    browser: &Browser,
    record: &Value,
    process: &Value,
    run: &Value,
    steps: &[Value],
    selection: &Selection,
) -> Result<String, JsValue> {
    let t = |zh, en| browser.text(zh, en);
    let tasks = task_browser(browser, run, &selection.task)?;
    let steps: Vec<_> = steps
        .iter()
        .filter(|step| filtered(step, selection))
        .collect();
    let selected = steps
        .iter()
        .position(|step| string(step, "id") == selection.step)
        .or_else(|| {
            (!selection.task.is_empty())
                .then(|| {
                    steps
                        .iter()
                        .rposition(|step| step["taskId"].as_str() == Some(&selection.task))
                })
                .flatten()
        })
        .or_else(|| steps.len().checked_sub(1));
    let filters = [
        ("all", t("全部", "All")),
        ("checks", t("证明检查", "Proof checks")),
        ("decisions", t("计划与交付", "Plans and deliveries")),
    ]
    .into_iter()
    .map(|(filter, label)| {
        format!(
            r#"<button data-process-filter="{filter}" aria-pressed="{}">{label}</button>"#,
            filter == selection.filter
        )
    })
    .collect::<String>();
    let filter_note = if selection.task.is_empty() {
        String::new()
    } else {
        format!(
            r#"<p class="process-filter-note">{} <button data-process-task="">{}</button></p>"#,
            t(
                "正在查看所选任务的步骤",
                "Showing steps for the selected task"
            ),
            t("显示全部", "Show all")
        )
    };
    let mut listing = String::new();
    for (index, &step) in steps.iter().enumerate() {
        let task_name = if let Some(id) = step["taskId"].as_str().filter(|id| !id.is_empty()) {
            let fallback = json!({ "id": id, "objective": "" });
            let task = items(run, "tasks")
                .iter()
                .find(|task| string(task, "id") == id)
                .unwrap_or(&fallback);
            format!(
                r#"<span class="process-step-task">{}</span>"#,
                html(&browser.task_name(task))
            )
        } else {
            String::new()
        };
        let status = if string(step, "status").is_empty() {
            String::new()
        } else {
            format!(
                r#"<span class="process-step-status">{}</span>"#,
                html(browser.status(&step["status"]))
            )
        };
        let number = index + 1;
        write!(listing, r#"<li data-kind="{}" data-tone="{}"><button data-process-step="{}" aria-pressed="{}" aria-controls="process-step-detail">
        <span class="process-step-count">{number:02}</span><span><time datetime="{}">{}</time><strong>{}</strong>{task_name}{status}</span></button></li>"#,
            html(string(step, "kind")), tone(step["status"].as_str()), html(string(step, "id")), Some(index) == selected,
            html(string(step, "at")), html(&browser.time(&step["at"], true)?), html(string(step, "title"))).unwrap();
    }
    let details = match selected {
        Some(index) => detail(
            record,
            process,
            run,
            steps[index],
            selection,
            browser.english,
        )?,
        None => format!(
            r#"<p class="process-empty">{}</p>"#,
            t(
                "这个筛选条件下没有保存的步骤。",
                "No saved steps match this filter."
            )
        ),
    };
    let navigation = match selected.filter(|_| steps.len() > 1) {
        Some(index) => format!(
            r#"<nav class="process-step-navigation" aria-label="{}"><button data-process-step="{}" {}>{}{}</button>
          <span>{} / {}</span><button data-process-step="{}" {}>{}{}</button></nav>"#,
            t("逐步阅读", "Read step by step"),
            html(string(steps[index.saturating_sub(1)], "id")),
            if index == 0 { "disabled" } else { "" },
            icon("chevron-left"),
            t("上一步", "Previous"),
            index + 1,
            steps.len(),
            html(string(steps[(index + 1).min(steps.len() - 1)], "id")),
            if index == steps.len() - 1 {
                "disabled"
            } else {
                ""
            },
            t("下一步", "Next"),
            icon("chevron-right")
        ),
        None => String::new(),
    };
    Ok(format!(
        r#"{tasks}<div class="process-timeline-toolbar"><h4>{} <span>{}</span></h4><div class="process-step-filters" role="group" aria-label="{}">{filters}</div></div>
      {filter_note}<div class="process-reader"><ol class="process-step-list" id="process-step-list" aria-label="{}">{listing}</ol>
      <article class="process-step-detail" id="process-step-detail" tabindex="-1" aria-live="polite">{details}{navigation}</article></div>"#,
        t("研究步骤", "Research steps"),
        steps.len(),
        t("筛选研究步骤", "Filter research steps"),
        t("按时间排列的研究步骤", "Research steps in time order")
    ))
}
