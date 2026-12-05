use super::shell::{add, tx};
use serde_json::Value;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, FocusOptions, HtmlElement};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Filter {
    #[default]
    Open,
    Solved,
    All,
}

impl Filter {
    fn label(self, english: bool) -> &'static str {
        match self {
            Self::Open => tx(english, "开放", "Open"),
            Self::Solved => tx(english, "已解出", "Solved"),
            Self::All => tx(english, "全部", "All"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Solved => "solved",
            Self::All => "all",
        }
    }

    pub fn parse(key: &str) -> Self {
        match key {
            "solved" => Self::Solved,
            "all" => Self::All,
            _ => Self::Open,
        }
    }

    pub fn includes(self, status: &Value) -> bool {
        self == Self::All || status == self.key()
    }
}

pub(super) fn field<'a>(data: &'a Value, key: &str) -> &'a str {
    data[key].as_str().unwrap_or_default()
}

pub(super) fn items<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data[key].as_array().map_or(&[], Vec::as_slice)
}

pub(super) fn focus(root: &Element, selector: &str) {
    if let Ok(Some(target)) = root.query_selector(selector)
        && let Ok(target) = target.dyn_into::<HtmlElement>()
    {
        let options = FocusOptions::new();
        options.set_prevent_scroll(true);
        let _ = target.focus_with_options(&options);
    }
}

pub(super) fn render(
    root: &Element,
    tasks: &[Value],
    me: &Value,
    filter: Filter,
    english: bool,
    return_to: Option<&str>,
) -> Result<(), JsValue> {
    let focused = root.owner_document().and_then(|doc| doc.active_element());
    let focused = focused.as_ref().filter(|node| root.contains(Some(node)));
    let focused_task = return_to
        .map(str::to_owned)
        .or_else(|| focused?.get_attribute("data-task"));
    let focused_filter = focused.and_then(|node| node.get_attribute("data-filter"));
    root.set_text_content(None);
    let section = add(root, "section", "", "")?;
    section.set_attribute("aria-label", tx(english, "题目列表", "Problem list"))?;
    let controls = add(&section, "div", "community-filter", "")?;
    for option in [Filter::Open, Filter::Solved, Filter::All] {
        let selected = option == filter;
        let button = add(
            &controls,
            "button",
            if selected { "is-on" } else { "" },
            option.label(english),
        )?;
        button.set_attribute("data-filter", option.key())?;
        button.set_attribute("aria-pressed", if selected { "true" } else { "false" })?;
        let count = tasks
            .iter()
            .filter(|task| option.includes(&task["status"]))
            .count();
        add(&button, "span", "", &count.to_string())?;
    }
    let shown = tasks.iter().filter(|task| filter.includes(&task["status"]));
    if shown.clone().next().is_none() {
        add(
            &section,
            "p",
            "community-empty",
            if filter == Filter::Open {
                tx(
                    english,
                    "目前没有开放的题目。",
                    "No open problems right now.",
                )
            } else {
                tx(english, "还没有题目。", "No problems yet.")
            },
        )?;
    } else {
        let list = add(&section, "ol", "community-tasks", "")?;
        for task in shown {
            row(&list, task, me, english)?;
        }
    }
    if let Some(id) = focused_task {
        // The application task ids are T followed by decimal digits. Filter before building a selector.
        if super::shell::task_id(&id) {
            focus(root, &format!("[data-task='{id}']"));
        }
    } else if let Some(key) = focused_filter {
        focus(
            root,
            &format!("[data-filter='{}']", Filter::parse(&key).key()),
        );
    }
    Ok(())
}

fn row(list: &Element, task: &Value, me: &Value, english: bool) -> Result<(), JsValue> {
    let id = field(task, "id");
    let status = field(task, "status");
    let entry = add(list, "li", "", "")?;
    let button = add(&entry, "button", "", "")?;
    button.set_attribute("data-task", id)?;
    add(&button, "span", "community-id", id)?;
    let title = add(&button, "span", "community-title", "")?;
    add(&title, "strong", "", field(task, "title"))?;
    let statement = field(task, "statement")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    add(&title, "code", "community-preview", &statement)?;
    let environment = if task["environment"] == "mathlib" {
        "Mathlib"
    } else {
        "Lean core"
    };
    let mut tags = environment.to_owned();
    for tag in items(task, "tags").iter().filter_map(Value::as_str) {
        tags.push_str(" · ");
        tags.push_str(tag);
    }
    add(&title, "small", "", &tags)?;

    let side = add(&button, "span", "community-side", "")?;
    let label = match status {
        "open" => tx(english, "开放", "Open"),
        "solved" => tx(english, "已解出", "Solved"),
        "withdrawn" => tx(english, "已撤下", "Withdrawn"),
        _ => status,
    };
    let solver = field(task, "solver");
    let label = if solver.is_empty() {
        label.to_owned()
    } else {
        format!("{label} · {solver}")
    };
    add(
        &side,
        "span",
        &format!("community-status is-{status}"),
        &label,
    )?;
    let mut meta = Vec::new();
    if let Some(claims) = task["claims"].as_u64().filter(|count| *count != 0) {
        meta.push(if english {
            format!("{claims} working")
        } else {
            format!("{claims} 人在做")
        });
    }
    if let Some(submissions) = task["submissions"].as_u64().filter(|count| *count != 0) {
        meta.push(if english {
            let noun = if submissions == 1 {
                "submission"
            } else {
                "submissions"
            };
            format!("{submissions} {noun}")
        } else {
            format!("{submissions} 次提交")
        });
    }
    if items(me, "claims")
        .iter()
        .any(|claim| claim["taskId"] == id)
    {
        meta.push(tx(english, "你已认领", "claimed by you").to_owned());
    }
    add(&side, "span", "community-meta", &meta.join(" · "))?;
    let points = add(
        &button,
        "span",
        "community-points",
        &task["currentPoints"].to_string(),
    )?;
    add(&points, "small", "", tx(english, "分", "pts"))?;
    Ok(())
}
