use super::{Draft, Job, Page, view::icon};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, FocusOptions, HtmlElement, ScrollIntoViewOptions, ScrollLogicalPosition};

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum File {
    #[default]
    Main,
    Template,
}

impl File {
    fn name(self) -> &'static str {
        match self {
            Self::Main => "main.tex",
            Self::Template => "template.tex",
        }
    }

    fn read(self, draft: &Draft) -> &str {
        match self {
            Self::Main => &draft.main,
            Self::Template => &draft.template,
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    file: File,
    job_id: String,
    jump: Option<u32>,
    draft: Option<Draft>,
}

impl Page {
    pub(super) fn update_source(&self, job: Option<&Job>) {
        let mut source = self.source.borrow_mut();
        let same_job = job.is_some_and(|job| job.id == source.job_id);
        if !same_job {
            source.file = File::Main;
            source.jump = None;
            source.job_id = job.map_or_else(String::new, |job| job.id.clone());
            self.field::<Element>("copy-status").set_text_content(None);
        }
        let draft = job.and_then(|job| job.draft.as_ref());
        if same_job && source.draft.as_ref() == draft {
            return;
        }
        source.draft = draft.cloned();
        if let Some(draft) = draft {
            self.render_lines(source.file, source.file.read(draft), source.jump);
            self.render_findings(draft);
        }
    }

    pub(super) fn select_source(&self, file: File, jump: Option<u32>) {
        let mut source = self.source.borrow_mut();
        source.file = file;
        source.jump = jump;
        self.field::<Element>("copy-status").set_text_content(None);
        if let Some(draft) = &source.draft {
            self.render_lines(file, file.read(draft), jump);
        }
        if let Some(line) = jump
            && let Ok(Some(row)) = self
                .field::<Element>("lines")
                .query_selector(&format!("[data-line='{line}']"))
        {
            let row: HtmlElement = row.unchecked_into();
            let focus = FocusOptions::new();
            focus.set_prevent_scroll(true);
            let _ = row.focus_with_options(&focus);
            let scroll = ScrollIntoViewOptions::new();
            scroll.set_block(ScrollLogicalPosition::Nearest);
            row.scroll_into_view_with_scroll_into_view_options(&scroll);
        }
    }

    pub(super) fn copy_source(self: &std::rc::Rc<Self>) {
        let (job_id, file, content) = {
            let source = self.source.borrow();
            let Some(draft) = source.draft.as_ref() else {
                return;
            };
            (
                source.job_id.clone(),
                source.file,
                source.file.read(draft).to_owned(),
            )
        };
        let page = self.clone();
        spawn_local(async move {
            let clipboard = page.window.navigator().clipboard();
            let copied = !clipboard.is_undefined()
                && JsFuture::from(clipboard.write_text(&content)).await.is_ok();
            let source = page.source.borrow();
            if page.lifetime.signal().aborted() || source.job_id != job_id || source.file != file {
                return;
            }
            let message = if copied {
                page.label("已复制源码。", "Source copied.")
            } else {
                page.label(
                    "无法复制源码，请下载源稿。",
                    "Could not copy the source. Download the files to keep a copy.",
                )
            };
            page.field::<Element>("copy-status")
                .set_text_content(Some(message));
        });
    }

    fn render_lines(&self, file: File, content: &str, jump: Option<u32>) {
        for (name, expected) in [("main", File::Main), ("template", File::Template)] {
            let _ = self.field::<Element>(name).set_attribute(
                "aria-pressed",
                if file == expected { "true" } else { "false" },
            );
        }
        let pre = self.field::<Element>("code");
        let _ = pre.set_attribute("aria-label", file.name());
        if file == File::Main {
            let _ = pre.set_attribute("lang", "en");
        } else {
            let _ = pre.remove_attribute("lang");
        }
        let lines = self.field::<Element>("lines");
        lines.set_text_content(None);
        let fragment = self.doc.create_document_fragment();
        for (index, line) in content.trim_end().split('\n').enumerate() {
            let Ok(row) = self.doc.create_element("span") else {
                continue;
            };
            let line_number = index + 1;
            let marked =
                file == File::Main && jump.is_some_and(|line| line as usize == line_number);
            row.set_class_name(if marked {
                "paper-code-line paper-marked"
            } else {
                "paper-code-line"
            });
            let _ = row.set_attribute("data-line", &line_number.to_string());
            let _ = row.set_attribute("tabindex", "-1");
            if let Some(number) =
                self.add(&row, "span", "paper-line-number", &line_number.to_string())
            {
                let _ = number.set_attribute("aria-hidden", "true");
            }
            if let Some(text) = self.add(&row, "span", "paper-line-text", "") {
                self.highlight(&text, line);
            }
            let _ = row.append_child(&self.doc.create_text_node("\n"));
            let _ = fragment.append_child(&row);
        }
        let _ = lines.append_child(&fragment);
    }

    fn highlight(&self, parent: &Element, line: &str) {
        if line.starts_with('%') {
            self.add(parent, "span", "paper-comment", line);
            return;
        }
        let mut rest = line;
        while let Some(index) = rest.find(['\\', '$']) {
            let (plain, special) = rest.split_at(index);
            if !plain.is_empty() {
                let _ = parent.append_child(&self.doc.create_text_node(plain));
            }
            let length = if special.starts_with('$') {
                1
            } else {
                let after = &special[1..];
                let letters = after.bytes().take_while(u8::is_ascii_alphabetic).count();
                let command = if letters > 0 {
                    letters
                } else {
                    after
                        .chars()
                        .next()
                        .filter(|ch| !ch.is_whitespace())
                        .map_or(0, char::len_utf8)
                };
                1 + command
            };
            let (command, tail) = special.split_at(length);
            self.add(parent, "span", "paper-command", command);
            rest = tail;
        }
        if !rest.is_empty() {
            let _ = parent.append_child(&self.doc.create_text_node(rest));
        }
    }

    fn render_findings(&self, draft: &Draft) {
        let pending = draft.review == "pending";
        self.field::<Element>("review-badge")
            .set_class_name(if pending {
                "paper-badge paper-pending"
            } else {
                "paper-badge paper-accepted"
            });
        self.field::<Element>("review-icon")
            .set_inner_html(&icon(if pending { "alert" } else { "check" }));
        self.field::<Element>("review-text")
            .set_text_content(Some(if pending {
                self.label("待审", "Review needed")
            } else {
                self.label("模型审阅完成", "Model review complete")
            }));
        let findings = self.field::<Element>("findings");
        findings.set_text_content(None);
        if draft.findings.is_empty() {
            let note = if pending {
                self.label(
                    "这份正文还在等待审阅结论。",
                    "This draft is awaiting a review decision.",
                )
            } else {
                self.label(
                    "没有待处理的审阅意见。",
                    "There are no outstanding review findings.",
                )
            };
            self.add(&findings, "p", "paper-no-findings", note);
        }
        for finding in &draft.findings {
            let Some(item) = self.add(&findings, "div", "paper-finding", "") else {
                continue;
            };
            self.add(&item, "p", "", &finding.message);
            if let Some(line) = finding.line.filter(|line| *line > 0)
                && let Some(button) = self.add(&item, "button", "paper-inline", "")
            {
                let _ = button.set_attribute("type", "button");
                let _ = button.set_attribute("data-paper-line", &line.to_string());
                button.set_inner_html(&icon("locate"));
                let label = if self.english {
                    format!("Jump to line {line}")
                } else {
                    format!("定位到第 {line} 行")
                };
                let _ = button.append_child(&self.doc.create_text_node(&label));
            }
        }
    }

    fn add(&self, root: &Element, tag: &str, class_name: &str, text: &str) -> Option<Element> {
        let element = self.doc.create_element(tag).ok()?;
        element.set_class_name(class_name);
        if !text.is_empty() {
            element.set_text_content(Some(text));
        }
        root.append_child(&element).ok()?;
        Some(element)
    }
}
