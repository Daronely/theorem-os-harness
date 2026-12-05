use super::data::{Explanation, Reading, Section, Step};
use crate::archive_markup::escape_html as esc;
use std::fmt::Write;

pub(super) struct Markup {
    pub html: String,
    pub rich: Vec<String>,
    english: bool,
}

impl Markup {
    pub fn new(english: bool) -> Self {
        Self {
            html: String::new(),
            rich: Vec::new(),
            english,
        }
    }

    fn label<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn math(&mut self, text: &str) {
        let index = self.rich.len();
        self.rich.push(text.to_owned());
        write!(self.html, "<span data-reading-rich='{index}'></span>").unwrap();
    }

    fn math_list(&mut self, items: &[String]) {
        self.html.push_str("<ul>");
        for text in items {
            self.html.push_str("<li>");
            self.math(text);
            self.html.push_str("</li>");
        }
        self.html.push_str("</ul>");
    }

    pub fn assumptions(&mut self, conditions: &[String]) {
        if !conditions.is_empty() {
            let title = self.label("适用条件", "Assumptions");
            write!(
                self.html,
                "<div class='share-reading-conditions'><h3>{title}</h3>"
            )
            .unwrap();
            self.math_list(conditions);
            self.html.push_str("</div>");
        }
    }

    pub fn recorded(&mut self, reading: Option<&Reading>) {
        let tasks = reading.map_or(&[][..], |reading| reading.tasks.as_slice());
        let note = if tasks.is_empty() {
            self.label(
                "这份快照未附逐步讲解，可从路线图阅读源码中的声明，再对照验收证明。",
                "This snapshot has no recorded step-by-step explanation. The route map shows source declarations alongside the accepted proof.",
            )
        } else {
            self.label(
                "下面是这次研究保存的任务与推导思路。",
                "These tasks and reasoning notes were recorded during the research.",
            )
        };
        write!(self.html, "<p class='share-reading-coverage'>{note}</p>").unwrap();
        if tasks.is_empty() {
            return;
        }
        self.html.push_str("<ol class='share-recorded-tasks'>");
        for (index, task) in tasks.iter().enumerate() {
            write!(self.html, "<li><h3 id='share-task-{index}' tabindex='-1'>").unwrap();
            self.math(&task.title);
            self.html.push_str("</h3>");
            if let Some(statement) = &task.statement {
                self.math(statement);
            }
            if !task.premises.is_empty() {
                let label = self.label("这一步的前提", "Assumptions for this step");
                write!(self.html, "<div><h4>{label}</h4>").unwrap();
                self.math_list(&task.premises);
                self.html.push_str("</div>");
            }
            if let Some(reasoning) = task.reasoning.as_deref().filter(|text| !text.is_empty()) {
                let label = self.label("推导思路", "Reasoning");
                self.reasoning(label, reasoning);
            }
            if !task.conditions.is_empty() {
                let label = self.label("条件对应的任务版本：", "Condition versions: ");
                write!(self.html, "<p class='share-step-uses'>{label}").unwrap();
                for condition in &task.conditions {
                    write!(
                        self.html,
                        "<span><code>{} · {}</code> </span>",
                        esc(&condition.task_id),
                        esc(&condition.version)
                    )
                    .unwrap();
                }
                self.html.push_str("</p>");
            }
            if let Some(finding) = task
                .finding
                .as_deref()
                .filter(|text| !text.is_empty() && Some(*text) != task.reasoning.as_deref())
            {
                let label = self.label("研究发现", "Recorded finding");
                self.reasoning(label, finding);
            }
            if !task.dependencies.is_empty() {
                let label = self.label("依赖前面的结论：", "Depends on: ");
                write!(self.html, "<p class='share-step-uses'>{label}").unwrap();
                for (index, id) in task.dependencies.iter().enumerate() {
                    if index > 0 {
                        self.html.push_str(" · ");
                    }
                    if let Some(target) = tasks.iter().position(|task| task.id == *id) {
                        self.jump_button(
                            &format!("share-task-{target}"),
                            &tasks[target].title,
                            "text-button",
                        );
                    } else {
                        self.html.push_str(&esc(id));
                    }
                }
                self.html.push_str("</p>");
            }
            let code = task
                .source
                .as_ref()
                .map(|source| source.code.as_str())
                .or(task
                    .lean_statement
                    .as_deref()
                    .filter(|code| !code.is_empty()));
            if let Some(code) = code {
                let label = self.label("对应 Lean 与版本", "Lean and recorded version");
                let version_label = self.label("任务版本 ", "Task version ");
                write!(
                    self.html,
                    "<details class='share-step-evidence'><summary>{label}</summary>\
                    <pre tabindex='0'><code>{}</code></pre><p>{version_label}<code>{}</code></p>",
                    esc(code),
                    esc(&task.version)
                )
                .unwrap();
                if let Some(source) = &task.source {
                    write!(
                        self.html,
                        "<p>commit <code>{}</code> · SHA-256 <code>{}</code></p>",
                        esc(&source.commit),
                        esc(&source.sha256)
                    )
                    .unwrap();
                }
                self.html.push_str("</details>");
            }
            self.html.push_str("</li>");
        }
        self.html.push_str("</ol>");
    }

    fn reasoning(&mut self, label: &str, text: &str) {
        write!(self.html, "<div><h4>{label}</h4>").unwrap();
        self.math(text);
        self.html.push_str("</div>");
    }

    pub fn explanation(&mut self, explanation: &Explanation, proof: &str) {
        self.html.push_str("<div class='share-reading-overview'>");
        self.math(&explanation.overview);
        let label = self.label("证明中的结论", "Proof contents");
        write!(
            self.html,
            "</div><nav class='share-reading-contents' aria-label='{label}'>"
        )
        .unwrap();
        for (index, section) in explanation.sections.iter().enumerate() {
            self.jump_button(&format!("share-declaration-{index}"), section.title(), "");
        }
        self.html.push_str("</nav>");
        let proof: Vec<_> = proof.split('\n').collect();
        for (index, section) in explanation.sections.iter().enumerate() {
            write!(
                self.html,
                "<section class='share-reading-declaration'>\
                <h3 id='share-declaration-{index}' tabindex='-1'>"
            )
            .unwrap();
            self.math(section.title());
            self.html
                .push_str("</h3><div class='share-reading-statement'>");
            self.math(&section.statement);
            self.html.push_str("</div>");
            if !section.steps.is_empty() {
                self.html.push_str("<ol class='share-derivations'>");
                for (step_index, step) in section.steps.iter().enumerate() {
                    self.step(index, step_index, step, &explanation.sections, &proof);
                }
                self.html.push_str("</ol>");
            } else if section.kind == "theorem" {
                let label = self.label(
                    "这条声明未附逐步讲解。",
                    "No step-by-step explanation was recorded for this declaration.",
                );
                write!(self.html, "<p>{label}</p>").unwrap();
            }
            self.html.push_str("</section>");
        }
        if !explanation.axioms.is_empty() {
            let label = self.label("证明使用的公理", "Axioms used by the proof");
            write!(
                self.html,
                "<details class='share-step-evidence'><summary>{label}</summary><ul>"
            )
            .unwrap();
            for axiom in &explanation.axioms {
                write!(self.html, "<li><code>{}</code></li>", esc(axiom)).unwrap();
            }
            self.html.push_str("</ul></details>");
        }
        let metrics = &explanation.metrics;
        if metrics.explained_lines < metrics.proof_lines {
            let prefix = self.label("讲解覆盖 ", "The explanation covers ");
            let suffix = self.label(
                " 行证明；其余部分可对照源码。",
                " proof lines. Consult the source for the remaining lines.",
            );
            write!(
                self.html,
                "<p class='share-reading-coverage'>{prefix}{}/{}{suffix}</p>",
                metrics.explained_lines, metrics.proof_lines
            )
            .unwrap();
        }
    }

    fn step(
        &mut self,
        section: usize,
        index: usize,
        step: &Step,
        sections: &[Section],
        proof: &[&str],
    ) {
        let position = index + 1;
        let title = if self.english {
            format!("Step {position}")
        } else {
            format!("第{position}步")
        };
        write!(
            self.html,
            "<li id='share-derivation-{section}-{index}' tabindex='-1' \
            data-share-derivation='{section}:{index}'><h4>{title}</h4>"
        )
        .unwrap();
        self.math(&step.text);
        if !step.uses.is_empty() {
            let uses = self.label("使用的结论：", "Uses: ");
            write!(self.html, "<p class='share-step-uses'>{uses}").unwrap();
            for (index, used) in step.uses.iter().enumerate() {
                if index > 0 {
                    self.html.push_str(" · ");
                }
                if let Some(target) = sections
                    .iter()
                    .position(|section| section.name == used.name)
                {
                    self.jump_button(
                        &format!("share-declaration-{target}"),
                        &used.name,
                        "text-button",
                    );
                } else {
                    write!(self.html, "<code>{}</code>", esc(&used.name)).unwrap();
                }
            }
            self.html.push_str("</p>");
        }
        let label = self.label("看目标变化与对应源码", "Goal changes and source");
        write!(
            self.html,
            "<details class='share-step-evidence'><summary>{label}</summary>"
        )
        .unwrap();
        if let Some(goals) = &step.goals {
            let before = self.label("这一步之前", "Before this step");
            let after = self.label("这一步之后", "After this step");
            write!(
                self.html,
                "<div class='share-goal-changes'><div><h5>{before}</h5>\
                <pre>{}</pre></div><div><h5>{after}</h5>",
                esc(&goals.before.join("\n\n"))
            )
            .unwrap();
            if goals.after_count == 0 {
                let closed = self.label("这个目标已证完。", "This goal is closed.");
                write!(self.html, "<p>{closed}</p>").unwrap();
            } else {
                let mut text = goals.after.join("\n\n");
                if goals.after_count > goals.after.len() {
                    let tasks = self.label("个其余目标", "additional goals");
                    write!(
                        text,
                        "\n… {} {tasks}",
                        goals.after_count - goals.after.len()
                    )
                    .unwrap();
                }
                write!(self.html, "<pre>{}</pre>", esc(&text)).unwrap();
            }
            self.html.push_str("</div></div>");
        }
        let code = step
            .lines
            .iter()
            .map(|lines| {
                proof
                    .get(lines.start.saturating_sub(1).min(proof.len())..lines.end.min(proof.len()))
                    .unwrap_or_default()
                    .join("\n")
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        write!(
            self.html,
            "<pre tabindex='0'><code>{}</code></pre>",
            esc(&code)
        )
        .unwrap();
        if !step.reviews.is_empty() {
            self.html.push_str("<div class='share-step-reviews'>");
            for review in &step.reviews {
                self.math(review);
            }
            self.html.push_str("</div>");
        }
        self.html.push_str("</details></li>");
    }

    fn jump_button(&mut self, id: &str, title: &str, class: &str) {
        write!(
            self.html,
            "<button type='button' class='{class}' data-reading-jump='{id}'>{}</button>",
            esc(title)
        )
        .unwrap();
    }
}
