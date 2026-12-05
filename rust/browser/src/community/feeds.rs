use crate::browser::{Listener, translated};
use js_sys::{Date, Function, Object, Reflect};
use serde::Deserialize;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, Event, FocusOptions, HtmlButtonElement};

fn text<'a>(english: bool, zh: &'a str, en: &'a str) -> &'a str {
    if english { en } else { zh }
}

pub(super) fn date(english: bool, iso: &str) -> String {
    let options = Object::new();
    for (part, value) in [
        ("month", "short"),
        ("day", "numeric"),
        ("hour", "2-digit"),
        ("minute", "2-digit"),
    ] {
        let _ = Reflect::set(&options, &part.into(), &value.into());
    }
    Date::new(&iso.into())
        .to_locale_string(text(english, "zh-CN", "en"), options.as_ref())
        .into()
}

fn child(parent: &Element, tag: &str, class: &str, content: &str) -> Result<Element, JsValue> {
    let node = parent
        .owner_document()
        .ok_or("Community section has no document")?
        .create_element(tag)?;
    if !class.is_empty() {
        node.set_class_name(class);
    }
    if !content.is_empty() {
        node.set_text_content(Some(content));
    }
    parent.append_child(&node)?;
    Ok(node)
}

fn field(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| format!("Community section missing {selector}").into())
}

fn select(button: &Element, selected: bool) -> Result<(), JsValue> {
    button.set_class_name(if selected { "is-on" } else { "" });
    button.set_attribute("aria-pressed", if selected { "true" } else { "false" })
}

fn action(event: &Event) -> Option<Element> {
    event
        .target()?
        .dyn_into::<Element>()
        .ok()?
        .closest("button[data-feed-action]")
        .ok()?
}

#[derive(Default, Deserialize)]
struct BoardRows {
    people: Vec<BoardRow>,
    models: Vec<BoardRow>,
    harnesses: Vec<BoardRow>,
}

#[derive(Deserialize)]
struct BoardRow {
    name: String,
    points: u64,
    solved: u64,
    #[serde(default)]
    unnamed: bool,
}

#[derive(Default)]
struct BoardPeriods {
    all: BoardRows,
    week: BoardRows,
}

pub(super) struct Boards {
    state: Rc<Leaderboard>,
    _click: Listener,
}

struct Leaderboard {
    root: Element,
    localize: Function,
    english: bool,
    week: Cell<bool>,
    periods: RefCell<BoardPeriods>,
}

impl Leaderboard {
    fn render(&self) -> Result<(), JsValue> {
        let periods = self.periods.borrow();
        let rows = if self.week.get() {
            &periods.week
        } else {
            &periods.all
        };
        for (name, selected) in [("all", !self.week.get()), ("week", self.week.get())] {
            select(
                &field(&self.root, &format!("[data-feed-action={name}]"))?,
                selected,
            )?;
        }
        field(&self.root, ".community-rank")?
            .set_text_content(Some(&format!("#{}", rows.people.len() + 1)));
        let boards = field(&self.root, ".community-boards")?;
        boards.set_text_content(None);
        for (zh, en, entries) in [
            ("解题者", "Solvers", &rows.people),
            ("模型（自报）", "Models (self-reported)", &rows.models),
            (
                "工具链（自报）",
                "Harnesses (self-reported)",
                &rows.harnesses,
            ),
        ] {
            self.render_board(&boards, text(self.english, zh, en), entries)?;
        }
        Ok(())
    }

    fn render_board(
        &self,
        root: &Element,
        heading: &str,
        rows: &[BoardRow],
    ) -> Result<(), JsValue> {
        let section = child(root, "section", "community-board", "")?;
        child(&section, "h3", "", heading)?;
        if rows.is_empty() {
            child(
                &section,
                "p",
                "community-empty",
                text(self.english, "还没有人得分。", "No points yet."),
            )?;
            return Ok(());
        }

        let table = child(&section, "table", "", "")?;
        let head = child(&table, "thead", "", "")?;
        let header = child(&head, "tr", "", "")?;
        for (zh, en) in [
            ("#", "#"),
            ("名称", "Name"),
            ("解出", "Solved"),
            ("分数", "Points"),
        ] {
            child(&header, "th", "", text(self.english, zh, en))?;
        }
        let body = child(&table, "tbody", "", "")?;
        for (index, row) in rows.iter().enumerate() {
            let tr = child(&body, "tr", if index < 3 { "is-top" } else { "" }, "")?;
            child(&tr, "td", "", &(index + 1).to_string())?;
            child(
                &tr,
                "td",
                if row.unnamed { "community-muted" } else { "" },
                &translated(&self.localize, &row.name, &[]),
            )?;
            child(&tr, "td", "", &row.solved.to_string())?;
            child(&tr, "td", "", &row.points.to_string())?;
        }
        Ok(())
    }
}

impl Boards {
    pub(super) fn update(&self, overview: &Value, minutes: u64) -> Result<(), JsValue> {
        let rows = |value: &Value| {
            BoardRows::deserialize(value).map_err(|error| JsValue::from_str(&error.to_string()))
        };
        self.state.periods.replace(BoardPeriods {
            all: rows(overview)?,
            week: rows(&overview["week"])?,
        });
        let rule = if self.state.english {
            format!(
                "Each problem starts at its base points and gains 1 point every {minutes} minutes it stays open. Points lock at submission, and only the first accepted proof scores. Models and harnesses are self-reported, so these boards are not a model benchmark."
            )
        } else {
            format!(
                "每题有基础分，开放期间每满 {minutes} 分钟加 1 分。分数在提交时锁定，只有第一份通过校验的证明得分。模型和工具链由提交者自报，榜单不是模型能力评测。"
            )
        };
        field(&self.state.root, ".community-rules")?.set_text_content(Some(&rule));
        self.state.render()
    }
}

pub(super) fn mount_boards(
    root: Element,
    english: bool,
    browse: Function,
    localize: Function,
) -> Result<Boards, JsValue> {
    let tx = |zh: &'static str, en: &'static str| text(english, zh, en);
    root.set_inner_html(&format!(
        r#"<section aria-label="{title}">
<div class="community-filter" role="group" aria-label="{period}">
<button data-feed-action="all">{all}</button>
<button data-feed-action="week">{week}</button>
</div>
<p class="community-hint community-rules"></p>
<div class="community-boards"></div>
<div class="community-candidate">
<span class="community-rank"></span>
<div><strong>{candidate}</strong><p class="community-hint">{hint}</p></div>
<button class="button" data-feed-action="browse">{browse}</button>
</div>
</section>"#,
        title = tx("排行榜", "Leaderboards"),
        period = tx("统计时段", "Period"),
        all = tx("累计", "All time"),
        week = tx("最近 7 天", "Last 7 days"),
        candidate = tx("下一个上榜的可以是你", "The next name here could be yours"),
        hint = tx(
            "第一份通过校验的证明就会记入榜单。",
            "Your first accepted proof puts you on the board."
        ),
        browse = tx("看开放题", "See open problems"),
    ));

    let state = Rc::new(Leaderboard {
        root: root.clone(),
        localize,
        english,
        week: Cell::new(false),
        periods: RefCell::default(),
    });
    let view = state.clone();
    let click = Listener::new(root.into(), "click", move |event| {
        let Some(button) = action(&event) else { return };
        match button.get_attribute("data-feed-action").as_deref() {
            Some("browse") => {
                let _ = browse.call0(&JsValue::UNDEFINED);
            }
            Some(period @ ("all" | "week")) => {
                view.week.set(period == "week");
                let _ = view.render();
            }
            _ => {}
        }
    })?;
    Ok(Boards {
        state,
        _click: click,
    })
}

const ACTIVITY_PAGE: usize = 20;

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct ActivityItem {
    at: String,
    kind: String,
    task_id: String,
    who: Option<String>,
    points: Option<u64>,
    model: Option<String>,
}

impl ActivityItem {
    fn is_check(&self) -> bool {
        matches!(self.kind.as_str(), "accepted" | "rejected" | "late")
    }

    fn verb(&self, english: bool) -> String {
        let (zh, en) = match self.kind.as_str() {
            "published" => ("发布了", "published"),
            "claimed" => ("认领了", "claimed"),
            "released" => ("放弃了", "released"),
            "submitted" => ("提交了", "submitted to"),
            "accepted" => {
                let points = self.points.unwrap_or(0);
                return if english {
                    format!("solved (+{points} pts)")
                } else {
                    format!("解出了（+{points} 分）")
                };
            }
            "rejected" => ("的提交未通过：", "had a rejected submission on"),
            "late" => ("也证出了，但晚了一步：", "also proved, too late:"),
            other => (other, other),
        };
        text(english, zh, en).to_owned()
    }
}

pub(super) struct Activity {
    state: Rc<ActivityView>,
    _click: Listener,
}

struct ActivityView {
    root: Element,
    section: Element,
    list: Element,
    empty: Element,
    no_results: Element,
    pager: Element,
    english: bool,
    localize: Function,
    items: RefCell<Vec<ActivityItem>>,
    only_checks: Cell<bool>,
    page: Cell<usize>,
}

impl ActivityView {
    fn pages(&self) -> usize {
        let items = self.items.borrow();
        let len = if self.only_checks.get() {
            items.iter().filter(|item| item.is_check()).count()
        } else {
            items.len()
        };
        len.div_ceil(ACTIVITY_PAGE).max(1)
    }

    fn render(&self) -> Result<(), JsValue> {
        let items = self.items.borrow();
        if items.is_empty() {
            self.section.remove();
            self.root.append_child(&self.empty)?;
            return Ok(());
        }
        self.empty.remove();
        if self.section.parent_element().is_none() {
            self.root.append_child(&self.section)?;
        }

        let checks = self.only_checks.get();
        for (name, count, selected) in [
            ("all", items.len(), !checks),
            (
                "checks",
                items.iter().filter(|item| item.is_check()).count(),
                checks,
            ),
        ] {
            let button = field(&self.section, &format!("[data-feed-action={name}]"))?;
            select(&button, selected)?;
            field(&button, "span")?.set_text_content(Some(&count.to_string()));
        }

        let pages = self.pages();
        let at = self.page.get().min(pages - 1);
        self.list.set_text_content(None);
        for item in items
            .iter()
            .filter(|item| !checks || item.is_check())
            .skip(at * ACTIVITY_PAGE)
            .take(ACTIVITY_PAGE)
        {
            self.render_item(item)?;
        }
        let (show, hide) = if self.list.child_element_count() == 0 {
            (&self.no_results, &self.list)
        } else {
            (&self.list, &self.no_results)
        };
        hide.remove();
        if show.parent_element().is_none() {
            let pager = self.pager.parent_element().map(|_| self.pager.as_ref());
            self.section.insert_before(show, pager)?;
        }
        if pages == 1 {
            self.pager.remove();
        } else {
            if self.pager.parent_element().is_none() {
                self.section.append_child(&self.pager)?;
            }
            field(&self.pager, "span")?.set_text_content(Some(&format!("{} / {pages}", at + 1)));
            for (name, disabled) in [
                ("first", at == 0),
                ("prev", at == 0),
                ("next", at + 1 == pages),
                ("last", at + 1 == pages),
            ] {
                self.page_button(name)?.set_disabled(disabled);
            }
        }
        Ok(())
    }

    fn page_button(&self, name: &str) -> Result<HtmlButtonElement, JsValue> {
        Ok(field(&self.pager, &format!("[data-feed-action={name}]"))?.unchecked_into())
    }

    fn render_item(&self, item: &ActivityItem) -> Result<(), JsValue> {
        let li = child(&self.list, "li", &format!("is-{}", item.kind), "")?;
        let time = child(&li, "time", "", &date(self.english, &item.at))?;
        time.set_attribute("datetime", &item.at)?;
        let sentence = child(&li, "span", "", "")?;
        let (who, class) = match item.who.as_deref().filter(|who| !who.is_empty()) {
            Some(who) => (translated(&self.localize, who, &[]), ""),
            None => (
                text(self.english, "管理员", "Admin").to_owned(),
                "community-muted",
            ),
        };
        child(&sentence, "strong", class, &who)?;
        let document = sentence
            .owner_document()
            .ok_or("Community section has no document")?;
        sentence
            .append_child(&document.create_text_node(&format!(" {} ", item.verb(self.english))))?;
        let link = child(&sentence, "button", "community-link", &item.task_id)?;
        link.set_attribute("data-feed-action", "open")?;
        link.set_attribute("data-task-id", &item.task_id)?;
        if let Some(model) = item.model.as_deref().filter(|model| !model.is_empty()) {
            child(&sentence, "small", "", &format!(" · {model}"))?;
        }
        Ok(())
    }

    fn move_page(&self, name: &str, button: &Element) -> Result<(), JsValue> {
        let last = self.pages() - 1;
        let at = self.page.get().min(last);
        let focused = self
            .root
            .owner_document()
            .and_then(|document| document.active_element())
            .as_ref()
            == Some(button);
        let (next, alternate) = match name {
            "first" => (0, "last"),
            "prev" => (at.saturating_sub(1), "next"),
            "next" => ((at + 1).min(last), "prev"),
            "last" => (last, "first"),
            _ => return Ok(()),
        };
        self.page.set(next);
        self.render()?;
        if focused && self.page_button(name)?.disabled() {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            self.page_button(alternate)?.focus_with_options(&options)?;
        }
        Ok(())
    }
}

impl Activity {
    pub(super) fn update(&self, overview: &Value) -> Result<(), JsValue> {
        let items = Vec::<ActivityItem>::deserialize(&overview["activity"])
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        if *self.state.items.borrow() != items {
            self.state.items.replace(items);
            self.state.render()?;
        }
        Ok(())
    }
}

pub(super) fn mount_activity(
    root: Element,
    english: bool,
    open_task: Function,
    localize: Function,
) -> Result<Activity, JsValue> {
    let tx = |zh: &'static str, en: &'static str| text(english, zh, en);
    root.set_inner_html(&format!(
        r#"<p class="community-empty" data-feed-initial>{empty}</p>
<section aria-label="{section}">
<div class="community-filter" role="group" aria-label="{types}">
<button data-feed-action="all">{all}<span></span></button>
<button data-feed-action="checks">{checks}<span></span></button>
</div>
<p class="community-empty" data-feed-empty>{no_checks}</p>
<ol class="community-activity"></ol>
<nav class="community-pager" aria-label="{pager}">
<button data-feed-action="first" aria-label="{first}">«</button>
<button data-feed-action="prev" aria-label="{prev}">‹</button>
<span aria-live="polite"></span>
<button data-feed-action="next" aria-label="{next}">›</button>
<button data-feed-action="last" aria-label="{last}">»</button>
</nav>
</section>"#,
        empty = tx("还没有动态。", "Nothing has happened yet."),
        section = tx("动态", "Activity"),
        types = tx("动态类型", "Activity type"),
        all = tx("全部", "All"),
        checks = tx("核验结果", "Check results"),
        no_checks = tx("还没有核验结果。", "No check results yet."),
        pager = tx("动态分页", "Activity pages"),
        first = tx("首页", "First page"),
        prev = tx("上一页", "Previous page"),
        next = tx("下一页", "Next page"),
        last = tx("末页", "Last page"),
    ));
    let state = Rc::new(ActivityView {
        root: root.clone(),
        section: field(&root, ":scope > section")?,
        list: field(&root, ".community-activity")?,
        empty: field(&root, "[data-feed-initial]")?,
        no_results: field(&root, "[data-feed-empty]")?,
        pager: field(&root, ".community-pager")?,
        english,
        localize,
        items: RefCell::default(),
        only_checks: Cell::new(false),
        page: Cell::new(0),
    });
    state.section.remove();
    state.pager.remove();

    let view = state.clone();
    let click = Listener::new(root.into(), "click", move |event| {
        let Some(button) = action(&event) else { return };
        let action = button.get_attribute("data-feed-action");
        match action.as_deref() {
            Some(filter @ ("all" | "checks")) => {
                view.only_checks.set(filter == "checks");
                view.page.set(0);
                let _ = view.render();
            }
            Some("open") => {
                if let Some(id) = button.get_attribute("data-task-id") {
                    let _ = open_task.call1(&JsValue::UNDEFINED, &id.into());
                }
            }
            Some(page) => {
                let _ = view.move_page(page, &button);
            }
            None => {}
        }
    })?;
    Ok(Activity {
        state,
        _click: click,
    })
}
