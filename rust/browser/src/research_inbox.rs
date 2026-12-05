use crate::{collaboration_inbox::CollaborationInboxPanel, research_page::Context};
use js_sys::{Date, JSON};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::future_to_promise;
use web_sys::{AbortSignal, Element, RequestInit, UrlSearchParams};

pub(crate) struct NativeInbox {
    _panel: CollaborationInboxPanel,
    _request: Closure<dyn Fn(String, AbortSignal, JsValue) -> js_sys::Promise>,
    _route: Closure<dyn Fn(String, String) -> String>,
    _prose: Closure<dyn Fn(Element, JsValue)>,
    _stamp: Closure<dyn Fn(String) -> String>,
}

impl NativeInbox {
    pub(crate) fn mount(root: &Element, context: &Context, heading: bool) -> Result<Self, JsValue> {
        let host = root
            .owner_document()
            .ok_or("Missing people document")?
            .create_element("section")?;
        host.set_class_name("collaboration-inbox");
        host.set_id("collaboration-inbox");
        host.set_attribute("data-collaboration-inbox", "")?;
        host.set_attribute("aria-label", context.text("个人处理中心", "Personal inbox"))?;
        root.append_child(&host)?;
        let context = context.clone();
        let requests = context.clone();
        let request = Closure::new(move |path: String, signal: AbortSignal, body: JsValue| {
            let context = requests.clone();
            future_to_promise(async move {
                let options = RequestInit::new();
                options.set_signal(Some(&signal));
                if let Some(body) = body.as_string() {
                    options.set_method("POST");
                    options.set_body_opt_str(Some(&body));
                }
                context
                    .transport
                    .request(path, options.unchecked_into())
                    .await
                    .map_err(|cause| JsValue::from(context.error(&cause)))
            })
        });
        let routing = context.clone();
        let route = Closure::new(move |href: String, filter: String| {
            let result = || {
                let location = routing.window.location();
                let params = UrlSearchParams::new_with_str(&location.search()?)?;
                params.set("inbox", &filter);
                let source = format!(
                    "{}?{}#collaboration-inbox",
                    location.pathname()?,
                    params.to_string()
                );
                let href = routing.context_href(&href);
                if location.pathname()? == "/people.html" {
                    with_people_return(&href, &source)
                } else {
                    Ok(href)
                }
            };
            result().unwrap_or(href)
        });
        let renderer = context.prose.clone();
        let prose = Closure::new(move |slot: Element, source: JsValue| {
            if let Some(source) = source.as_string() {
                report(renderer.render_route(&slot, &source, true));
            } else {
                slot.set_text_content(None);
            }
        });
        let english = context.english;
        let stamp = Closure::new(move |value: String| stamp(english, &value));
        let panel = CollaborationInboxPanel::new(
            host,
            english,
            context.own_id.clone(),
            heading,
            !heading,
            request.as_ref().unchecked_ref::<js_sys::Function>().clone(),
            route.as_ref().unchecked_ref::<js_sys::Function>().clone(),
            prose.as_ref().unchecked_ref::<js_sys::Function>().clone(),
            stamp.as_ref().unchecked_ref::<js_sys::Function>().clone(),
        )?;
        if !heading {
            let slot = panel.empty_slot()?;
            slot.set_inner_html(&format!(
                r#"<p class="research-empty">{} · <a class="text-button" href="workspace.html?tab=search&amp;lang={}">{}</a></p>"#,
                context.text("暂无待办", "No to-dos yet"),
                context.text("zh", "en"),
                context.text("查找已有研究", "Find existing research"),
            ));
        }
        Ok(Self {
            _panel: panel,
            _request: request,
            _route: route,
            _prose: prose,
            _stamp: stamp,
        })
    }
}

pub(crate) fn stamp(english: bool, value: &str) -> String {
    let date = Date::new(&value.into());
    let options = JSON::parse(r#"{"dateStyle":"medium","timeStyle":"short"}"#).unwrap();
    date.to_locale_string(if english { "en-US" } else { "zh-CN" }, &options)
        .into()
}

pub(crate) fn with_people_return(href: &str, source: &str) -> Result<String, JsValue> {
    if source.split(['?', '#']).next() != Some("/people.html")
        || source.chars().any(|c| c.is_control() || c == '\\')
    {
        return Ok(href.into());
    }
    let (address, hash) = href
        .split_once('#')
        .map_or((href, ""), |(address, _)| (address, &href[address.len()..]));
    let (path, query) = address.split_once('?').unwrap_or((address, ""));
    let params = UrlSearchParams::new_with_str(query)?;
    params.set("peopleReturn", source);
    Ok(format!("{path}?{}{hash}", params.to_string()))
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        web_sys::console::error_1(&error);
    }
}
