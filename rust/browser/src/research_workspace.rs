use crate::{
    browser::Listener,
    library_trial_history::LibraryTrialHistoryPanel,
    markup_text::escape_html as escape,
    research_inbox::{NativeInbox, stamp},
    research_page::{Context, Mounted, ResearchPage, element, mount_page},
    status::mount_status,
};
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlDetailsElement, HtmlElement, MouseEvent, Url};

mod adapters;
mod asset_updates;
mod collections;
mod drafts;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Inbox,
    Search,
    Usage,
    Brief,
    Collections,
    Drafts,
    Trials,
    Help,
}

impl Tab {
    const ALL: [Self; 8] = [
        Self::Inbox,
        Self::Search,
        Self::Usage,
        Self::Brief,
        Self::Collections,
        Self::Drafts,
        Self::Trials,
        Self::Help,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Search => "search",
            Self::Usage => "usage",
            Self::Brief => "brief",
            Self::Collections => "collections",
            Self::Drafts => "drafts",
            Self::Trials => "trials",
            Self::Help => "help",
        }
    }

    fn label(self, context: &Context) -> &str {
        match self {
            Self::Inbox => context.text("我的待办", "My inbox"),
            Self::Search => context.text("全局搜索", "Search"),
            Self::Usage => context.text("用量账本", "Usage"),
            Self::Brief => context.text("研究简报", "Research briefs"),
            Self::Collections => context.text("专题资料夹", "Collections"),
            Self::Drafts => context.text("账号草稿", "Account drafts"),
            Self::Trials => context.text("数学库试用", "Library trials"),
            Self::Help => context.text("帮助与版本", "Help and version"),
        }
    }

    fn primary(self) -> bool {
        matches!(
            self,
            Self::Inbox | Self::Search | Self::Brief | Self::Collections
        )
    }

    fn find(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.name() == value)
    }

    fn from_location(context: &Context) -> Self {
        context
            .search()
            .get("tab")
            .as_deref()
            .and_then(Self::find)
            .unwrap_or(Self::Inbox)
    }
}

struct Workspace {
    root: Element,
    context: Context,
    tab: Cell<Option<Tab>>,
    panel: RefCell<Option<Mounted>>,
}

impl Workspace {
    fn render(self: &Rc<Self>, tab: Tab) -> Result<(), JsValue> {
        if self.tab.get() == Some(tab) {
            return Ok(());
        }
        self.panel.take();
        self.tab.set(Some(tab));
        let nav = element(&self.root, ".workspace-tabs")?;
        let more = element(&self.root, "[data-workspace-more]")?;
        let mut visible = String::new();
        let mut rest = String::new();
        for candidate in Tab::ALL {
            let current = candidate == tab;
            let path = format!("workspace.html?tab={}", candidate.name());
            let href = self.context.context_href(&path);
            let output = if candidate.primary() || current {
                &mut visible
            } else {
                &mut rest
            };
            write!(
                output,
                r#"<a href="{}" data-workspace-tab="{}"{}>{}</a>"#,
                escape(&href),
                candidate.name(),
                if current {
                    r#" aria-current="page""#
                } else {
                    ""
                },
                candidate.label(&self.context)
            )
            .unwrap();
        }
        nav.set_inner_html(&visible);
        more.set_inner_html(&rest);
        if let Some(active) = nav.query_selector("[aria-current='page']")? {
            let bounds = nav.get_bounding_client_rect();
            let active = active.get_bounding_client_rect();
            let delta = if active.left() < bounds.left() {
                active.left() - bounds.left()
            } else if active.right() > bounds.right() {
                active.right() - bounds.right()
            } else {
                0.0
            };
            nav.set_scroll_left(nav.scroll_left() + delta as i32);
        }
        let host = element(&self.root, "[data-workspace-content]")?;
        host.set_text_content(None);
        host.set_class_name(if self.context.authenticated && tab != Tab::Help {
            "workspace-content"
        } else {
            ""
        });
        match self.mount_panel(&host, tab) {
            Ok(panel) => {
                self.panel.replace(Some(panel));
            }
            Err(error) => {
                let alert = self.context.document.create_element("p")?;
                alert.set_class_name("research-error");
                alert.set_attribute("role", "alert")?;
                alert.set_text_content(Some(&self.context.error(&error)));
                host.append_child(&alert)?;
                return Ok(());
            }
        }
        if self.context.window.location().hash()?.as_str() == "#asset-updates"
            && let Some(updates) = self.context.document.get_element_by_id("asset-updates")
        {
            let callback = Closure::once_into_js(move || updates.scroll_into_view());
            self.context
                .window
                .request_animation_frame(callback.unchecked_ref())?;
        }
        Ok(())
    }

    fn mount_panel(&self, host: &Element, tab: Tab) -> Result<Mounted, JsValue> {
        let context = &self.context;
        if tab == Tab::Help {
            return Ok(Mounted::new(mount_status(host.clone())?));
        }
        if !context.authenticated {
            let location = context.window.location();
            let search = context.search();
            search.set("lang", context.text("zh", "en"));
            search.set("tab", tab.name());
            let login = context.sign_in_href(&format!(
                "/workspace.html?{}{}",
                String::from(search.to_string()),
                location.hash()?
            ));
            host.set_inner_html(&format!(
                r#"<section class="research-panel"><div class="research-section-head"><div><h2>{}</h2></div></div>
                <p>{}</p><div class="research-actions"><a class="button button-primary" href="{}">{}</a>
                <a href="practice.html?lang={}">{}</a></div></section>"#,
                context.text("登录后继续你的研究", "Sign in to continue your research"),
                context.text("待办、搜索、用量和资料夹保存在你的账号中。", "Your inbox, search, usage and collections belong to your account."),
                escape(&login),
                context.text("登录", "Sign in"),
                context.text("zh", "en"),
                context.text("先体验一次完整参与流程", "Try the participation flow first"),
            ));
            return Ok(Mounted::new(()));
        }
        match tab {
            Tab::Inbox => {
                let inbox = NativeInbox::mount(host, context, false)?;
                let updates = context.document.create_element("div")?;
                host.append_child(&updates)?;
                let updates = asset_updates::mount(&updates, context.clone())?;
                Ok(Mounted::new((inbox, updates)))
            }
            Tab::Search => adapters::search(host, context),
            Tab::Usage => adapters::usage(host, context),
            Tab::Brief => adapters::records(host, context, String::new()),
            Tab::Collections => collections::mount(host, context.clone()),
            Tab::Drafts => drafts::mount(host, context.clone()),
            Tab::Trials => {
                let english = context.english;
                let date = Closure::<dyn Fn(String) -> String>::new(move |value: String| {
                    stamp(english, &value)
                });
                let panel = LibraryTrialHistoryPanel::new(
                    host.clone(),
                    english,
                    &context.transport,
                    None,
                    None,
                    adapters::callback(&date),
                )?;
                Ok(Mounted::new((panel, date)))
            }
            Tab::Help => unreachable!(),
        }
    }

    fn choose(self: &Rc<Self>, tab: Tab, link: &Element) -> Result<(), JsValue> {
        let url = Url::new(&self.context.window.location().href()?)?;
        url.search_params().set("tab", tab.name());
        url.set_hash("");
        self.context.window.history()?.push_state_with_url(
            &JsValue::NULL,
            "",
            Some(&url.href()),
        )?;
        if let Some(details) = link
            .closest("details")?
            .and_then(|node| node.dyn_into::<HtmlDetailsElement>().ok())
        {
            details.set_open(false);
        }
        self.render(tab)
    }
}

fn mount_view(content: &Element, context: Context) -> Result<Mounted, JsValue> {
    content.set_inner_html(&format!(
        r#"<div class="workspace-page" data-workspace-page>
        <header class="workspace-heading"><div><p class="research-eyebrow">TheoremOS / Research</p>
        <h1>{}</h1><p>{}</p></div><div class="research-actions"><a class="button" href="practice.html?lang={}">{}</a>
        <a class="button button-primary" href="./">{}</a></div></header>
        <div class="workspace-tabbar"><nav class="workspace-tabs" aria-label="{}"></nav>
        <details class="workspace-tabs-more"><summary>{}</summary><div data-workspace-more></div></details></div>
        <div data-workspace-content style="display: contents"></div></div>"#,
        context.text("我的研究", "My research"),
        context.text("接着处理待办，找回线索，整理研究结果。", "Pick up a task, find a lead, or bring your research together."),
        context.text("zh", "en"),
        context.text("参与演练", "Try the practice"),
        context.text("开始研究", "Start research"),
        context.text("个人研究工具", "Personal research tools"),
        context.text("更多页面", "More pages"),
    ));
    let root = element(content, "[data-workspace-page]")?;
    if context.authenticated {
        element(&root, "[data-workspace-content]")?.remove_attribute("style")?;
    }
    let workspace = Rc::new(Workspace {
        root: root.clone(),
        context,
        tab: Cell::default(),
        panel: RefCell::default(),
    });
    let current = workspace.clone();
    let click = Listener::new(root.into(), "click", move |event| {
        let Ok(event) = event.dyn_into::<MouseEvent>() else {
            return;
        };
        if event.button() != 0
            || event.ctrl_key()
            || event.meta_key()
            || event.shift_key()
            || event.alt_key()
        {
            return;
        }
        if let Some(link) = event
            .target()
            .and_then(|node| node.dyn_into::<Element>().ok())
            .and_then(|node| node.closest("[data-workspace-tab]").ok().flatten())
            && let Some(tab) = link
                .get_attribute("data-workspace-tab")
                .as_deref()
                .and_then(Tab::find)
        {
            event.prevent_default();
            if let Err(error) = current.choose(tab, &link) {
                web_sys::console::error_1(&error);
            }
            if let Ok(Some(active)) = current
                .root
                .query_selector(".workspace-tabs [aria-current='page']")
                && let Ok(link) = active.dyn_into::<HtmlElement>()
            {
                let _ = link.focus();
            }
        }
    })?;
    let current = workspace.clone();
    let pop = Listener::new(
        workspace.context.window.clone().into(),
        "popstate",
        move |_| {
            if let Err(error) = current.render(Tab::from_location(&current.context)) {
                web_sys::console::error_1(&error);
            }
        },
    )?;
    workspace.render(Tab::from_location(&workspace.context))?;
    Ok(Mounted::new((workspace, click, pop)))
}

#[wasm_bindgen]
pub fn mount_research_workspace() -> Result<ResearchPage, JsValue> {
    mount_page(("我的研究", "My research"), mount_view)
}
