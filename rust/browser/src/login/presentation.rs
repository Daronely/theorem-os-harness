use crate::workbench_presentation::Locale;
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, HtmlAnchorElement, HtmlElement, Url, UrlSearchParams, Window};

const ENGLISH: &str = include_str!("../../../../apps/web/i18n/login.json");
const ATTRIBUTES: [&str; 7] = [
    "aria-label",
    "title",
    "placeholder",
    "alt",
    "content",
    "aria-description",
    "data-label",
];

pub(super) struct Presentation {
    locale: Locale,
    english: Option<HashMap<String, String>>,
}

impl Presentation {
    pub(super) fn new(window: &Window, document: &Document, search: &str) -> Result<Self, JsValue> {
        let locale = Locale::detect(window, &UrlSearchParams::new_with_str(search)?);
        let presentation = Self {
            locale,
            english: (locale == Locale::English)
                .then(|| serde_json::from_str(ENGLISH).expect("login dictionary")),
        };
        presentation.prepare_document(window, document)?;
        Ok(presentation)
    }

    pub(super) fn text(&self, key: &str, args: &[&str]) -> String {
        let text = if self.english.is_some()
            && key == "验证码已发送至 {0}，{1} 分钟内有效。"
            && args.get(1) == Some(&"1")
        {
            "Code sent to {0}. It is valid for {1} minute."
        } else {
            self.get(key).unwrap_or(key)
        };
        // Read each argument from the template. Text supplied by the user is never a template.
        let mut rest = text;
        let mut formatted = String::new();
        while let Some((prefix, suffix)) = rest.split_once('{') {
            formatted.push_str(prefix);
            if let Some((slot, tail)) = suffix.split_once('}')
                && let Ok(index) = slot.parse::<usize>()
                && let Some(value) = args.get(index)
            {
                formatted.push_str(value);
                rest = tail;
            } else {
                formatted.push('{');
                rest = suffix;
            }
        }
        formatted.push_str(rest);
        formatted
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.english.as_ref()?.get(key).map(String::as_str)
    }

    pub(super) fn error(&self, reason: &str) -> String {
        if let Some(text) = self.get(reason) {
            text.to_owned()
        } else if let Some((key, detail)) = reason.rsplit_once(" · ")
            && !detail.contains('·')
            && let Some(text) = self.get(key)
        {
            format!("{text} · {detail}")
        } else {
            reason.to_owned()
        }
    }

    fn prepare_document(&self, window: &Window, document: &Document) -> Result<(), JsValue> {
        let english = self.english.is_some();
        let html = document.document_element().ok_or("Missing document root")?;
        html.set_attribute("lang", self.locale.html_lang())?;
        if english {
            let walker = document.create_tree_walker_with_what_to_show(document, 4)?;
            while let Some(node) = walker.next_node()? {
                let value = node.node_value().unwrap_or_default();
                let key = value.split_whitespace().collect::<Vec<_>>().join(" ");
                if let Some(text) = self.get(&key) {
                    let leading = value.len() - value.trim_start().len();
                    node.set_node_value(Some(&format!(
                        "{}{}{}",
                        &value[..leading],
                        text,
                        &value[value.trim_end().len()..]
                    )));
                }
            }
            let nodes = document.query_selector_all(
                "[aria-label],[title],[placeholder],[alt],[content],[aria-description],[data-label]",
            )?;
            for index in 0..nodes.length() {
                if let Some(node) = nodes.item(index) {
                    let element: web_sys::Element = node.unchecked_into();
                    for attribute in ATTRIBUTES {
                        if let Some(value) = element.get_attribute(attribute)
                            && let Some(text) = self.get(&value)
                        {
                            element.set_attribute(attribute, text)?;
                        }
                    }
                }
            }
        }
        self.locale.localize_site_links(document)?;
        let button: HtmlElement = document
            .get_element_by_id("locale-switch")
            .ok_or("Missing locale switch")?
            .unchecked_into();
        let (label, lang, title) = if english {
            ("中文", "zh-CN", "Switch the interface to Chinese")
        } else {
            ("English", "en", "将界面切换为英文")
        };
        button.set_text_content(Some(label));
        button.set_lang(lang);
        button.set_title(title);
        button.set_attribute("translate", "no")?;
        button.set_hidden(false);
        self.update_feedback(window, document)
    }

    pub(super) fn switch_locale(&self, window: &Window) -> Result<(), JsValue> {
        let next = self.locale.other();
        let saved = next.store(window);
        let location = window.location();
        let url = Url::new(&location.href()?)?;
        let params = url.search_params();
        if params.has("lang") || !saved {
            params.set("lang", next.code());
            window
                .history()?
                .replace_state_with_url(&JsValue::NULL, "", Some(&url.href()))?;
        }
        location.reload()
    }

    pub(super) fn update_feedback(
        &self,
        window: &Window,
        document: &Document,
    ) -> Result<(), JsValue> {
        let link: HtmlAnchorElement = document
            .get_element_by_id("login-feedback")
            .ok_or("Missing feedback link")?
            .unchecked_into();
        let environment = self.locale.environment(window, document)?;
        link.set_href(&self.locale.feedback_url(&environment)?);
        Ok(())
    }
}
