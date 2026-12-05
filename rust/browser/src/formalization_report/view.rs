use super::{Fragment, Pane, Selection};
use crate::{
    archive_chrome::lucide_icon,
    archive_export::download_archive_text,
    background_review::render_background_review,
    browser_prose::Prose,
    correspondence_view::{CorrespondenceView, aspect_label, relation_label},
    formalization_evidence_view::render_evidence,
    formalization_quotes::{Piece, Quote, Source, pieces, whole_quote_indices},
    rich_prose::{Range, linked},
    workbench_messages::translate,
};
use js_sys::{Array, Date, Function, Intl::DateTimeFormat, JSON, Object, Reflect};
use serde::Deserialize;
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element};

fn get(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn list(values: &[usize]) -> String {
    values
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn date_formatter(english: bool) -> Result<Function, JsValue> {
    let options = Object::new();
    for (key, value) in [
        ("year", "numeric"),
        ("month", "long"),
        ("day", "numeric"),
        ("hour", "2-digit"),
        ("minute", "2-digit"),
    ] {
        Reflect::set(&options, &key.into(), &value.into())?;
    }
    Reflect::set(&options, &"hour12".into(), &JsValue::FALSE)?;
    let locale = if english { "en-US" } else { "zh-CN" };
    Ok(DateTimeFormat::new(&Array::of1(&locale.into()), &options).format())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pair {
    original: String,
    original_start: Option<usize>,
    original_end: Option<usize>,
    lean: Vec<Value>,
    aspect: String,
    relation: String,
}

impl Pair {
    fn rank(&self) -> u8 {
        match self.relation.as_str() {
            "mismatch" => 3,
            "unresolved" => 2,
            "equivalent" => 1,
            _ => 0,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Data {
    original: String,
    statement: String,
    correspondences: Vec<Pair>,
    targets: Vec<Target>,
    problem_id: String,
    semantic_review: Option<String>,
    reviews: Vec<Value>,
}

#[derive(Deserialize)]
struct Target {
    name: String,
}

struct Original {
    text: String,
    pieces: Vec<Piece>,
    links: Vec<Range>,
    marks: Vec<Option<Range>>,
    groups: Vec<Element>,
}

impl Original {
    fn new(data: &Data) -> Self {
        let quotes = data
            .correspondences
            .iter()
            .map(|pair| pair.original_start.map(|_| pair.original.as_str()));
        let hidden = whole_quote_indices(&data.original, quotes);
        let source = Source::new(&data.original);
        let quotes = data
            .correspondences
            .iter()
            .enumerate()
            .map(|(index, pair)| {
                Some(Quote {
                    start: pair.original_start?,
                    end: pair.original_end?,
                    placed: !pair.lean.is_empty(),
                    hidden: hidden.contains(&index),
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
            text: data.original.clone(),
            pieces,
            links,
            marks,
            groups: Vec::new(),
        }
    }

    fn mount(&mut self, view: &View, host: &Element, pairs: &[Pair]) -> Result<(), JsValue> {
        // Every link keeps its focusable node. Marking a different range only changes its children.
        for group in linked(&self.text, &self.links, &[]).chunk_by(|a, b| a.link == b.link) {
            let node = view.add(host, "span", "")?;
            if let Some(index) = group[0].link {
                let piece = &self.pieces[index];
                let items = piece.quotes.iter().map(|&index| &pairs[index]);
                let weakest = items.clone().max_by_key(|item| item.rank()).unwrap();
                let mut titles = Vec::new();
                for pair in items {
                    let title = format!(
                        "{} · {}",
                        view.t(aspect_label(&pair.aspect), &[]),
                        view.t(relation_label(&pair.relation).0, &[]),
                    );
                    if !titles.contains(&title) {
                        titles.push(title);
                    }
                }
                if !piece.wider.is_empty() {
                    titles.push(view.t("再点一次，选中包含它的更长片段", &[]));
                    let levels = piece
                        .wider
                        .iter()
                        .map(|level| list(level))
                        .collect::<Vec<_>>();
                    node.set_attribute("data-wider", &levels.join(";"))?;
                }
                node.set_class_name(&format!("explain-link is-{}", weakest.relation));
                node.set_attribute("role", "button")?;
                node.set_attribute("tabindex", "0")?;
                node.set_attribute("title", &titles.join("\n"))?;
                node.set_attribute("data-action", "correspondence")?;
                node.set_attribute("data-correspondence", &list(&piece.quotes))?;
            }
            self.groups.push(node);
        }
        Ok(())
    }

    fn draw(&self, view: &View, active: &[usize]) -> Result<(), JsValue> {
        let marks = active
            .iter()
            .filter_map(|&index| self.marks.get(index)?.as_ref().copied())
            .collect::<Vec<_>>();
        let runs = linked(&self.text, &self.links, &marks);
        for (host, group) in self
            .groups
            .iter()
            .zip(runs.chunk_by(|a, b| a.link == b.link))
        {
            let chosen = group[0].link.is_some_and(|index| {
                self.pieces[index]
                    .quotes
                    .iter()
                    .any(|id| active.contains(id))
            });
            host.class_list().toggle_with_force("is-active", chosen)?;
            host.set_text_content(None);
            for run in group {
                if run.marked.is_some() {
                    let mark = view.add(host, "mark", "explain-chosen")?;
                    view.typesetter.append(&mark, &run.segments)?;
                } else {
                    view.typesetter.append(host, &run.segments)?;
                }
            }
        }
        let _ = view.typesetter.settle();
        Ok(())
    }
}

fn encode(value: &impl serde::Serialize) -> Result<String, JsValue> {
    serde_json::to_string(value).map_err(|error| JsValue::from_str(&error.to_string()))
}

struct Mounted {
    digest: String,
    statement: String,
    direct: bool,
    reviews: usize,
    notice: Element,
    background: Element,
    background_markup: String,
    lean_button: Element,
    prose_button: Element,
    original: Original,
    pairs: Option<CorrespondenceView>,
    pair_data: String,
    chosen: Option<CorrespondenceView>,
    active: Vec<usize>,
}

type Translate = Closure<dyn Fn(String, JsValue, JsValue) -> String>;
type Rich = Closure<dyn Fn(Element, JsValue)>;
type DateLabel = Closure<dyn Fn(String) -> String>;

pub(super) struct View {
    document: Document,
    toolbar: Element,
    chosen: Element,
    prose: Element,
    english: bool,
    typesetter: Rc<Prose>,
    translate: Translate,
    rich: Rich,
    date: DateLabel,
    no_icon: Closure<dyn Fn(Element)>,
    mounted: Option<Mounted>,
}

impl View {
    pub(super) fn new(
        toolbar: Element,
        chosen: Element,
        prose: Element,
        english: bool,
    ) -> Result<Self, JsValue> {
        let document = toolbar.owner_document().ok_or("Missing report document")?;
        let window = document.default_view().ok_or("Missing report window")?;
        let typesetter = Prose::workbench(window, document.clone())?;
        let translate = Translate::new(move |key: String, first: JsValue, second: JsValue| {
            let args = [first, second]
                .iter()
                .filter_map(JsValue::as_string)
                .collect::<Vec<_>>();
            translate(
                english,
                &key,
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
            )
        });
        let rich = Rich::new({
            let typesetter = Rc::clone(&typesetter);
            move |element: Element, text: JsValue| {
                let result =
                    typesetter.render_route(&element, &text.as_string().unwrap_or_default(), false);
                if let Err(error) = result {
                    wasm_bindgen::throw_val(error);
                }
            }
        });
        let format = date_formatter(english)?;
        let date = DateLabel::new(move |value: String| {
            let date = Date::new(&value.as_str().into());
            if date.get_time().is_finite() {
                format
                    .call1(&JsValue::UNDEFINED, &date)
                    .ok()
                    .and_then(|label| label.as_string())
                    .unwrap_or(value)
            } else {
                value
            }
        });
        Ok(Self {
            document,
            toolbar,
            chosen,
            prose,
            english,
            typesetter,
            translate,
            rich,
            date,
            no_icon: Closure::new(|_: Element| {}),
            mounted: None,
        })
    }

    fn t(&self, key: &str, args: &[&str]) -> String {
        translate(self.english, key, args)
    }

    fn add(&self, parent: &Element, tag: &str, class: &str) -> Result<Element, JsValue> {
        let node = self.document.create_element(tag)?;
        node.set_class_name(class);
        parent.append_child(&node)?;
        Ok(node)
    }

    fn write(
        &self,
        parent: &Element,
        tag: &str,
        class: &str,
        content: &str,
    ) -> Result<Element, JsValue> {
        let node = self.add(parent, tag, class)?;
        node.set_text_content(Some(content));
        Ok(node)
    }

    fn name(&self, host: &Element, name: &str) -> Result<(), JsValue> {
        let code = self.add(host, "code", "")?;
        code.set_attribute("translate", "no")?;
        for (index, part) in name.split_inclusive(['.', '_']).enumerate() {
            if index > 0 {
                self.add(&code, "wbr", "")?;
            }
            code.append_child(&self.document.create_text_node(part))?;
        }
        Ok(())
    }

    fn icon(&self, host: &Element, icon: &str) -> Result<(), JsValue> {
        if let Some(icon) = lucide_icon(&self.document, icon)? {
            host.append_child(&icon)?;
        }
        Ok(())
    }

    fn pane_button(&self, host: &Element, pane: &str, label: &str) -> Result<Element, JsValue> {
        let button = self.write(host, "button", "", label)?;
        button.set_attribute("type", "button")?;
        button.set_attribute("data-action", "pane")?;
        button.set_attribute("data-pane", pane)?;
        Ok(button)
    }

    fn correspondence(
        &self,
        host: Element,
        mode: &str,
        data: &str,
    ) -> Result<CorrespondenceView, JsValue> {
        CorrespondenceView::new(
            host,
            mode,
            data,
            self.translate.as_ref().unchecked_ref::<Function>().clone(),
            self.rich.as_ref().unchecked_ref::<Function>().clone(),
            self.no_icon.as_ref().unchecked_ref::<Function>().clone(),
        )
    }

    fn clear(&self) {
        self.toolbar.set_text_content(None);
        self.chosen.set_text_content(None);
        self.prose.set_text_content(None);
    }

    fn mount(&self, raw: &JsValue, digest: String) -> Result<Mounted, JsValue> {
        self.clear();
        let json = String::from(JSON::stringify(raw)?);
        let value: Value =
            serde_json::from_str(&json).map_err(|error| JsValue::from_str(&error.to_string()))?;
        let data: Data = serde_json::from_value(value.clone())
            .map_err(|error| JsValue::from_str(&error.to_string()))?;

        let target = self.add(&self.toolbar, "div", "explain-target")?;
        let label = if data.targets.len() > 1 {
            self.t("目标定理 ({0})", &[&data.targets.len().to_string()])
        } else {
            self.t("目标定理", &[])
        };
        self.write(&target, "span", "explain-target-label", &label)?;
        for item in &data.targets {
            self.name(&target, &item.name)?;
        }
        let download = self.add(&self.toolbar, "button", "text-button")?;
        download.set_attribute("type", "button")?;
        download.set_attribute("data-download-statement", "")?;
        download.set_attribute("data-action", "download-statement")?;
        self.icon(&download, "download")?;
        download.append_child(&self.document.create_text_node(&self.t("下载 Lean", &[])))?;
        let switcher = self.add(&self.toolbar, "div", "source-switch explain-pane-switch")?;
        switcher.set_attribute("role", "group")?;
        switcher.set_attribute("aria-label", &self.t("显示的一侧", &[]))?;
        let lean_button = self.pane_button(&switcher, "lean", "Lean")?;
        let prose_button = self.pane_button(&switcher, "prose", &self.t("原题", &[]))?;

        let article = self.add(&self.prose, "article", "explain-document")?;
        let notice = self.add(&article, "p", "explain-notice")?;
        let direct = data.semantic_review.as_deref() == Some("not-performed");
        self.icon(
            &notice,
            if direct {
                "circle-check"
            } else {
                "triangle-alert"
            },
        )?;
        let notice = self.add(&notice, "span", "")?;
        let background = self.add(&article, "section", "explain-section background-review")?;
        background.set_attribute("hidden", "")?;

        let original_id = "formal-original-heading";
        let section = self.add(&article, "section", "explain-section formal-problem")?;
        section.set_attribute("aria-labelledby", original_id)?;
        let header = self.add(&section, "header", "explain-section-head")?;
        let meta = self.add(&header, "div", "explain-section-meta")?;
        self.name(&meta, &data.problem_id)?;
        self.write(&header, "h3", "", &self.t("原题", &[]))?
            .set_id(original_id);
        let host = self.add(&section, "p", "explain-rich formal-original")?;
        let mut original = Original::new(&data);
        original.mount(self, &host, &data.correspondences)?;
        original.draw(self, &[])?;
        if original
            .pieces
            .iter()
            .any(|piece| !data.correspondences[piece.quote].lean.is_empty())
        {
            let note = self.add(&section, "p", "formal-note")?;
            self.icon(&note, "locate-fixed")?;
            let label = if original.pieces.iter().any(|piece| !piece.wider.is_empty()) {
                "点原文中划线的片段，标出审核模型认定与它对应的 Lean，再点一次，选中包含它的更长片段；点 Lean 的一行，找出写在这一行的对照。"
            } else {
                "点原文中划线的片段，标出审核模型认定与它对应的 Lean；点 Lean 的一行，找出写在这一行的对照。"
            };
            self.write(&note, "span", "", &self.t(label, &[]))?;
        }

        let pair_data = encode(&json!({
            "original": data.original,
            "statement": data.statement,
            "correspondences": value["correspondences"],
        }))?;
        let pairs = if data.correspondences.is_empty() {
            None
        } else {
            let id = "formal-correspondence-heading";
            let section = self.add(&article, "section", "explain-section")?;
            section.set_attribute("aria-labelledby", id)?;
            let header = self.add(&section, "header", "explain-section-head")?;
            self.write(
                &header,
                "h3",
                "",
                &self.t(
                    "原题与 Lean 陈述的对照 ({0})",
                    &[&data.correspondences.len().to_string()],
                ),
            )?
            .set_id(id);
            let host = self.add(&section, "ol", "")?;
            Some(self.correspondence(host, "pairs", &pair_data)?)
        };
        let evidence = self.add(&article, "div", "formal-evidence")?;
        render_evidence(
            &evidence,
            &value,
            self.translate.as_ref().unchecked_ref::<Function>().clone(),
            self.rich.as_ref().unchecked_ref::<Function>().clone(),
            self.date.as_ref().unchecked_ref::<Function>().clone(),
        )?;
        Ok(Mounted {
            digest,
            statement: data.statement,
            direct,
            reviews: data.reviews.len(),
            notice,
            background,
            background_markup: String::new(),
            lean_button,
            prose_button,
            original,
            pairs,
            pair_data,
            chosen: None,
            active: Vec::new(),
        })
    }

    pub(super) fn draw(
        &mut self,
        report: &JsValue,
        selection: &Selection,
        confirmed: bool,
    ) -> Result<(), JsValue> {
        if report.is_undefined() || report.is_null() {
            if self.mounted.take().is_some() {
                self.clear();
            }
            return Ok(());
        }
        let digest = get(report, "evidenceSha256")
            .as_string()
            .unwrap_or_default();
        let mut mounted = match self.mounted.take() {
            Some(mounted) if mounted.digest == digest => mounted,
            _ => self.mount(report, digest)?,
        };
        let result = self.update(&mut mounted, report, selection, confirmed);
        self.mounted = Some(mounted);
        result
    }

    fn update(
        &self,
        view: &mut Mounted,
        report: &JsValue,
        selection: &Selection,
        confirmed: bool,
    ) -> Result<(), JsValue> {
        for (button, active) in [
            (&view.lean_button, matches!(selection.pane, Pane::Lean)),
            (&view.prose_button, matches!(selection.pane, Pane::Prose)),
        ] {
            button.set_attribute("aria-pressed", if active { "true" } else { "false" })?;
        }
        let notice = if view.direct {
            self.t("Lean 编译通过。证明仍需独立验收。", &[])
        } else if confirmed {
            self.t("你已确认此陈述作为研究原题。证明仍需独立验收。", &[])
        } else {
            self.t(
                "这份 Lean 陈述由模型写出。另一个模型只看 Lean，把它译回数学；{0} 个审核模型拿原题逐项对照 Lean 陈述和这份回译后才通过，未经人工审阅。Lean 只检查了陈述能编译，没有检查它是否忠实于原题。",
                &[&view.reviews.to_string()],
            )
        };
        if view.notice.text_content().as_deref() != Some(&notice) {
            view.notice.set_text_content(Some(&notice));
        }
        let review = get(report, "backgroundReview");
        let markup = render_background_review(
            &review,
            false,
            self.english,
            self.translate.as_ref().unchecked_ref(),
        );
        if view.background_markup != markup {
            if markup.is_empty() {
                view.background.set_attribute("hidden", "")?;
                view.background.remove_attribute("data-background-review")?;
            } else {
                view.background.remove_attribute("hidden")?;
                view.background.set_attribute(
                    "data-background-review",
                    &get(&review, "status").as_string().unwrap_or_default(),
                )?;
            }
            view.background.set_inner_html(&markup);
            view.background_markup = markup;
        }
        if view.active != selection.active {
            view.original.draw(self, &selection.active)?;
            if let Some(pairs) = &view.pairs {
                let active = selection
                    .active
                    .iter()
                    .map(|&index| index as u32)
                    .collect::<Vec<_>>();
                pairs.set_active(&active)?;
            }
            view.active.clone_from(&selection.active);
        }
        if let Some(step) = selection.fragment.as_ref().map(Fragment::step)
            && !step.indices.is_empty()
        {
            if view.chosen.is_none() {
                let host = self.add(&self.chosen, "div", "")?;
                host.set_attribute("style", "display:contents")?;
                view.chosen = Some(self.correspondence(host, "chosen", &view.pair_data)?);
            }
            let indices = step
                .indices
                .iter()
                .map(|&index| index as u32)
                .collect::<Vec<_>>();
            view.chosen
                .as_ref()
                .unwrap()
                .show_chosen(&indices, step.level, step.levels)?;
        } else if view.chosen.take().is_some() {
            self.chosen.set_text_content(None);
        }
        Ok(())
    }

    pub(super) fn download(&self) -> Result<(), JsValue> {
        if let Some(view) = &self.mounted {
            download_archive_text(
                &theoremos_lean_source::outline::file_name(&view.statement, "-problem"),
                &view.statement,
                "text/plain;charset=utf-8",
            )?;
        }
        Ok(())
    }
}
