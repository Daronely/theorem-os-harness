use super::fonts::{Sheet, Usage, plan};
use crate::{archive_export::download_archive_text, markup_text::text};
use base64::{Engine, engine::general_purpose::STANDARD};
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use std::collections::{HashMap, hash_map::Entry};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::{Document, Element, HtmlDetailsElement, HtmlElement, Response, Url, Window};

const STYLESHEETS: [&str; 3] = ["app.css", "research.css", "assets/katex/katex.min.css"];

pub(super) struct Export {
    document: Document,
    window: Window,
    copy: HtmlElement,
    width: f64,
    source: String,
    title: String,
    run_id: String,
    english: bool,
}

impl Export {
    // Capture the clicked report before any pending formula, stylesheet or font read.
    pub(super) fn capture(
        article: &Element,
        window: &Window,
        title: &str,
        run_id: &str,
        english: bool,
    ) -> Result<Self, JsValue> {
        let document = article
            .owner_document()
            .ok_or("Missing research document")?;
        let copy = article
            .clone_node_with_deep(true)?
            .dyn_into::<HtmlElement>()?;
        let width = article.get_bounding_client_rect().width();
        let source = window.location().href()?;
        for node in elements(
            &copy,
            "[data-brief-controls],details.research-bookmark-control,.research-error",
        )? {
            node.remove();
        }
        for node in elements(&copy, "details")? {
            node.unchecked_ref::<HtmlDetailsElement>().set_open(true);
        }
        for node in elements(&copy, "a[href]")? {
            if let Some(href) = node
                .get_attribute("href")
                .filter(|href| !href.starts_with('#'))
            {
                node.set_attribute("href", &Url::new_with_base(&href, &source)?.href())?;
            }
        }
        Ok(Self {
            document,
            window: window.clone(),
            copy,
            width,
            source,
            title: title.into(),
            run_id: run_id.into(),
            english,
        })
    }

    pub(super) async fn download(self, load_math: Function) -> Result<(), JsValue> {
        let math = load_math.call0(&JsValue::UNDEFINED)?;
        let math = JsFuture::from(Promise::resolve(&math)).await?;
        self.render_math(&math)?;
        let sheets = self.read_sheets().await?;
        let plan = plan(&sheets, &self.font_usage()?, |source, base| {
            Url::new_with_base(source, base).ok().map(|url| url.href())
        })
        .map_err(|error| JsValue::from_str(&error))?;
        let reads = plan
            .urls()
            .iter()
            .map(|url| {
                let (url, window, english) = (url.clone(), self.window.clone(), self.english);
                future_to_promise(async move {
                    let message = text(
                        english,
                        "导出字体未能读取，请重试。",
                        "Export fonts could not be loaded. Please retry.",
                    );
                    let response = fetch(&window, &url, message).await?;
                    let buffer = JsFuture::from(response.array_buffer()?).await?;
                    let encoded = STANDARD.encode(Uint8Array::new(&buffer).to_vec());
                    Ok(format!("data:font/woff2;base64,{encoded}").into())
                })
            })
            .collect::<Array>();
        let data = JsFuture::from(Promise::all(&reads))
            .await?
            .unchecked_into::<Array>()
            .iter()
            .map(|value| value.as_string().unwrap_or_default())
            .collect::<Vec<_>>();
        self.save_html(&plan.embed(&data))
    }

    async fn read_sheets(&self) -> Result<Vec<Sheet>, JsValue> {
        let urls = STYLESHEETS
            .iter()
            .map(|path| Url::new_with_base(path, &self.source).map(|url| url.href()))
            .collect::<Result<Vec<_>, _>>()?;
        let reads = urls
            .iter()
            .map(|url| {
                let (url, window, english) = (url.clone(), self.window.clone(), self.english);
                future_to_promise(async move {
                    let message = text(
                        english,
                        "导出样式未能读取，请重试。",
                        "Export styles could not be loaded. Please retry.",
                    );
                    let response = fetch(&window, &url, message).await?;
                    JsFuture::from(response.text()?).await
                })
            })
            .collect::<Array>();
        let values = JsFuture::from(Promise::all(&reads))
            .await?
            .unchecked_into::<Array>();
        Ok(urls
            .into_iter()
            .zip(values.iter())
            .map(|(url, css)| Sheet {
                url,
                css: css.as_string().unwrap_or_default(),
            })
            .collect())
    }

    fn render_math(&self, math: &JsValue) -> Result<(), JsValue> {
        let render = Reflect::get(math, &"render".into())?.dyn_into::<Function>()?;
        let options = Object::new();
        for (key, value) in [
            ("throwOnError", true.into()),
            ("trust", false.into()),
            ("strict", "ignore".into()),
            ("maxSize", 20.into()),
            ("maxExpand", 1000.into()),
            ("output", "htmlAndMathml".into()),
        ] {
            Reflect::set(&options, &key.into(), &value)?;
        }
        for node in elements(&self.copy, r#".math:not([data-math-state="ready"])"#)? {
            let formula = node.get_attribute("title").unwrap_or_default();
            let fallback = node.text_content().unwrap_or_default();
            let suffix = fallback.strip_prefix(&formula).unwrap_or_default();
            Reflect::set(
                &options,
                &"displayMode".into(),
                &node.class_list().contains("math-display").into(),
            )?;
            match render.call3(math, &formula.into(), &node, &options) {
                Ok(_) => {
                    if !suffix.is_empty() {
                        let bases = elements(&node, ".katex-html > .katex-base")?;
                        bases
                            .last()
                            .unwrap_or(&node)
                            .append_child(&self.document.create_text_node(suffix))?;
                    }
                    node.class_list().remove_1("math-source")?;
                    node.set_attribute("data-math-state", "ready")?;
                }
                Err(_) => {
                    node.set_text_content(Some(&fallback));
                    node.set_attribute("data-math-state", "source")?;
                }
            }
        }
        Ok(())
    }

    fn font_usage(&self) -> Result<Vec<Usage>, JsValue> {
        let preview = self
            .document
            .create_element("div")?
            .dyn_into::<HtmlElement>()?;
        preview.set_class_name("research-page");
        preview.set_attribute("aria-hidden", "true")?;
        let style = preview.style();
        for (key, value) in [
            ("position", "fixed"),
            ("left", "-10000px"),
            ("top", "0"),
            ("width", &format!("{}px", self.width)),
            ("pointer-events", "none"),
        ] {
            style.set_property(key, value)?;
        }
        preview.append_child(&self.copy)?;
        self.document
            .body()
            .ok_or("Missing research page body")?
            .append_child(&preview)?;
        let usage = collect_usage(&self.document, &self.window, &self.copy);
        preview.remove();
        usage
    }

    fn save_html(&self, sheets: &[String]) -> Result<(), JsValue> {
        let offline = self
            .document
            .implementation()?
            .create_html_document_with_title(&self.title)?;
        let html = offline
            .document_element()
            .ok_or("Missing offline document")?;
        html.set_attribute("lang", text(self.english, "zh-CN", "en"))?;
        let head = offline.head().ok_or("Missing offline document head")?;
        let charset = offline.create_element("meta")?;
        charset.set_attribute("charset", "utf-8")?;
        head.insert_before(&charset, head.first_child().as_ref())?;
        let viewport = offline.create_element("meta")?;
        viewport.set_attribute("name", "viewport")?;
        viewport.set_attribute("content", "width=device-width, initial-scale=1")?;
        head.append_child(&viewport)?;
        let style = offline.create_element("style")?;
        style.set_text_content(Some(&format!(
            "{}\nbody{{display:block;margin:0;padding:40px;background:#fff;color:#222}}.workspace-brief{{max-width:920px;margin:auto}}.topbar{{display:none}}@media(max-width:700px){{body{{padding:16px}}}}@media print{{body{{padding:0}}}}",
            sheets.join("\n"),
        )));
        head.append_child(&style)?;
        let body = offline.body().ok_or("Missing offline document body")?;
        body.set_class_name("research-page");
        body.append_child(&offline.import_node_with_deep(&self.copy, true)?)?;
        download_archive_text(
            &format!("theoremos-brief-{}.html", self.run_id),
            &format!("<!doctype html>\n{}", html.outer_html()),
            "text/html;charset=utf-8",
        )
    }
}

fn elements(root: &Element, selector: &str) -> Result<Vec<Element>, JsValue> {
    let list = root.query_selector_all(selector)?;
    Ok((0..list.length())
        .filter_map(|index| list.get(index)?.dyn_into::<Element>().ok())
        .collect())
}

fn collect_usage(
    document: &Document,
    window: &Window,
    article: &Element,
) -> Result<Vec<Usage>, JsValue> {
    let mut grouped: HashMap<_, usize> = HashMap::new();
    let mut usage: Vec<Usage> = Vec::new();
    let walker = document.create_tree_walker_with_what_to_show(article, 4)?; // SHOW_TEXT
    while let Some(node) = walker.next_node()? {
        let value = node.text_content().unwrap_or_default();
        let Some(parent) = node.parent_element().filter(|_| !value.trim().is_empty()) else {
            continue;
        };
        if parent.closest(".katex-mathml,script,style")?.is_some() {
            continue;
        }
        let Some(style) = window.get_computed_style(&parent)? else {
            continue;
        };
        let families = style.get_property_value("font-family")?;
        let style_name = style.get_property_value("font-style")?;
        let weight = style.get_property_value("font-weight")?;
        let signature = (families, style_name, weight);
        match grouped.entry(signature) {
            Entry::Occupied(entry) => usage[*entry.get()].text.push_str(&value),
            Entry::Vacant(entry) => {
                let (families, style, weight) = entry.key();
                usage.push(Usage {
                    families: families
                        .split(',')
                        .map(|family| family.trim().to_owned())
                        .collect(),
                    style: style.clone(),
                    weight: weight.parse().unwrap_or(400.),
                    text: value,
                });
                entry.insert(usage.len() - 1);
            }
        }
    }
    Ok(usage)
}

async fn fetch(window: &Window, url: &str, message: &str) -> Result<Response, JsValue> {
    let response = JsFuture::from(window.fetch_with_str(url))
        .await?
        .dyn_into::<Response>()?;
    if response.ok() {
        Ok(response)
    } else {
        Err(message.into())
    }
}
