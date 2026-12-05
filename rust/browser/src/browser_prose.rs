use crate::{
    archive_assets::{load_element, load_script},
    rich_prose::{Kind, Segment, segments, whitespace},
};
use js_sys::{Array, Date, Function, JSON, Promise, Reflect};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use unicode_general_category::{GeneralCategory, get_general_category};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::{Document, Element, Node, Window};

const EXCLUDED: &str = "pre, code, textarea, script, style, svg, math, .math, .katex, [data-solution-route], [data-typeset-prose]";

pub(crate) struct Prose {
    window: Window,
    document: Document,
    script: String,
    renderer_global: &'static str,
    stylesheet: String,
    style_ready: Cell<bool>,
    renderer: RefCell<Option<Function>>,
    request: RefCell<Option<Promise>>,
    next_attempt: Cell<f64>,
    pending: RefCell<Vec<Formula>>,
    preserve_detached: Cell<bool>,
    options: [JsValue; 2],
}

struct Formula {
    host: Element,
    source: String,
    suffix: String,
    display: bool,
}

impl Formula {
    fn render(&self, renderer: &Function, options: &[JsValue; 2]) -> Result<(), JsValue> {
        renderer.call3(
            &JsValue::UNDEFINED,
            &self.source.as_str().into(),
            &self.host,
            &options[usize::from(self.display)],
        )?;
        if !self.suffix.is_empty() {
            let bases = self.host.query_selector_all(".katex-html > .katex-base")?;
            let base = bases
                .item(bases.length().saturating_sub(1))
                .unwrap_or_else(|| self.host.clone().into());
            if let Some(document) = self.host.owner_document() {
                base.append_child(&document.create_text_node(&self.suffix))?;
            }
        }
        self.host.class_list().remove_1("math-source")?;
        self.host.set_attribute("data-math-state", "ready")
    }

    fn fallback(&self) {
        self.host
            .set_text_content(Some(&format!("{}{}", self.source, self.suffix)));
        let _ = self.host.set_attribute("data-math-state", "source");
    }
}

impl Prose {
    pub(super) fn new(
        window: Window,
        document: Document,
        relative: &str,
        version: &str,
    ) -> Result<Rc<Self>, JsValue> {
        Self::with_assets(
            window,
            document,
            format!("{relative}data/math.js?v={version}"),
            format!("{relative}assets/katex/katex.min.css"),
            "katex",
        )
    }

    #[cfg(any(feature = "workbench", feature = "formalization-report"))]
    pub(crate) fn workbench(window: Window, document: Document) -> Result<Rc<Self>, JsValue> {
        Self::with_assets(
            window,
            document,
            "math.js".into(),
            "assets/katex/katex.min.css".into(),
            "theoremosMath",
        )
    }

    fn with_assets(
        window: Window,
        document: Document,
        script: String,
        stylesheet: String,
        renderer_global: &'static str,
    ) -> Result<Rc<Self>, JsValue> {
        let options = |display| {
            JSON::parse(
                &json!({
                    "displayMode": display,
                    "throwOnError": true,
                    "trust": false,
                    "strict": "ignore",
                    "maxSize": 20,
                    "maxExpand": 1000,
                    "output": "htmlAndMathml",
                })
                .to_string(),
            )
        };
        Ok(Rc::new(Self {
            window,
            document,
            script,
            renderer_global,
            stylesheet,
            style_ready: Cell::new(false),
            renderer: RefCell::new(None),
            request: RefCell::new(None),
            next_attempt: Cell::new(0.0),
            pending: RefCell::new(Vec::new()),
            preserve_detached: Cell::new(false),
            options: [options(false)?, options(true)?],
        }))
    }

    #[cfg(feature = "workbench")]
    pub(crate) fn math_runtime(self: &Rc<Self>) -> Promise {
        let prose = self.clone();
        future_to_promise(async move {
            prose
                .load_assets()
                .await
                .ok_or("Math renderer is unavailable")?;
            Reflect::get(prose.window.as_ref(), &prose.renderer_global.into())
        })
    }

    fn script_renderer(&self) -> Option<Function> {
        let math = Reflect::get(self.window.as_ref(), &self.renderer_global.into()).ok()?;
        Reflect::get(&math, &"render".into()).ok()?.dyn_into().ok()
    }

    #[cfg(any(feature = "workbench", feature = "formalization-report"))]
    pub(crate) fn preserve_detached(&self) {
        self.preserve_detached.set(true);
    }

    #[cfg(any(feature = "workbench", feature = "formalization-report"))]
    pub(crate) fn clear_pending(&self) {
        self.pending.borrow_mut().clear();
    }

    async fn stylesheet(&self) -> Result<(), JsValue> {
        if self.style_ready.get()
            || self
                .document
                .query_selector("style[data-theoremos-math-style]")?
                .is_some()
        {
            self.style_ready.set(true);
            return Ok(());
        }
        let link = self.document.create_element("link")?;
        link.set_attribute("rel", "stylesheet")?;
        link.set_attribute("href", &self.stylesheet)?;
        let result = load_element(&self.document, &link, &self.stylesheet).await;
        if result.is_ok() {
            self.style_ready.set(true);
        } else {
            link.remove();
        }
        result
    }

    async fn load_assets(self: &Rc<Self>) -> Option<Function> {
        let prose = self.clone();
        let script = future_to_promise(async move {
            if prose.script_renderer().is_none() {
                load_script(&prose.script).await?;
            }
            Ok(JsValue::UNDEFINED)
        });
        let prose = self.clone();
        let style = future_to_promise(async move {
            prose.stylesheet().await?;
            Ok(JsValue::UNDEFINED)
        });
        // Retain either successful asset across a partial failure.
        let _ = JsFuture::from(Promise::all_settled(&Array::of2(&script, &style))).await;
        self.style_ready
            .get()
            .then(|| self.script_renderer())
            .flatten()
    }

    fn can_retry(&self) -> bool {
        !self.document.hidden() && self.window.navigator().on_line()
    }

    pub(super) fn ready(&self) -> bool {
        self.renderer.borrow().is_some()
    }

    /// Resolve even when the optional renderer fails so reading can proceed with the TeX source.
    pub(super) fn prepare(self: &Rc<Self>) -> Promise {
        if let Some(request) = self.request.borrow().as_ref() {
            return request.clone();
        }
        if self.ready() || Date::now() < self.next_attempt.get() {
            return Promise::resolve(&JsValue::UNDEFINED);
        }
        let prose = self.clone();
        let request = future_to_promise(async move {
            // Some callers assemble the rich DOM before attaching it in the same turn.
            prose.pending.borrow_mut().retain(|formula| {
                let connected = formula.host.is_connected();
                let retained = connected || prose.preserve_detached.get();
                if retained {
                    let _ = formula.host.set_attribute("data-math-state", "loading");
                }
                retained
            });
            let mut renderer = prose.load_assets().await;
            if renderer.is_none() && prose.can_retry() {
                let delay = Promise::new(&mut |resolve, _reject| {
                    if prose
                        .window
                        .set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 5_000)
                        .is_err()
                    {
                        let _ = resolve.call0(&JsValue::UNDEFINED);
                    }
                });
                let _ = JsFuture::from(delay).await;
                if prose.can_retry() {
                    renderer = prose.load_assets().await;
                }
            }
            let mut pending = prose.pending.borrow_mut();
            if !prose.preserve_detached.get() {
                pending.retain(|formula| formula.host.is_connected());
            }
            if let Some(renderer) = renderer {
                for formula in pending.drain(..) {
                    if formula.render(&renderer, &prose.options).is_err() {
                        formula.fallback();
                    }
                }
                prose.renderer.replace(Some(renderer));
            } else {
                prose.next_attempt.set(Date::now() + 30_000.0);
                for formula in pending.iter() {
                    formula.fallback();
                }
            }
            prose.request.replace(None);
            Ok(JsValue::UNDEFINED)
        });
        self.request.replace(Some(request.clone()));
        request
    }

    pub(crate) fn settle(self: &Rc<Self>) -> Promise {
        if self.pending.borrow().is_empty() {
            return Promise::resolve(&JsValue::UNDEFINED);
        }
        self.prepare()
    }

    #[cfg(feature = "workbench")]
    pub(crate) fn render_inline(
        self: &Rc<Self>,
        root: &Element,
        selector: &str,
    ) -> Result<(), JsValue> {
        let hosts = root.query_selector_all(selector)?;
        for index in 0..hosts.length() {
            if let Some(host) = hosts
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                self.render_formula(Formula {
                    source: host.text_content().unwrap_or_default(),
                    host,
                    suffix: String::new(),
                    display: false,
                })?;
            }
        }
        let _ = self.settle();
        Ok(())
    }

    pub(super) fn typeset(self: &Rc<Self>, root: &Element) -> Result<Promise, JsValue> {
        let walker = self
            .document
            .create_tree_walker_with_what_to_show(root, 4)?;
        let mut nodes = Vec::new();
        while let Some(node) = walker.next_node()? {
            if let Some(parent) = node.parent_element()
                && parent.closest(EXCLUDED)?.is_none()
            {
                let segments = segments(&node.text_content().unwrap_or_default());
                if contains_math(&segments) {
                    nodes.push((node, parent, segments));
                }
            }
        }
        for (node, parent, segments) in nodes {
            let wrapper = self.document.create_element("span")?;
            wrapper.set_attribute("data-typeset-prose", "")?;
            self.append(&wrapper, &segments)?;
            parent.replace_child(&wrapper, &node)?;
        }
        Ok(self.settle())
    }

    pub(crate) fn render_route(
        self: &Rc<Self>,
        root: &Element,
        text: &str,
        block: bool,
    ) -> Result<(), JsValue> {
        let segments = segments(text);
        root.set_text_content(None);
        if block {
            let container = self.document.create_element("div")?;
            container.set_class_name("solution-route-prose");
            for paragraph in paragraphs(segments) {
                let line = self.document.create_element("p")?;
                self.append(&line, &paragraph)?;
                container.append_child(&line)?;
            }
            root.append_child(&container)?;
        } else {
            self.append(root, &segments)?;
        }
        let _ = self.settle();
        Ok(())
    }

    pub(crate) fn append(&self, parent: &Node, parts: &[Segment]) -> Result<(), JsValue> {
        for (index, segment) in parts.iter().enumerate() {
            let node: Node = match segment.kind {
                Kind::Text => {
                    let content = if index > 0 && parts[index - 1].kind == Kind::Math {
                        &segment.text[punctuation(&segment.text).len()..]
                    } else {
                        &segment.text
                    };
                    self.document.create_text_node(content).into()
                }
                Kind::Code => {
                    let code = self.document.create_element("code")?;
                    code.set_class_name("explain-code");
                    code.set_attribute("translate", "no")?;
                    code.set_text_content(Some(&segment.text));
                    code.into()
                }
                Kind::Strong => {
                    let strong = self.document.create_element("strong")?;
                    self.append(&strong, &segments(&segment.text))?;
                    strong.into()
                }
                Kind::Math | Kind::Display => {
                    let suffix = parts
                        .get(index + 1)
                        .filter(|next| next.kind == Kind::Text && segment.kind == Kind::Math)
                        .map_or("", |next| punctuation(&next.text));
                    self.formula(segment, suffix)?.into()
                }
            };
            parent.append_child(&node)?;
        }
        Ok(())
    }

    fn formula(&self, segment: &Segment, suffix: &str) -> Result<Element, JsValue> {
        let host = self.document.create_element("span")?;
        let display = segment.kind == Kind::Display;
        host.set_class_name(if display {
            "math math-display math-source"
        } else {
            "math math-source"
        });
        host.set_attribute("title", &segment.text)?;
        host.set_attribute("translate", "no")?;
        self.render_formula(Formula {
            host: host.clone(),
            source: segment.text.clone(),
            suffix: suffix.to_owned(),
            display,
        })?;
        Ok(host)
    }

    fn render_formula(&self, formula: Formula) -> Result<(), JsValue> {
        if let Some(renderer) = self.renderer.borrow().as_ref() {
            if formula.render(renderer, &self.options).is_err() {
                formula.fallback();
            }
        } else {
            formula.fallback();
            if Date::now() >= self.next_attempt.get() {
                formula.host.set_attribute("data-math-state", "loading")?;
            }
            self.pending.borrow_mut().push(formula);
        }
        Ok(())
    }
}

fn contains_math(parts: &[Segment]) -> bool {
    parts.iter().any(|part| match part.kind {
        Kind::Strong => contains_math(&segments(&part.text)),
        Kind::Code | Kind::Math | Kind::Display => true,
        Kind::Text => false,
    })
}

fn punctuation(text: &str) -> &str {
    let length = text
        .chars()
        .take_while(|&c| {
            matches!(
                c,
                ',' | '.'
                    | ';'
                    | ':'
                    | '!'
                    | '?'
                    | '、'
                    | '。'
                    | '，'
                    | '；'
                    | '：'
                    | '！'
                    | '？'
                    | '…'
                    | '\''
                    | '"'
            ) || matches!(
                get_general_category(c),
                GeneralCategory::ClosePunctuation | GeneralCategory::FinalPunctuation
            )
        })
        .map(char::len_utf8)
        .sum();
    &text[..length]
}

fn paragraphs(parts: Vec<Segment>) -> Vec<Vec<Segment>> {
    let mut paragraphs = vec![Vec::new()];
    for part in parts {
        if part.kind != Kind::Text {
            paragraphs.last_mut().unwrap().push(part);
            continue;
        }
        let text = part.text.as_str();
        let mut start = 0;
        let mut previous = None;
        for (line_end, _) in text.match_indices('\n') {
            if let Some(prior) = previous
                && text[prior + 1..line_end]
                    .trim_matches(whitespace)
                    .is_empty()
            {
                if start <= prior {
                    let body = text[start..prior].trim_end_matches('\r');
                    if !body.is_empty() {
                        paragraphs.last_mut().unwrap().push(Segment {
                            kind: Kind::Text,
                            text: body.to_owned(),
                        });
                    }
                    paragraphs.push(Vec::new());
                }
                start = line_end + 1;
            }
            previous = Some(line_end);
        }
        if start < text.len() {
            paragraphs.last_mut().unwrap().push(Segment {
                kind: Kind::Text,
                text: text[start..].to_owned(),
            });
        }
    }
    paragraphs.retain(|paragraph| {
        paragraph
            .iter()
            .any(|part| part.kind != Kind::Text || !part.text.trim_matches(whitespace).is_empty())
    });
    paragraphs
}
