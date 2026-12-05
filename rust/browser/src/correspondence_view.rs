use crate::{browser_translate::translated, formalization_quotes::covers_all};
use js_sys::Function;
use serde::Deserialize;
use wasm_bindgen::prelude::*;
use web_sys::{Document, Element};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pair {
    aspect: String,
    relation: String,
    original: String,
    lean_text: String,
    lean: Vec<serde_json::Value>,
    reviewers: usize,
    explanations: Vec<String>,
}

impl Pair {
    fn aspect(&self) -> &str {
        match self.aspect.as_str() {
            "domains" => "对象与取值范围",
            "assumptions" => "假设",
            "conclusions" => "结论",
            "definitions" => "用到的定义",
            "quantifierScope" => "量词范围",
            "instanceCoherence" => "类型类实例",
            value => value,
        }
    }

    fn relation(&self) -> (&str, &str) {
        match self.relation.as_str() {
            "direct" => ("直接对应", "passed"),
            "equivalent" => ("等价改写", "passed"),
            "mismatch" => ("不一致", "failed"),
            "unresolved" => ("未能判定", "warning"),
            value => (value, "warning"),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Problem {
    id: String,
    has_pieces: bool,
    has_wider: bool,
}

#[derive(Deserialize)]
struct Content {
    original: String,
    statement: Option<String>,
    correspondences: Vec<Pair>,
    problem: Option<Problem>,
}

struct Chosen {
    quote: Element,
    aspects: Element,
    wider: Element,
}

struct Browser {
    document: Document,
    translate: Function,
    rich: Function,
    icon: Function,
}

impl Browser {
    fn add(&self, parent: &Element, tag: &str, class: &str) -> Result<Element, JsValue> {
        let node = self.document.create_element(tag)?;
        if !class.is_empty() {
            node.set_class_name(class);
        }
        parent.append_child(&node)?;
        Ok(node)
    }

    fn write(
        &self,
        parent: &Element,
        tag: &str,
        class: &str,
        text: &str,
    ) -> Result<Element, JsValue> {
        let node = self.add(parent, tag, class)?;
        node.set_text_content(Some(text));
        Ok(node)
    }

    fn t(&self, key: &str, args: &[&str]) -> String {
        translated(&self.translate, key, args)
    }

    fn label(
        &self,
        parent: &Element,
        tag: &str,
        class: &str,
        key: &str,
    ) -> Result<Element, JsValue> {
        self.write(parent, tag, class, &self.t(key, &[]))
    }

    fn render_prose(&self, node: &Element, text: Option<&str>) -> Result<(), JsValue> {
        let text = text.map_or(JsValue::UNDEFINED, JsValue::from_str);
        self.rich.call2(&JsValue::UNDEFINED, node, &text)?;
        Ok(())
    }

    fn prose(&self, parent: &Element, tag: &str, text: &str) -> Result<(), JsValue> {
        let node = self.add(parent, tag, "explain-rich")?;
        self.render_prose(&node, Some(text))
    }

    fn button(&self, parent: &Element, class: &str, action: &str) -> Result<Element, JsValue> {
        let button = self.add(parent, "button", class)?;
        button.set_attribute("type", "button")?;
        button.set_attribute("data-action", action)?;
        Ok(button)
    }

    fn mount_problem(
        &self,
        host: &Element,
        content: &Content,
        problem: &Problem,
    ) -> Result<(Element, Vec<Element>), JsValue> {
        host.set_class_name("explain-section formal-problem");
        let id = "explain-problem-heading";
        host.set_attribute("aria-labelledby", id)?;
        let header = self.add(host, "header", "explain-section-head")?;
        let meta = self.add(&header, "div", "explain-section-meta")?;
        self.label(&meta, "span", "badge", "形式化")?;
        let code = self.add(&meta, "code", "")?;
        code.set_attribute("translate", "no")?;
        for (index, part) in problem.id.split_inclusive(['.', '_']).enumerate() {
            if index > 0 {
                self.add(&code, "wbr", "")?;
            }
            code.append_child(&self.document.create_text_node(part))?;
        }
        self.label(&header, "h2", "", "原题")?.set_id(id);
        let prose = self.add(host, "p", "explain-rich formal-original")?;
        let note = self.add(host, "p", "formal-note")?;
        let icon = self.add(&note, "span", "")?;
        icon.set_attribute("style", "display:contents")?;
        self.icon.call1(&JsValue::UNDEFINED, &icon)?;
        self.label(
            &note,
            "span",
            "",
            if !problem.has_pieces {
                "主定理的 Lean 陈述由原题形式化生成，未记录逐项审核对应。"
            } else if problem.has_wider {
                "主定理的陈述来自一份通过审核的形式化，审核模型逐项对照过原题和 Lean 陈述。点原文中划线的片段，标出对应的 Lean；再点一次，选中包含它的更长片段。"
            } else {
                "主定理的陈述来自一份通过审核的形式化，审核模型逐项对照过原题和 Lean 陈述。点原文中划线的片段，标出对应的 Lean。"
            },
        )?;
        let rows = if content.correspondences.is_empty() {
            Vec::new()
        } else {
            let details = self.add(host, "details", "explain-reviews formal-problem-details")?;
            let count = content.correspondences.len().to_string();
            self.write(
                &details,
                "summary",
                "",
                &self.t("原题与 Lean 陈述的对照 ({0})", &[&count]),
            )?;
            let list = self.add(&details, "ol", "formal-correspondences")?;
            self.mount_pairs(&list, content)?
        };
        Ok((prose, rows))
    }

    fn mount_pairs(&self, list: &Element, content: &Content) -> Result<Vec<Element>, JsValue> {
        list.set_class_name("formal-correspondences");
        content
            .correspondences
            .iter()
            .enumerate()
            .map(|(index, pair)| self.mount_pair(list, content, pair, index))
            .collect()
    }

    fn mount_pair(
        &self,
        list: &Element,
        content: &Content,
        pair: &Pair,
        index: usize,
    ) -> Result<Element, JsValue> {
        let row = self.add(list, "li", "formal-correspondence")?;
        let index = index.to_string();
        row.set_attribute("data-item", &index)?;
        let header = self.add(&row, "div", "formal-correspondence-head")?;
        self.label(&header, "span", "formal-aspect", pair.aspect())?;
        let (relation, tone) = pair.relation();
        self.label(&header, "span", &format!("badge {tone}"), relation)?;
        if pair.reviewers > 1 {
            self.write(
                &header,
                "span",
                "formal-reviewers",
                &self.t("{0} 个审核模型", &[&pair.reviewers.to_string()]),
            )?;
        }
        let text = self.add(&row, "div", "formal-pair")?;
        self.label(&text, "span", "formal-pair-label", "原题")?;
        if covers_all(&content.original, &pair.original) {
            self.label(&text, "span", "formal-whole", "整段原题")?;
        } else {
            self.prose(&text, "span", &pair.original)?;
        }
        self.write(&text, "span", "formal-pair-label", "Lean")?;
        let lean = self.add(&text, "div", "")?;
        let label = if content
            .statement
            .as_ref()
            .is_some_and(|statement| covers_all(statement, &pair.lean_text))
        {
            self.t("整份 Lean 陈述", &[])
        } else {
            pair.lean_text.clone()
        };
        if pair.lean.is_empty() {
            self.unplaced(&lean, &label)?;
        } else {
            let button = self.button(&lean, "formal-lean", "correspondence")?;
            button.set_attribute("data-correspondence", &index)?;
            button.set_attribute("translate", "no")?;
            button.set_attribute("title", &self.t("在 Lean 中标出", &[]))?;
            button.set_text_content(Some(&label));
        }
        if !pair.explanations.is_empty() {
            let details = self.add(&row, "details", "explain-reviews")?;
            let count = pair.explanations.len().to_string();
            self.write(
                &details,
                "summary",
                "",
                &self.t("审核说明 ({0})", &[&count]),
            )?;
            let notes = self.add(&details, "ul", "")?;
            for note in &pair.explanations {
                self.prose(&notes, "li", note)?;
            }
        }
        Ok(row)
    }

    fn unplaced(&self, host: &Element, source: &str) -> Result<(), JsValue> {
        let reason = self.t(
            "Lean 源码里没有原样写出这一段；审核模型可能引用了 Lean 展开后的类型",
            &[],
        );
        let trimmed = source.trim();
        let lines = trimmed.split('\n').count();
        let folded = source.encode_utf16().count() > 160 || lines > 3;
        let (outer, summary) = if folded {
            let details = self.add(host, "details", "formal-unplaced")?;
            let summary = self.add(&details, "summary", "")?;
            let first = trimmed.split('\n').next().unwrap_or_default().trim();
            let preview = if first.encode_utf16().count() > 80 || lines > 1 {
                let units: Vec<u16> = first.encode_utf16().take(80).collect();
                format!("{} …", String::from_utf16_lossy(&units).trim_end())
            } else {
                first.to_owned()
            };
            self.write(&summary, "code", "formal-lean is-preview", &preview)?
                .set_attribute("translate", "no")?;
            (details, Some(summary))
        } else {
            (host.clone(), None)
        };
        let class = if folded || lines > 1 {
            "formal-lean is-unplaced is-block"
        } else {
            "formal-lean is-unplaced"
        };
        let code = self.write(&outer, "code", class, source)?;
        code.set_attribute("translate", "no")?;
        code.set_attribute("title", &reason)?;
        self.label(
            summary.as_ref().unwrap_or(host),
            "span",
            "formal-unplaced-note",
            "源码里没有原样写出",
        )?
        .set_attribute("title", &reason)?;
        if let Some(summary) = summary {
            let toggle = self.add(&summary, "span", "formal-unplaced-toggle")?;
            self.label(&toggle, "span", "is-closed", "展开")?;
            self.label(&toggle, "span", "is-open", "收起")?;
        }
        Ok(())
    }

    fn mount_chosen(&self, host: &Element) -> Result<Chosen, JsValue> {
        self.label(host, "span", "formal-chosen-label", "原题")?;
        let quote_slot = self.add(host, "span", "formal-chosen-quote")?;
        let quote = self.add(&quote_slot, "span", "")?;
        let foot = self.add(host, "div", "formal-chosen-foot")?;
        let aspects = self.add(&foot, "span", "")?;
        aspects.set_attribute("style", "display:contents")?;
        let wider = self.button(&foot, "text-button formal-chosen-wider", "wider")?;
        wider.set_attribute("hidden", "")?;
        Ok(Chosen {
            quote,
            aspects,
            wider,
        })
    }
}

#[wasm_bindgen]
pub struct CorrespondenceView {
    browser: Browser,
    content: Content,
    original: Option<Element>,
    rows: Vec<Element>,
    chosen: Option<Chosen>,
}

#[wasm_bindgen]
impl CorrespondenceView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        host: Element,
        mode: &str,
        data: &str,
        translate: Function,
        rich: Function,
        icon: Function,
    ) -> Result<CorrespondenceView, JsValue> {
        let content: Content =
            serde_json::from_str(data).map_err(|error| JsValue::from_str(&error.to_string()))?;
        let document = host
            .owner_document()
            .ok_or("Missing correspondence document")?;
        let browser = Browser {
            document,
            translate,
            rich,
            icon,
        };
        host.set_text_content(None);
        let (original, rows, chosen) = match mode {
            "chosen" => (None, Vec::new(), Some(browser.mount_chosen(&host)?)),
            "problem" => {
                let problem = content.problem.as_ref().ok_or("Missing problem")?;
                let (original, rows) = browser.mount_problem(&host, &content, problem)?;
                (Some(original), rows, None)
            }
            "pairs" => (None, browser.mount_pairs(&host, &content)?, None),
            _ => return Err("Unknown correspondence view".into()),
        };
        Ok(Self {
            browser,
            content,
            original,
            rows,
            chosen,
        })
    }

    pub fn original_host(&self) -> Option<Element> {
        self.original.clone()
    }

    pub fn set_active(&self, indices: &[u32]) -> Result<(), JsValue> {
        for (index, row) in self.rows.iter().enumerate() {
            row.class_list()
                .toggle_with_force("is-active", indices.contains(&(index as u32)))?;
        }
        Ok(())
    }

    pub fn show_chosen(&self, indices: &[u32], level: usize, levels: usize) -> Result<(), JsValue> {
        let chosen = self.chosen.as_ref().ok_or("Missing chosen bar")?;
        let mut pairs = indices
            .iter()
            .filter_map(|index| self.content.correspondences.get(*index as usize));
        let Some(first) = pairs.next() else {
            return Ok(());
        };
        if covers_all(&self.content.original, &first.original) {
            self.browser.render_prose(&chosen.quote, None)?;
            chosen.quote.set_class_name("formal-whole");
            chosen
                .quote
                .set_text_content(Some(&self.browser.t("整段原题", &[])));
        } else {
            if chosen.quote.class_name() != "explain-rich" {
                chosen.quote.set_text_content(None);
                chosen.quote.set_class_name("explain-rich");
            }
            self.browser
                .render_prose(&chosen.quote, Some(&first.original))?;
        }
        // Keep join order stable, as it reflects the first occurrence of each reviewer aspect.
        let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
        for pair in std::iter::once(first).chain(pairs) {
            let relation = pair.relation().0;
            let aspect = self.browser.t(pair.aspect(), &[]);
            if let Some((_, names)) = groups.iter_mut().find(|(name, _)| *name == relation) {
                if !names.contains(&aspect) {
                    names.push(aspect);
                }
            } else {
                groups.push((relation, vec![aspect]));
            }
        }
        chosen.aspects.set_text_content(None);
        let separator = self.browser.t("、", &[]);
        for (relation, aspects) in groups {
            let label = self.browser.t(relation, &[]);
            let text = self
                .browser
                .t("{0}：{1}", &[&label, &aspects.join(&separator)]);
            self.browser.write(&chosen.aspects, "span", "", &text)?;
        }
        if levels > 1 {
            chosen.wider.remove_attribute("hidden")?;
            let label = if level + 1 < levels {
                "选中更长的片段"
            } else {
                "回到最短的片段"
            };
            chosen
                .wider
                .set_text_content(Some(&self.browser.t(label, &[])));
        } else {
            chosen.wider.set_attribute("hidden", "")?;
        }
        Ok(())
    }
}
