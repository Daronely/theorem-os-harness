use super::{Reader, StepRef, data, field, present, ref_of, text};
use js_sys::{Array, JSON};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, mem};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    Element, FocusOptions, HtmlDetailsElement, HtmlElement, PopStateEvent, Url, UrlSearchParams,
    css,
};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum EntryKind {
    Place,
    Jump,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Entry {
    explain: EntryKind,
    target: String,
    language: String,
    depth: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<Place>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unfold: Option<bool>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Place {
    prose: f64,
    lean: f64,
    pane: Pane,
    #[serde(skip_serializing_if = "Option::is_none")]
    compare: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    active: Option<StepRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gap: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<Detail>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    contents: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    rail: Option<RailPlace>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    opened: BTreeSet<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_from: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mainline: Option<MainlinePlace>,
    #[serde(rename = "use", skip_serializing_if = "Option::is_none")]
    citation: Option<CitationPlace>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Pane {
    Lean,
    Prose,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Detail {
    Outline,
    Steps,
}

#[derive(Serialize, Deserialize)]
struct RailPlace {
    target: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    reading: Option<ReadingPlace>,
}

#[derive(Serialize, Deserialize)]
struct ReadingPlace {
    #[serde(rename = "ref")]
    reference: StepRef,
    offset: f64,
}

#[derive(Serialize, Deserialize)]
struct MainlinePlace {
    stage: String,
    section: u32,
}

#[derive(Serialize, Deserialize)]
struct CitationPlace {
    section: String,
    step: String,
    #[serde(rename = "use")]
    name: String,
}

fn entry_of(value: &JsValue) -> Option<Entry> {
    if !present(value) {
        return None;
    }
    serde_json::from_str(&JSON::stringify(value).ok()?.as_string()?).ok()
}

fn encode(entry: &Entry) -> Result<JsValue, JsValue> {
    let json = serde_json::to_string(entry).map_err(|error| error.to_string())?;
    JSON::parse(&json)
}

fn focus(element: &HtmlElement) -> Result<(), JsValue> {
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    element.focus_with_options(&options)
}

impl Reader {
    pub(super) fn anchor_of(&self, reference: StepRef) -> Option<HtmlElement> {
        let section = reference.section;
        let selector = match reference.step {
            Some(step) => format!(r#"[data-anchor="{section}"][data-step="{step}"]"#),
            None => format!(r#"[data-anchor="{section}"]:not([data-step])"#),
        };
        self.prose
            .query_selector(&selector)
            .ok()
            .flatten()?
            .dyn_into()
            .ok()
    }

    /// A pixel position alone points to different text after a column reflows.
    pub(super) fn reading_position(&self) -> Result<Option<(HtmlElement, f64)>, JsValue> {
        if self.prose.scroll_top() == 0 {
            return Ok(None);
        }
        let view = self.prose.get_bounding_client_rect();
        let anchors = self.prose.query_selector_all(
            ".explain-document :is([data-anchor], h1, h2, p, summary, .formal-original)",
        )?;
        for index in 0..anchors.length() {
            if let Some(anchor) = anchors
                .item(index)
                .and_then(|item| item.dyn_into::<HtmlElement>().ok())
            {
                let bounds = anchor.get_bounding_client_rect();
                if bounds.height() > 0.0
                    && bounds.bottom() > view.top()
                    && bounds.top() < view.bottom()
                {
                    return Ok(Some((anchor, bounds.top() - view.top())));
                }
            }
        }
        Ok(None)
    }

    pub(super) fn restore_reading_anchor(&self, anchor: &Element, offset: f64) {
        let bounds = anchor.get_bounding_client_rect();
        // Keep at least one line visible if the clipped paragraph became shorter after reflow.
        let visible_offset = offset.max((24.0 - bounds.height()).min(0.0));
        let top = bounds.top() - self.prose.get_bounding_client_rect().top();
        self.prose.set_scroll_top(
            (top + f64::from(self.prose.scroll_top()) - visible_offset).round() as i32,
        );
    }

    pub(super) fn write_link(&self) -> Result<(), JsValue> {
        let place = UrlSearchParams::new()?;
        if let Some(reference) = self.active {
            let name = text(&self.sections().get(reference.section), "name");
            if !name.is_empty() {
                place.set("at", &name);
                if let Some(step) = reference.step {
                    place.set("step", &(u64::from(step) + 1).to_string());
                }
            }
        }
        if self.outline {
            place.set("view", "outline");
        }
        if let Some(node) = &self.node {
            place.set("node", node);
        }
        let address = Url::new(&self.window.location().href()?)?;
        address.set_hash(&String::from(place.to_string()));
        // Offline files may not have a writable history in every browser.
        let history = self.window.history()?;
        let _ = history.replace_state_with_url(&history.state()?, "", Some(&address.href()));
        Ok(())
    }

    fn sections(&self) -> Array {
        field(&self.explained, "sections")
            .dyn_into::<Array>()
            .unwrap_or_default()
    }

    pub(super) fn open_linked(&mut self) -> Result<(), JsValue> {
        let linked = mem::take(&mut self.linked);
        let fragment = linked.trim_start_matches('#');
        let place = UrlSearchParams::new_with_str(fragment)?;
        let previous_anchor = fragment
            .strip_prefix("explain-section-")
            .filter(|index| !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit()));
        if place.get("view").as_deref() == Some("outline") {
            self.outline = true;
        }
        if let Some(node) = place.get("node") {
            self.node = Some(node);
            self.route_open = true;
        }
        let sections = self.sections();
        let section = if let Some(anchor) = previous_anchor {
            anchor.parse::<u32>().ok()
        } else {
            place.get("at").and_then(|name| {
                sections
                    .iter()
                    .position(|item| text(&item, "name") == name)
                    .and_then(|index| u32::try_from(index).ok())
            })
        };
        let Some(section) = section.filter(|&index| index < sections.length()) else {
            if previous_anchor.is_some()
                || place.has("at")
                || place.has("node")
                || place.has("view")
            {
                self.write_link()?;
            }
            return self.draw();
        };
        let step = place
            .get("step")
            .and_then(|value| value.parse::<u32>().ok())
            .and_then(|value| value.checked_sub(1))
            .filter(|&index| {
                field(&sections.get(section), "steps")
                    .dyn_into::<Array>()
                    .ok()
                    .is_some_and(|steps| index < steps.length())
            });
        let reference = StepRef {
            section,
            step,
            statement: false,
        };
        self.opened.insert(section);
        self.select(reference, false, None, Vec::new())?;
        let line = self.ref_start(reference);
        self.frame(move |reader| {
            if let Some(line) = line.filter(|_| !reader.narrow()) {
                reader.reveal_line(line, None)?;
            }
            Ok(())
        })
    }

    pub(super) fn jump(&mut self, action: &Element, keyboard: bool) -> Result<(), JsValue> {
        let Ok(section) = data(action, "target").parse::<u32>() else {
            return Ok(());
        };
        if section >= self.sections().length() {
            return Ok(());
        }
        let kind = data(action, "action");
        let from_citation = kind == "use";
        let from_contents = kind == "contents-jump";
        let from_rail = kind == "contents-rail-jump";
        let rail = if from_rail {
            let reading = self
                .reading_position()?
                .and_then(|(anchor, _)| anchor.closest("[data-anchor]").ok().flatten())
                .and_then(|anchor| {
                    let reference = ref_of(&anchor)?;
                    Some(ReadingPlace {
                        reference,
                        offset: anchor.get_bounding_client_rect().top()
                            - self.prose.get_bounding_client_rect().top(),
                    })
                });
            self.pane_lean = false;
            Some(RailPlace {
                target: section,
                reading,
            })
        } else {
            None
        };
        let place = Place {
            prose: f64::from(self.prose.scroll_top()),
            lean: f64::from(self.lean_scroll.scroll_top()),
            pane: if self.pane_lean {
                Pane::Lean
            } else {
                Pane::Prose
            },
            compare: Some(self.compare),
            active: self.active,
            gap: self.gap,
            detail: Some(if self.outline {
                Detail::Outline
            } else {
                Detail::Steps
            }),
            contents: from_contents,
            rail,
            opened: if self.outline {
                self.opened.clone()
            } else {
                BTreeSet::new()
            },
            next_from: (kind == "section-next")
                .then(|| data(action, "section").parse().ok())
                .flatten(),
            mainline: (kind == "mainline-jump").then(|| MainlinePlace {
                stage: data(action, "stage"),
                section,
            }),
            citation: from_citation.then(|| CitationPlace {
                section: data(action, "section"),
                step: data(action, "step"),
                name: data(action, "use"),
            }),
        };
        let from = Entry {
            explain: EntryKind::Place,
            target: self.target.clone(),
            language: self.language.clone(),
            depth: self.depth,
            place: Some(place),
            section: None,
            unfold: None,
        };
        let to = Entry {
            explain: EntryKind::Jump,
            target: from.target.clone(),
            language: from.language.clone(),
            depth: self.depth.saturating_add(1),
            place: None,
            section: Some(section),
            unfold: Some(!from_citation),
        };
        let history = self.window.history()?;
        // A file with disabled history can still jump in the current page.
        if history
            .replace_state_with_url(&encode(&from)?, "", None)
            .is_ok()
            && history.push_state_with_url(&encode(&to)?, "", None).is_ok()
        {
            self.depth = to.depth;
        }
        if from_contents {
            self.dialog = None;
        }
        self.show_declaration(section, !from_citation)?;
        if keyboard || from_contents || from_rail {
            self.frame(move |reader| {
                if let Some(element) = reader
                    .document
                    .get_element_by_id(&format!("explain-section-{section}"))
                    .and_then(|element| element.dyn_into::<HtmlElement>().ok())
                {
                    focus(&element)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    pub(super) fn show_declaration(&mut self, section: u32, unfold: bool) -> Result<(), JsValue> {
        if section >= self.sections().length() {
            return self.draw();
        }
        if unfold {
            self.opened.insert(section);
        }
        let reference = StepRef {
            section,
            step: None,
            statement: false,
        };
        self.select(reference, false, None, Vec::new())?;
        if unfold && !self.narrow() {
            let line = self.ref_start(reference);
            self.frame(move |reader| {
                if let Some(line) = line {
                    reader.reveal_line(line, None)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    fn restore(&mut self, place: Place) -> Result<(), JsValue> {
        self.active = place.active;
        self.gap = place.gap;
        self.chosen.clear();
        self.pinned.clear();
        if let Some(lean) = &mut self.lean {
            lean.reset_fragment();
        }
        if let Some(detail) = place.detail {
            self.outline = matches!(detail, Detail::Outline);
        }
        self.opened = place.opened;
        if self.narrow() {
            self.pane_lean = matches!(place.pane, Pane::Lean);
        } else if let Some(compare) = place.compare {
            self.compare = compare;
        }
        self.draw()?;
        self.mark_use(None)?;
        let refocus = self.returning;
        self.frame(move |reader| {
            if let Some(lean) = &reader.lean {
                lean.hold_scroll_sync();
            }
            let from_contents = place.contents || place.rail.is_some();
            let rail_origin = if let Some(rail) = &place.rail
                && reader
                    .lean
                    .as_ref()
                    .is_some_and(|lean| lean.contents_visible())
            {
                reader
                    .contents
                    .query_selector(&format!(r#"[data-target="{}"]"#, rail.target))?
            } else {
                None
            };
            let selector = if from_contents {
                r#"[data-action="contents"]"#.to_owned()
            } else if let Some(citation) = &place.citation {
                format!(
                    r#"[data-action="use"][data-section="{}"][data-step="{}"][data-use="{}"]"#,
                    css::escape(&citation.section),
                    css::escape(&citation.step),
                    css::escape(&citation.name),
                )
            } else if let Some(mainline) = &place.mainline {
                format!(
                    r#"[data-action="mainline-jump"][data-stage="{}"][data-target="{}"]"#,
                    css::escape(&mainline.stage),
                    mainline.section,
                )
            } else if let Some(section) = place.next_from {
                format!(r#"[data-action="section-next"][data-section="{section}"]"#)
            } else {
                r#"[data-action="proof-jump"]"#.to_owned()
            };
            let origin = if let Some(origin) = &rail_origin {
                Some(origin.clone())
            } else if from_contents {
                reader.head.query_selector(&selector)?
            } else {
                reader.prose.query_selector(&selector)?
            };
            if place.mainline.is_some()
                && let Some(details) = origin
                    .as_ref()
                    .and_then(|control| control.closest("details").ok().flatten())
                    .and_then(|details| details.dyn_into::<HtmlDetailsElement>().ok())
            {
                details.set_open(true);
            }
            if let Some(reading) = place.rail.and_then(|rail| rail.reading)
                && let Some(anchor) = reader.anchor_of(reading.reference)
            {
                reader.restore_reading_anchor(&anchor, reading.offset);
            } else {
                reader.prose.set_scroll_top(place.prose.round() as i32);
            }
            reader.lean_scroll.set_scroll_top(place.lean.round() as i32);
            let focused = reader.document.active_element();
            if refocus
                || focused.as_ref().is_none_or(|focused| {
                    reader
                        .document
                        .body()
                        .is_some_and(|body| body.unchecked_ref::<Element>() == focused)
                        || reader.prose.contains(Some(focused))
                })
            {
                if let Some(rail_origin) = rail_origin
                    && let Some(lean) = &reader.lean
                    && let Some(list) = reader.contents.query_selector(".explain-rail-list")?
                {
                    lean.reveal_contents_item(&list, &rail_origin);
                }
                if let Some(control) =
                    origin.and_then(|origin| origin.dyn_into::<HtmlElement>().ok())
                {
                    focus(&control)?;
                }
            }
            Ok(())
        })
    }

    fn apply_entry(&mut self, entry: Entry) -> Result<(), JsValue> {
        self.depth = entry.depth;
        let result = if let Some(place) = entry.place {
            self.restore(place)
        } else if let Some(section) = entry.section {
            self.show_declaration(section, entry.unfold.unwrap_or_default())
        } else {
            self.draw()
        };
        self.returning = false;
        result
    }

    /// Hosted target changes replace the document asynchronously. Wait for that document
    /// before looking up a heading or restoring its scroll position.
    pub(super) fn restore_pending_navigation(&mut self) -> Result<bool, JsValue> {
        if present(&self.explained)
            && let Some(entry) = self.pending_navigation.take()
        {
            self.apply_entry(entry)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn popstate(&mut self, event: PopStateEvent) -> Result<(), JsValue> {
        let entry = entry_of(&event.state());
        let address = UrlSearchParams::new_with_str(&self.window.location().search()?)?;
        if self.dialog.as_deref() == Some("contents") {
            self.dialog = None;
        }
        self.pending_navigation = None;
        let (target, language) = if let Some(entry) = &entry {
            (entry.target.clone(), entry.language.clone())
        } else if self.offline {
            (self.target.clone(), self.language.clone())
        } else {
            (
                address.get("target").unwrap_or_else(|| self.target.clone()),
                address
                    .get("language")
                    .filter(|language| matches!(language.as_str(), "zh" | "en"))
                    .unwrap_or_else(|| self.language.clone()),
            )
        };
        if entry.is_some() {
            self.linked.clear();
        }
        self.depth = entry.as_ref().map_or(0, |entry| entry.depth);
        if target != self.target || language != self.language {
            self.pending_navigation = entry;
            if self.pending_navigation.is_none() {
                self.returning = false;
            }
            self.open_explanation(target, language)
        } else if let Some(entry) = entry {
            if present(&self.explained) {
                self.apply_entry(entry)
            } else {
                self.pending_navigation = Some(entry);
                self.draw()
            }
        } else {
            self.returning = false;
            self.draw()
        }
    }

    pub(super) fn hashchange(&mut self) -> Result<(), JsValue> {
        if entry_of(&self.window.history()?.state()?).is_some() {
            return Ok(());
        }
        self.linked = self.window.location().hash()?;
        if self.linked.is_empty() {
            Ok(())
        } else {
            self.draw()
        }
    }

    pub(super) fn choose(&mut self, target: String, language: String) -> Result<(), JsValue> {
        if !self.offline {
            let params = UrlSearchParams::new()?;
            params.set("run", &self.run_id);
            params.set("target", &target);
            params.set("language", &language);
            let address = format!("?{}", String::from(params.to_string()));
            let _ =
                self.window
                    .history()?
                    .replace_state_with_url(&JsValue::NULL, "", Some(&address));
        }
        self.depth = 0;
        self.pending_navigation = None;
        self.returning = false;
        self.open_explanation(target, language)
    }
}
