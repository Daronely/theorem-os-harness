use crate::workbench_presentation::{Locale, localize_document};
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, HtmlAnchorElement, HtmlElement, UrlSearchParams, Window};

const ENGLISH: &str = include_str!("../../../../apps/web/i18n/login.json");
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
        let html = document.document_element().ok_or("Missing document root")?;
        html.set_attribute("lang", self.locale.html_lang())?;
        if self.english.is_some() {
            localize_document(document, |key| self.get(key))?;
        }
        self.locale.localize_site_links(document)?;
        let button: HtmlElement = document
            .get_element_by_id("locale-switch")
            .ok_or("Missing locale switch")?
            .unchecked_into();
        self.locale.prepare_switch(&button)?;
        self.update_feedback(window, document)
    }

    pub(super) fn switch_locale(&self, window: &Window) -> Result<(), JsValue> {
        self.locale.switch(window)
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
