use super::{Context, Mounted};
use crate::{
    browser::Listener,
    markup_text::escape_html as escape,
    research_inbox::stamp,
    research_mutation::ResearchMutation,
    research_page::{element, field},
};
use js_sys::{Object, Reflect, encode_uri_component};
use serde::Deserialize;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, AbortSignal, Element, HtmlInputElement, RequestInit, UrlSearchParams,
};

const DRAFTS: &str = "/api/research/personal/drafts";

#[derive(Deserialize)]
struct DraftList {
    account: bool,
    items: Vec<Draft>,
}

#[derive(Deserialize)]
struct Draft {
    id: String,
    scope: Scope,
    versions: Vec<Version>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Scope {
    kind: String,
    project_id: Option<String>,
    statement_version_id: Option<String>,
    run_id: Option<String>,
    task_id: Option<String>,
    task_version: Option<String>,
    commit: Option<String>,
    issue_id: Option<String>,
    thread_id: Option<String>,
    source_feedback_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    id: String,
    revision: u64,
    summary: String,
    device_name: String,
    saved_at: String,
    conflict: bool,
    status: Option<String>,
    submission: Option<Submission>,
}

#[derive(Deserialize)]
struct Submission {
    href: Option<String>,
}

impl Version {
    fn open(&self) -> bool {
        self.status.as_deref().unwrap_or("open") == "open"
    }
}

impl Draft {
    fn editor_href(&self, version: &Version) -> Result<String, JsValue> {
        let scope = &self.scope;
        let params = UrlSearchParams::new()?;
        if let Some(project) = scope.project_id.as_deref() {
            params.set("id", project);
        }
        params.set("accountDraft", &self.id);
        params.set("draftVersion", &version.id);
        if scope.kind == "problem" {
            return Ok(format!("./?{}", String::from(params.to_string())));
        }
        for (key, value) in [
            ("version", &scope.statement_version_id),
            ("run", &scope.run_id),
            ("task", &scope.task_id),
            ("taskVersion", &scope.task_version),
            ("commit", &scope.commit),
        ] {
            if let Some(value) = value {
                params.set(key, value);
            }
        }
        if scope.run_id.is_some()
            && matches!(
                scope.kind.as_str(),
                "guidance" | "annotation" | "annotation-reply" | "review"
            )
        {
            params.delete("id");
            if let Some(project) = &scope.project_id {
                params.set("project", project);
            }
            params.set("tab", "route");
            if let Some(thread) = &scope.thread_id {
                params.set("annotation", thread);
            }
            if let Some(source) = &scope.source_feedback_id {
                params.set("feedback", source);
            }
            return Ok(format!("problem.html?{}", String::from(params.to_string())));
        }
        if let Some(source) = &scope.source_feedback_id {
            match scope.kind.as_str() {
                "review" => params.set("feedback", source),
                "candidate" => params.set("revise", source),
                _ => {}
            }
        }
        let fragment = match (scope.kind.as_str(), &scope.issue_id) {
            ("candidate", _) => "candidate-composer".into(),
            (_, Some(issue)) => format!("issue-{issue}"),
            ("issue", None) => "collaboration-issues".into(),
            _ => "project-feedback".into(),
        };
        Ok(format!(
            "theorems.html?{}#{fragment}",
            String::from(params.to_string())
        ))
    }
}

struct Panel {
    context: Context,
    root: Element,
    rows: Element,
    filter: Element,
    status: Element,
    error: Element,
    controller: AbortController,
    loading: Cell<bool>,
    show_archived: Cell<bool>,
    list: RefCell<Option<DraftList>>,
    mutation: RefCell<ResearchMutation>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.controller.abort();
    }
}

impl Panel {
    fn set_busy(&self, busy: bool) {
        self.loading.set(busy);
        self.status
            .toggle_attribute_with_force("hidden", !busy)
            .ok();
        let buttons = self
            .root
            .query_selector_all("[data-draft-refresh], [data-personal-discard-account-draft]");
        if let Ok(buttons) = buttons {
            for index in 0..buttons.length() {
                if let Some(button) = buttons
                    .item(index)
                    .and_then(|node| node.dyn_into::<Element>().ok())
                {
                    button.toggle_attribute_with_force("disabled", busy).ok();
                }
            }
        }
    }

    fn set_error(&self, error: Option<&JsValue>) {
        let message = error.map(|error| {
            if field(error, "name").as_string().as_deref() == Some("AbortError") {
                self.context
                    .text(
                        "登录状态已更新，请重试。当前输入已保留。",
                        "Your sign-in was renewed. Please retry. Your input is preserved.",
                    )
                    .to_owned()
            } else {
                self.context.error(error)
            }
        });
        self.error.set_text_content(message.as_deref());
        self.error
            .toggle_attribute_with_force("hidden", message.is_none())
            .ok();
    }

    fn render(&self) -> Result<(), JsValue> {
        let list = self.list.borrow();
        self.filter.toggle_attribute_with_force(
            "hidden",
            list.as_ref().is_some_and(|list| !list.account),
        )?;
        let Some(list) = list.as_ref() else {
            return Ok(());
        };
        let context = &self.context;
        if !list.account {
            self.rows.set_inner_html(&format!(
                "<p>{}</p>",
                context.text(
                    "登录账号后，可以把编辑中的内容保存到账号，在其他设备继续。",
                    "Sign in to save work in progress to your account and continue on another device.",
                ),
            ));
            return Ok(());
        }

        let details = self
            .rows
            .query_selector_all("[data-personal-draft][open]")?;
        let opened = (0..details.length())
            .filter_map(|index| {
                details
                    .item(index)?
                    .dyn_into::<Element>()
                    .ok()?
                    .get_attribute("data-personal-draft")
            })
            .collect::<HashSet<_>>();
        let archived = self.show_archived.get();
        let mut html = String::new();
        for draft in &list.items {
            let mut versions = draft
                .versions
                .iter()
                .filter(|version| archived || version.open())
                .peekable();
            let Some(first) = versions.peek() else {
                continue;
            };
            write!(
                html,
                r#"<details data-personal-draft="{}"{}><summary>{}</summary>"#,
                escape(&draft.id),
                if opened.contains(&draft.id) {
                    " open"
                } else {
                    ""
                },
                escape(&first.summary),
            )
            .unwrap();
            for version in versions {
                self.render_version(&mut html, draft, version)?;
            }
            html.push_str("</details>");
        }
        if html.is_empty() {
            write!(
                html,
                r#"<p data-personal-drafts-empty{}>{}</p>"#,
                if self.loading.get() || !self.error.has_attribute("hidden") { " hidden" } else { "" },
                context.text(
                    "没有未完成的账号草稿。编辑器中可保存工作，也可查看已归档版本。",
                    "No unfinished account drafts. Save work from an editor or show archived versions.",
                ),
            ).unwrap();
        }
        self.rows.set_inner_html(&html);
        Ok(())
    }

    fn render_version(
        &self,
        html: &mut String,
        draft: &Draft,
        version: &Version,
    ) -> Result<(), JsValue> {
        let context = &self.context;
        write!(
            html,
            r#"<article class="collaboration-draft"><p>{} · {} · {} {}</p>"#,
            escape(&version.device_name),
            escape(&stamp(context.english, &version.saved_at)),
            context.text("版本", "Version"),
            version.revision,
        )
        .unwrap();
        if version.conflict {
            write!(
                html,
                "<p>{}</p>",
                context.text(
                    "与另一台设备的编辑同时保存，两份内容均保留。",
                    "Saved alongside another device’s work. Both versions are preserved.",
                ),
            )
            .unwrap();
        }
        let submitted = version.status.as_deref() == Some("submitted");
        if !version.open()
            && let Some(status) = &version.status
        {
            write!(
                html,
                r#"<p data-draft-status="{}">{}"#,
                escape(status),
                if submitted {
                    context.text("已提交并归档", "Submitted and archived")
                } else {
                    context.text("已丢弃", "Discarded")
                },
            )
            .unwrap();
            if let Some(href) = version
                .submission
                .as_ref()
                .and_then(|submission| submission.href.as_deref())
            {
                write!(
                    html,
                    r#" · <a href="{}">{}</a>"#,
                    escape(href),
                    context.text("查看实际提交记录", "Open the submitted record"),
                )
                .unwrap();
            }
            html.push_str("</p>");
        }
        write!(
            html,
            r#"<a class="button" href="{}">{}</a>"#,
            escape(&draft.editor_href(version)?),
            if draft.scope.kind == "problem" && submitted {
                context.text("以此原题另起一题", "Start a new problem from this version")
            } else {
                context.text("回到编辑器恢复", "Open the editor to restore")
            },
        )
        .unwrap();
        if version.open() {
            write!(
                html,
                r#" <button class="text-button" type="button" data-personal-discard-account-draft="{}"{}>{}</button>"#,
                escape(&version.id),
                if self.loading.get() { " disabled" } else { "" },
                context.text("丢弃这个账号版本", "Discard this account version"),
            ).unwrap();
        }
        html.push_str("</article>");
        Ok(())
    }

    fn reload(self: &Rc<Self>) {
        if self.loading.get() {
            return;
        }
        self.set_busy(true);
        let context = self.context.clone();
        let signal = self.controller.signal();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let result = read(&context, &signal).await;
            if let Some(panel) = weak.upgrade().filter(|_| !signal.aborted()) {
                panel.finish(result);
            }
        });
    }

    fn finish(&self, result: Result<DraftList, JsValue>) {
        self.set_busy(false);
        match result {
            Ok(list) => {
                self.set_error(None);
                self.list.replace(Some(list));
            }
            Err(cause) => self.set_error(Some(&cause)),
        }
        if let Err(cause) = self.render() {
            self.set_error(Some(&cause));
        }
    }

    fn discard(self: &Rc<Self>, id: &str, version_id: &str) -> Result<(), JsValue> {
        if self.loading.get() {
            return Ok(());
        }
        let input = Object::new();
        Reflect::set(&input, &"versionId".into(), &version_id.into())?;
        Reflect::set(&input, &"action".into(), &"discard".into())?;
        let url = format!("{DRAFTS}/{}", String::from(encode_uri_component(id)));
        let Some(request) = self
            .mutation
            .borrow_mut()
            .begin("PATCH".into(), url, &input)?
        else {
            return Ok(());
        };
        self.set_error(None);
        self.set_busy(true);
        let context = self.context.clone();
        let signal = self.controller.signal();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_method(&request.method);
            options.set_signal(Some(&signal));
            options.set_body(&JsValue::from_str(&request.body));
            let result = context
                .transport
                .request(request.url, options.unchecked_into())
                .await;
            if let Some(panel) = weak.upgrade().filter(|_| !signal.aborted()) {
                let status = result
                    .as_ref()
                    .err()
                    .and_then(|error| field(error, "status").as_f64())
                    .map(|status| status as u16);
                panel.mutation.borrow_mut().finish(result.is_ok(), status);
                match result {
                    Ok(_) => {
                        panel.set_busy(false);
                        panel.reload();
                    }
                    Err(cause) => panel.finish(Err(cause)),
                }
            }
        });
        Ok(())
    }
}

async fn read(context: &Context, signal: &AbortSignal) -> Result<DraftList, JsValue> {
    let url = format!("{DRAFTS}?status=all");
    let mut result = context.request(&url, Some(signal)).await;
    if let Err(error) = &result
        && field(error, "name").as_string().as_deref() == Some("AbortError")
        && !signal.aborted()
        && context.transport.is_bound()
    {
        result = context.request(&url, Some(signal)).await;
    }
    serde_json::from_value(result?).map_err(|error| error.to_string().into())
}

pub(super) fn mount(root: &Element, context: Context) -> Result<Mounted, JsValue> {
    root.set_inner_html(&format!(
        r#"<section class="research-personal-drafts" data-personal-drafts-panel>
<div class="research-section-head"><h3>{}</h3><button class="text-button" type="button" data-draft-refresh>{}</button></div>
<p class="research-error" role="alert" data-draft-error hidden></p>
<p role="status" data-draft-loading hidden>{}</p>
<label class="research-check" data-draft-filter><input type="checkbox" data-personal-show-archived-drafts> {}</label>
<div data-draft-rows></div>
</section>"#,
        context.text("账号草稿", "Account drafts"),
        context.text("刷新版本", "Refresh versions"),
        context.text("正在读取账号草稿…", "Loading account drafts…"),
        context.text("显示已提交或已丢弃的草稿", "Show submitted and discarded drafts"),
    ));
    let panel = Rc::new(Panel {
        context,
        root: root.clone(),
        rows: element(root, "[data-draft-rows]")?,
        filter: element(root, "[data-draft-filter]")?,
        status: element(root, "[data-draft-loading]")?,
        error: element(root, "[data-draft-error]")?,
        controller: AbortController::new()?,
        loading: Cell::default(),
        show_archived: Cell::default(),
        list: RefCell::default(),
        mutation: RefCell::default(),
    });
    let for_click = panel.clone();
    let click = Listener::new(root.clone().into(), "click", move |event| {
        let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        else {
            return;
        };
        if target.has_attribute("data-draft-refresh") {
            for_click.reload();
        } else if let Some(version) = target.get_attribute("data-personal-discard-account-draft")
            && let Ok(Some(draft)) = target.closest("[data-personal-draft]")
            && let Some(id) = draft.get_attribute("data-personal-draft")
            && let Err(error) = for_click.discard(&id, &version)
        {
            for_click.set_error(Some(&error));
        }
    })?;
    let for_filter = panel.clone();
    let filter = Listener::new(
        element(root, "[data-personal-show-archived-drafts]")?.into(),
        "change",
        move |event| {
            if let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<HtmlInputElement>().ok())
            {
                for_filter.show_archived.set(input.checked());
                if let Err(error) = for_filter.render() {
                    for_filter.set_error(Some(&error));
                }
            }
        },
    )?;
    panel.reload();
    Ok(Mounted::new((click, filter, panel)))
}
