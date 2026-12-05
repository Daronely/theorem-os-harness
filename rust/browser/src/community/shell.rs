use super::{
    Session, feeds, join, task,
    task_list::{self, Filter, field, items},
    window,
};
use crate::browser::Listener;
use js_sys::{Error, Function, JSON, Object, Promise, Reflect, encode_uri_component};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{future_to_promise, spawn_local};
use web_sys::{AbortController, Element, Event, HtmlElement, KeyboardEvent};

const TABS: [(&str, &str, &str); 4] = [
    ("tasks", "题目", "Problems"),
    ("boards", "排行榜", "Leaderboards"),
    ("activity", "动态", "Activity"),
    ("join", "参与", "Join"),
];

pub(super) fn tx<'a>(english: bool, zh: &'a str, en: &'a str) -> &'a str {
    if english { en } else { zh }
}

pub(super) fn add(
    parent: &Element,
    tag: &str,
    class: &str,
    text: &str,
) -> Result<Element, JsValue> {
    let element = parent
        .owner_document()
        .ok_or("Missing document")?
        .create_element(tag)?;
    if !class.is_empty() {
        element.set_class_name(class);
    }
    if !text.is_empty() {
        element.set_text_content(Some(text));
    }
    parent.append_child(&element)?;
    Ok(element)
}

fn element(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| Error::new(&format!("Missing community element {selector}")).into())
}

fn hidden(element: &Element, hidden: bool) {
    element.unchecked_ref::<HtmlElement>().set_hidden(hidden);
}

pub(super) fn task_id(id: &str) -> bool {
    id.strip_prefix('T').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn login_href(dest: &str) -> String {
    format!(
        "/login.html?returnTo={}",
        String::from(encode_uri_component(dest))
    )
}

fn localized(localizer: &Function, value: &str) -> String {
    localizer
        .call1(&JsValue::UNDEFINED, &value.into())
        .ok()
        .and_then(|answer| answer.as_string())
        .unwrap_or_else(|| value.to_owned())
}

fn read(value: JsValue) -> Result<Value, JsValue> {
    let serialized = String::from(JSON::stringify(&value)?);
    serde_json::from_str(&serialized).map_err(|error| Error::new(&error.to_string()).into())
}

#[derive(Clone, PartialEq, Eq)]
enum Route {
    Tasks,
    Task(String),
    Boards,
    Activity,
    Join,
}

impl Route {
    fn current() -> Self {
        let hash = window().location().hash().unwrap_or_default();
        match hash.as_str() {
            "#boards" => Self::Boards,
            "#activity" => Self::Activity,
            "#join" => Self::Join,
            _ => match hash.strip_prefix("#task-").filter(|id| task_id(id)) {
                Some(id) => Self::Task(id.to_owned()),
                None => Self::Tasks,
            },
        }
    }

    fn tab(&self) -> &'static str {
        match self {
            Self::Tasks | Self::Task(_) => "tasks",
            Self::Boards => "boards",
            Self::Activity => "activity",
            Self::Join => "join",
        }
    }
}

enum Panel {
    Tasks,
    Task(task::CommunityTask),
    Boards(feeds::Boards),
    Activity(feeds::Activity),
    Join(join::Join),
}

struct Data {
    overview: Value,
    signed_in: bool,
    me: Value,
}

impl Data {
    fn read_only(&self) -> bool {
        self.overview["readOnly"] == true
    }

    fn checker(&self) -> bool {
        self.overview["checker"] == true
    }
}

struct Actions {
    refresh: Closure<dyn Fn() -> Promise>,
    browse: Closure<dyn Fn()>,
    show: Closure<dyn Fn(String)>,
    back: Closure<dyn Fn()>,
}

impl Actions {
    fn new(page: &Weak<Page>) -> Self {
        let target = page.clone();
        let refresh = Closure::<dyn Fn() -> Promise>::new(move || {
            let target = target.upgrade();
            future_to_promise(async move {
                if let Some(page) = target {
                    page.refresh().await;
                }
                Ok(JsValue::UNDEFINED)
            })
        });
        let target = page.clone();
        let browse = Closure::<dyn Fn()>::new(move || {
            if let Some(page) = target.upgrade() {
                page.browse();
            }
        });
        let target = page.clone();
        let show = Closure::<dyn Fn(String)>::new(move |id: String| {
            if let Some(page) = target.upgrade() {
                page.show(&id);
            }
        });
        let back = Closure::<dyn Fn()>::new(move || {
            let _ = window().location().set_hash("tasks");
        });
        Self {
            refresh,
            browse,
            show,
            back,
        }
    }

    fn adapters(&self, localize: &Function, destination: &str) -> Result<JsValue, JsValue> {
        let object = Object::new();
        for (key, value) in [
            ("refreshOverview", self.refresh.as_ref().clone()),
            ("localizeMessage", JsValue::from(localize.clone())),
            ("loginHref", login_href(destination).into()),
            ("back", self.back.as_ref().clone()),
        ] {
            Reflect::set(&object, &key.into(), &value)?;
        }
        Ok(object.into())
    }
}

struct Page {
    loading: Element,
    view: Element,
    tabs: Element,
    container: Element,
    english: bool,
    localize: Function,
    session: Rc<Session>,
    abort: AbortController,
    reads: Cell<u32>,
    data: RefCell<Option<Data>>,
    panel: RefCell<Option<(Route, Panel)>>,
    steps: RefCell<Option<join::Steps>>,
    route: RefCell<Route>,
    return_focus: RefCell<Option<String>>,
    navigated: Cell<bool>,
    filter: Cell<Filter>,
    actions: Actions,
}

impl Page {
    async fn refresh(self: &Rc<Self>) {
        let read = self.reads.get().wrapping_add(1);
        self.reads.set(read);
        let result = self.load().await;
        if self.abort.signal().aborted() || self.reads.get() != read {
            return;
        }
        if let Err(error) = result.and_then(|(data, csrf)| {
            self.session.csrf.replace(csrf);
            self.data.replace(Some(data));
            self.paint()?;
            self.set_error("")?;
            hidden(&self.loading, true);
            hidden(&self.view, false);
            self.view.set_attribute("data-community", "")?;
            Ok(())
        }) {
            let message = Reflect::get(&error, &"message".into())
                .ok()
                .and_then(|message| message.as_string())
                .or_else(|| error.as_string());
            let message = message.as_deref().unwrap_or_else(|| {
                tx(
                    self.english,
                    "暂时无法连接服务，请稍后重试。",
                    "Could not connect. Please try again.",
                )
            });
            let _ = self.set_error(&localized(&self.localize, message));
        }
    }

    async fn load(&self) -> Result<(Data, String), JsValue> {
        let signal = self.abort.signal();
        let get = |route| self.session.request(route, None, Some(&signal));
        let overview = read(get("/api/community/overview").await?)?;
        let current = if overview["readOnly"] == true {
            Value::Null
        } else {
            read(get("/api/session").await?)?
        };
        let signed_in = current["account"].is_object();
        let me = if signed_in {
            read(get("/api/community/me").await?)?
        } else {
            Value::Null
        };
        Ok((
            Data {
                overview,
                signed_in,
                me,
            },
            field(&current, "csrfToken").to_owned(),
        ))
    }

    fn set_error(&self, message: &str) -> Result<(), JsValue> {
        if !self.view.has_attribute("data-community") {
            if !message.is_empty() {
                self.loading.set_text_content(Some(message));
            }
        } else {
            let alert = element(&self.view, "[data-community-error]")?;
            alert.set_text_content(Some(message));
            hidden(&alert, message.is_empty());
        }
        Ok(())
    }

    fn follow(&self) {
        let next = Route::current();
        let previous = self.route.replace(next.clone());
        if let Route::Task(id) = previous
            && !matches!(next, Route::Task(_))
        {
            self.return_focus.replace(Some(id));
        }
        self.navigated.set(true);
        let _ = chrome(self.english);
        let _ = self.paint_panel();
        if self.tabs.get_bounding_client_rect().top() < 0.0 {
            self.tabs.scroll_into_view();
        }
    }

    fn browse(&self) {
        self.filter.set(Filter::Open);
        self.go("tasks");
        let _ = self.paint_panel();
    }

    fn show(&self, id: &str) {
        if !task_id(id) {
            return;
        }
        if let Some(data) = self.data.borrow().as_ref()
            && let Some(task) = items(&data.overview, "tasks")
                .iter()
                .find(|task| task["id"] == id)
            && !self.filter.get().includes(&task["status"])
        {
            self.filter.set(Filter::All);
        }
        self.go(&format!("task-{id}"));
    }

    fn go(&self, hash: &str) {
        let _ = window().location().set_hash(hash);
    }

    fn paint(&self) -> Result<(), JsValue> {
        {
            let data = self.data.borrow();
            let Some(data) = data.as_ref() else {
                return Ok(());
            };
            let totals = &data.overview["totals"];
            for (key, _, _) in TOTALS {
                let target = element(&self.view, &format!("[data-total='{key}']"))?;
                target.set_text_content(Some(&number(totals, key).to_string()));
            }
            let solved = number(totals, "solved");
            let count = number(totals, "tasks");
            let progress = element(&self.view, "#community-progress")?;
            progress.set_attribute("max", &count.max(1).to_string())?;
            progress.set_attribute("value", &solved.to_string())?;
            element(&self.view, ".community-progress output")?
                .set_text_content(Some(&format!("{solved} / {count}")));
            let working = number(totals, "working");
            element(&self.view, ".community-live i")?.set_class_name(if working > 0 {
                "is-on"
            } else {
                ""
            });
            let working = if self.english {
                format!("{working} working now")
            } else {
                format!("{working} 人在做")
            };
            element(&self.view, ".community-live span")?.set_text_content(Some(&working));
            self.paint_latest(data)?;
            let guide = element(&self.view, "[data-community-guide]")?;
            let mut steps = self.steps.borrow_mut();
            if data.read_only() {
                let _ = steps.take();
                guide.set_text_content(None);
            } else {
                if steps.is_none() {
                    *steps = Some(join::mount_steps(
                        guide,
                        self.english,
                        self.actions
                            .browse
                            .as_ref()
                            .unchecked_ref::<Function>()
                            .clone(),
                    )?);
                }
                if let Some(steps) = steps.as_ref() {
                    steps.update_access(data.signed_in);
                }
            }
            hidden(&element(&self.view, "[data-read-only]")?, !data.read_only());
            hidden(
                &element(&self.view, "[data-checker-offline]")?,
                data.read_only() || data.checker(),
            );
        }
        self.paint_panel()
    }

    fn paint_latest(&self, data: &Data) -> Result<(), JsValue> {
        let target = element(&self.view, "[data-community-latest]")?;
        target.set_text_content(None);
        let Some(item) = items(&data.overview, "activity")
            .iter()
            .find(|item| matches!(field(item, "kind"), "accepted" | "rejected" | "late"))
        else {
            return Ok(());
        };
        let kind = field(item, "kind");
        let id = field(item, "taskId");
        let label = match kind {
            "accepted" => tx(self.english, "通过", "Accepted"),
            "rejected" => tx(self.english, "未通过", "Rejected"),
            _ => tx(self.english, "通过但晚了", "Accepted, too late"),
        };
        let button = add(&target, "button", "community-latest", "")?;
        button.set_attribute("data-task", id)?;
        add(
            &button,
            "strong",
            "",
            tx(self.english, "最新核验", "Latest check"),
        )?;
        add(
            &button,
            "span",
            &format!("community-status is-{kind}"),
            label,
        )?;
        let who = field(item, "who");
        let description = if who.is_empty() {
            format!("{id} · ")
        } else {
            format!("{id} · {} · ", localized(&self.localize, who))
        };
        let detail = add(&button, "span", "", &description)?;
        let at = field(item, "at");
        let time = add(&detail, "time", "", &feeds::date(self.english, at))?;
        time.set_attribute("datetime", at)?;
        add(&button, "span", "", "→")?.set_attribute("aria-hidden", "true")?;
        Ok(())
    }

    fn paint_panel(&self) -> Result<(), JsValue> {
        let data = self.data.borrow();
        let Some(data) = data.as_ref() else {
            return Ok(());
        };
        let route = self.route.borrow().clone();
        let route = if data.read_only() && route == Route::Join {
            Route::Tasks
        } else {
            route
        };
        for (tab, _, _) in TABS {
            let button = element(&self.tabs, &format!("[data-tab='{tab}']"))?;
            hidden(&button, data.read_only() && tab == "join");
            let selected = tab == route.tab();
            button.set_attribute("aria-selected", if selected { "true" } else { "false" })?;
            button.set_attribute("tabindex", if selected { "0" } else { "-1" })?;
        }
        self.container
            .set_attribute("aria-labelledby", &format!("community-tab-{}", route.tab()))?;
        let mut panel = self.panel.borrow_mut();
        if panel.as_ref().is_none_or(|(current, _)| *current != route) {
            let _ = panel.take();
            self.container.set_text_content(None);
            let mounted = match &route {
                Route::Tasks => Panel::Tasks,
                Route::Task(id) => Panel::Task(task::mount(
                    self.container.clone(),
                    id.clone(),
                    self.english,
                    self.navigated.get(),
                    self.session.clone(),
                    self.actions
                        .adapters(&self.localize, &format!("/community.html#task-{id}"))?,
                )?),
                Route::Boards => Panel::Boards(feeds::mount_boards(
                    self.container.clone(),
                    self.english,
                    self.actions
                        .browse
                        .as_ref()
                        .unchecked_ref::<Function>()
                        .clone(),
                    self.localize.clone(),
                )?),
                Route::Activity => Panel::Activity(feeds::mount_activity(
                    self.container.clone(),
                    self.english,
                    self.actions
                        .show
                        .as_ref()
                        .unchecked_ref::<Function>()
                        .clone(),
                    self.localize.clone(),
                )?),
                Route::Join => Panel::Join(join::mount(
                    self.container.clone(),
                    self.english,
                    self.session.clone(),
                    self.actions
                        .adapters(&self.localize, "/community.html#join")?,
                )?),
            };
            *panel = Some((route, mounted));
        }
        match panel.as_ref().map(|(_, panel)| panel) {
            Some(Panel::Tasks) => task_list::render(
                &self.container, items(&data.overview, "tasks"), &data.me,
                self.filter.get(), self.english, self.return_focus.take().as_deref(),
            )?,
            Some(Panel::Task(task)) => task.update_access(&json!({
                "signedIn": data.signed_in, "checker": data.checker(), "readOnly": data.read_only(), "me": data.me,
            }).to_string())?,
            Some(Panel::Boards(boards)) => {
                let seconds = data.me["limits"]["pointsIntervalSeconds"].as_u64().unwrap_or(3600);
                boards.update(&data.overview, (seconds + 30) / 60)?;
            }
            Some(Panel::Activity(activity)) => activity.update(&data.overview)?,
            Some(Panel::Join(join)) => join.update_access(&json!({
                "signedIn": data.signed_in, "me": data.me,
            }).to_string())?,
            None => {}
        }
        Ok(())
    }

    fn click(&self, event: Event) {
        let Some(target) = event_element(&event) else {
            return;
        };
        let Ok(Some(button)) = target.closest("[data-tab], [data-filter], [data-task]") else {
            return;
        };
        if let Some(tab) = button.get_attribute("data-tab") {
            self.go(&tab);
        } else if let Some(filter) = button.get_attribute("data-filter") {
            self.filter.set(Filter::parse(&filter));
            let _ = self.paint_panel();
        } else if let Some(task) = button.get_attribute("data-task") {
            self.show(&task);
        }
    }

    fn keys(&self, event: Event) {
        let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        let Some(target) =
            event_element(&event).and_then(|target| target.get_attribute("data-tab"))
        else {
            return;
        };
        let visible = if self.data.borrow().as_ref().is_some_and(Data::read_only) {
            3
        } else {
            4
        };
        let Some(at) = TABS[..visible]
            .iter()
            .position(|(tab, _, _)| target == *tab)
        else {
            return;
        };
        let next = match key.key().as_str() {
            "ArrowRight" => (at + 1) % visible,
            "ArrowLeft" => (at + visible - 1) % visible,
            "Home" => 0,
            "End" => visible - 1,
            _ => return,
        };
        key.prevent_default();
        let tab = TABS[next].0;
        self.go(tab);
        task_list::focus(&self.tabs, &format!("[data-tab='{tab}']"));
    }
}

fn event_element(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn number(data: &Value, key: &str) -> u64 {
    data[key].as_u64().unwrap_or_default()
}

const TOTALS: [(&str, &str, &str); 4] = [
    ("open", "开放", "Open"),
    ("solved", "已解出", "Solved"),
    ("submissions", "提交", "Submissions"),
    ("people", "解题者", "Solvers"),
];

fn chrome(english: bool) -> Result<(), JsValue> {
    let window = window();
    let document = window.document().ok_or("Missing document")?;
    let html = document
        .document_element()
        .ok_or("Missing document element")?;
    let language = tx(english, "zh", "en");
    html.set_attribute("lang", tx(english, "zh-CN", "en"))?;
    document.set_title(tx(
        english,
        "社区开放解题 · TheoremOS",
        "Community open problems · TheoremOS",
    ));
    let home = element(&html, "[data-community-home]")?;
    home.set_text_content(Some(tx(english, "打开工作台", "Open the workbench")));
    home.set_attribute("href", &format!("./?lang={language}"))?;
    let other = element(&html, "[data-community-language]")?;
    other.set_text_content(Some(tx(english, "English", "中文")));
    let hash = window.location().hash().unwrap_or_default();
    other.set_attribute(
        "href",
        &format!("community.html?lang={}{hash}", tx(english, "en", "zh")),
    )?;
    let skip = element(&html, ".skip-link")?;
    skip.set_text_content(Some(tx(english, "跳到主要内容", "Skip to main content")));
    Ok(())
}

fn scaffold(
    root: &Element,
    english: bool,
) -> Result<(Element, Element, Element, Element), JsValue> {
    let loading = add(
        root,
        "div",
        "community-loading",
        tx(english, "正在读取社区题目…", "Loading community problems…"),
    )?;
    loading.set_attribute("role", "status")?;
    let view = add(root, "div", "community", "")?;
    hidden(&view, true);
    // This shell contains only fixed bilingual copy. Server data is inserted as text nodes.
    view.set_inner_html(&format!(r#"
        <header class="community-head"><div><h1>{}</h1><p>{}</p></div><dl class="community-totals"></dl></header>
        <div class="community-pulse"><div class="community-progress">
          <label for="community-progress">{}</label><progress id="community-progress"></progress><output for="community-progress"></output>
        </div><span class="community-live"><i aria-hidden="true"></i><span></span></span><div data-community-latest></div></div>
        <div data-community-guide></div>
        <p class="community-notice" data-read-only hidden>{}</p>
        <p class="community-notice" data-checker-offline hidden>{}</p>
        <p class="community-notice" data-community-error role="alert" hidden></p>
        <div class="community-tabs" role="tablist" aria-label="{}"></div>
        <div id="community-panel" role="tabpanel"></div>"#,
        tx(english, "社区开放解题", "Community open problems"),
        tx(english, "管理员发布冻结的 Lean 目标，任何人或其 Agent 都可以认领、提交证明。服务器在隔离沙箱里独立编译并检查公理，第一份通过的证明获得提交那一刻锁定的分数。",
            "Admins publish frozen Lean goals; anyone, or their agent, can claim one and submit a proof. The server compiles it in an isolated sandbox and checks its axioms; the first accepted proof earns the points locked when it was sent."),
        tx(english, "已解出", "Solved"),
        tx(english, "这里只能浏览公开题目和证明。", "You can browse public problems and proofs here."),
        tx(english, "证明校验服务当前不可用，暂不接收提交。", "The proof checker is unavailable; submissions are paused."),
        tx(english, "社区栏目", "Community sections"),
    ));
    let totals = element(&view, ".community-totals")?;
    for (key, zh, en) in TOTALS {
        let total = add(&totals, "div", "", "")?;
        add(&total, "dt", "", tx(english, zh, en))?;
        add(&total, "dd", "", "")?.set_attribute("data-total", key)?;
    }
    let tabs = element(&view, ".community-tabs")?;
    for (tab, zh, en) in TABS {
        let button = add(&tabs, "button", "", tx(english, zh, en))?;
        button.set_id(&format!("community-tab-{tab}"));
        button.set_attribute("data-tab", tab)?;
        button.set_attribute("role", "tab")?;
        button.set_attribute("aria-controls", "community-panel")?;
    }
    let container = element(&view, "#community-panel")?;
    Ok((loading, view, tabs, container))
}

#[wasm_bindgen]
pub struct CommunityPage {
    page: Rc<Page>,
    interval: i32,
    _refresh: Closure<dyn Fn()>,
    _listeners: Vec<Listener>,
}

impl Drop for CommunityPage {
    fn drop(&mut self) {
        self.page.abort.abort();
        window().clear_interval_with_handle(self.interval);
    }
}

#[wasm_bindgen]
pub fn mount_community(
    root: Element,
    english: bool,
    localize: Function,
) -> Result<CommunityPage, JsValue> {
    chrome(english)?;
    let (loading, view, tabs, container) = scaffold(&root, english)?;
    let abort = AbortController::new()?;
    let page = Rc::new_cyclic(|this| Page {
        loading,
        view: view.clone(),
        tabs: tabs.clone(),
        container,
        english,
        localize,
        session: Rc::default(),
        abort,
        reads: Cell::default(),
        data: RefCell::default(),
        panel: RefCell::default(),
        steps: RefCell::default(),
        route: RefCell::new(Route::current()),
        return_focus: RefCell::default(),
        navigated: Cell::default(),
        filter: Cell::default(),
        actions: Actions::new(this),
    });
    let listeners = vec![
        Listener::new(view.into(), "click", {
            let page = page.clone();
            move |event| page.click(event)
        })?,
        Listener::new(tabs.into(), "keydown", {
            let page = page.clone();
            move |event| page.keys(event)
        })?,
        Listener::new(window().into(), "hashchange", {
            let page = page.clone();
            move |_| page.follow()
        })?,
    ];
    let refresh = Closure::<dyn Fn()>::new({
        let page = page.clone();
        move || {
            if !page.view.owner_document().is_some_and(|doc| doc.hidden()) {
                let page = page.clone();
                spawn_local(async move { page.refresh().await });
            }
        }
    });
    let interval = window().set_interval_with_callback_and_timeout_and_arguments_0(
        refresh.as_ref().unchecked_ref(),
        15_000,
    )?;
    spawn_local({
        let page = page.clone();
        async move { page.refresh().await }
    });
    Ok(CommunityPage {
        page,
        interval,
        _refresh: refresh,
        _listeners: listeners,
    })
}
