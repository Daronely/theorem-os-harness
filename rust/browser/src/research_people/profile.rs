use super::{Context, Mounted, own};
use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::escape_html as escape,
    research_inbox::{NativeInbox, stamp, with_people_return},
    research_mutation::ResearchMutation,
};
use js_sys::{Object, Reflect, encode_uri_component};
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Document, Element, FocusOptions, HtmlButtonElement, HtmlDetailsElement,
    HtmlInputElement, RequestInit, ScrollIntoViewOptions, ScrollLogicalPosition, UrlSearchParams,
};

mod picker;

struct Profile {
    root: Element,
    context: Context,
    id: String,
    own: bool,
    prose: Rc<Prose>,
    read: RefCell<Option<AbortController>>,
    lifetime: AbortController,
    mutation: RefCell<ResearchMutation>,
    following: Cell<bool>,
    editor: RefCell<Option<own::Editor>>,
    inbox: RefCell<Option<NativeInbox>>,
    picker: RefCell<Option<picker::Picker>>,
}

pub(super) fn mount(root: &Element, context: Context, id: String) -> Result<Mounted, JsValue> {
    let own = context.own_id == id;
    let prose = context.prose.clone();
    let mut html = format!(
        r#"<div class="research-content">
            <nav class="research-breadcrumb" aria-label="{}"><a href="{}">← {}</a></nav>
            <div data-profile-error hidden></div>
            <div data-profile-loading>
              <section class="research-panel">
                <div class="research-section-head"><div><h2>{}</h2></div></div>
                <p class="research-empty">{}</p>
              </section>
            </div>"#,
        context.text("返回目录", "Back to directory"),
        escape(&context.people_href(None)),
        context.text("返回数学家目录", "Back to mathematicians"),
        context.text("数学家主页", "Researcher profile"),
        context.text("正在读取资料…", "Loading profile…"),
    );
    if own {
        html.push_str(r#"<section id="profile-updates" class="research-own-overview" data-own-research-overview hidden></section>"#);
    }
    html.push_str(r#"<div class="research-content" data-profile-details hidden></div>"#);
    if own {
        html.push_str(r#"<div data-profile-editor hidden></div><div data-profile-feed></div>"#);
    }
    html.push_str("</div>");
    root.set_inner_html(&html);
    let profile = Rc::new(Profile {
        root: root.clone(),
        context,
        id,
        own,
        prose,
        read: RefCell::default(),
        lifetime: AbortController::new()?,
        mutation: RefCell::default(),
        following: Cell::new(false),
        editor: RefCell::default(),
        inbox: RefCell::default(),
        picker: RefCell::default(),
    });
    let weak = Rc::downgrade(&profile);
    let listener = Listener::new(root.clone().into(), "click", move |event| {
        let Some(profile) = weak.upgrade() else {
            return;
        };
        let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        else {
            return;
        };
        if target
            .closest("[data-profile-follow]")
            .ok()
            .flatten()
            .is_some()
        {
            report(profile.follow());
        } else if let Some(button) = target.closest("[data-add-researcher]").ok().flatten() {
            report(profile.toggle_picker(&button));
        }
    })?;
    let feed = if own {
        Some(own::mount_feed(
            &profile.select("[data-profile-feed]")?,
            profile.context.clone(),
        )?)
    } else {
        None
    };
    profile.refresh()?;
    Ok(Mounted::new((profile, listener, feed)))
}

impl Profile {
    fn select(&self, selector: &str) -> Result<Element, JsValue> {
        select(&self.root, selector)
    }

    fn refresh(self: &Rc<Self>) -> Result<(), JsValue> {
        if let Some(previous) = self.read.take() {
            previous.abort();
        }
        let controller = AbortController::new()?;
        let signal = controller.signal();
        self.read.replace(Some(controller));
        let context = self.context.clone();
        let path = format!("/api/research/people/{}", enc(&self.id));
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            let result = context
                .transport
                .request(path, options.unchecked_into())
                .await;
            let Some(profile) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            profile.read.take();
            report(
                profile
                    .select("[data-profile-loading]")
                    .and_then(|loading| loading.set_attribute("hidden", "")),
            );
            match result {
                Ok(result) => report(profile.render(&field(&result, "item"))),
                Err(cause) => report(profile.read_failed(cause)),
            }
        });
        Ok(())
    }

    fn read_failed(&self, cause: JsValue) -> Result<(), JsValue> {
        if matches!(number(&cause, "status"), Some(401.0 | 403.0 | 404.0)) {
            self.editor.take();
            self.inbox.take();
            self.picker.take();
            let details = self.select("[data-profile-details]")?;
            details.set_text_content(None);
            details.set_attribute("hidden", "")?;
            if self.own {
                let editor = self.select("[data-profile-editor]")?;
                editor.set_text_content(None);
                editor.set_attribute("hidden", "")?;
                self.select("[data-own-research-overview]")?
                    .set_attribute("hidden", "")?;
            }
            self.set_heading("")?;
        }
        let failure = self.select("[data-profile-error]")?;
        failure.set_inner_html(&error_box(&error(&self.context, &cause)));
        failure.remove_attribute("hidden")?;
        Ok(())
    }

    fn set_heading(&self, name: &str) -> Result<(), JsValue> {
        let document = self
            .root
            .owner_document()
            .ok_or("Missing people document")?;
        if let Some(heading) = document.query_selector("[data-people-profile-title]")? {
            let name = if name.is_empty() {
                if self.own {
                    self.context.text("我的主页", "My profile")
                } else {
                    self.context.text("数学家主页", "Researcher profile")
                }
            } else {
                name
            };
            heading.set_text_content(Some(name));
        }
        Ok(())
    }

    fn render(self: &Rc<Self>, value: &JsValue) -> Result<(), JsValue> {
        self.select("[data-profile-error]")?
            .set_attribute("hidden", "")?;
        let context = &self.context;
        let name = string(value, "displayName");
        self.set_heading(name.trim())?;
        self.picker.take();
        self.following
            .set(field(value, "following").as_bool().unwrap_or(false));
        let mut actions = String::new();
        if !self.own {
            actions.push_str(r#"<div class="research-profile-actions">"#);
            if context.authenticated {
                write!(
                    actions,
                    r#"<div><button class="button" type="button" data-profile-follow aria-pressed="{}">{}</button><div data-profile-follow-error></div></div>"#,
                    self.following.get(),
                    self.follow_label(false),
                ).unwrap();
            } else {
                actions.push_str(&button_link(
                    &context.login_href(),
                    context.text("登录后关注", "Sign in to follow"),
                ));
            }
            if context.authenticated && !context.own_id.is_empty() {
                write!(
                    actions,
                    r#"<button class="button" type="button" data-add-researcher="{}" aria-expanded="false">{}</button>"#,
                    escape(&self.id),
                    context.text("添加到我的题目", "Add to my theorem"),
                ).unwrap();
            } else {
                actions.push_str(&button_link(
                    &context.login_href(),
                    context.text("登录后添加到题目", "Sign in to add to a theorem"),
                ));
            }
            actions.push_str("</div>");
        }
        let mut html = String::new();
        panel_start(
            &mut html,
            "",
            context.text("研究方向与简介", "Research interests and biography"),
            "",
            &actions,
        );
        write!(html, r#"<div class="research-person"><div class="research-avatar" aria-hidden="true">{}</div><div><div class="research-chips">"#,
            escape(&name.chars().next().map(String::from).unwrap_or_default())).unwrap();
        for field in array(value, "fields")
            .iter()
            .filter_map(|value| value.as_string())
        {
            let params = UrlSearchParams::new()?;
            params.set("field", &field);
            let href = context.context_href(&format!("people.html?{}", params.to_string()));
            write!(html, r#"<a class="research-chip research-field-choice" data-people-field="{}" href="{}">{}</a>"#,
                escape(&field), escape(&href), escape(&field)).unwrap();
        }
        write!(
            html,
            r#"</div><p class="research-status">{}"#,
            escape(&name_of(context, &string(value, "visibility")))
        )
        .unwrap();
        let updated = string(value, "updatedAt");
        if !updated.is_empty() {
            write!(
                html,
                " · {}{}",
                context.text("更新于 ", "Updated "),
                escape(&stamp(context.english, &updated))
            )
            .unwrap();
        }
        html.push_str("</p></div></div>");
        let bio = string(value, "bio");
        if bio.is_empty() {
            empty(
                &mut html,
                context.text("尚未填写简介。", "No biography yet."),
            );
        } else {
            html.push_str(r#"<div class="research-description" data-profile-bio></div>"#);
        }
        let links: Vec<_> = array(value, "links")
            .iter()
            .filter_map(|value| value.as_string())
            .filter(|link| {
                let lower = link.to_ascii_lowercase();
                lower.starts_with("https://") || lower.starts_with("http://")
            })
            .collect();
        if !links.is_empty() {
            html.push_str(r#"<div class="research-actions">"#);
            for link in links {
                let link = escape(&link);
                write!(html, r#"<a class="research-inline-link" href="{link}" target="_blank" rel="noopener noreferrer">{link}</a>"#).unwrap();
            }
            html.push_str("</div>");
        }
        html.push_str("<div data-profile-picker></div></section>");
        self.render_sections(value, &mut html)?;
        let details = self.select("[data-profile-details]")?;
        details.set_inner_html(&html);
        details.remove_attribute("hidden")?;
        if !bio.is_empty() {
            self.prose
                .render_route(&self.select("[data-profile-bio]")?, &bio, true)?;
        }
        if self.own {
            self.mount_own(value)?;
        }
        Ok(())
    }

    fn render_sections(&self, value: &JsValue, html: &mut String) -> Result<(), JsValue> {
        let context = &self.context;
        let projects_title = context.text("参与的研究", "Research projects");
        let contributions_title = context.text("贡献与来源", "Contributions and sources");
        write!(html, r##"<nav class="research-section-nav" aria-label="{}"><a href="#research-projects">{projects_title}</a><a href="#research-contributions">{contributions_title}</a>"##,
            context.text("主页内容", "Profile sections")).unwrap();
        if self.own {
            write!(
                html,
                r##"<a href="#profile-management">{}</a><a href="#profile-updates">{}</a>"##,
                context.text("资料设置", "Profile settings"),
                context.text("我的更新", "My updates")
            )
            .unwrap();
        }
        html.push_str("</nav>");
        panel_start(
            html,
            "research-projects",
            if self.own {
                context.text("我的研究", "My research")
            } else {
                projects_title
            },
            "",
            "",
        );
        html.push_str(r#"<ul class="research-list">"#);
        let mut projects: Vec<_> = array(value, "projects").iter().collect();
        if self.own {
            projects.sort_by_cached_key(|project| std::cmp::Reverse(string(project, "updatedAt")));
        }
        for project in &projects {
            let href =
                context.context_href(&format!("theorems.html?id={}", enc(&string(project, "id"))));
            write!(html, r#"<li><a class="research-list-item" href="{}"><span class="research-item-title">{}</span><span class="research-item-meta"><span>{}</span><span>{}</span><span>{}</span></span></a></li>"#,
                escape(&href), escape(&string(project, "title")), escape(&string(&field(project, "owner"), "displayName")),
                escape(&name_of(context, &string(project, "visibility"))), escape(&stamp(context.english, &string(project, "updatedAt")))).unwrap();
        }
        html.push_str("</ul>");
        if projects.is_empty() {
            empty(
                html,
                context.text(
                    "还没有可展示的研究。",
                    "No research projects to display yet.",
                ),
            );
        }
        html.push_str("</section>");
        panel_start(
            html,
            "research-contributions",
            contributions_title,
            context.text(
                "每条记录都对应实际提交的版本、反馈或产物。",
                "Each record points to a submitted version, feedback or artifact.",
            ),
            "",
        );
        let contributions = array(value, "contributions");
        for contribution in contributions.iter() {
            let created = string(&contribution, "createdAt");
            write!(html, r#"<article class="research-event"><div class="research-item-meta"><span>{}</span><time datetime="{}">{}</time></div><p>"#,
                escape(&name_of(context, &string(&contribution, "kind"))), escape(&created), escape(&stamp(context.english, &created))).unwrap();
            let summary = escape(&string(&contribution, "summary"));
            if let Some(href) = event_href(context, &contribution, "research-contributions", None)?
            {
                write!(
                    html,
                    r#"<a data-research-contribution="{}" href="{}">{summary}</a>"#,
                    escape(&string(&contribution, "id")),
                    escape(&href)
                )
                .unwrap();
            } else {
                html.push_str(&summary);
            }
            html.push_str("</p>");
            let evidence = array(&contribution, "evidenceRefs");
            if evidence.length() > 0 {
                html.push_str(r#"<div class="research-chips">"#);
                for evidence in evidence.iter().filter_map(|value| value.as_string()) {
                    write!(
                        html,
                        r#"<span class="research-chip">{}</span>"#,
                        escape(&evidence)
                    )
                    .unwrap();
                }
                html.push_str("</div>");
            }
            html.push_str("</article>");
        }
        if contributions.length() == 0 {
            empty(html, context.text("尚无贡献记录。你可以在定理页发起题目、修订陈述或提出建议。", "No contributions recorded yet. Create a theorem, revise its statement or contribute a suggestion."));
        }
        html.push_str("</section>");
        Ok(())
    }

    fn mount_own(self: &Rc<Self>, value: &JsValue) -> Result<(), JsValue> {
        if self.inbox.borrow().is_none() {
            let root = self.select("[data-own-research-overview]")?;
            root.remove_attribute("hidden")?;
            self.inbox
                .replace(Some(NativeInbox::mount(&root, &self.context, true)?));
        }
        if let Some(editor) = self.editor.borrow().as_ref() {
            return editor.update(value.clone());
        }
        let mut html = String::new();
        panel_start(
            &mut html,
            "profile-management",
            self.context.text("资料设置", "Profile settings"),
            "",
            "",
        );
        write!(html, "<details><summary>{}</summary><div data-profile-editor-form></div></details></section>",
            self.context.text("编辑我的资料", "Edit my profile")).unwrap();
        let editor = self.select("[data-profile-editor]")?;
        editor.set_inner_html(&html);
        editor.remove_attribute("hidden")?;
        let weak = Rc::downgrade(self);
        let refresh = Rc::new(move || {
            if let Some(profile) = weak.upgrade() {
                report(profile.refresh());
            }
        });
        self.editor.replace(Some(own::mount_editor(
            &self.select("[data-profile-editor-form]")?,
            self.context.clone(),
            value.clone(),
            refresh,
        )?));
        if self.context.window.location().hash()? == "#profile-management" {
            let document = self
                .root
                .owner_document()
                .ok_or("Missing people document")?;
            reveal_editor(&document)?;
        }
        Ok(())
    }

    fn toggle_picker(&self, button: &Element) -> Result<(), JsValue> {
        let slot = self.select("[data-profile-picker]")?;
        if self.picker.take().is_some() {
            slot.set_text_content(None);
            button.set_attribute("aria-expanded", "false")?;
        } else if !self.context.own_id.is_empty() {
            self.picker.replace(Some(picker::Picker::mount(
                &slot,
                self.context.clone(),
                self.context.own_id.clone(),
                self.id.clone(),
            )?));
            button.set_attribute("aria-expanded", "true")?;
        }
        Ok(())
    }

    fn follow_label(&self, saving: bool) -> &str {
        if saving {
            self.context.text("正在保存…", "Saving…")
        } else if self.following.get() {
            self.context.text("已关注", "Following")
        } else {
            self.context.text("关注", "Follow")
        }
    }

    fn follow(self: &Rc<Self>) -> Result<(), JsValue> {
        let button: HtmlButtonElement = self.select("[data-profile-follow]")?.dyn_into()?;
        let message = self.select("[data-profile-follow-error]")?;
        let following = !self.following.get();
        let method = if following { "POST" } else { "DELETE" };
        let path = format!("/api/research/follows/person/{}", enc(&self.id));
        let input = Object::new();
        Reflect::set(&input, &"following".into(), &following.into())?;
        let request = match self
            .mutation
            .borrow_mut()
            .begin(method.into(), path, &input)
        {
            Ok(Some(request)) => request,
            Ok(None) => return Ok(()),
            Err(cause) => {
                message.set_inner_html(&error_box(&error(&self.context, &cause)));
                return Ok(());
            }
        };
        message.set_text_content(None);
        button.set_disabled(true);
        button.set_text_content(Some(self.follow_label(true)));
        let context = self.context.clone();
        let signal = self.lifetime.signal();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_method(&request.method);
            options.set_body_opt_str(Some(&request.body));
            options.set_signal(Some(&signal));
            let result = context
                .transport
                .request(request.url, options.unchecked_into())
                .await;
            let Some(profile) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            let status = result
                .as_ref()
                .err()
                .and_then(|cause| number(cause, "status"))
                .map(|value| value as u16);
            profile.mutation.borrow_mut().finish(result.is_ok(), status);
            if let Err(cause) = result {
                message.set_inner_html(&error_box(&error(&context, &cause)));
            } else {
                profile.following.set(following);
                report(
                    button.set_attribute("aria-pressed", if following { "true" } else { "false" }),
                );
            }
            button.set_text_content(Some(profile.follow_label(false)));
            button.set_disabled(false);
        });
        Ok(())
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        self.lifetime.abort();
        if let Some(read) = self.read.take() {
            read.abort();
        }
    }
}

pub(super) fn reveal_editor(document: &Document) -> Result<(), JsValue> {
    let Some(panel) = document.get_element_by_id("profile-management") else {
        return Ok(());
    };
    if let Some(details) = panel.query_selector("details")? {
        details
            .unchecked_into::<HtmlDetailsElement>()
            .set_open(true);
    }
    let input = panel.query_selector("input")?;
    let focus = Closure::once_into_js(move || {
        if !panel.is_connected() {
            return;
        }
        let scroll = ScrollIntoViewOptions::new();
        scroll.set_block(ScrollLogicalPosition::Start);
        panel.scroll_into_view_with_scroll_into_view_options(&scroll);
        if let Some(input) = input {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            report(
                input
                    .unchecked_into::<HtmlInputElement>()
                    .focus_with_options(&options),
            );
        }
    });
    document
        .default_view()
        .ok_or("Missing people window")?
        .request_animation_frame(focus.unchecked_ref())?;
    Ok(())
}

pub(super) fn event_href(
    context: &Context,
    event: &JsValue,
    section: &str,
    search: Option<&str>,
) -> Result<Option<String>, JsValue> {
    let asset = string(event, "assetId");
    if !asset.is_empty() {
        let version = param(event, "assetVersion", "version");
        return Ok(Some(context.context_href(&format!(
            "library.html?entry={}{version}",
            enc(&asset)
        ))));
    }
    let project = string(event, "projectId");
    if project.is_empty() {
        return Ok(None);
    }
    let run = param(event, "runId", "run");
    let version = param(event, "statementVersionId", "version");
    let feedback = string(event, "feedbackId");
    let fragment = if !feedback.is_empty() {
        format!("#feedback-{}", enc(&feedback))
    } else if !version.is_empty() {
        "#statement-versions".into()
    } else {
        String::new()
    };
    let href = context.context_href(&format!(
        "theorems.html?id={}{run}{version}{fragment}",
        enc(&project)
    ));
    let location = context.window.location();
    let source = format!(
        "{}{}#{section}",
        location.pathname()?,
        search.map(str::to_owned).unwrap_or(location.search()?)
    );
    Ok(Some(with_people_return(&href, &source)?))
}

fn param(value: &JsValue, field: &str, key: &str) -> String {
    let value = string(value, field);
    if value.is_empty() {
        String::new()
    } else {
        format!("&{key}={}", enc(&value))
    }
}

fn select(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| JsValue::from_str(selector))
}

fn panel_start(html: &mut String, id: &str, title: &str, note: &str, actions: &str) {
    html.push_str(r#"<section class="research-panel""#);
    if !id.is_empty() {
        write!(html, r#" id="{id}""#).unwrap();
    }
    write!(
        html,
        r#"><div class="research-section-head"><div><h2>{}</h2>"#,
        escape(title)
    )
    .unwrap();
    if !note.is_empty() {
        write!(html, "<p>{}</p>", escape(note)).unwrap();
    }
    write!(html, "</div>{actions}</div>").unwrap();
}

fn button_link(href: &str, label: &str) -> String {
    format!(
        r#"<a class="button" href="{}">{}</a>"#,
        escape(href),
        escape(label)
    )
}

fn empty(html: &mut String, message: &str) {
    write!(html, r#"<p class="research-empty">{}</p>"#, escape(message)).unwrap();
}

fn error_box(message: &str) -> String {
    format!(
        r#"<p class="research-error" role="alert">{}</p>"#,
        escape(message)
    )
}

fn enc(value: &str) -> String {
    encode_uri_component(value).into()
}

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn array(value: &JsValue, key: &str) -> js_sys::Array {
    field(value, key).dyn_into().unwrap_or_default()
}

fn string(value: &JsValue, key: &str) -> String {
    field(value, key).as_string().unwrap_or_default()
}

fn number(value: &JsValue, key: &str) -> Option<f64> {
    field(value, key).as_f64()
}

fn name_of(context: &Context, value: &str) -> String {
    match value {
        "private" => context.text("仅自己", "Private").into(),
        "public" => context.text("公开", "Public").into(),
        "members" => context.text("成员可见", "Members").into(),
        "discussion" => context.text("讨论", "Discussion").into(),
        "guidance" => context.text("数学指导", "Guidance").into(),
        "plan-edit" => context.text("计划修改", "Plan edit").into(),
        "route-control" => context.text("路线调整", "Route change").into(),
        "plan-approval" => context.text("计划批准", "Plan approval").into(),
        "proof-submission" => context.text("候选证明", "Proof submission").into(),
        _ => crate::workbench_messages::localize(context.english, value).into_owned(),
    }
}

fn error(context: &Context, cause: &JsValue) -> String {
    if field(cause, "name") == "AbortError" {
        return context
            .text(
                "登录状态已更新，请重试。当前输入已保留。",
                "Your sign-in was renewed. Please retry. Your input is preserved.",
            )
            .into();
    }
    field(cause, "message")
        .as_string()
        .or_else(|| cause.as_string())
        .unwrap_or_else(|| {
            context
                .text("请求失败，请重试。", "Request failed. Please retry.")
                .into()
        })
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        web_sys::console::error_1(&error);
    }
}
