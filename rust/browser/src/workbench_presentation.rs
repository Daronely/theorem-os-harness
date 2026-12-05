use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlAnchorElement, HtmlElement, Url, UrlSearchParams, Window};

pub(crate) fn localize_document<'a>(
    document: &Document,
    translate: impl Fn(&str) -> Option<&'a str>,
) -> Result<(), JsValue> {
    const ATTRIBUTES: [&str; 7] = [
        "aria-label",
        "title",
        "placeholder",
        "alt",
        "content",
        "aria-description",
        "data-label",
    ];
    let walker = document.create_tree_walker_with_what_to_show(document, 4)?;
    while let Some(node) = walker.next_node()? {
        let value = node.node_value().unwrap_or_default();
        let key = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(text) = translate(&key) {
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
            let element: Element = node.unchecked_into();
            for attribute in ATTRIBUTES {
                if let Some(value) = element.get_attribute(attribute)
                    && let Some(text) = translate(&value)
                {
                    element.set_attribute(attribute, text)?;
                }
            }
        }
    }
    Ok(())
}

const LOCALE_KEY: &str = "theorem-os.web-locale.v1";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Locale {
    Chinese,
    English,
}

impl Locale {
    fn from_code(value: &str) -> Option<Self> {
        match value {
            "zh" => Some(Self::Chinese),
            "en" => Some(Self::English),
            _ => None,
        }
    }

    pub(crate) fn detect(window: &Window, params: &UrlSearchParams) -> Self {
        if let Some(locale) = params.get("lang").as_deref().and_then(Self::from_code) {
            locale.store(window);
            return locale;
        }
        if let Some(locale) = window
            .local_storage()
            .ok()
            .flatten()
            .and_then(|storage| storage.get_item(LOCALE_KEY).ok().flatten())
            .as_deref()
            .and_then(Self::from_code)
        {
            return locale;
        }
        let navigator = window.navigator();
        if navigator
            .languages()
            .get(0)
            .as_string()
            .or_else(|| navigator.language())
            .is_some_and(|language| language.to_ascii_lowercase().starts_with("zh"))
        {
            Self::Chinese
        } else {
            Self::English
        }
    }

    pub(crate) fn store(self, window: &Window) -> bool {
        window
            .local_storage()
            .ok()
            .flatten()
            .is_some_and(|storage| storage.set_item(LOCALE_KEY, self.code()).is_ok())
    }

    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Chinese => "zh",
            Self::English => "en",
        }
    }

    pub(crate) fn html_lang(self) -> &'static str {
        match self {
            Self::Chinese => "zh-CN",
            Self::English => "en-US",
        }
    }

    pub(crate) fn other(self) -> Self {
        match self {
            Self::Chinese => Self::English,
            Self::English => Self::Chinese,
        }
    }

    pub(crate) fn prepare_switch(self, button: &HtmlElement) -> Result<(), JsValue> {
        let (label, lang, title) = if self == Self::English {
            ("中文", "zh-CN", "Switch the interface to Chinese")
        } else {
            ("English", "en", "将界面切换为英文")
        };
        button.set_text_content(Some(label));
        button.set_lang(lang);
        button.set_title(title);
        button.set_attribute("translate", "no")?;
        button.set_hidden(false);
        Ok(())
    }

    pub(crate) fn switch(self, window: &Window) -> Result<(), JsValue> {
        let next = self.other();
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

    fn site(self, page: &str) -> String {
        let prefix = if self == Self::English { "en/" } else { "" };
        format!("https://theoremos.top/{prefix}{page}")
    }

    pub(crate) fn localize_site_links(self, document: &Document) -> Result<(), JsValue> {
        let links = document.query_selector_all("a[data-site]")?;
        for index in 0..links.length() {
            if let Some(node) = links.item(index) {
                let link: HtmlAnchorElement = node.unchecked_into();
                let page = link.get_attribute("data-site").unwrap_or_default();
                link.set_href(&self.site(&page));
            }
        }
        Ok(())
    }

    pub(crate) fn environment(
        self,
        window: &Window,
        document: &Document,
    ) -> Result<String, JsValue> {
        let agent = window.navigator().user_agent().unwrap_or_default();
        let system = [
            ("iPhone", "iOS"),
            ("iPad", "iOS"),
            ("Android", "Android"),
            ("Mac OS X", "macOS"),
            ("Windows", "Windows"),
            ("Linux", "Linux"),
        ]
        .into_iter()
        .find_map(|(needle, name)| agent.contains(needle).then_some(name))
        .unwrap_or("Other");
        let browser = [
            ("Edg/", "Edge"),
            ("Firefox/", "Firefox"),
            ("Chrome/", "Chrome"),
            ("Version/", "Safari"),
        ]
        .into_iter()
        .find_map(|(needle, name)| {
            let (_, rest) = agent.split_once(needle)?;
            let version = rest.split(|ch: char| !ch.is_ascii_digit()).next()?;
            if version.is_empty() || (name == "Safari" && !rest.contains("Safari/")) {
                None
            } else {
                Some(format!("{name} {version}"))
            }
        })
        .unwrap_or_else(|| "Browser".to_owned());
        let width = window.inner_width()?.as_f64().unwrap_or_default();
        let height = window.inner_height()?.as_f64().unwrap_or_default();
        let mut summary = format!(
            "TheoremOS workbench · {system} · {browser} · {width}×{height} · {}",
            self.code()
        );
        if let Some(build) = document
            .query_selector("meta[name='theoremos-build']")?
            .and_then(|node| node.get_attribute("content"))
            .filter(|value| {
                value.len() == 64
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        {
            summary.push_str(" · web ");
            summary.push_str(&build[..12]);
        }
        Ok(summary)
    }

    pub(crate) fn feedback_url(self, environment: &str) -> Result<String, JsValue> {
        let url = Url::new(&self.site("feedback.html"))?;
        let params = url.search_params();
        params.set("area", "workbench");
        params.set("kind", "bug");
        params.set("environment", environment);
        Ok(url.href())
    }
}
