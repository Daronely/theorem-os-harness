use crate::{
    browser::Listener, collaboration_message_summary::CollaborationMessageSummary,
    markup_text::escape_html as escape, research_overview_card::card_markup,
    research_overview_model::build_research_overview,
    research_overview_view::filter_research_overview,
};
use js_sys::{Array, Function, Object, Reflect};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, Event, FocusOptions, HtmlElement, HtmlInputElement, HtmlSelectElement, MouseEvent,
};

fn get(input: &JsValue, key: &str) -> JsValue {
    Reflect::get(input, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn text(input: &JsValue, key: &str) -> String {
    get(input, key).as_string().unwrap_or_default()
}

fn html(input: &JsValue, key: &str) -> String {
    escape(&text(input, key))
}

fn list(input: &JsValue, key: &str) -> Array {
    get(input, key).dyn_into::<Array>().unwrap_or_default()
}

fn select(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| JsValue::from_str(selector))
}

fn nodes(root: &Element, selector: &str) -> Result<Vec<Element>, JsValue> {
    let list = root.query_selector_all(selector)?;
    Ok((0..list.length())
        .filter_map(|index| list.get(index)?.dyn_into::<Element>().ok())
        .collect())
}

fn hide(node: &Element, hidden: bool) {
    node.unchecked_ref::<HtmlElement>().set_hidden(hidden);
}

fn label<'a>(english: bool, zh: &'a str, en: &'a str) -> &'a str {
    if english { en } else { zh }
}

fn event_target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn call(helpers: &JsValue, name: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    let function = get(helpers, name).dyn_into::<Function>()?;
    function.apply(&JsValue::UNDEFINED, &args.iter().cloned().collect())
}

#[derive(Default)]
struct Filter {
    query: String,
    status: String,
    organization: String,
    tag: String,
    sort: String,
}

struct Card {
    element: Element,
    markup: String,
}

struct Panel {
    root: Element,
    english: bool,
    helpers: JsValue,
    model: Object,
    snapshot: JsValue,
    filter: Filter,
    cards: HashMap<String, Card>,
    inbox: String,
    tags: String,
}

#[wasm_bindgen]
pub struct ResearchOverviewPanel {
    panel: Rc<RefCell<Panel>>,
    messages: Option<CollaborationMessageSummary>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl ResearchOverviewPanel {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        helpers: JsValue,
        messages: Function,
    ) -> Result<Self, JsValue> {
        root.set_class_name("research-overview");
        root.set_attribute("data-research-overview", "")?;
        root.set_attribute("aria-label", label(english, "我的研究", "My research"))?;
        root.set_inner_html(&shell(english));
        let messages = CollaborationMessageSummary::mount(
            select(&root, "[data-overview-message-slot]")?,
            english,
            messages,
        )?;
        let panel = Rc::new(RefCell::new(Panel {
            root: root.clone(),
            english,
            helpers,
            model: Object::new(),
            snapshot: JsValue::UNDEFINED,
            filter: Filter {
                status: "all".into(),
                organization: "current".into(),
                sort: "recent".into(),
                ..Filter::default()
            },
            cards: HashMap::new(),
            inbox: String::new(),
            tags: String::new(),
        }));

        let listeners = vec![
            Listener::new(root.clone().into(), "input", {
                let panel = panel.clone();
                move |event| {
                    if let Some(input) = event_target(&event)
                        .filter(|node| node.has_attribute("data-overview-search"))
                        .and_then(|node| node.dyn_into::<HtmlInputElement>().ok())
                    {
                        let mut panel = panel.borrow_mut();
                        panel.filter.query = input.value();
                        report(panel.render_cards());
                    }
                }
            })?,
            Listener::new(root.clone().into(), "change", {
                let panel = panel.clone();
                move |event| {
                    let Some(input) = event_target(&event)
                        .and_then(|node| node.dyn_into::<HtmlSelectElement>().ok())
                    else {
                        return;
                    };
                    let mut panel = panel.borrow_mut();
                    if input.has_attribute("data-overview-organization") {
                        panel.filter.organization = input.value();
                    } else if input.has_attribute("data-overview-tag") {
                        panel.filter.tag = input.value();
                    } else if input.has_attribute("data-overview-sort") {
                        panel.filter.sort = input.value();
                    } else {
                        return;
                    }
                    report(panel.render_cards());
                }
            })?,
            Listener::new(root.into(), "click", {
                let panel = panel.clone();
                move |event| {
                    if let Some(target) = event_target(&event) {
                        report(click(&panel, &event, target));
                    }
                }
            })?,
        ];
        Ok(Self {
            panel,
            messages: Some(messages),
            _listeners: listeners,
        })
    }

    pub fn update(&self, input: &JsValue, snapshot: &JsValue) -> Result<(), JsValue> {
        let mut panel = self.panel.borrow_mut();
        panel.model = build_research_overview(input)?;
        panel.snapshot = snapshot.clone();
        panel.render()
    }

    pub fn dispose(&mut self) -> Result<(), JsValue> {
        self.messages.take();
        let panel = self.panel.borrow();
        panel.unmount(&panel.root)?;
        panel.root.set_text_content(None);
        Ok(())
    }
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        wasm_bindgen::throw_val(error);
    }
}

fn click(panel: &Rc<RefCell<Panel>>, event: &Event, target: Element) -> Result<(), JsValue> {
    if let Some(button) = target.closest("[data-overview-filter]")? {
        let mut panel = panel.borrow_mut();
        if let Some(status) = button.get_attribute("data-overview-filter") {
            panel.filter.status = status;
            panel.render_cards()?;
        }
        return Ok(());
    }

    let helpers = panel.borrow().helpers.clone();
    if target.closest("[data-overview-retry]")?.is_some() {
        call(&helpers, "retry", &[])?;
        return Ok(());
    }
    if !event.dyn_ref::<MouseEvent>().is_some_and(|mouse| {
        mouse.button() == 0
            && !mouse.meta_key()
            && !mouse.ctrl_key()
            && !mouse.shift_key()
            && !mouse.alt_key()
    }) {
        return Ok(());
    }
    if let Some(link) = target.closest("[data-overview-open-run], [data-overview-open-chat]")? {
        let (name, id) = if let Some(id) = link.get_attribute("data-overview-open-chat") {
            ("openChat", id)
        } else {
            (
                "openRun",
                link.get_attribute("data-overview-open-run")
                    .unwrap_or_default(),
            )
        };
        event.prevent_default();
        call(&helpers, name, &[id.into()])?;
    }
    Ok(())
}

impl Panel {
    fn render(&mut self) -> Result<(), JsValue> {
        let actions = list(&self.model, "actions");
        let inbox = select(&self.root, "[data-overview-inbox]")?;
        hide(&inbox, actions.length() == 0);
        select(&inbox, "[data-overview-inbox-count]")?
            .set_text_content(Some(&actions.length().to_string()));
        let mut rows = String::new();
        for action in actions.iter() {
            let run = text(&action, "runId");
            let conversation = text(&action, "conversationId");
            let kind = text(&action, "kind");
            let link = if run.is_empty() {
                html(&action, "href")
            } else {
                let input = Object::new();
                Reflect::set(&input, &"runId".into(), &run.into())?;
                Reflect::set(&input, &"href".into(), &get(&action, "href"))?;
                if let Some(tab) = match kind.as_str() {
                    "plan" => Some("route"),
                    "feedback" => Some("discussion"),
                    _ => None,
                } {
                    Reflect::set(&input, &"tab".into(), &tab.into())?;
                }
                escape(
                    &call(&self.helpers, "problemEntryHref", &[input.into()])?
                        .as_string()
                        .unwrap_or_default(),
                )
            };
            let open = if conversation.is_empty() || get(&action, "runId").is_truthy() {
                String::new()
            } else {
                format!(r#" data-overview-open-chat="{}""#, escape(&conversation))
            };
            let t = |zh, en| label(self.english, zh, en);
            let purpose = match kind.as_str() {
                "statement" => t("确认题意", "Review statement"),
                "research" => t("继续研究", "Continue research"),
                "plan" => t("审阅计划", "Review plan"),
                "feedback" => t("处理反馈", "Review feedback"),
                _ => t("查看更新", "View update"),
            };
            rows.push_str(&format!(
                r#"<li><a href="{link}" data-overview-action="{id}"{open}><span>{purpose}</span><strong data-overview-rich="inline">{title}</strong><span aria-hidden="true">→</span></a></li>"#,
                id = html(&action, "id"), title = html(&action, "title")
            ));
        }
        if self.inbox != rows {
            let list = select(&inbox, "ul")?;
            self.unmount(&list)?;
            list.set_inner_html(&rows);
            self.mount_rich(&list)?;
            self.inbox = rows;
        }

        for (kind, key) in [("shared", "error"), ("personal", "personalError")] {
            let node = select(&self.root, &format!("[data-overview-error={kind}]"))?;
            let message = text(&self.snapshot, key);
            hide(&node, message.is_empty());
            select(&node, "span")?.set_text_content(Some(&message));
        }
        let loading = get(&self.snapshot, "loading").is_truthy();
        hide(
            &select(&self.root, "[data-overview-loading]")?,
            !loading || get(&self.snapshot, "research").is_truthy(),
        );
        self.render_cards()
    }

    fn render_cards(&mut self) -> Result<(), JsValue> {
        let all = list(&self.model, "cards");
        let has_cards = all.length() != 0;
        hide(&select(&self.root, ".research-overview-tools")?, !has_cards);
        hide(
            &select(&self.root, "[data-overview-more-filters]")?,
            !has_cards,
        );
        for button in nodes(&self.root, "[data-overview-filter]")? {
            let pressed = button.get_attribute("data-overview-filter").as_deref()
                == Some(&self.filter.status);
            button.set_attribute("aria-pressed", if pressed { "true" } else { "false" })?;
        }
        let filtered = filter_research_overview(
            &all,
            &list(&self.snapshot, "personal"),
            &self.filter.query,
            &self.filter.status,
            &self.filter.organization,
            &self.filter.tag,
            &self.filter.sort,
        )?;
        let mut tags = format!(
            r#"<option value="">{}</option>"#,
            label(self.english, "所有标签", "All tags")
        );
        for tag in list(&filtered, "tags")
            .iter()
            .filter_map(|tag| tag.as_string())
        {
            let tag = escape(&tag);
            tags.push_str(&format!(r#"<option value="{tag}">{tag}</option>"#));
        }
        if tags != self.tags {
            let select: HtmlSelectElement =
                select(&self.root, "[data-overview-tag]")?.dyn_into()?;
            select.set_inner_html(&tags);
            select.set_value(&self.filter.tag);
            self.tags = tags;
        }

        let visible = list(&filtered, "cards");
        let container = select(&self.root, ".research-overview-cards")?;
        let document = container
            .owner_document()
            .ok_or("Missing overview document")?;
        let mut focus = document
            .active_element()
            .filter(|node| container.contains(Some(node)));
        let mut previous = std::mem::take(&mut self.cards);
        let mut position = container.first_element_child();
        for row in visible.iter() {
            let record = get(&row, "card");
            let id = text(&record, "id");
            let markup = card_markup(&record, self.english, &self.helpers)?;
            let old = previous.remove(&id);
            let element = match old {
                Some(old) if old.markup == markup => old.element,
                old => {
                    let wrapper = document.create_element("div")?;
                    wrapper.set_inner_html(&markup);
                    let element = wrapper
                        .first_element_child()
                        .ok_or("Missing overview card")?;
                    if let Some(old) = old {
                        let old_node = old.element;
                        preserve_details(&old_node, &element)?;
                        for selector in [
                            "[data-overview-personal-note]",
                            "[data-overview-personal-control]",
                        ] {
                            if let (Some(old_slot), Some(next_slot)) = (
                                old_node.query_selector(selector)?,
                                element.query_selector(selector)?,
                            ) {
                                next_slot.replace_with_with_node_1(&old_slot)?;
                            }
                        }
                        if let Some(active) =
                            focus.as_ref().filter(|node| old_node.contains(Some(node)))
                        {
                            focus = replacement_focus(&element, active)?;
                        }
                        self.unmount(&old_node)?;
                        old_node.replace_with_with_node_1(&element)?;
                        if position.as_ref() == Some(&old_node) {
                            position = Some(element.clone());
                        }
                    }
                    self.mount_rich(&element)?;
                    element
                }
            };
            if position.as_ref() != Some(&element) {
                container.insert_before(&element, position.as_deref())?;
            }
            position = element.next_element_sibling();
            for (kind, selector) in [
                ("personalNote", "[data-overview-personal-note]"),
                ("personalControl", "[data-overview-personal-control]"),
            ] {
                if let Some(slot) = element.query_selector(selector)? {
                    self.mount(&slot, kind, get(&row, "saved"), record.clone())?;
                }
            }
            self.cards.insert(id, Card { element, markup });
        }
        for old in previous.into_values() {
            self.unmount(&old.element)?;
            old.element.remove();
        }
        if let Some(active) = focus
            .filter(|node| {
                container.contains(Some(node)) && document.active_element().as_ref() != Some(node)
            })
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
        {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            active.focus_with_options(&options)?;
        }
        let note = select(&self.root, "[data-overview-empty]")?;
        hide(
            &note,
            visible.length() != 0 || get(&self.snapshot, "loading").is_truthy(),
        );
        note.set_text_content(Some(
            if has_cards
                || get(&filtered, "queryActive").is_truthy()
                || self.filter.status != "all"
                || self.filter.organization != "current"
                || !self.filter.tag.is_empty()
            {
                label(self.english, "没有匹配的研究。", "No matching research.")
            } else {
                label(
                    self.english,
                    "第一道题的对话、研究和后续版本会保存在这里。",
                    "Your first problem, research runs and later versions will appear here.",
                )
            },
        ));
        Ok(())
    }

    fn mount(
        &self,
        slot: &Element,
        kind: &str,
        value: JsValue,
        card: JsValue,
    ) -> Result<(), JsValue> {
        call(
            &self.helpers,
            "mount",
            &[slot.clone().into(), kind.into(), value, card],
        )?;
        Ok(())
    }

    fn mount_rich(&self, element: &Element) -> Result<(), JsValue> {
        for slot in nodes(element, "[data-overview-rich]")? {
            let kind = slot.get_attribute("data-overview-rich").unwrap_or_default();
            let text = slot.text_content().unwrap_or_default();
            slot.set_text_content(None);
            self.mount(&slot, &kind, text.into(), JsValue::UNDEFINED)?;
        }
        Ok(())
    }

    fn unmount(&self, element: &Element) -> Result<(), JsValue> {
        for slot in nodes(
            element,
            "[data-overview-rich], [data-overview-personal-note], [data-overview-personal-control]",
        )? {
            self.mount(&slot, "clear", JsValue::UNDEFINED, JsValue::UNDEFINED)?;
        }
        Ok(())
    }
}

fn replacement_focus(next: &Element, active: &Element) -> Result<Option<Element>, JsValue> {
    if active.tag_name() == "SUMMARY"
        && let Some(kind) = active
            .parent_element()
            .and_then(|node| node.get_attribute("data-overview-details"))
    {
        for name in ["history", "statement"] {
            if kind == name {
                return next.query_selector(&format!("[data-overview-details={name}] > summary"));
            }
        }
    }
    if let Some(href) = active.get_attribute("href") {
        return Ok(nodes(next, "a[href]")?.into_iter().find(|node| {
            node.get_attribute("href").as_ref() == Some(&href)
                && node.get_attribute("data-overview-primary")
                    == active.get_attribute("data-overview-primary")
                && node.get_attribute("data-overview-open")
                    == active.get_attribute("data-overview-open")
        }));
    }
    Ok(None)
}

fn preserve_details(old: &Element, next: &Element) -> Result<(), JsValue> {
    for kind in ["history", "statement"] {
        let selector = format!("[data-overview-details={kind}]");
        if old.query_selector(&format!("{selector}[open]"))?.is_some()
            && let Some(element) = next.query_selector(&selector)?
        {
            element.set_attribute("open", "")?;
        }
    }
    Ok(())
}

fn shell(english: bool) -> String {
    let t = |zh, en| label(english, zh, en);
    let mut filters = String::new();
    for (kind, title) in [
        ("all", t("全部", "All")),
        ("waiting", t("待处理", "Needs attention")),
        ("active", t("进行中", "Active")),
        ("passed", t("有通过记录", "Has verified runs")),
    ] {
        filters.push_str(&format!(
            r#"<button type="button" data-overview-filter="{kind}">{title}</button>"#
        ));
    }
    let options = |entries: &[(&str, &str)]| -> String {
        entries
            .iter()
            .map(|(key, value)| format!(r#"<option value="{key}">{value}</option>"#))
            .collect()
    };
    let organization = options(&[
        ("current", t("未归档", "Unarchived")),
        ("all", t("全部题目", "All problems")),
        ("active", t("持续研究", "Active research")),
        ("parked", t("暂放", "Parked")),
        ("archived", t("已归档", "Archived")),
        ("pinned", t("已置顶", "Pinned")),
    ]);
    let sort = options(&[
        ("recent", t("最近研究", "Recent research")),
        ("organization", t("最近整理", "Recently organized")),
        ("oldest", t("最早研究", "Oldest research")),
        ("title", t("题目名称", "Title")),
    ]);
    format!(
        r#"<header class="research-overview-heading"><div><p>{continue_research}</p><h2>{title}</h2></div><a href="theorems.html" class="text-button">{collaboration} ↗</a></header>
<div data-overview-message-slot></div>
<section class="research-overview-inbox" data-overview-inbox aria-label="{attention}" hidden><h3>{attention} <span data-overview-inbox-count></span></h3><ul></ul></section>
<div class="research-overview-tools" hidden>
  <label><span class="sr-only">{search}</span><input type="search" data-overview-search placeholder="{placeholder}"></label>
  <div role="group" aria-label="{status}">{filters}</div>
</div>
<details data-overview-more-filters hidden>
  <summary>{more}</summary>
  <div class="research-overview-personal-tools" data-overview-personal-tools>
    <label>{organize}<select data-overview-organization>{organization}</select></label>
    <label>{tag}<select data-overview-tag></select></label>
    <label>{sort_label}<select data-overview-sort>{sort}</select></label>
  </div>
</details>
<p class="research-overview-error" data-overview-error="shared" role="alert" hidden><span></span> <button type="button" class="text-button" data-overview-retry>{retry}</button></p>
<p class="research-overview-error" data-overview-error="personal" role="alert" hidden><span></span> <button type="button" class="text-button" data-overview-retry>{retry_personal}</button></p>
<p role="status" class="research-overview-note" data-overview-loading hidden>{loading}</p>
<div class="research-overview-cards"></div>
<p class="research-overview-note" data-overview-empty hidden></p>"#,
        title = t("我的研究", "My research"),
        continue_research = t("继续研究", "Continue your research"),
        collaboration = t("定理与协作者", "Theorems and collaborators"),
        attention = t("待我处理", "Needs your attention"),
        search = t("搜索我的研究", "Search my research"),
        placeholder = t(
            "搜索题目、定理或对话",
            "Find a problem, theorem or conversation"
        ),
        status = t("研究状态", "Research status"),
        more = t("更多筛选与排序", "More filters and sorting"),
        organize = t("个人整理", "My organization"),
        tag = t("标签", "Tag"),
        sort_label = t("排序", "Sort"),
        retry = t("重新读取", "Try again"),
        retry_personal = t("重新读取个人整理", "Reload my organization"),
        loading = t("正在读取协作项目…", "Loading shared projects…"),
    )
}
