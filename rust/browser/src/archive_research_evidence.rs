use crate::archive_markup::{escape_html as html, text};
use serde_json::Value;

pub(crate) fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

pub(crate) fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn field(value: &Value, key: &str) -> String {
    html(string(value, key))
}

fn joined(values: impl IntoIterator<Item = String>, empty: &str) -> String {
    let values: Vec<_> = values.into_iter().collect();
    if values.is_empty() {
        empty.to_owned()
    } else {
        values.join("; ")
    }
}

fn text_list(values: &[Value], empty: &str) -> String {
    joined(values.iter().filter_map(Value::as_str).map(html), empty)
}

fn list(value: &Value, unknown: &str, empty: &str, render: impl Fn(&Value) -> String) -> String {
    match value.as_array() {
        None => format!("<p>{unknown}</p>"),
        Some(values) if values.is_empty() => format!("<p>{empty}</p>"),
        Some(values) => format!(
            "<ul>{}</ul>",
            values
                .iter()
                .map(|item| format!("<li>{}</li>", render(item)))
                .collect::<String>()
        ),
    }
}

fn modules(values: &[Value], mentions: &str, empty: &str) -> String {
    joined(
        values.iter().map(|value| {
            let name = field(value, "name");
            let mentioned = items(value, "mentioned");
            if mentioned.is_empty() {
                name
            } else {
                format!("{name} ({mentions}: {})", text_list(mentioned, empty))
            }
        }),
        empty,
    )
}

fn short(value: &Value, key: &str) -> String {
    html(&string(value, key).chars().take(12).collect::<String>())
}

fn library_usage(usage: &Value, english: bool, unknown: &str, empty: &str) -> String {
    if usage.is_null() {
        return format!("<p>{unknown}</p>");
    }
    let t = |zh, en| text(english, zh, en);
    let mentions = t("源码名称提及", "Names mentioned in source");
    let note = t(
        "模块引用和名称提及仅反映保存的源码。",
        "Imports and name mentions describe the saved source.",
    );
    let installed = usage["installed"]
        .as_array()
        .map(|values| joined(values.iter().map(|value| field(value, "name")), empty));
    let drafts = usage["drafts"].as_array().map(|values| {
        joined(
            values.iter().map(|draft| {
                format!(
                    "{} · {}: {}",
                    field(draft, "workerId"),
                    short(draft, "sourceDigest"),
                    modules(items(draft, "modules"), mentions, empty)
                )
            }),
            empty,
        )
    });
    let revision = |key| {
        let value = &usage[key];
        if value.is_null() {
            unknown.to_owned()
        } else {
            format!(
                "{} · {}",
                short(value, "commit"),
                modules(items(value, "modules"), mentions, empty)
            )
        }
    };
    format!(
        "<p>{note}</p><ul><li>{}: {}</li><li>{}: {}</li><li>{}: {}</li><li>{}: {}</li></ul>",
        t("已安装", "Installed"),
        installed.as_deref().unwrap_or(unknown),
        t("草稿引用（未验证）", "Draft imports (unchecked)"),
        drafts.as_deref().unwrap_or(unknown),
        t("集成提交引用", "Integrated commit imports"),
        revision("canonical"),
        t("通过检查的提交引用", "Checked commit imports"),
        revision("checked")
    )
}

pub(crate) fn research_evidence(run: &Value, english: bool) -> String {
    if ["sourceUses", "lemmaRequests", "knowledgeApplications"]
        .iter()
        .all(|key| items(run, key).is_empty())
        && run["libraryUsage"].is_null()
    {
        return String::new();
    }
    let t = |zh, en| text(english, zh, en);
    let unknown = t("未知：没有保存记录", "Unknown: no saved record");
    let empty = t("无条目", "No entries");
    let consumer = t("目标任务", "Consumer task");
    let reference_items = list(&run["sourceUses"], unknown, empty, |item| {
        format!(
            "<p><strong>{}</strong> · {} · {}</p><p>{consumer}: {}</p><p>{}: {}</p><p>{}: {}</p><p>{}: {}</p>",
            field(item, "kind"),
            field(item, "reference"),
            field(item, "locator"),
            field(&item["consumer"], "taskId"),
            t("假设", "Assumptions"),
            text_list(items(item, "assumptions"), empty),
            t("适配", "Adaptation"),
            field(item, "adaptation"),
            t("待完成", "Remaining"),
            text_list(items(item, "remaining"), empty)
        )
    });
    let requests = list(&run["lemmaRequests"], unknown, empty, |item| {
        let name = html(
            item["theorem"]
                .as_str()
                .unwrap_or_else(|| string(item, "id")),
        );
        let lean_type = field(item, "type");
        let type_html = if lean_type.is_empty() {
            String::new()
        } else {
            format!(r#"<p class="mono">{lean_type}</p>"#)
        };
        format!(
            "<p><strong>{name}</strong> · {}</p><p>{}</p>{type_html}<p>{}: {}</p>",
            field(item, "deliveryStatus"),
            field(item, "objective"),
            t("依赖任务", "Dependencies"),
            text_list(items(item, "dependencies"), empty)
        )
    });
    let applications = list(&run["knowledgeApplications"], unknown, empty, |item| {
        let check = &item["check"];
        let status = if check.is_null() {
            unknown
        } else {
            match string(check, "status") {
                "elaborated" => t("局部表达式检查通过", "Local expression elaborated"),
                "failed" => t("局部表达式检查失败", "Local expression check failed"),
                "unavailable" => t("局部检查不可用", "Local check unavailable"),
                status => status,
            }
        };
        let reason = field(check, "reason");
        let reason_html = if reason.is_empty() {
            String::new()
        } else {
            format!("<p>{reason}</p>")
        };
        format!(
            "<p><strong>{}</strong> · {}</p><p>{consumer}: {}</p><p>{}</p>{reason_html}",
            field(&item["declaration"], "name"),
            field(&item["declaration"], "file"),
            field(&item["consumer"], "taskId"),
            html(status)
        )
    });
    format!(
        r#"<details class="process-research-evidence"><summary>{}</summary><p>{}</p>
    <h4>{}</h4>{reference_items}<h4>{}</h4>{requests}<h4>{}</h4>{applications}
    <h4>{}</h4>{}</details>"#,
        t("资料与复用记录", "References and reuse"),
        t(
            "资料引用、引理请求和局部应用检查分别记录；整题结果以验收记录为准。",
            "References, lemma requests and local application checks are recorded separately. Whole-problem results follow the acceptance records."
        ),
        t("资料引用", "Source references"),
        t("引理请求", "Lemma requests"),
        t("知识库应用", "Knowledge applications"),
        t("模块引用阶段", "Module usage stages"),
        library_usage(&run["libraryUsage"], english, unknown, empty)
    )
}
