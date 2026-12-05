use crate::{archive_markup::escape_html, browser::Listener};
use js_sys::{Array, Date, Function, Intl, JsString, Number, Object};
use serde::Deserialize;
use std::{cmp::Ordering, fmt::Write};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, Element, HtmlElement, HtmlInputElement, HtmlSelectElement, KeyboardEvent,
    UrlSearchParams,
};

#[derive(Clone, Copy, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    OfficialAccepted,
    LocallyVerified,
    InProgressNotOfficiallyAccepted,
}

impl Status {
    pub(crate) fn verified(self) -> bool {
        self != Self::InProgressNotOfficiallyAccepted
    }

    pub(crate) fn label(self, english: bool) -> &'static str {
        match (self, english) {
            (Self::OfficialAccepted, true) => "Officially accepted",
            (Self::OfficialAccepted, false) => "官方已验收",
            (Self::LocallyVerified, true) => "Locally verified",
            (Self::LocallyVerified, false) => "本地验收通过",
            (Self::InProgressNotOfficiallyAccepted, true) => "Research snapshot",
            (Self::InProgressNotOfficiallyAccepted, false) => "研究快照",
        }
    }
}

#[derive(Deserialize)]
struct Source {
    lines: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexRecord {
    id: String,
    title: String,
    subtitle: String,
    area: String,
    model: String,
    status: Status,
    updated_at: String,
    reading_mode: Option<String>,
    campaign: Option<serde::de::IgnoredAny>,
    process_summary: Option<serde::de::IgnoredAny>,
    sources: Vec<Source>,
}

struct Record {
    index: IndexRecord,
    search: String,
    updated: f64,
    date: String,
}

fn lower(text: &JsString) -> String {
    String::from(text.to_locale_lower_case(None)).replace('_', " ")
}

fn date_label(date: &JsValue) -> String {
    String::from(Date::new(date).to_iso_string())[..10].to_owned()
}

impl Record {
    fn row(&self, output: &mut String, selected: &str, english: bool) {
        let record = &self.index;
        let id = escape_html(&record.id);
        let title = escape_html(&record.title);
        let subtitle = escape_html(&record.subtitle);
        let area = escape_html(&record.area);
        let label = record.status.label(english);
        let separator = if english { ", " } else { "，" };
        let pressed = record.id == selected;
        let selection = if pressed { "is-selected" } else { "" };
        let (symbol, file_icon, badge, status_icon) = if record.status.verified() {
            ("", "file-check-2", "accepted", "circle-check")
        } else {
            ("progress", "file-clock", "progress", "flask-conical")
        };
        let reading = match (record.reading_mode.as_deref(), english) {
            (Some("derivation"), true) => r#"<span class="reading-badge">Step-by-step</span>"#,
            (Some("derivation"), false) => r#"<span class="reading-badge">逐步讲解</span>"#,
            (Some("source"), true) => r#"<span class="reading-badge is-source">Lean source</span>"#,
            (Some("source"), false) => r#"<span class="reading-badge is-source">源码导读</span>"#,
            _ => "",
        };
        write!(
            output,
            r#"<li><button type="button" class="proof-row {selection}" data-proof-id="{id}"
                aria-pressed="{pressed}" aria-label="{title}{separator}{label}">
                <span class="row-symbol {symbol}"><i data-lucide="{file_icon}"></i></span>
                <span><span class="row-title">{title}</span><span class="row-subtitle">{subtitle}<span class="area-label">{area}</span>{reading}</span></span>
                <span class="row-end"><span class="status-badge {badge}"><i data-lucide="{status_icon}"></i>{label}</span><span class="row-date">{date}</span></span>
                </button>"#,
            date = self.date,
        )
        .unwrap();
        if record.process_summary.is_some() {
            let (action, route) = if english {
                ("Open routes and trajectory: ", "Routes &amp; trajectory")
            } else {
                ("打开路线与轨迹：", "路线图与全局轨迹")
            };
            write!(
                output,
                r#"<button class="row-route-open" data-proof-route="{id}" aria-label="{action}{title}"><i data-lucide="git-branch"></i><span>{route}</span><i data-lucide="arrow-right"></i></button>"#
            )
            .unwrap();
        }
        output.push_str("</li>");
    }
}

#[wasm_bindgen]
pub struct ArchiveDirectory {
    english: bool,
    records: Vec<Record>,
    compare_titles: Function,
    search: HtmlInputElement,
    sort: HtmlSelectElement,
    statuses: Vec<HtmlInputElement>,
    list: Element,
    empty: HtmlElement,
    results: Element,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl ArchiveDirectory {
    #[wasm_bindgen(constructor)]
    pub fn new(
        json: &str,
        snapshot_at: &str,
        english: bool,
        update: Function,
    ) -> Result<ArchiveDirectory, JsValue> {
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or("Missing archive document")?;
        let search = required(&document, "search")?.dyn_into::<HtmlInputElement>()?;
        let sort = required(&document, "sort")?.dyn_into::<HtmlSelectElement>()?;
        let statuses = document.get_elements_by_name("status");
        let statuses: Vec<_> = (0..statuses.length())
            .filter_map(|index| statuses.item(index)?.dyn_into::<HtmlInputElement>().ok())
            .collect();
        let list = required(&document, "proof-list")?;
        let empty = required(&document, "empty-state")?.dyn_into::<HtmlElement>()?;
        let results = required(&document, "result-count")?;
        let records: Vec<IndexRecord> =
            serde_json::from_str(json).map_err(|error| JsValue::from_str(&error.to_string()))?;
        let total = records.len();
        let accepted = records
            .iter()
            .filter(|record| record.status == Status::OfficialAccepted)
            .count();
        let verified = records
            .iter()
            .filter(|record| record.status == Status::LocallyVerified)
            .count();
        let lines: u32 = records
            .iter()
            .flat_map(|record| &record.sources)
            .map(|source| source.lines)
            .sum();
        for (id, count) in [
            ("nav-count", total),
            ("all-filter-count", total),
            ("accepted-count", accepted),
            ("accepted-filter-count", accepted),
            ("verified-count", verified),
            ("verified-filter-count", verified),
            ("progress-count", total - accepted - verified),
            ("progress-filter-count", total - accepted - verified),
        ] {
            required(&document, id)?.set_text_content(Some(&count.to_string()));
        }
        let lines = String::from(Number::from(lines).to_locale_string("en"));
        required(&document, "line-count")?.set_text_content(Some(&lines));
        required(&document, "snapshot-date")?
            .set_text_content(Some(&date_label(&snapshot_at.into())));
        let records = records
            .into_iter()
            .map(|index| {
                let search = lower(&JsString::from(format!(
                    "{} {} {} {} {}",
                    index.title, index.subtitle, index.area, index.id, index.model
                )));
                let time = JsValue::from_str(&index.updated_at);
                Record {
                    search,
                    updated: Date::parse(&index.updated_at),
                    date: date_label(&time),
                    index,
                }
            })
            .collect();
        let locales = Array::new();
        locales.push(&"en".into());
        let compare_titles = Intl::Collator::new(&locales, &Object::new()).compare();
        let mut listeners = Vec::new();
        for (element, event) in [
            (search.clone().into(), "input"),
            (sort.clone().into(), "change"),
        ]
        .into_iter()
        .chain(
            statuses
                .iter()
                .map(|status| (status.clone().into(), "change")),
        ) {
            let update = update.clone();
            listeners.push(Listener::new(element, event, move |_| {
                let _ = update.call0(&JsValue::UNDEFINED);
            })?);
        }
        let reset = empty
            .query_selector("[data-action=reset]")?
            .ok_or("Missing archive reset button")?;
        {
            let search = search.clone();
            let statuses = statuses.clone();
            let update = update.clone();
            listeners.push(Listener::new(reset.into(), "click", move |_| {
                search.set_value("");
                set_status(&statuses, "all");
                let _ = update.call0(&JsValue::UNDEFINED);
                let _ = search.focus();
            })?);
        }
        let key_list = list.clone();
        listeners.push(Listener::new(
            list.clone().into(),
            "keydown",
            move |event| {
                let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
                    return;
                };
                let Some(target) = key
                    .target()
                    .and_then(|node| node.dyn_into::<Element>().ok())
                else {
                    return;
                };
                if target.matches("[data-proof-id]").unwrap_or(false) {
                    navigate_rows(&key_list, key, &update);
                }
            },
        )?);
        Ok(Self {
            english,
            records,
            compare_titles,
            search,
            sort,
            statuses,
            list,
            empty,
            results,
            _listeners: listeners,
        })
    }

    pub fn render(&self, selected: &str) -> String {
        let typed_query = self.search.value();
        let query = lower(&JsString::from(typed_query.as_str()).trim());
        let status = match self.status().as_str() {
            "accepted" => Some(Status::OfficialAccepted),
            "verified" => Some(Status::LocallyVerified),
            "progress" => Some(Status::InProgressNotOfficiallyAccepted),
            _ => None,
        };
        let sort = self.sort.value();
        let mut shown: Vec<_> = self
            .records
            .iter()
            .filter(|record| {
                status.is_none_or(|status| record.index.status == status)
                    && record.search.contains(&query)
            })
            .collect();
        shown.sort_by(|a, b| {
            let recent = || b.updated.partial_cmp(&a.updated).unwrap_or(Ordering::Equal);
            match sort.as_str() {
                "title" => {
                    let comparison = self
                        .compare_titles
                        .call2(
                            &JsValue::UNDEFINED,
                            &a.index.title.as_str().into(),
                            &b.index.title.as_str().into(),
                        )
                        .ok()
                        .and_then(|value| value.as_f64())
                        .unwrap_or_default();
                    (comparison as i32).cmp(&0)
                }
                "verified" => a.index.status.cmp(&b.index.status).then_with(recent),
                _ => recent(),
            }
        });
        let selected = if shown.iter().any(|record| record.index.id == selected) {
            selected
        } else {
            shown.first().map_or("", |record| record.index.id.as_str())
        };
        let mut rows = String::new();
        for record in &shown {
            record.row(&mut rows, selected, self.english);
        }
        self.list.set_inner_html(&rows);
        self.empty.set_hidden(!shown.is_empty());
        let count = shown.len();
        let mut results = if self.english {
            format!("{count} {}", if count == 1 { "record" } else { "records" })
        } else {
            format!("{count} 条记录")
        };
        if !typed_query.is_empty() {
            write!(results, " · “{typed_query}”").unwrap();
        }
        self.results.set_text_content(Some(&results));
        selected.to_owned()
    }
}

impl ArchiveDirectory {
    pub(crate) fn location_record(&self, proof: Option<&str>) -> (&str, &'static str) {
        let record = self
            .records
            .iter()
            .find(|record| proof == Some(record.index.id.as_str()))
            .or_else(|| {
                self.records
                    .iter()
                    .find(|record| record.index.status == Status::OfficialAccepted)
            });
        let Some(record) = record else {
            return ("", "overview");
        };
        let record = &record.index;
        let tab = if record.reading_mode.is_some() || record.campaign.is_some() {
            "reading"
        } else if record.process_summary.is_some() {
            "process"
        } else {
            "overview"
        };
        (&record.id, tab)
    }

    pub(crate) fn restore_filters(&self, params: &UrlSearchParams) {
        self.search.set_value(&params.get("q").unwrap_or_default());
        let sort = params.get("sort");
        self.sort.set_value(match sort.as_deref() {
            Some("title") => "title",
            Some("recent") => "recent",
            _ => "verified",
        });
        let status = params.get("status");
        let status = match status.as_deref() {
            Some("accepted") => "accepted",
            Some("verified") => "verified",
            Some("progress") => "progress",
            _ => "all",
        };
        set_status(&self.statuses, status);
    }

    pub(crate) fn write_filters(&self, params: &UrlSearchParams) {
        let status = self.status();
        if status != "all" {
            params.set("status", &status);
        }
        let query = self.search.value();
        if !query.is_empty() {
            params.set("q", &query);
        }
        let sort = self.sort.value();
        if sort != "verified" {
            params.set("sort", &sort);
        }
    }

    fn status(&self) -> String {
        self.statuses
            .iter()
            .find(|status| status.checked())
            .map_or_else(|| "all".to_owned(), HtmlInputElement::value)
    }
}

fn required(document: &Document, id: &str) -> Result<Element, JsValue> {
    document
        .get_element_by_id(id)
        .ok_or_else(|| JsValue::from_str(&format!("Missing archive element #{id}")))
}

fn set_status(statuses: &[HtmlInputElement], value: &str) {
    for status in statuses {
        status.set_checked(status.value() == value);
    }
}

fn navigate_rows(list: &Element, event: &KeyboardEvent, update: &Function) {
    let Ok(rows) = list.query_selector_all("[data-proof-id]") else {
        return;
    };
    let rows: Vec<_> = (0..rows.length())
        .filter_map(|index| rows.item(index)?.dyn_into::<HtmlElement>().ok())
        .collect();
    let Some(current) = rows
        .iter()
        .position(|row| row.get_attribute("aria-pressed").as_deref() == Some("true"))
    else {
        return;
    };
    let next = match event.key().as_str() {
        "Home" => 0,
        "End" => rows.len() - 1,
        "ArrowDown" => (current + 1) % rows.len(),
        "ArrowUp" => (current + rows.len() - 1) % rows.len(),
        _ => return,
    };
    event.prevent_default();
    let Some(id) = rows[next].get_attribute("data-proof-id") else {
        return;
    };
    let _ = update.call1(&JsValue::UNDEFINED, &id.as_str().into());
    if let Ok(Some(row)) = list.query_selector("[data-proof-id][aria-pressed=true]")
        && let Ok(row) = row.dyn_into::<HtmlElement>()
    {
        let _ = row.focus();
    }
}
