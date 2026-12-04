//! Inspection tables share the same escaping for historical names, messages and evidence paths.
mod contributions;
mod cooperative;
mod report;
mod scheduling;
mod team;
pub use contributions::render as contributions;
pub use report::render;
use serde_json::Value;
use std::fmt::Write;

fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn display(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n
            .as_f64()
            .map(|n| ryu_js::Buffer::new().format(n).to_owned())
            .unwrap_or_default(),
        Value::Bool(b) => b.to_string(),
        Value::Object(_) => "[object Object]".into(),
        Value::Array(a) => a
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    display(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
    }
}
fn cell(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    let mut newline = false;
    for c in text.chars() {
        match c {
            '\n' | '\r' if !newline => escaped.push(' '),
            '\n' | '\r' => (),
            '|' => escaped.push_str("\\|"),
            '`' => escaped.push('\''),
            _ => escaped.push(c),
        }
        newline = matches!(c, '\r' | '\n');
    }
    escaped
}
fn table(headers: &[&str], values: impl IntoIterator<Item = Vec<String>>) -> String {
    let mut lines = vec![
        format!("| {} |", headers.join(" | ")),
        format!("| {} |", vec!["---"; headers.len()].join(" | ")),
    ];
    lines.extend(values.into_iter().map(|row| {
        format!(
            "| {} |",
            row.iter().map(|s| cell(s)).collect::<Vec<_>>().join(" | ")
        )
    }));
    lines.join("\n")
}
fn section(out: &mut String, title: &str, text: &str) {
    write!(out, "\n## {title}\n\n{text}\n").unwrap();
}
fn fields(record: &Value, keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| display(&record[k])).collect()
}
fn joined(value: &Value, separator: &str) -> String {
    rows(value)
        .iter()
        .map(display)
        .collect::<Vec<_>>()
        .join(separator)
}
fn default(value: &Value, text: &str) -> String {
    if value.is_null() {
        text.into()
    } else {
        display(value)
    }
}

fn truth(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
fn date(value: &Value) -> String {
    value
        .as_f64()
        .and_then(|n| chrono::DateTime::from_timestamp_millis(n as i64))
        .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_else(|| "—".into())
}
fn either(first: &Value, second: &Value) -> String {
    if first.is_null() {
        display(second)
    } else {
        display(first)
    }
}
fn nonempty(value: String, fallback: &str) -> String {
    if value.is_empty() {
        fallback.into()
    } else {
        value
    }
}
fn names(v: &Value, fallback: &str) -> String {
    nonempty(joined(v, ", "), fallback)
}
fn maybe_table(
    out: &mut String,
    title: &str,
    headings: &[&str],
    values: impl IntoIterator<Item = Vec<String>>,
    empty: &str,
) {
    let mut values = values.into_iter().peekable();
    if values.peek().is_some() {
        section(out, title, &table(headings, values));
    } else {
        section(out, title, empty);
    }
}

pub fn artifacts(artifacts: &Value) -> String {
    let journal = &artifacts["journal"];
    let mut text = String::new();
    let mut row = vec![
        display(&artifacts["stateFile"]),
        default(&artifacts["resultFile"], "absent"),
    ];
    row.extend(fields(
        journal,
        &["source", "status", "runBinding", "coverage"],
    ));
    section(
        &mut text,
        "Stored artifacts",
        &table(
            &[
                "State",
                "Result",
                "Journal source",
                "Read status",
                "Run binding",
                "Coverage",
            ],
            [row],
        ),
    );
    if let Some(file) = journal["file"].as_str().filter(|s| !s.is_empty()) {
        write!(text,"\nJournal: {}; prefix digest: {}; bytes: {}; ignored lines: {}; prefix limited: {}; incomplete tail bytes: {}.\n",
               cell(file),default(&journal["digest"],"unknown"),display(&journal["bytesRead"]),display(&journal["ignoredLines"]),display(&journal["truncated"]),display(&journal["incompleteTailBytes"])).unwrap();
    }
    if let Some(file) = journal["batchFile"].as_str().filter(|s| !s.is_empty()) {
        write!(text, "\nBatch mapping: {}.\n", cell(file)).unwrap();
    }
    if !rows(&journal["diagnostics"]).is_empty() {
        write!(
            text,
            "\nJournal diagnostics: {}.\n",
            rows(&journal["diagnostics"])
                .iter()
                .map(|v| cell(&display(v)))
                .collect::<Vec<_>>()
                .join(", ")
        )
        .unwrap();
    }
    text.push_str("\nState and journal are separate observations; the captured prefix does not establish complete event coverage.\n");
    let cont = &artifacts["continuation"];
    match cont["status"].as_str() {
        Some("recorded") => {
            let source = &cont["source"];
            section(
                &mut text,
                "Frozen continuation source",
                &table(
                    &[
                        "Source run",
                        "Frozen state digest",
                        "Source build",
                        "Source method",
                        "Source commit",
                        "Source plan",
                    ],
                    [fields(
                        source,
                        &[
                            "runId",
                            "stateDigest",
                            "buildDigest",
                            "methodDigest",
                            "canonicalCommit",
                            "planVersion",
                        ],
                    )],
                ),
            );
            write!(
                text,
                "\nSnapshot: {}; seed-history: {}; captured at: {}; evidence: {}.\n",
                display(&cont["snapshotDigest"]),
                display(&cont["attachment"]["sha256"]),
                display(&cont["capturedAt"]),
                display(&cont["evidence"])
            )
            .unwrap();
            write!(text,"\nSource state attribution: {}. Only frozen provenance is shown; historical execution is not merged into this run.\n",cell(&display(&source["stateFile"]))).unwrap();
        }
        Some("unknown") => section(
            &mut text,
            "Frozen continuation source",
            &format!(
                "unknown ({}); snapshot: {}.",
                cell(&display(&cont["reason"])),
                display(&cont["snapshotDigest"])
            ),
        ),
        _ => (),
    }
    let declarations = &artifacts["declarations"];
    match declarations["status"].as_str() {
        Some("recorded") => {
            section(
                &mut text,
                "Recorded declaration artifacts",
                &table(
                    &[
                        "Declaration",
                        "File",
                        "Requested closed type",
                        "Source commit",
                        "Checked commit",
                        "Lean receipts",
                    ],
                    rows(&declarations["declarations"]).iter().map(|d| {
                        let mut row = fields(
                            d,
                            &["name", "file", "type", "sourceCommit", "checkedCommit"],
                        );
                        row.push(joined(&d["receiptIds"], ", "));
                        row
                    }),
                ),
            );
            write!(text,"\nManifest: {}; digest: {}. Evidence: recorded-not-replayed; acceptance: not-assessed; requires fresh check. These historical helper receipts do not establish current correctness or original-problem acceptance.\n",
                   cell(&display(&declarations["file"])),display(&declarations["digest"])).unwrap();
        }
        Some("unknown") => section(
            &mut text,
            "Recorded declaration artifacts",
            &format!(
                "unknown ({}); source: {}.",
                cell(&display(&declarations["reason"])),
                cell(&display(&declarations["file"]))
            ),
        ),
        _ => (),
    }
    text
}
