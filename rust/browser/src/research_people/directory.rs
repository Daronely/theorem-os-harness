use super::{Context, Mounted};
use crate::{browser::Listener, markup_text::escape_html as esc};
use js_sys::{Error, encode_uri_component};
use serde::Deserialize;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{AbortController, Element, Event, EventTarget, HtmlInputElement, UrlSearchParams};

const PAGE_SIZE: usize = 12;

#[derive(Clone, PartialEq, Eq)]
struct Filter {
    query: String,
    field: String,
    offset: usize,
}

impl Filter {
    fn is_active(&self) -> bool {
        !self.query.is_empty() || !self.field.is_empty() || self.offset > 0
    }

    fn href(&self, context: &Context, id: Option<&str>) -> String {
        let filters = UrlSearchParams::new().expect("empty URL parameters");
        if let Some(id) = id {
            filters.set("id", id);
        }
        if !self.query.is_empty() {
            filters.set("q", &self.query);
        }
        if !self.field.is_empty() {
            filters.set("field", &self.field);
        }
        if self.offset > 0 {
            filters.set("offset", &self.offset.to_string());
        }
        let serialized = String::from(filters.to_string());
        if serialized.is_empty() {
            context.context_href("people.html")
        } else {
            context.context_href(&format!("people.html?{serialized}"))
        }
    }

    fn endpoint(&self) -> String {
        format!(
            "/api/research/people?q={}&field={}&offset={}&limit={PAGE_SIZE}",
            encode_uri_component(&self.query),
            encode_uri_component(&self.field),
            self.offset,
        )
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    items: Vec<Person>,
    #[serde(default)]
    fields: Vec<String>,
    next_offset: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Person {
    id: String,
    display_name: String,
    fields: Vec<String>,
    bio: String,
    research: Option<Research>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Research {
    project_count: usize,
    contribution_count: usize,
    latest_project: Option<Project>,
    latest_contribution: Option<Contribution>,
}

#[derive(Deserialize)]
struct Project {
    id: String,
    title: String,
}

#[derive(Deserialize)]
struct Contribution {
    summary: String,
}

struct Directory {
    context: Context,
    filter: RefCell<Filter>,
    next_offset: Cell<Option<usize>>,
    abort: RefCell<Option<AbortController>>,
    query: HtmlInputElement,
    field: HtmlInputElement,
    toolbar: Element,
    fields: Element,
    status: Element,
    grid: Element,
    empty: Element,
    actions: Element,
}

impl Drop for Directory {
    fn drop(&mut self) {
        if let Some(abort) = self.abort.get_mut().take() {
            abort.abort();
        }
    }
}

impl Directory {
    fn update(self: &Rc<Self>, query: String, field: String, offset: usize) -> Result<(), JsValue> {
        let previous = self.filter.borrow();
        let offset = if previous.query != query || previous.field != field {
            0
        } else {
            offset
        };
        let next = Filter {
            query,
            field,
            offset,
        };
        // The input that fired this change keeps its value and cursor position.
        if self.query.value() != next.query {
            self.query.set_value(&next.query);
        }
        if self.field.value() != next.field {
            self.field.set_value(&next.field);
        }
        let same = *previous == next;
        drop(previous);
        if same {
            return Ok(());
        }
        let href = next.href(&self.context, None);
        self.context
            .window
            .history()?
            .replace_state_with_url(&JsValue::NULL, "", Some(&href))?;
        self.filter.replace(next);
        self.read()
    }

    fn read(self: &Rc<Self>) -> Result<(), JsValue> {
        let abort = AbortController::new()?;
        if let Some(previous) = self.abort.replace(Some(abort.clone())) {
            previous.abort();
        }
        self.show(None)?;
        self.status.remove_attribute("hidden")?;
        self.status.set_inner_html(&format!(
            r#"<p class="research-status" role="status">{}</p>"#,
            self.context.text("正在读取…", "Loading…"),
        ));
        let context = self.context.clone();
        let path = self.filter.borrow().endpoint();
        let directory = Rc::downgrade(self);
        spawn_local(async move {
            let signal = abort.signal();
            let outcome = context.request_text(&path, Some(&signal)).await;
            if signal.aborted() {
                return;
            }
            let Some(directory) = directory.upgrade() else {
                return;
            };
            directory.abort.take();
            match outcome.and_then(|value| {
                serde_json::from_value(value).map_err(|_| {
                    context
                        .text(
                            "无法读取数学家目录。",
                            "Could not read the mathematician directory.",
                        )
                        .to_owned()
                })
            }) {
                Ok(page) => {
                    directory.status.set_text_content(None);
                    let _ = directory.status.set_attribute("hidden", "");
                    if let Err(error) = directory.show(Some(page)) {
                        web_sys::console::error_1(&error);
                    }
                }
                Err(message) => directory.status.set_inner_html(&format!(
                    r#"<p class="research-error" role="alert">{}</p>"#,
                    esc(&message),
                )),
            }
        });
        Ok(())
    }

    fn show(&self, page: Option<Page>) -> Result<(), JsValue> {
        let filter = self.filter.borrow();
        let context = &self.context;
        let no_profiles = page.as_ref().is_some_and(|page| page.items.is_empty());
        let publication = no_profiles && !filter.is_active();
        self.toolbar
            .toggle_attribute_with_force("hidden", publication)?;
        let intro = if publication {
            context.text(
                "公开个人资料后，同行可在此按姓名、简介或研究领域找到你。",
                "Publish your profile so peers can find you here by name, biography or field.",
            )
        } else {
            context.text(
                "按姓名、简介或研究领域寻找数学家，再从主页了解他们的研究。",
                "Find mathematicians by name, biography or field, then explore their research.",
            )
        };
        if let Some(document) = self.toolbar.owner_document() {
            if let Some(element) = document.query_selector("[data-people-directory-intro]")? {
                element.set_text_content(Some(intro));
            }
            if let Some(account) = document.query_selector("[data-people-account-link]")? {
                let href = if context.own_id.is_empty() {
                    context.login_href()
                } else {
                    filter.href(context, Some(&context.own_id))
                };
                account.set_attribute("href", &href)?;
            }
        }
        self.grid.set_text_content(None);
        self.empty.set_text_content(None);
        self.empty
            .toggle_attribute_with_force("hidden", !no_profiles)?;
        self.next_offset
            .set(page.as_ref().and_then(|page| page.next_offset));
        if let Some(page) = page {
            self.fields.set_inner_html(
                &page
                    .fields
                    .iter()
                    .map(|field| format!(r#"<option value="{}"></option>"#, esc(field)))
                    .collect::<String>(),
            );
            self.grid.set_inner_html(
                &page
                    .items
                    .iter()
                    .map(|person| person.card(context, &filter))
                    .collect::<String>(),
            );
            let biographies = self.grid.query_selector_all(".research-card-description")?;
            for (index, person) in page.items.iter().enumerate() {
                if let Some(bio) = biographies
                    .item(index as u32)
                    .and_then(|node| node.dyn_into::<Element>().ok())
                {
                    let text = if person.bio.is_empty() {
                        context.text("尚未填写简介。", "No biography yet.")
                    } else {
                        &person.bio
                    };
                    context.prose.render_route(&bio, text, true)?;
                }
            }
            if no_profiles {
                self.empty.set_inner_html(&empty_markup(context, &filter));
            }
        }
        let mut pagination = String::new();
        if filter.offset > 0 {
            pagination.push_str(&format!(
                r#"<button type="button" class="text-button" data-people-previous>{}</button>"#,
                context.text("上一页", "Previous"),
            ));
        }
        if self.next_offset.get().is_some() {
            pagination.push_str(&format!(
                r#"<button type="button" class="text-button" data-people-next>{}</button>"#,
                context.text("下一页", "Next"),
            ));
        }
        self.actions.set_inner_html(&pagination);
        Ok(())
    }

    fn click(self: &Rc<Self>, event: Event) -> Result<(), JsValue> {
        let Some(button) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        else {
            return Ok(());
        };
        if let Some(field) = button.get_attribute("data-people-field") {
            return self.update(self.query.value().trim().into(), field, 0);
        }
        if button.has_attribute("data-people-reset") {
            return self.update(String::new(), String::new(), 0);
        }
        let offset = if button.has_attribute("data-people-previous") {
            Some(self.filter.borrow().offset.saturating_sub(PAGE_SIZE))
        } else if button.has_attribute("data-people-next") {
            self.next_offset.get()
        } else {
            None
        };
        if let Some(offset) = offset {
            self.update(self.query.value().trim().into(), self.field.value(), offset)?;
        }
        Ok(())
    }
}

impl Person {
    fn card(&self, context: &Context, filter: &Filter) -> String {
        let name = esc(&self.display_name);
        let href = esc(&filter.href(context, Some(&self.id)));
        let avatar = esc(self
            .display_name
            .chars()
            .next()
            .map_or("", |c| &self.display_name[..c.len_utf8()]));
        let fields = if self.fields.is_empty() {
            format!(
                r#"<p class="research-status">{}</p>"#,
                context.text("尚未填写研究领域", "No fields listed")
            )
        } else {
            let chips = self.fields.iter().map(|field| {
                let field = esc(field);
                format!(r#"<button type="button" class="research-chip research-field-choice" data-people-field="{field}">{field}</button>"#)
            }).collect::<String>();
            format!(r#"<div class="research-chips">{chips}</div>"#)
        };
        let research = self
            .research
            .as_ref()
            .map_or_else(String::new, |research| research.preview(context, &self.id));
        format!(
            r#"<li class="research-directory-card"><div class="research-person">
              <div class="research-avatar" aria-hidden="true">{avatar}</div>
              <h2 class="research-card-heading"><a href="{href}">{name}</a></h2></div>
              {fields}<div class="research-card-description"></div>{research}
              <a class="research-inline-link" href="{href}">{} →</a></li>"#,
            context.text("查看主页", "View profile"),
        )
    }
}

impl Research {
    fn preview(&self, context: &Context, id: &str) -> String {
        let counts = if context.english {
            format!(
                "{} projects · {} contributions",
                self.project_count, self.contribution_count
            )
        } else {
            format!(
                "{} 项研究 · {} 项贡献",
                self.project_count, self.contribution_count
            )
        };
        let mut markup = format!(
            r#"<div class="research-person-work" data-person-research="{}"><p class="research-status">{counts}</p>"#,
            esc(id)
        );
        if let Some(project) = &self.latest_project {
            let href = context.context_href(&format!(
                "theorems.html?id={}",
                encode_uri_component(&project.id)
            ));
            markup.push_str(&format!(
                r#"<a href="{}">{}{}</a>"#,
                esc(&href),
                context.text("最近研究：", "Latest project: "),
                esc(&project.title)
            ));
        }
        if let Some(contribution) = &self.latest_contribution {
            markup.push_str(&format!(
                "<p>{}{}</p>",
                context.text("最近贡献：", "Latest contribution: "),
                esc(&contribution.summary)
            ));
        }
        if self.project_count == 0 && self.contribution_count == 0 {
            markup.push_str(&format!(
                r#"<p class="research-status">{}</p>"#,
                context.text(
                    "暂无可见研究或贡献记录。",
                    "No visible projects or contributions yet."
                )
            ));
        }
        markup.push_str("</div>");
        markup
    }
}

fn empty_markup(context: &Context, filter: &Filter) -> String {
    let (message, reset) = if filter.is_active() {
        (
            context.text(
                "没有匹配的数学家。可以清除筛选后重新寻找。",
                "No matching mathematicians. Clear the filters to try again.",
            ),
            format!(
                r#"<button class="button" type="button" data-people-reset>{}</button>"#,
                context.text("清除筛选", "Clear filters")
            ),
        )
    } else {
        (
            context.text(
                "还没有公开的数学家资料。完善并公开你的资料，让同行找到你。",
                "No public profiles yet. Complete and publish your profile so others can find you.",
            ),
            String::new(),
        )
    };
    let (href, action) = if !context.own_id.is_empty() {
        (
            format!(
                "{}#profile-management",
                filter.href(context, Some(&context.own_id))
            ),
            context.text("完善我的资料", "Complete my profile"),
        )
    } else {
        let href = filter.href(context, None);
        let separator = if href.contains('?') { '&' } else { '?' };
        (
            context.sign_in_href(&format!(
                "{href}{separator}editProfile=1#profile-management"
            )),
            context.text("登录完善资料", "Sign in to complete your profile"),
        )
    };
    format!(
        r#"<div data-people-empty><p class="research-empty">{message}</p>
        <div class="research-actions">{reset}<a class="button" href="{}">{action}</a></div></div>"#,
        esc(&href),
    )
}

pub(super) fn mount(container: &Element, context: Context) -> Result<Mounted, JsValue> {
    let search = context.search();
    let filter = Filter {
        query: search.get("q").unwrap_or_default(),
        field: search.get("field").unwrap_or_default(),
        offset: search
            .get("offset")
            .and_then(|offset| offset.parse().ok())
            .unwrap_or(0),
    };
    let label = context.text("姓名、简介或领域", "Name, biography or field");
    container.set_inner_html(&format!(
        r#"<section class="research-discovery research-page-section" aria-label="{}">
          <div class="research-directory-toolbar">
            <form class="research-search" role="search">
              <label class="sr-only" for="research-people-query">{label}</label>
              <input id="research-people-query" type="search" placeholder="{label}" maxlength="128">
              <button class="button" type="submit">{}</button>
            </form>
            <label class="research-field research-people-field-input"><span>{}</span>
              <input list="research-directory-fields" placeholder="{}">
              <datalist id="research-directory-fields"></datalist>
            </label>
          </div>
          <div data-directory-status hidden></div><ul class="research-directory-grid"></ul>
          <div data-directory-empty hidden></div><div class="research-actions" data-directory-pagination></div>
        </section>"#,
        context.text("数学家目录", "Mathematician directory"),
        context.text("搜索", "Search"),
        context.text("按研究领域筛选", "Filter by research field"),
        context.text("选择或输入研究领域", "Choose or enter a research field"),
    ));
    let find = |selector: &str| -> Result<Element, JsValue> {
        container
            .query_selector(selector)?
            .ok_or_else(|| Error::new(selector).into())
    };
    let query = find("#research-people-query")?.dyn_into::<HtmlInputElement>()?;
    let field = find(".research-people-field-input input")?.dyn_into::<HtmlInputElement>()?;
    query.set_value(&filter.query);
    field.set_value(&filter.field);
    let directory = Rc::new(Directory {
        context,
        filter: RefCell::new(filter),
        next_offset: Cell::default(),
        abort: RefCell::default(),
        query,
        field,
        toolbar: find(".research-directory-toolbar")?,
        fields: find("#research-directory-fields")?,
        status: find("[data-directory-status]")?,
        grid: find(".research-directory-grid")?,
        empty: find("[data-directory-empty]")?,
        actions: find("[data-directory-pagination]")?,
    });
    let bind =
        |target: EventTarget, event, handle: fn(&Rc<Directory>, Event) -> Result<(), JsValue>| {
            let directory = Rc::downgrade(&directory);
            Listener::new(target, event, move |event| {
                if let Some(directory) = directory.upgrade()
                    && let Err(error) = handle(&directory, event)
                {
                    web_sys::console::error_1(&error);
                }
            })
        };
    let listeners = [
        bind(find("form")?.into(), "submit", |directory, event| {
            event.prevent_default();
            directory.update(
                directory.query.value().trim().into(),
                directory.field.value(),
                0,
            )
        })?,
        bind(directory.field.clone().into(), "input", |directory, _| {
            directory.update(
                directory.query.value().trim().into(),
                directory.field.value(),
                0,
            )
        })?,
        bind(container.clone().into(), "click", Directory::click)?,
    ];
    directory.read()?;
    Ok(Mounted::new((listeners, directory)))
}
