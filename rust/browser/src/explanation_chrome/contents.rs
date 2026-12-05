use super::{Labels, Panel, esc, flag, get, icon, icons, lean_name, present, string};
use crate::browser_prose::Prose;
use js_sys::Array;
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, HtmlInputElement};

pub(super) struct Section {
    name: String,
    title: String,
    target: bool,
}

impl Section {
    fn title(&self) -> &str {
        if self.title.is_empty() {
            &self.name
        } else {
            &self.title
        }
    }
}

pub(super) struct Contents {
    dialog: Element,
    labels: Labels,
    prose: Rc<Prose>,
    lang: Cell<&'static str>,
    pub(super) sections: RefCell<Vec<Section>>,
    current: Cell<Option<u32>>,
}

impl Contents {
    pub(super) fn new(dialog: Element, labels: Labels, prose: Rc<Prose>) -> Self {
        Self {
            dialog,
            labels,
            prose,
            lang: Cell::new("en"),
            sections: RefCell::default(),
            current: Cell::new(None),
        }
    }

    pub(super) fn set_document(&self, document: &JsValue) -> usize {
        self.lang.set(if string(document, "language") == "zh" {
            "zh-CN"
        } else {
            "en"
        });
        let mut sections = self.sections.borrow_mut();
        sections.clear();
        let mut unexplained = 0;
        let entries = get(document, "sections");
        if present(&entries) {
            for entry in Array::from(&entries).iter() {
                sections.push(Section {
                    name: string(&entry, "name"),
                    title: string(&entry, "title"),
                    target: flag(&entry, "target"),
                });
                let gaps = get(&entry, "unexplained");
                if Array::is_array(&gaps) {
                    unexplained += gaps.unchecked_into::<Array>().length() as usize;
                }
            }
        }
        unexplained
    }

    pub(super) fn draw_rail(&self, panel: &mut Panel) -> Result<(), JsValue> {
        let sections = self.sections.borrow();
        let visible = sections.len() > 1;
        panel
            .host
            .unchecked_ref::<HtmlElement>()
            .set_hidden(!visible);
        let mut markup = String::new();
        if visible {
            write!(markup, r#"<p id="explain-rail-heading" class="explain-rail-heading">{}</p><ol class="explain-rail-list" role="list">"#, self.labels.html("证明章节"))
                .expect("write rail heading");
            let lang = self.lang.get();
            let target = self.labels.html("主定理");
            for (i, section) in sections.iter().enumerate() {
                write!(markup, r#"<li><button type="button" data-action="contents-rail-jump" data-target="{i}"><span class="explain-rail-number" aria-hidden="true">{}</span><span class="explain-rail-title" lang="{lang}" data-explanation-title="{i}">{}</span>"#,
                    i + 1, esc(section.title()))
                    .expect("write rail item");
                if section.target {
                    write!(
                        markup,
                        r#"<span class="explain-rail-target">{target}</span>"#
                    )
                    .expect("write rail target");
                }
                markup.push_str("</button></li>");
            }
            markup.push_str("</ol>");
        }
        if panel.show(markup)? {
            self.rewrite_titles(&panel.host, &sections)?;
        }
        Ok(())
    }

    pub(super) fn update_list(&self, selected: Option<u32>, rebuilt: bool) -> Result<(), JsValue> {
        if self.current.replace(selected) != selected || rebuilt {
            let query = self
                .dialog
                .query_selector(r#"input[type="search"]"#)?
                .map(|input| input.unchecked_into::<HtmlInputElement>().value())
                .unwrap_or_default();
            self.draw_list(&query)?;
        }
        Ok(())
    }

    pub(super) fn draw_list(&self, query: &str) -> Result<(), JsValue> {
        let Some(list) = self.dialog.query_selector(".explain-contents-list")? else {
            return Ok(());
        };
        let query = query.trim().to_lowercase();
        let sections = self.sections.borrow();
        let mut entries = sections
            .iter()
            .enumerate()
            .filter(|(_, section)| {
                section.title.to_lowercase().contains(&query)
                    || section.name.to_lowercase().contains(&query)
            })
            .peekable();
        let mut markup = String::new();
        if entries.peek().is_none() {
            write!(
                markup,
                r#"<p class="explain-contents-empty" role="status">{}</p>"#,
                self.labels.html("没有匹配的声明")
            )
            .expect("write empty notice");
        } else {
            let entries: Vec<_> = entries.collect();
            for (target, label) in [(true, "主定理"), (false, "辅助声明")] {
                let mut group = entries
                    .iter()
                    .filter(|(_, section)| section.target == target)
                    .peekable();
                if group.peek().is_none() {
                    continue;
                }
                write!(markup, "<section><h3>{}</h3><ul>", self.labels.html(label))
                    .expect("write group");
                let lang = self.lang.get();
                for &(i, section) in group {
                    let current = self.current.get() == Some(i as u32);
                    let aria = if current {
                        r#" aria-current="location""#
                    } else {
                        ""
                    };
                    write!(markup, r#"<li><button type="button" data-action="contents-jump" data-target="{i}"{aria}><span class="explain-contents-number" aria-hidden="true">{}</span><span class="explain-contents-entry" lang="{lang}"><span data-explanation-title="{i}">{}</span>"#,
                        i + 1, esc(section.title()))
                        .expect("write contents item");
                    if !section.title.is_empty() && section.title != section.name {
                        write!(
                            markup,
                            r#"<code translate="no">{}</code>"#,
                            lean_name(&section.name)
                        )
                        .expect("write declaration name");
                    }
                    markup.push_str("</span>");
                    if current {
                        write!(
                            markup,
                            r#"<span class="explain-contents-current">{}</span>"#,
                            self.labels.html("正在读")
                        )
                        .expect("write current chapter");
                    } else {
                        markup.push_str(&icon("chevron-right"));
                    }
                    markup.push_str("</button></li>");
                }
                markup.push_str("</ul></section>");
            }
        }
        list.set_inner_html(&markup);
        icons(&list)?;
        self.rewrite_titles(&list, &sections)
    }

    fn rewrite_titles(&self, host: &Element, sections: &[Section]) -> Result<(), JsValue> {
        let titles = host.query_selector_all("[data-explanation-title]")?;
        for i in 0..titles.length() {
            if let Some(host) = titles
                .item(i)
                .and_then(|node| node.dyn_into::<Element>().ok())
                && let Some(index) = host
                    .get_attribute("data-explanation-title")
                    .and_then(|value| value.parse::<usize>().ok())
                && let Some(section) = sections.get(index)
            {
                self.prose.render_route(&host, section.title(), false)?;
            }
        }
        Ok(())
    }
}
