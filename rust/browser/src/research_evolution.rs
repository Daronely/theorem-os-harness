use crate::{
    browser::Listener, markup_text::escape_html as escape, research_inbox::stamp,
    research_page::element,
};
use js_sys::Function;
use serde::Deserialize;
use std::{cell::RefCell, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlSelectElement};

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct ObservationRef {
    sequence: u64,
    state_digest: String,
}

impl ObservationRef {
    fn key(&self) -> String {
        format!("{}:{}", self.sequence, self.state_digest)
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Moment {
    #[serde(flatten)]
    reference: ObservationRef,
    observed_at: String,
    tasks: u64,
    changes: Changes,
}

#[derive(Deserialize, PartialEq)]
struct Changes {
    added: u64,
    changed: u64,
    removed: u64,
    checks: u64,
    human: u64,
}

#[derive(Deserialize)]
struct Update {
    moments: Option<Vec<Moment>>,
    selected: Option<ObservationRef>,
    error: Option<String>,
    loading: bool,
}

fn text<'a>(english: bool, zh: &'a str, en: &'a str) -> &'a str {
    if english { en } else { zh }
}

#[wasm_bindgen]
pub struct ResearchEvolution {
    root: Element,
    select: HtmlSelectElement,
    english: bool,
    moments: Rc<RefCell<Option<Vec<Moment>>>>,
    _listeners: [Listener; 3],
}

#[wasm_bindgen]
impl ResearchEvolution {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        choose: Function,
        refresh: Function,
    ) -> Result<Self, JsValue> {
        let label = |zh, en| text(english, zh, en);
        root.set_inner_html(&format!(
            r#"<div class="research-evolution-heading">
<h3>{heading}</h3><button type="button" class="text-button" data-evolution-refresh>{refresh_label}</button>
</div><p class="research-error" role="alert" hidden></p><p role="status" hidden>{loading}</p>
<label hidden>{reading}<select data-evolution-moment></select></label>
<p data-evolution-empty hidden>{empty}</p>
<div data-evolution-summary hidden><p>{historical}</p><p class="research-evolution-changes"></p>
<button type="button" class="button" data-evolution-live>{live}</button></div>"#,
            heading = label("这次尝试如何演变", "How this attempt evolved"),
            refresh_label = label("刷新保存记录", "Refresh saved records"),
            loading = label(
                "正在读取计划、任务与检查的保存时点…",
                "Loading saved moments of the plan, tasks and checks…",
            ),
            reading = label("阅读时点", "Reading moment"),
            empty = label(
                "这次尝试还没有保存路线快照。",
                "No route snapshot has been saved for this attempt yet.",
            ),
            historical = label(
                "正在阅读保存时点，路线、推导和检查来自同一份记录。完整原题的最终验收请查看当前记录。",
                "The route, derivations and checks below come from this saved moment. Return to the current record for final acceptance of the complete problem.",
            ),
            live = label("回到当前记录", "Return to the current record"),
        ));
        let select: HtmlSelectElement = element(&root, "select")?.dyn_into()?;
        let moments = Rc::new(RefCell::new(None::<Vec<Moment>>));
        let change = {
            let select = select.clone();
            let moments = moments.clone();
            let choose = choose.clone();
            Listener::new(select.clone().into(), "change", move |_| {
                let key = select.value();
                let reference = moments.borrow().as_ref().and_then(|items| {
                    items
                        .iter()
                        .find(|item| item.reference.key() == key)
                        .map(|item| item.reference.clone())
                });
                if let Some(reference) = reference {
                    let _ = choose.call2(
                        &JsValue::UNDEFINED,
                        &(reference.sequence as f64).into(),
                        &reference.state_digest.into(),
                    );
                } else {
                    let _ = choose.call0(&JsValue::UNDEFINED);
                }
            })?
        };
        let live = Listener::new(
            element(&root, "[data-evolution-live]")?.into(),
            "click",
            move |_| {
                let _ = choose.call0(&JsValue::UNDEFINED);
            },
        )?;
        let retry = Listener::new(
            element(&root, "[data-evolution-refresh]")?.into(),
            "click",
            move |_| {
                let _ = refresh.call0(&JsValue::UNDEFINED);
            },
        )?;
        Ok(Self {
            root,
            select,
            moments,
            english,
            _listeners: [change, live, retry],
        })
    }

    pub fn update(&self, value: &str) -> Result<(), JsValue> {
        let Update {
            moments,
            selected,
            error,
            loading,
        } = serde_json::from_str(value).map_err(|error| error.to_string())?;
        let message = element(&self.root, "[role=alert]")?;
        message.set_text_content(error.as_deref());
        message
            .toggle_attribute_with_force("hidden", error.as_ref().is_none_or(String::is_empty))?;
        element(&self.root, "[role=status]")?
            .toggle_attribute_with_force("hidden", !(loading && moments.is_none()))?;
        element(&self.root, "label")?.toggle_attribute_with_force("hidden", moments.is_none())?;
        element(&self.root, "[data-evolution-empty]")?
            .toggle_attribute_with_force("hidden", !moments.as_ref().is_some_and(Vec::is_empty))?;

        if *self.moments.borrow() != moments {
            self.render_options(moments.as_deref().unwrap_or_default());
            self.moments.replace(moments);
        }
        let key = selected
            .as_ref()
            .map_or_else(|| "current".to_owned(), ObservationRef::key);
        if self.select.value() != key {
            self.select.set_value(&key);
        }
        let moments = self.moments.borrow();
        let current = selected.and_then(|reference| {
            moments
                .as_ref()?
                .iter()
                .find(|item| item.reference == reference)
        });
        let summary = element(&self.root, "[data-evolution-summary]")?;
        summary.toggle_attribute_with_force("hidden", current.is_none())?;
        if let Some(current) = current {
            summary.set_attribute(
                "data-evolution-selected",
                &current.reference.sequence.to_string(),
            )?;
            let Changes {
                added,
                changed,
                removed,
                checks,
                human,
            } = current.changes;
            let changes = if self.english {
                format!(
                    "Since the preceding record: {added} steps added, {changed} changed, {removed} removed; {checks} new checks and {human} human record changes."
                )
            } else {
                format!(
                    "相邻保存记录：新增 {added} 步，调整 {changed} 步，移出 {removed} 步；新增 {checks} 份检查，{human} 项人工记录变化。"
                )
            };
            element(&summary, ".research-evolution-changes")?.set_text_content(Some(&changes));
        } else {
            summary.remove_attribute("data-evolution-selected")?;
        }
        Ok(())
    }
}

impl ResearchEvolution {
    fn render_options(&self, moments: &[Moment]) {
        let mut options = format!(
            r#"<option value="current">{}</option>"#,
            text(
                self.english,
                "当前记录 · 持续更新",
                "Current record · live updates",
            ),
        );
        for moment in moments {
            write!(
                options,
                r#"<option value="{}">#{} · {} · {} {}</option>"#,
                escape(&moment.reference.key()),
                moment.reference.sequence,
                escape(&stamp(self.english, &moment.observed_at)),
                moment.tasks,
                text(self.english, "步骤", "steps"),
            )
            .unwrap();
        }
        self.select.set_inner_html(&options);
    }
}
