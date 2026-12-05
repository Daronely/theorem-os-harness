use super::{Page, State};
use wasm_bindgen::JsCast;
use web_sys::{
    Element, HtmlAnchorElement, HtmlButtonElement, HtmlDetailsElement, HtmlDialogElement,
    HtmlElement, HtmlFormElement, HtmlInputElement, HtmlSelectElement,
};

impl Page {
    pub(super) fn field<T: JsCast>(&self, name: &str) -> T {
        self.root
            .query_selector(&format!("[data-paper-field={name}]"))
            .ok()
            .flatten()
            .unwrap_or_else(|| panic!("Paper view is missing {name}"))
            .unchecked_into()
    }

    fn set(&self, name: &str, value: &str) {
        self.field::<Element>(name).set_text_content(Some(value));
    }

    pub(super) fn show(&self, name: &str, visible: bool) {
        self.field::<HtmlElement>(name).set_hidden(!visible);
    }

    pub(super) fn mount_view(&self, back: &str, chat: bool) {
        let tr = |zh, en| self.label(zh, en);
        self.root.set_inner_html(&format!(
            r#"<header class="paper-topbar"><div class="paper-wrap paper-topbar-inner">
<a class="brand" href="./"><img src="assets/mark.svg" alt="" width="26" height="26"><span>Theorem<span class="brand-os">OS</span></span></a>
<span class="paper-topbar-title">{page_title}</span>
</div></header>
<main class="paper-wrap paper-main" id="paper-main" tabindex="-1">
<a class="paper-back paper-inline" data-paper-field="back">{arrow}{back_label}</a>
<p role="status" data-paper-field="boot">{loading}</p>
<p role="alert" data-paper-field="boot-error" hidden></p>
<div class="paper-heading" data-paper-field="heading" hidden>
<div><h1 data-paper-field="title"></h1><p class="paper-statement paper-target-name"><code data-paper-field="target"></code></p></div>
<div class="paper-actions" data-paper-field="exports" hidden>
<button class="paper-button paper-primary" type="button" data-paper-action="pdf" data-paper-field="pdf">{download}<span data-paper-field="pdf-label"></span></button>
<a class="paper-button paper-primary" data-paper-field="download">{download}<span data-paper-field="download-label"></span></a>
</div></div>
<div class="paper-controls" data-paper-field="controls" hidden>
<label data-paper-field="targets" hidden>{target}<select data-paper-field="target-select"></select></label>
<button class="paper-button" type="button" data-paper-action="settings" data-paper-field="settings">
<span data-paper-field="settings-icon">{file_pen}</span><span data-paper-field="settings-label"></span></button>
</div>
<p class="paper-error" role="alert" data-paper-field="failure" hidden><span data-paper-field="failure-text"></span>
<button class="paper-inline" type="button" data-paper-action="reload">{reload}</button></p>
<p class="paper-error" role="alert" data-paper-field="job-error" hidden></p>
<p class="paper-progress" role="status" data-paper-field="progress" hidden><i class="spinner" aria-hidden="true"></i>
<strong data-paper-field="phase"></strong><span>{come_back}</span></p>
<section class="paper-panel paper-empty" data-paper-field="empty" hidden>
<div class="paper-empty-icon">{file_pen}</div><div><h2 data-paper-field="empty-title"></h2><p data-paper-field="empty-instructions" hidden></p></div>
</section>
<div class="paper-grid" data-paper-field="source" hidden>
<section class="paper-sheet" aria-label="{source_label}">
<div class="paper-filebar">
<div class="paper-files" role="group" aria-label="{choose_file}">
<button type="button" aria-pressed="true" data-paper-action="main" data-paper-field="main">{file}<span data-paper-field="main-label"></span></button>
<button type="button" aria-pressed="false" data-paper-action="template" data-paper-field="template">{file}<span data-paper-field="template-label"></span></button>
</div>
<button class="paper-copy" type="button" data-paper-action="copy">{copy_icon}{copy}</button>
</div>
<span class="sr-only" role="status" data-paper-field="copy-status"></span>
<pre class="paper-code" aria-label="main.tex" lang="en" data-paper-field="code"><code data-paper-field="lines"></code></pre>
</section>
<aside class="paper-panel" aria-labelledby="paper-review-title">
<header class="paper-panel-head"><h2 id="paper-review-title">{review}</h2>
<span class="paper-badge" data-paper-field="review-badge"><span data-paper-field="review-icon"></span><span data-paper-field="review-text"></span></span>
</header>
<div data-paper-field="findings"></div>
</aside>
</div>
<dialog class="paper-dialog" data-paper-field="dialog" aria-labelledby="paper-settings-title">
<form data-paper-field="form">
<header><h2 id="paper-settings-title">{start_title}</h2></header>
<dl><dt>{target}</dt><dd class="paper-target-name"><code data-paper-field="dialog-target"></code></dd>
<dt>{model}</dt><dd class="paper-target-name"><span data-paper-field="provider-name"></span><span data-paper-field="model-ready" hidden> · <code data-paper-field="model-name"></code></span></dd></dl>
<details class="paper-model-settings" data-paper-field="model-settings">
<summary>{change_model}</summary>
<label><span id="paper-model-provider-label">{model_provider}</span>
<select aria-labelledby="paper-model-provider-label" data-paper-field="provider"></select></label>
<label>{model}<input data-paper-field="model" maxlength="128" required></label>
</details>
<div data-paper-field="key-slot"></div>
<p data-paper-field="key-note" hidden></p>
<p class="paper-error" role="alert" data-paper-field="dialog-error" hidden></p>
<footer><button type="button" class="paper-button" data-paper-action="close" data-paper-field="close">{cancel}</button>
<button type="submit" class="paper-button paper-primary" data-paper-field="generate">{start}</button></footer>
</form>
</dialog>
</main>"#,
            page_title = tr("论文初稿", "Paper draft"),
            arrow = icon("arrow"),
            back_label = if chat { tr("返回对话", "Back to conversation") } else { tr("返回工作台", "Back to workbench") },
            loading = tr("正在读取验收证明…", "Loading the accepted proof…"),
            download = icon("download"),
            target = tr("目标定理", "Target theorem"),
            file_pen = icon("file-pen"),
            reload = tr("重新读取", "Reload"),
            come_back = tr("可以离开页面，稍后回来查看。", "You can leave this page and return later."),
            source_label = tr("LaTeX 源码", "LaTeX source"),
            choose_file = tr("选择源文件", "Choose a source file"),
            file = icon("file"),
            copy = tr("复制", "Copy"),
            copy_icon = icon("copy"),
            review = tr("独立审阅", "Independent review"),
            start_title = tr("开始生成初稿", "Start generating the draft"),
            model = tr("模型", "Model"),
            change_model = tr("更改模型", "Change model"),
            model_provider = tr("模型服务商", "Model provider"),
            cancel = tr("取消", "Cancel"),
            start = tr("开始生成", "Start generation"),
        ));
        self.field::<HtmlAnchorElement>("back").set_href(back);
        self.doc
            .set_title(tr("论文初稿 · TheoremOS", "Paper draft · TheoremOS"));
        if let Some(html) = self.doc.document_element() {
            let _ = html.set_attribute("lang", tr("zh-CN", "en"));
        }
        if let Ok(Some(skip)) = self.doc.query_selector(".skip-link") {
            skip.set_text_content(Some(tr("跳到主要内容", "Skip to main content")));
        }
    }

    pub(super) fn boot_error(&self, failure: &str) {
        self.show("boot", false);
        self.show("boot-error", true);
        self.set("boot-error", failure);
    }

    pub(super) fn render(&self) {
        let state = self.state.borrow();
        let overview = state.overview.as_ref();
        let job = state.job(&self.run);
        let busy = job.is_some_and(|job| job.active());
        let draft = job.and_then(|job| job.draft.as_ref());
        let can_export = draft.is_some() && !busy;
        self.show("heading", overview.is_some());
        self.show("controls", overview.is_some());
        if let Some(overview) = overview {
            self.set("title", &overview.title);
            self.set("target", state.target());
            self.show("targets", overview.targets.len() > 1);
            let select = self.field::<HtmlSelectElement>("target-select");
            if select.length() as usize != overview.targets.len() {
                let options = overview
                    .targets
                    .iter()
                    .map(|name| (name.as_str(), name.as_str()));
                self.render_options(&select, options);
            }
            select.set_value(state.target());
            select.set_disabled(state.submitting);
            self.field::<HtmlButtonElement>("settings").set_disabled(
                state.reading || busy || overview.providers.is_empty() || state.submitting,
            );
            self.set(
                "settings-label",
                if draft.is_some() {
                    self.label("重新生成", "Regenerate")
                } else {
                    self.label("生成初稿", "Generate draft")
                },
            );
            self.field::<Element>("settings-icon")
                .set_inner_html(&icon(if draft.is_some() { "again" } else { "file-pen" }));
        }
        self.show("exports", can_export);
        let download = self.field::<HtmlAnchorElement>("download");
        if can_export {
            let path = format!("{}/download?{}", self.base, self.query());
            download.set_href(&path);
            download.set_download("");
            self.set(
                "download-label",
                if draft.is_some_and(|draft| draft.review == "pending") {
                    self.label("下载待审源稿", "Download draft for review")
                } else {
                    self.label("下载 LaTeX 源稿", "Download LaTeX source")
                },
            );
        } else {
            let _ = download.remove_attribute("href");
            let _ = download.remove_attribute("download");
        }
        self.field::<HtmlButtonElement>("pdf")
            .set_disabled(state.exporting);
        self.set(
            "pdf-label",
            if state.exporting {
                self.label("正在导出 PDF…", "Exporting PDF…")
            } else {
                self.label("导出 PDF", "Export PDF")
            },
        );

        let dialog = self.field::<HtmlDialogElement>("dialog");
        self.show("failure", !state.failure.is_empty() && !dialog.open());
        self.show("dialog-error", !state.failure.is_empty() && dialog.open());
        self.set("failure-text", &state.failure);
        self.set("dialog-error", &state.failure);
        let detail = job.and_then(|job| job.error.as_deref()).unwrap_or_default();
        self.show("job-error", !detail.is_empty());
        if !detail.is_empty() {
            let message = match detail {
                "invalid_structure" => self
                    .label(
                        "修订后的 LaTeX 未通过结构检查。",
                        "The revised LaTeX did not pass the structure check.",
                    )
                    .to_owned(),
                "interrupted" => self
                    .label(
                        "生成已中断，可以重新生成。",
                        "Generation was interrupted. You can try again.",
                    )
                    .to_owned(),
                "generation_failed" => self
                    .label(
                        "模型未能生成或审阅完整的正文。",
                        "The model could not finish drafting or reviewing the paper.",
                    )
                    .to_owned(),
                other => self.localize(other),
            };
            self.set("job-error", &message);
        }
        self.show("progress", busy);
        if let Some(job) = job.filter(|job| job.active()) {
            self.set(
                "phase",
                match job.status.as_str() {
                    "reviewing" => self.label("正在独立审阅", "Reviewing the draft"),
                    "revising" => self.label("正在按意见修订", "Revising the draft"),
                    _ => self.label("正在撰写正文", "Writing the draft"),
                },
            );
        }
        self.show(
            "empty",
            state.session.is_some() && draft.is_none() && !busy && state.failure.is_empty(),
        );
        self.set(
            "empty-title",
            if state.reading {
                self.label("正在读取验收证明…", "Loading the accepted proof…")
            } else {
                self.label("尚无论文初稿", "No paper draft yet")
            },
        );
        self.show("empty-instructions", !state.reading);
        self.set("empty-instructions", if overview.is_none_or(|overview| overview.providers.is_empty()) {
            self.label("请先为工作台配置支持 Responses API 的模型服务商。", "Configure a Responses API provider for the workbench to generate a draft.")
        } else {
            self.label("点击「生成初稿」，模型会根据已验收的 Lean 证明撰写英文正文。", "Select Generate draft to write the English paper from the accepted Lean proof.")
        });
        let has_source = draft.is_some();
        self.show("source", has_source);
        self.set("main-label", if has_source { "main.tex" } else { "" });
        self.set(
            "template-label",
            if has_source { "template.tex" } else { "" },
        );
        self.update_source(job);
        self.update_settings(&state);
    }

    fn render_options<'a>(
        &self,
        select: &HtmlSelectElement,
        options: impl Iterator<Item = (&'a str, &'a str)>,
    ) {
        select.set_text_content(None);
        for (value, name) in options {
            let Ok(element) = self.doc.create_element("option") else {
                continue;
            };
            let _ = element.set_attribute("value", value);
            element.set_text_content(Some(name));
            let _ = select.append_child(&element);
        }
    }

    pub(super) fn api_key_input(&self) -> Option<HtmlInputElement> {
        self.field::<Element>("key-slot")
            .query_selector("input")
            .ok()
            .flatten()
            .map(JsCast::unchecked_into)
    }

    pub(super) fn open_settings(&self) {
        let state = self.state.borrow();
        let Some(overview) = state.overview.as_ref() else {
            return;
        };
        let Some(provider) = overview
            .providers
            .iter()
            .find(|provider| Some(&provider.id) == overview.default_provider_id.as_ref())
        else {
            return;
        };
        let id = provider.id.clone();
        let model_is_empty = provider.default_model.is_empty();
        let select = self.field::<HtmlSelectElement>("provider");
        self.render_options(
            &select,
            overview
                .providers
                .iter()
                .map(|provider| (provider.id.as_str(), provider.name.as_str())),
        );
        drop(state);
        let form = self.field::<HtmlFormElement>("form");
        form.reset();
        self.field::<HtmlDetailsElement>("model-settings")
            .set_open(model_is_empty);
        self.select_provider(id);
        let _ = self.field::<HtmlDialogElement>("dialog").show_modal();
        self.render();
    }

    pub(super) fn select_provider(&self, id: String) {
        let model = {
            let state = self.state.borrow();
            let Some(overview) = state.overview.as_ref() else {
                return;
            };
            let Some(provider) = overview.providers.iter().find(|provider| provider.id == id)
            else {
                return;
            };
            provider.default_model.clone()
        };
        self.field::<HtmlSelectElement>("provider").set_value(&id);
        self.field::<HtmlInputElement>("model").set_value(&model);
        self.field::<Element>("key-slot").set_text_content(None);
        {
            let mut state = self.state.borrow_mut();
            state.provider_id = id;
            state.failure.clear();
        }
        self.render();
    }

    pub(super) fn render_model(&self) {
        self.update_settings(&self.state.borrow());
    }

    fn update_settings(&self, state: &State) {
        let provider = state.provider();
        self.set("dialog-target", state.target());
        self.set(
            "provider-name",
            provider.map_or("", |provider| &provider.name),
        );
        let model = self.field::<HtmlInputElement>("model");
        let value = model.value();
        self.set("model-name", &value);
        self.show("model-ready", !value.is_empty());
        model.set_disabled(state.submitting);
        self.field::<HtmlSelectElement>("provider")
            .set_disabled(state.submitting);
        self.field::<HtmlButtonElement>("close")
            .set_disabled(state.submitting);
        self.field::<HtmlButtonElement>("generate")
            .set_disabled(state.submitting || provider.is_none() || value.trim().is_empty());
        let mut note = "";
        let mut key_input = false;
        if let Some(provider) = provider {
            match provider.key.as_str() {
                "required" if self.tab_key(state, provider).is_some() => {
                    note = self.label(
                        "将使用此标签页已记住的 API Key。",
                        "Uses the API key remembered in this tab.",
                    );
                }
                "required" => key_input = true,
                "saved" => note = self.label("将使用已保存的 API Key。", "Uses the saved API key."),
                "server" => {
                    note = self.label(
                        "将使用工作台配置的 API Key。",
                        "Uses the API key configured for the workbench.",
                    )
                }
                _ => {}
            }
        }
        let slot = self.field::<Element>("key-slot");
        if key_input && self.api_key_input().is_none() {
            slot.set_inner_html(r#"<label>API Key<input name="apiKey" type="password" autocomplete="off" minlength="8" maxlength="4096" required></label>"#);
        } else if !key_input {
            slot.set_text_content(None);
        }
        self.set("key-note", note);
        self.show("key-note", !note.is_empty());
    }
}

// The same Lucide glyphs the hosted page used before the WASM migration.
pub(super) fn icon(name: &str) -> String {
    let shapes = match name {
        "arrow" => r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#,
        "download" => {
            r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="m7 10 5 5 5-5"/><path d="M12 15V3"/>"#
        }
        "file-pen" => {
            r#"<path d="M12 22H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8l6 6v3"/><path d="M14 2v6h6"/><path d="M18 15 12 21l-1 2 2-1 6-6"/>"#
        }
        "file" => {
            r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8l6 6v12a2 2 0 0 1-2 2Z"/><path d="M14 2v6h6"/><path d="m10 12-2 2 2 2m4-4 2 2-2 2"/>"#
        }
        "copy" => {
            r#"<rect width="14" height="14" x="8" y="8" rx="2"/><path d="M4 16c-1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#
        }
        "again" => r#"<path d="M3 12a9 9 0 1 1 2.6 6.4M3 12V4m0 8h8"/>"#,
        "check" => r#"<path d="m20 6-11 11-5-5"/>"#,
        "alert" => r#"<circle cx="12" cy="12" r="10"/><path d="M12 8v4m0 4h.01"/>"#,
        "locate" => {
            r#"<circle cx="12" cy="12" r="7"/><circle cx="12" cy="12" r="2"/><path d="M12 2v3m0 14v3M2 12h3m14 0h3"/>"#
        }
        _ => "",
    };
    format!(
        r#"<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{shapes}</svg>"#
    )
}
