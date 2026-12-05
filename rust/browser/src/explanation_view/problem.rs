use super::{Context, index, indices, list, list_attr, string, value};
use crate::{
    correspondence_view::{CorrespondenceView, aspect_label, relation_label},
    formalization_quotes::{Piece, Quote, Source, pieces, whole_quote_indices},
    rich_prose::{Range, linked},
};
use js_sys::Function;
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::Element;

type Translate = Closure<dyn Fn(String, JsValue, JsValue) -> String>;
type Rich = Closure<dyn Fn(Element, JsValue)>;
type Icon = Closure<dyn Fn(Element)>;

#[derive(PartialEq, Eq)]
struct FragmentStep {
    indices: Vec<usize>,
    level: usize,
    levels: usize,
}

pub(super) struct Problem {
    view: CorrespondenceView,
    chosen: Option<CorrespondenceView>,
    chosen_host: Element,
    chosen_data: String,
    original: Original,
    selection: Vec<usize>,
    step: Option<FragmentStep>,
    translate: Translate,
    rich: Rich,
    icon: Icon,
    pairs: usize,
}

impl Problem {
    pub(super) fn mount(
        cx: &Context,
        article: &Element,
        chosen_host: &Element,
        problem: &Value,
    ) -> Result<Self, JsValue> {
        let text = string(&problem["original"]);
        let pairs = list(&problem["correspondences"]);
        let mut original = Original::new(text, pairs);
        let data = json!({
            "original": text,
            "correspondences": pairs,
            "problem": {
                "id": string(&problem["problemId"]),
                "hasPieces": !original.pieces.is_empty(),
                "hasWider": original.pieces.iter().any(|piece| !piece.wider.is_empty())
            }
        })
        .to_string();
        let english = cx.english;
        let translate: Translate = Closure::new(move |key: String, a: JsValue, b: JsValue| {
            let args = [a, b]
                .into_iter()
                .take_while(|value| !value.is_undefined())
                .map(|value| {
                    value
                        .as_string()
                        .or_else(|| value.as_f64().map(|n| n.to_string()))
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>();
            let args = args.iter().map(String::as_str).collect::<Vec<_>>();
            crate::workbench_messages::translate(english, &key, &args)
        });
        let rich: Rich = {
            let cx = cx.clone();
            Closure::new(move |host: Element, text: JsValue| {
                let text = text.as_string().unwrap_or_default();
                if host.get_attribute("data-explain-rich-text").as_deref() == Some(&text) {
                    return;
                }
                let render = || -> Result<(), JsValue> {
                    host.set_attribute("data-explain-rich-text", &text)?;
                    host.set_text_content(None);
                    cx.rich(&host, &text)
                };
                if let Err(error) = render() {
                    wasm_bindgen::throw_val(error);
                }
            })
        };
        let icon: Icon = {
            let cx = cx.clone();
            Closure::new(move |host: Element| {
                if let Err(error) = cx.icon(&host, "shield-check") {
                    wasm_bindgen::throw_val(error);
                }
            })
        };
        let host = cx.add(article, "section", "")?;
        let view = CorrespondenceView::new(
            host,
            "problem",
            &data,
            callback(&translate),
            callback(&rich),
            callback(&icon),
        )?;
        if let Some(host) = view.original_host() {
            original.mount(cx, &host, pairs)?;
            original.update(cx, &[])?;
        }
        Ok(Self {
            view,
            chosen: None,
            chosen_host: chosen_host.clone(),
            chosen_data: data,
            original,
            selection: Vec::new(),
            step: None,
            translate,
            rich,
            icon,
            pairs: pairs.len(),
        })
    }

    pub(super) fn update(
        &mut self,
        cx: &Context,
        selected: &[usize],
        step: &JsValue,
    ) -> Result<(), JsValue> {
        if self.selection != selected {
            self.view.set_active(&unsigned(selected))?;
            self.original.update(cx, selected)?;
            self.selection = selected.to_vec();
        }
        let step = (!step.is_undefined() && !step.is_null())
            .then(|| FragmentStep {
                indices: indices(&value(step, "indices")),
                level: index(&value(step, "level")).unwrap_or_default(),
                levels: index(&value(step, "levels")).unwrap_or_default(),
            })
            .filter(|step| step.indices.iter().any(|&index| index < self.pairs));
        if self.step != step {
            if let Some(step) = &step {
                if self.chosen.is_none() {
                    self.chosen = Some(CorrespondenceView::new(
                        self.chosen_host.clone(),
                        "chosen",
                        &self.chosen_data,
                        callback(&self.translate),
                        callback(&self.rich),
                        callback(&self.icon),
                    )?);
                }
                if let Some(bar) = &self.chosen {
                    bar.show_chosen(&unsigned(&step.indices), step.level, step.levels)?;
                }
            } else {
                self.chosen = None;
                self.chosen_host.set_text_content(None);
            }
            self.step = step;
        }
        Ok(())
    }
}

fn callback(closure: &impl AsRef<JsValue>) -> Function {
    closure.as_ref().unchecked_ref::<Function>().clone()
}

fn unsigned(indices: &[usize]) -> Vec<u32> {
    indices.iter().map(|&index| index as u32).collect()
}

struct Original {
    text: String,
    pieces: Vec<Piece>,
    links: Vec<Range>,
    marks: Vec<Option<Range>>,
    groups: Vec<Element>,
}

impl Original {
    fn new(text: &str, pairs: &[Value]) -> Self {
        let whole = whole_quote_indices(
            text,
            pairs.iter().map(|pair| {
                pair["originalStart"]
                    .as_u64()
                    .map(|_| string(&pair["original"]))
            }),
        );
        let source = Source::new(text);
        let quotes = pairs
            .iter()
            .enumerate()
            .map(|(index, pair)| {
                Some(Quote {
                    start: pair["originalStart"].as_u64()? as usize,
                    end: pair["originalEnd"].as_u64()? as usize,
                    placed: !list(&pair["lean"]).is_empty(),
                    hidden: whole.contains(&index),
                })
            })
            .collect::<Vec<_>>();
        let pieces = pieces(&source, &quotes);
        let links = pieces
            .iter()
            .map(|piece| Range {
                start: piece.range.start,
                end: piece.range.end,
            })
            .collect();
        let marks = quotes
            .iter()
            .map(|quote| {
                let quote = quote.as_ref()?;
                let range = source.snap(quote.start, quote.end)?;
                Some(Range {
                    start: range.start,
                    end: range.end,
                })
            })
            .collect();
        Self {
            text: text.to_owned(),
            pieces,
            links,
            marks,
            groups: Vec::new(),
        }
    }

    fn mount(&mut self, cx: &Context, host: &Element, pairs: &[Value]) -> Result<(), JsValue> {
        for group in
            linked(&self.text, &self.links, &[]).chunk_by(|first, next| first.link == next.link)
        {
            let node = cx.add(host, "span", "")?;
            if let Some(index) = group[0].link {
                let piece = &self.pieces[index];
                let mut titles = Vec::new();
                let mut weakest = "";
                for &index in &piece.quotes {
                    let pair = &pairs[index];
                    let relation = string(&pair["relation"]);
                    if weakest.is_empty() || rank(relation) > rank(weakest) {
                        weakest = relation;
                    }
                    let title = format!(
                        "{} · {}",
                        cx.t(aspect_label(string(&pair["aspect"])), &[]),
                        cx.t(relation_label(relation).0, &[]),
                    );
                    if !titles.contains(&title) {
                        titles.push(title);
                    }
                }
                if !piece.wider.is_empty() {
                    titles.push(cx.t("再点一次，选中包含它的更长片段", &[]));
                    let wider = piece
                        .wider
                        .iter()
                        .map(|level| list_attr(level))
                        .collect::<Vec<_>>()
                        .join(";");
                    node.set_attribute("data-wider", &wider)?;
                }
                node.set_class_name(&format!("explain-link is-{weakest}"));
                node.set_attribute("role", "button")?;
                node.set_attribute("tabindex", "0")?;
                node.set_attribute("title", &titles.join("\n"))?;
                node.set_attribute("data-action", "correspondence")?;
                node.set_attribute("data-correspondence", &list_attr(&piece.quotes))?;
            }
            self.groups.push(node);
        }
        Ok(())
    }

    fn update(&self, cx: &Context, selected: &[usize]) -> Result<(), JsValue> {
        let marks = selected
            .iter()
            .filter_map(|&index| self.marks.get(index)?.as_ref().copied())
            .collect::<Vec<_>>();
        let runs = linked(&self.text, &self.links, &marks);
        for (host, group) in self
            .groups
            .iter()
            .zip(runs.chunk_by(|first, next| first.link == next.link))
        {
            let active = group[0].link.is_some_and(|index| {
                self.pieces[index]
                    .quotes
                    .iter()
                    .any(|id| selected.contains(id))
            });
            host.class_list().toggle_with_force("is-active", active)?;
            host.set_text_content(None);
            for run in group {
                if run.marked.is_some() {
                    let mark = cx.add(host, "mark", "explain-chosen")?;
                    cx.prose.append(&mark, &run.segments)?;
                } else {
                    cx.prose.append(host, &run.segments)?;
                }
            }
        }
        Ok(())
    }
}

fn rank(relation: &str) -> u8 {
    match relation {
        "mismatch" => 3,
        "unresolved" => 2,
        "equivalent" => 1,
        _ => 0,
    }
}
