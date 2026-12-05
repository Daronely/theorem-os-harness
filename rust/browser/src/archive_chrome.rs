use crate::browser::Listener;
use serde::Deserialize;
use std::{cell::RefCell, collections::BTreeMap, sync::LazyLock};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, FocusOptions, HtmlElement, KeyboardEvent, Node, Window};

#[derive(Deserialize)]
struct IconCatalog {
    icons: BTreeMap<String, String>,
}

static ICONS: LazyLock<IconCatalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../assets/lucide.json"))
        .expect("Checked Lucide icon data")
});

const THEME_KEY: &str = "theorem-os.web-theme.v1";

thread_local! {
    static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
}

fn document() -> Result<(Window, Document), JsValue> {
    let window = web_sys::window().ok_or("Missing archive window")?;
    let document = window.document().ok_or("Missing archive document")?;
    Ok((window, document))
}

#[wasm_bindgen]
pub fn render_archive_icons() -> Result<(), JsValue> {
    let (_, document) = document()?;
    let placeholders = document.query_selector_all("i[data-lucide]")?;
    for index in 0..placeholders.length() {
        let Some(placeholder) = placeholders
            .item(index)
            .and_then(|node| node.dyn_into::<Element>().ok())
        else {
            continue;
        };
        let Some(name) = placeholder.get_attribute("data-lucide") else {
            continue;
        };
        let Some(svg) = lucide_icon(&document, &name)? else {
            continue;
        };
        for key in placeholder
            .get_attribute_names()
            .iter()
            .filter_map(|key| key.as_string())
        {
            if let Some(value) = placeholder.get_attribute(&key) {
                svg.set_attribute(&key, &value)?;
            }
        }
        svg.class_list()
            .add_2("lucide", &format!("lucide-{name}"))?;
        placeholder.replace_with_with_node_1(&svg)?;
    }
    Ok(())
}

pub(crate) fn lucide_icon(document: &Document, name: &str) -> Result<Option<Element>, JsValue> {
    let Some(paths) = ICONS.icons.get(name) else {
        return Ok(None);
    };
    let svg = document.create_element_ns(Some("http://www.w3.org/2000/svg"), "svg")?;
    for (key, value) in [
        ("class", "lucide"),
        ("width", "24"),
        ("height", "24"),
        ("viewBox", "0 0 24 24"),
        ("fill", "none"),
        ("stroke", "currentColor"),
        ("stroke-width", "2"),
        ("stroke-linecap", "round"),
        ("stroke-linejoin", "round"),
        ("aria-hidden", "true"),
    ] {
        svg.set_attribute(key, value)?;
    }
    svg.set_inner_html(paths);
    Ok(Some(svg))
}

#[cfg(any(feature = "public-site", feature = "workbench"))]
#[wasm_bindgen]
pub fn mount_archive_chrome() -> Result<(), JsValue> {
    crate::mount_language_links()?;
    let (window, document) = document()?;
    let Some(menu) = document.query_selector(".classics-more")? else {
        return Ok(());
    };
    let outside_click = Listener::new(document.clone().into(), "click", {
        let menu = menu.clone();
        move |event| {
            let target = event
                .target()
                .and_then(|target| target.dyn_into::<Node>().ok());
            if menu.has_attribute("open") && !menu.contains(target.as_ref()) {
                let _ = menu.remove_attribute("open");
            }
        }
    })?;
    let dismiss = Listener::new(document.clone().into(), "keydown", move |event| {
        if event.unchecked_ref::<KeyboardEvent>().key() != "Escape" || !menu.has_attribute("open") {
            return;
        }
        event.prevent_default();
        let _ = menu.remove_attribute("open");
        if let Ok(Some(summary)) = menu.query_selector("summary") {
            let summary: HtmlElement = summary.unchecked_into();
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            let _ = summary.focus_with_options(&options);
        }
    })?;
    let mut listeners = vec![outside_click, dismiss];
    if let Some(toggle) = document.query_selector("[data-theme-toggle]")? {
        let root = document.document_element().ok_or("Missing archive root")?;
        toggle.set_attribute("aria-pressed", if dark(&root) { "true" } else { "false" })?;
        let color = document.query_selector(r#"meta[name="theme-color"]"#)?;
        listeners.push(Listener::new(toggle.clone().into(), "click", move |_| {
            let theme = if dark(&root) { "light" } else { "dark" };
            let _ = root.set_attribute("data-theme", theme);
            let _ = root.set_attribute("data-theme-preference", theme);
            let _ = toggle.set_attribute(
                "aria-pressed",
                if theme == "dark" { "true" } else { "false" },
            );
            if let Ok(Some(storage)) = window.local_storage() {
                let _ = storage.set_item(THEME_KEY, theme);
            }
            if let Some(color) = &color {
                let _ = color.set_attribute(
                    "content",
                    if theme == "dark" {
                        "#1b1a18"
                    } else {
                        "#f5f4ee"
                    },
                );
            }
        })?);
    }
    LISTENERS.set(listeners);
    Ok(())
}

fn dark(root: &Element) -> bool {
    root.get_attribute("data-theme").as_deref() == Some("dark")
}
