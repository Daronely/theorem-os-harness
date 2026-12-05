use crate::browser::Listener;
use js_sys::{Array, Function, Promise, Reflect};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Blob, BlobPropertyBag, Document, Event, HtmlAnchorElement, HtmlButtonElement,
    HtmlDialogElement, HtmlElement, HtmlFormElement, HtmlInputElement, HtmlOptionElement,
    HtmlSelectElement, HtmlTextAreaElement, Storage, Url, UrlSearchParams, Window,
};

const DRAFT_KEY: &str = "theoremos:feedback-draft:v1";
const DRAFT_SCHEMA: &str = "theoremos.feedback-draft.v1";
const ISSUE_URL: &str = "https://github.com/HuggingMath/TheoremOS/issues/new";

#[derive(Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    #[default]
    Bug,
    Feature,
    Question,
}

impl Kind {
    fn read(value: &str) -> Self {
        match value {
            "feature" => Self::Feature,
            "question" => Self::Question,
            _ => Self::Bug,
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::Bug => "bug",
            Self::Feature => "feature",
            Self::Question => "question",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Self::Bug => "[Bug]",
            Self::Feature => "[Feature]",
            Self::Question => "[Question]",
        }
    }
}

struct KindText {
    name: &'static str,
    hint: &'static str,
    placeholder: &'static str,
}

struct Text {
    kinds: [KindText; 3],
    missing_subject: &'static str,
    missing_description: &'static str,
    headings: [&'static str; 4],
    footer: &'static str,
    long_note: &'static str,
    note: &'static str,
    copied: &'static str,
    copy_failed: &'static str,
    downloaded: &'static str,
    draft_saved: &'static str,
    draft_restored: &'static str,
    draft_cleared: &'static str,
    draft_unavailable: &'static str,
    clear_confirm: &'static str,
}

const ZH: Text = Text {
    kinds: [
        KindText {
            name: "问题反馈",
            hint: "附上复现步骤、错误信息和预期结果，方便排查。",
            placeholder: "请描述遇到的问题",
        },
        KindText {
            name: "功能建议",
            hint: "说明使用场景，以及这项改进能解决的问题。",
            placeholder: "你希望增加或改进什么？",
        },
        KindText {
            name: "使用咨询",
            hint: "附上已经查阅的资料或尝试过的方法。",
            placeholder: "你想了解什么？",
        },
    ],
    missing_subject: "请填写反馈标题。",
    missing_description: "请填写详细描述。",
    headings: ["反馈类型", "相关位置", "详细描述", "环境与版本"],
    footer: "来自 TheoremOS 反馈页。",
    long_note: "内容较长，请先复制或下载全文，再到 GitHub 粘贴发布。",
    note: "将在 GitHub 打开草稿，提交后公开。",
    copied: "已复制反馈全文。",
    copy_failed: "未能自动复制，已选中全文，可手动复制。",
    downloaded: "已准备反馈 Markdown 下载。",
    draft_saved: "草稿已保留在此标签页。",
    draft_restored: "已恢复上次填写的反馈。",
    draft_cleared: "已清空反馈草稿。",
    draft_unavailable: "浏览器未能保留草稿，离开前请复制或下载全文。",
    clear_confirm: "清空这份尚未发布的反馈？",
};

const EN: Text = Text {
    kinds: [
        KindText {
            name: "Bug report",
            hint: "Add steps to reproduce, error messages and the expected result.",
            placeholder: "Describe the problem",
        },
        KindText {
            name: "Feature request",
            hint: "Explain when you would use this and the problem it would solve.",
            placeholder: "What would you like added or improved?",
        },
        KindText {
            name: "Question",
            hint: "Add what you have read or tried so far.",
            placeholder: "What would you like to know?",
        },
    ],
    missing_subject: "Enter a title for your feedback.",
    missing_description: "Enter a description.",
    headings: ["Type", "Area", "Description", "Environment"],
    footer: "Sent from the TheoremOS feedback page.",
    long_note: "This is too long for a link. Copy or download the full text, then paste it on GitHub.",
    note: "A draft opens on GitHub. It becomes public when you submit it there.",
    copied: "Copied the full text.",
    copy_failed: "Could not copy automatically. The full text is selected so you can copy it.",
    downloaded: "The Markdown download is ready.",
    draft_saved: "Draft saved in this tab.",
    draft_restored: "Your previous feedback has been restored.",
    draft_cleared: "Feedback draft cleared.",
    draft_unavailable: "The browser could not save your draft. Copy or download it before leaving.",
    clear_confirm: "Clear this unpublished feedback?",
};

#[derive(Deserialize, Serialize)]
struct Draft {
    schema: String,
    kind: Kind,
    area: String,
    subject: String,
    description: String,
    environment: String,
}

impl Draft {
    fn parse(raw: &str) -> Option<Self> {
        let draft: Self = serde_json::from_str(raw).ok()?;
        (draft.schema == DRAFT_SCHEMA
            && matches!(
                draft.area.as_str(),
                "" | "workbench" | "website" | "lean" | "access" | "other"
            )
            && draft.subject.encode_utf16().count() <= 100
            && draft.description.encode_utf16().count() <= 10_000
            && draft.environment.encode_utf16().count() <= 240)
            .then_some(draft)
    }
}

struct Page {
    window: Window,
    document: Document,
    text: &'static Text,
    form: HtmlFormElement,
    kinds: Vec<HtmlInputElement>,
    area: HtmlSelectElement,
    subject: HtmlInputElement,
    description: HtmlTextAreaElement,
    environment: HtmlInputElement,
    hint: HtmlElement,
    count: HtmlElement,
    review: HtmlDialogElement,
    summary: HtmlElement,
    note: HtmlElement,
    markdown: HtmlTextAreaElement,
    github: HtmlAnchorElement,
    status: HtmlElement,
    draft_status: HtmlElement,
    clear_draft: HtmlButtonElement,
    unsaved_draft: Cell<bool>,
}

fn element<T: JsCast>(document: &Document, id: &str) -> Result<T, JsValue> {
    document
        .get_element_by_id(id)
        .and_then(|node| node.dyn_into::<T>().ok())
        .ok_or_else(|| format!("Missing feedback element: {id}").into())
}

fn whitespace(ch: char) -> bool {
    (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}'
}

impl Page {
    fn read(window: Window, document: Document, text: &'static Text) -> Result<Self, JsValue> {
        let form: HtmlFormElement = element(&document, "feedback-form")?;
        let inputs = form.query_selector_all("input[name=\"feedback-kind\"]")?;
        let kinds = (0..inputs.length())
            .filter_map(|index| inputs.item(index)?.dyn_into().ok())
            .collect();
        Ok(Self {
            window,
            text,
            form,
            kinds,
            area: element(&document, "feedback-area")?,
            subject: element(&document, "feedback-subject")?,
            description: element(&document, "feedback-description")?,
            environment: element(&document, "feedback-environment")?,
            hint: element(&document, "feedback-description-hint")?,
            count: element(&document, "feedback-count")?,
            review: element(&document, "feedback-review")?,
            summary: element(&document, "feedback-review-summary")?,
            note: element(&document, "feedback-review-note")?,
            markdown: element(&document, "feedback-markdown")?,
            github: element(&document, "feedback-github")?,
            status: element(&document, "feedback-export-status")?,
            draft_status: element(&document, "feedback-draft-status")?,
            clear_draft: element(&document, "feedback-clear-draft")?,
            unsaved_draft: Cell::new(false),
            document,
        })
    }

    fn kind(&self) -> Kind {
        self.kinds
            .iter()
            .find(|input| input.checked())
            .map(|input| Kind::read(&input.value()))
            .unwrap_or_default()
    }

    fn kind_text(&self, kind: Kind) -> &KindText {
        &self.text.kinds[match kind {
            Kind::Bug => 0,
            Kind::Feature => 1,
            Kind::Question => 2,
        }]
    }

    fn set_kind(&self, kind: Kind) {
        for input in &self.kinds {
            input.set_checked(input.value() == kind.value());
        }
    }

    fn update_fields(&self) {
        let kind = self.kind();
        let subject = self.subject.value();
        let description = self.description.value();
        let kind_text = self.kind_text(kind);
        self.hint.set_text_content(Some(kind_text.hint));
        self.description.set_placeholder(kind_text.placeholder);
        self.subject
            .set_custom_validity(if subject.trim_matches(whitespace).is_empty() {
                self.text.missing_subject
            } else {
                ""
            });
        self.description
            .set_custom_validity(if description.trim_matches(whitespace).is_empty() {
                self.text.missing_description
            } else {
                ""
            });
        self.count.set_text_content(Some(&format!(
            "{} / {}",
            description.encode_utf16().count(),
            self.description.max_length()
        )));
        self.clear_draft.set_disabled(
            subject.is_empty()
                && description.is_empty()
                && self.environment.value().is_empty()
                && self.area.value().is_empty()
                && kind == Kind::Bug,
        );
    }

    fn storage(&self) -> Result<Storage, JsValue> {
        self.window
            .session_storage()?
            .ok_or_else(|| "Feedback draft storage unavailable".into())
    }

    fn save_draft(&self) {
        self.update_fields();
        let draft = Draft {
            schema: DRAFT_SCHEMA.to_owned(),
            kind: self.kind(),
            area: self.area.value(),
            subject: self.subject.value(),
            description: self.description.value(),
            environment: self.environment.value(),
        };
        let saved = serde_json::to_string(&draft)
            .map_err(|error| JsValue::from_str(&error.to_string()))
            .and_then(|json| self.storage()?.set_item(DRAFT_KEY, &json))
            .is_ok();
        self.unsaved_draft.set(!saved);
        self.draft_status.set_text_content(Some(if saved {
            self.text.draft_saved
        } else {
            self.text.draft_unavailable
        }));
    }

    fn restore_draft(&self) -> bool {
        let saved = match self
            .storage()
            .and_then(|storage| storage.get_item(DRAFT_KEY))
        {
            Ok(value) => value,
            Err(_) => {
                self.draft_status
                    .set_text_content(Some(self.text.draft_unavailable));
                return false;
            }
        };
        let Some(draft) = saved.as_deref().and_then(Draft::parse) else {
            return false;
        };
        self.set_kind(draft.kind);
        self.area.set_value(&draft.area);
        self.subject.set_value(&draft.subject);
        self.description.set_value(&draft.description);
        self.environment.set_value(&draft.environment);
        self.draft_status
            .set_text_content(Some(self.text.draft_restored));
        true
    }

    fn prefill(&self, params: &UrlSearchParams) -> bool {
        let kind = params.get("kind");
        let area = params.get("area");
        let environment = params.get("environment");
        if kind.as_deref().unwrap_or_default().is_empty()
            && area.as_deref().unwrap_or_default().is_empty()
            && environment.is_none()
        {
            return false;
        }
        if let Some(kind) = kind {
            self.set_kind(Kind::read(&kind));
        }
        if let Some(value) = area {
            let valid = (0..self.area.length()).any(|index| {
                self.area
                    .item(index)
                    .and_then(|item| item.dyn_into::<HtmlOptionElement>().ok())
                    .is_some_and(|option| option.value() == value && !option.disabled())
            });
            self.area.set_value(if valid { &value } else { "" });
        }
        if let Some(environment) = environment {
            let single_line = environment
                .split(whitespace)
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let limit = self.environment.max_length().max(0) as usize;
            let mut units = 0;
            let end = single_line.char_indices().find_map(|(offset, ch)| {
                units += ch.len_utf16();
                (units > limit).then_some(offset)
            });
            self.environment
                .set_value(&single_line[..end.unwrap_or(single_line.len())]);
        }
        true
    }

    fn begin(&self) -> Result<(), JsValue> {
        let restored = self.restore_draft();
        // Entry context can update earlier prefills. Keep a draft once a reader has typed text.
        let typed_work = restored
            && (!self.subject.value().trim_matches(whitespace).is_empty()
                || !self.description.value().trim_matches(whitespace).is_empty());
        let prefilled = !typed_work
            && self.prefill(&UrlSearchParams::new_with_str(
                &self.window.location().search()?,
            )?);
        if prefilled
            || (!restored
                && (!self.area.value().is_empty()
                    || !self.environment.value().is_empty()
                    || self.kind() != Kind::Bug))
        {
            self.save_draft();
        }
        self.update_fields();
        Ok(())
    }

    fn clear(&self) -> Result<(), JsValue> {
        if !self.window.confirm_with_message(self.text.clear_confirm)? {
            return Ok(());
        }
        // Remove stored content before clearing the editor, so an old draft cannot reappear.
        if self
            .storage()
            .and_then(|storage| storage.remove_item(DRAFT_KEY))
            .is_err()
        {
            self.draft_status
                .set_text_content(Some(self.text.draft_unavailable));
            return Ok(());
        }
        self.form.reset();
        self.update_fields();
        self.unsaved_draft.set(false);
        self.draft_status
            .set_text_content(Some(self.text.draft_cleared));
        let page_url = Url::new(&self.window.location().href()?)?;
        for key in ["kind", "area", "environment"] {
            page_url.search_params().delete(key);
        }
        self.window.history()?.replace_state_with_url(
            &JsValue::NULL,
            "",
            Some(&page_url.href()),
        )?;
        self.subject.focus()
    }

    fn preview(&self) -> Result<(), JsValue> {
        self.update_fields();
        if !self.form.report_validity() {
            return Ok(());
        }
        let kind = self.kind();
        let [
            kind_heading,
            area_heading,
            description_heading,
            environment_heading,
        ] = self.text.headings;
        let title = format!(
            "{} {}",
            kind.prefix(),
            self.subject.value().trim_matches(whitespace),
        );
        let area = self
            .area
            .selected_options()
            .item(0)
            .and_then(|option| option.text_content())
            .unwrap_or_else(|| self.area.value());
        let description = self.description.value();
        let environment = self.environment.value();
        let environment = environment.trim_matches(whitespace);
        let mut body = format!(
            "### {kind_heading}\n{}\n\n### {area_heading}\n{area}\n\n### {description_heading}\n{}",
            self.kind_text(kind).name,
            description.trim_matches(whitespace),
        );
        if !environment.is_empty() {
            body.push_str(&format!("\n\n### {environment_heading}\n{environment}"));
        }
        body.push_str(&format!("\n\n---\n{}", self.text.footer));
        let destination = Url::new(ISSUE_URL)?;
        let params = destination.search_params();
        params.set("title", &title);
        params.set("body", &body);
        let needs_paste = destination.href().len() > 7500;
        if needs_paste {
            params.delete("body");
        }

        self.markdown.set_value(&format!("# {title}\n\n{body}\n"));
        self.summary.set_text_content(Some(&title));
        self.note.set_text_content(Some(if needs_paste {
            self.text.long_note
        } else {
            self.text.note
        }));
        self.github.set_href(&destination.href());
        self.status.set_text_content(Some(""));
        self.review.show_modal()?;
        self.markdown.set_selection_range(0, 0)?;
        self.markdown.set_scroll_top(0);
        self.markdown.set_scroll_left(0);
        Ok(())
    }

    fn clipboard_write(&self) -> Result<Promise, JsValue> {
        let clipboard = Reflect::get(&self.window.navigator(), &"clipboard".into())?;
        // Some browsers omit the API. Keep synchronous failures on the same fallback path
        // as rejected clipboard promises.
        let write = Reflect::get(&clipboard, &"writeText".into())?.dyn_into::<Function>()?;
        let result = write.call1(&clipboard, &self.markdown.value().into())?;
        Ok(Promise::resolve(&result))
    }

    fn copy(self: &Rc<Self>) {
        let pending = self.clipboard_write();
        let page = self.clone();
        spawn_local(async move {
            let copied = match pending {
                Ok(promise) => JsFuture::from(promise).await.is_ok(),
                Err(_) => false,
            };
            if copied {
                page.status.set_text_content(Some(page.text.copied));
            } else {
                let _ = page.markdown.focus();
                page.markdown.select();
                page.status.set_text_content(Some(page.text.copy_failed));
            }
        });
    }

    fn download(&self) -> Result<(), JsValue> {
        let link = self
            .document
            .create_element("a")?
            .dyn_into::<HtmlAnchorElement>()?;
        let content = Array::of1(&self.markdown.value().into());
        let options = BlobPropertyBag::new();
        options.set_type("text/markdown;charset=utf-8");
        let blob = Blob::new_with_str_sequence_and_options(&content, &options)?;
        let object_url = Url::create_object_url_with_blob(&blob)?;
        link.set_href(&object_url);
        link.set_download("theoremos-feedback.md");
        link.click();
        let revoke = Closure::once_into_js(move || {
            let _ = Url::revoke_object_url(&object_url);
        });
        self.window
            .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 1000)?;
        self.status.set_text_content(Some(self.text.downloaded));
        Ok(())
    }
}

thread_local! {
    static LISTENERS: Cell<Vec<Listener>> = const { Cell::new(Vec::new()) };
}

pub(crate) fn mount_public_feedback() -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("Missing feedback window")?;
    let document = window.document().ok_or("Missing feedback document")?;
    let root = document
        .document_element()
        .ok_or("Missing feedback document root")?;
    let language = root.get_attribute("lang").unwrap_or_default();
    let text = if language.to_ascii_lowercase().starts_with("en") {
        &EN
    } else {
        &ZH
    };
    let fallback: HtmlElement = element(&document, "feedback-fallback")?;
    let close: HtmlButtonElement = element(&document, "feedback-review-close")?;
    let copy: HtmlButtonElement = element(&document, "feedback-copy")?;
    let download: HtmlButtonElement = element(&document, "feedback-download")?;
    let page = Rc::new(Page::read(window, document, text)?);
    let handler = |run: fn(&Rc<Page>, Event)| {
        let page = page.clone();
        move |event| run(&page, event)
    };
    let listeners = vec![
        Listener::new(
            page.form.clone().into(),
            "input",
            handler(|page, _| page.save_draft()),
        )?,
        Listener::new(
            page.form.clone().into(),
            "change",
            handler(|page, _| page.save_draft()),
        )?,
        Listener::new(
            page.window.clone().into(),
            "beforeunload",
            handler(|page, event| {
                if page.unsaved_draft.get() {
                    event.prevent_default();
                    let _ = Reflect::set(&event, &"returnValue".into(), &"".into());
                }
            }),
        )?,
        Listener::new(
            page.clear_draft.clone().into(),
            "click",
            handler(|page, _| {
                let _ = page.clear();
            }),
        )?,
        Listener::new(
            page.form.clone().into(),
            "submit",
            handler(|page, event| {
                event.prevent_default();
                let _ = page.preview();
            }),
        )?,
        Listener::new(
            close.into(),
            "click",
            handler(|page, _| page.review.close()),
        )?,
        Listener::new(copy.into(), "click", handler(|page, _| page.copy()))?,
        Listener::new(
            download.into(),
            "click",
            handler(|page, _| {
                let _ = page.download();
            }),
        )?,
    ];
    page.begin()?;
    page.form.set_hidden(false);
    fallback.set_hidden(true);
    LISTENERS.set(listeners);
    root.set_attribute("data-feedback-ready", "true")
}
