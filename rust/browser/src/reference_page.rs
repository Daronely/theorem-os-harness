use crate::{
    browser::Listener,
    status::{StatusPanel, mount_status_with_locale},
    workbench_presentation::Locale,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, HtmlAnchorElement, Url, Window};

#[wasm_bindgen]
pub struct ReferencePage {
    _listeners: Vec<Listener>,
    _status: Option<StatusPanel>,
}

fn canonical_page(window: &Window) -> Result<Url, JsValue> {
    let url = Url::new(&window.location().href()?)?;
    if let Some(stem) = url.pathname().strip_suffix(".en.html") {
        url.set_pathname(&format!("{stem}.html"));
    }
    Ok(url)
}

fn update_language_link(
    window: &Window,
    link: &HtmlAnchorElement,
    locale: Locale,
) -> Result<(), JsValue> {
    let url = canonical_page(window)?;
    url.search_params().set("lang", locale.other().code());
    link.set_href(&url.href());
    Ok(())
}

fn update_feedback(
    window: &Window,
    document: &Document,
    link: &HtmlAnchorElement,
    locale: Locale,
) -> Result<(), JsValue> {
    let environment = locale.environment(window, document)?;
    link.set_href(&locale.feedback_url(&environment)?);
    Ok(())
}

#[wasm_bindgen]
pub fn mount_reference_page() -> Result<Option<ReferencePage>, JsValue> {
    let window = web_sys::window().ok_or("Missing window")?;
    let document = window.document().ok_or("Missing document")?;
    let url = canonical_page(&window)?;
    let params = url.search_params();
    let locale = Locale::detect(&window, &params);
    let html = document.document_element().ok_or("Missing document root")?;
    if html.get_attribute("lang").as_deref() != Some(locale.html_lang()) {
        params.set("lang", locale.code());
        window.location().replace(&url.href())?;
        return Ok(None);
    }

    let mut listeners = Vec::new();
    if let Some(link) = document.get_element_by_id("locale-switch") {
        let link: HtmlAnchorElement = link.dyn_into()?;
        update_language_link(&window, &link, locale)?;
        let current = window.clone();
        listeners.push(Listener::new(
            window.clone().into(),
            "hashchange",
            move |_| {
                let _ = update_language_link(&current, &link, locale);
            },
        )?);
    }

    locale.localize_site_links(&document)?;
    let feedback = document.query_selector_all("a[data-feedback]")?;
    for index in 0..feedback.length() {
        if let Some(node) = feedback.item(index) {
            let link: HtmlAnchorElement = node.dyn_into()?;
            update_feedback(&window, &document, &link, locale)?;
            let (window, document) = (window.clone(), document.clone());
            listeners.push(Listener::new(link.clone().into(), "click", move |_| {
                let _ = update_feedback(&window, &document, &link, locale);
            })?);
        }
    }

    let status = document
        .get_element_by_id("service-status")
        .map(|host| mount_status_with_locale(window, host, locale))
        .transpose()?;
    Ok(Some(ReferencePage {
        _listeners: listeners,
        _status: status,
    }))
}
