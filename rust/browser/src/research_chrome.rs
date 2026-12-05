use crate::{
    archive_chrome::render_archive_icons,
    browser::Listener,
    workbench_messages::english,
    workbench_presentation::{Locale, localize_document},
};
use js_sys::Reflect;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    Document, Element, HtmlDetailsElement, HtmlElement, KeyboardEvent, Node, UrlSearchParams,
    Window,
};

fn element(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| format!("Missing research navigation element {selector}").into())
}

pub(super) fn insert_research_header(
    document: &Document,
    page: &str,
    title: (&str, &str),
) -> Result<(), JsValue> {
    let root = document
        .get_element_by_id("main")
        .ok_or("Missing research page")?;
    let header = document.create_element("header")?;
    header.set_class_name("topbar simple-topbar");
    header.set_inner_html(
        r#"<a class="brand" href="./" data-research-nav="workbench" aria-label="TheoremOS"><img src="assets/mark.svg" alt="" width="26" height="26"><span>Theorem<span class="brand-os">OS</span></span></a>
<nav class="topbar-primary research-nav" aria-label="当前位置" data-research-label-en="Current location">
  <a class="topbar-control" href="./" data-research-nav="workbench"><i data-lucide="arrow-left"></i><span data-research-en="Workbench">工作台</span></a>
  <span class="navigation-current" data-navigation-current aria-current="page"></span>
</nav>
<details class="navigation-menu" data-navigation-menu>
  <summary data-navigation-toggle aria-controls="research-navigation-panel"><i data-lucide="ellipsis"></i><span data-research-en="Menu">菜单</span></summary>
  <div id="research-navigation-panel" class="navigation-panel" data-navigation-panel>
    <nav class="navigation-links" aria-label="研究空间" data-research-label-en="Research space">
      <a href="workspace.html" data-research-nav="workspace" data-research-en="My research">我的研究</a>
      <a href="theorems.html" data-research-nav="theorems" data-research-en="Theorems">定理</a>
      <a href="people.html" data-research-nav="people" data-research-en="Mathematicians">数学家</a>
      <a href="library.html" data-research-nav="library" data-research-en="Library">数学库</a>
      <a href="workspace.html?tab=help" data-research-nav="help" data-research-en="Help">帮助</a>
    </nav>
    <div class="navigation-actions"><button data-research-locale type="button" class="navigation-item locale-switch" hidden></button></div>
  </div>
</details>"#,
    );
    let current = element(&header, "[data-navigation-current]")?;
    current.set_text_content(Some(title.0));
    current.set_attribute("data-research-en", title.1)?;
    if let Some(active) = header.query_selector(&format!(
        r#"[data-navigation-panel] [data-research-nav="{page}"]"#
    ))? {
        active.remove();
    }
    root.before_with_node_1(&header)?;
    Ok(())
}

pub(super) fn prepare_chrome(
    window: &Window,
    document: &Document,
    search: &UrlSearchParams,
    locale: Locale,
) -> Result<Vec<Listener>, JsValue> {
    document
        .document_element()
        .ok_or("Missing document root")?
        .set_attribute("lang", locale.html_lang())?;
    if locale == Locale::English {
        localize_document(document, english)?;
        let labels = document.query_selector_all("[data-research-en], [data-research-label-en]")?;
        for index in 0..labels.length() {
            let Some(element) = labels
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            else {
                continue;
            };
            if let Some(text) = element.get_attribute("data-research-en") {
                element.set_text_content(Some(&text));
            }
            if let Some(label) = element.get_attribute("data-research-label-en") {
                element.set_attribute("aria-label", &label)?;
            }
        }
    }
    navigation_links(document, search)?;
    render_archive_icons()?;
    let button: HtmlElement = document
        .query_selector("[data-research-locale]")?
        .ok_or("Missing research locale switch")?
        .unchecked_into();
    locale.prepare_switch(&button)?;
    let window = window.clone();
    let mut listeners = navigation(document)?;
    listeners.push(Listener::new(button.into(), "click", move |_| {
        let _ = locale.switch(&window);
    })?);
    Ok(listeners)
}

fn navigation_links(document: &Document, search: &UrlSearchParams) -> Result<(), JsValue> {
    let [chat, run, edit] = workbench_context(search);
    for (name, page) in [
        ("workbench", "./"),
        ("workspace", "workspace.html"),
        ("theorems", "theorems.html"),
        ("people", "people.html"),
        ("library", "library.html"),
        ("help", "workspace.html"),
    ] {
        let params = UrlSearchParams::new()?;
        if name == "workbench" {
            // A chat is the most specific return, followed by an edited problem and a run.
            if let Some((key, value)) = chat
                .as_ref()
                .map(|value| ("chat", value))
                .or_else(|| edit.as_ref().map(|value| ("editProblem", value)))
                .or_else(|| run.as_ref().map(|value| ("run", value)))
            {
                params.set(key, value);
            }
        } else {
            if name == "help" {
                params.set("tab", "help");
            }
            for (key, value) in [
                ("workbenchChat", &chat),
                ("workbenchRun", &run),
                ("workbenchEdit", &edit),
            ] {
                if let Some(value) = value {
                    params.set(key, value);
                }
            }
        }
        let query = String::from(params.to_string());
        let href = if query.is_empty() {
            page.to_owned()
        } else {
            format!("{page}?{query}")
        };
        let links = document.query_selector_all(&format!(r#"[data-research-nav="{name}"]"#))?;
        for index in 0..links.length() {
            if let Some(link) = links
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                link.set_attribute("href", &href)?;
            }
        }
    }
    Ok(())
}

fn navigation(document: &Document) -> Result<Vec<Listener>, JsValue> {
    let menu: HtmlDetailsElement = document
        .query_selector("[data-navigation-menu]")?
        .ok_or("Missing research navigation menu")?
        .unchecked_into();
    let summary: HtmlElement = element(&menu, "summary")?.unchecked_into();
    let pointer_menu = menu.clone();
    let pointer = Listener::new(document.clone().into(), "pointerdown", move |event| {
        let node = event
            .target()
            .and_then(|target| target.dyn_into::<Node>().ok());
        if pointer_menu.open() && !pointer_menu.contains(node.as_ref()) {
            pointer_menu.set_open(false);
        }
    })?;
    let focus_menu = menu.clone();
    let focus = Listener::new(menu.clone().into(), "focusout", move |event| {
        let node = Reflect::get(&event, &"relatedTarget".into())
            .ok()
            .and_then(|value| value.dyn_into::<Node>().ok());
        if !focus_menu.contains(node.as_ref()) {
            focus_menu.set_open(false);
        }
    })?;
    let key_menu = menu.clone();
    let key = Listener::new(menu.clone().into(), "keydown", move |event| {
        let event = event.unchecked_into::<KeyboardEvent>();
        if event.key() == "Escape" && key_menu.open() {
            event.prevent_default();
            event.stop_propagation();
            key_menu.set_open(false);
            let _ = summary.focus();
        }
    })?;
    let click_menu = menu.clone();
    let click = Listener::new(menu.into(), "click", move |event| {
        if event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
            .is_some_and(|target| {
                target
                    .closest("[data-navigation-panel] a, [data-research-locale]")
                    .ok()
                    .flatten()
                    .is_some()
            })
        {
            click_menu.set_open(false);
        }
    })?;
    Ok(vec![pointer, focus, key, click])
}

pub(super) fn workbench_context(search: &UrlSearchParams) -> [Option<String>; 3] {
    let hex_id = |byte: u8| matches!(byte, b'a'..=b'f' | b'0'..=b'9' | b'-');
    let chat = search
        .get("workbenchChat")
        .filter(|value| value.len() == 36 && value.bytes().all(hex_id));
    let run = search
        .get("workbenchRun")
        .filter(|value| (1..=36).contains(&value.len()) && value.bytes().all(hex_id));
    let edit = search.get("workbenchEdit").filter(|value| {
        (1..=128).contains(&value.len())
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    });
    [chat, run, edit]
}
