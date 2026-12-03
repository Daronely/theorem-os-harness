//! Decode Lean's newline-separated JSON messages and its older textual diagnostics.
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

const SPACE: &str = r"(?:[\s&&[^\x85]]|\u{feff})";
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
    r"(?m)(?:^|[\r\x{{2028}}\x{{2029}}])([^\r\n\x{{2028}}\x{{2029}}]+):([0-9]+):([0-9]+):{SPACE}*(error|warning|info)(?:\(([^\n)]*)\))?:"
)).unwrap()
});

fn whitespace(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

fn goals(message: &str) -> Option<&str> {
    let rest = message.strip_prefix("unsolved goals\n").or_else(|| {
        message
            .split_once("\nunsolved goals\n")
            .map(|(_, tail)| tail)
    })?;
    (!rest.is_empty()).then_some(rest)
}

fn raw_messages(lines: &mut Vec<&str>, messages: &mut Vec<Value>, unlocated: &mut Vec<String>) {
    if lines.is_empty() {
        return;
    }
    let output = lines.join("\n");
    lines.clear();
    let mut headers = HEADER.captures_iter(&output).peekable();
    let prefix_end = headers
        .peek()
        .map_or(output.len(), |header| header.get(1).unwrap().start());
    let prefix = output[..prefix_end].trim_end_matches(whitespace);
    if !prefix.is_empty() {
        unlocated.push(prefix.to_owned());
    }
    while let Some(header) = headers.next() {
        let end = headers
            .peek()
            .map_or(output.len(), |next| next.get(1).unwrap().start());
        let text = output[header.get(0).unwrap().end()..end].trim_matches(whitespace);
        let line = header[2].parse::<f64>().unwrap();
        let column = (header[3].parse::<f64>().unwrap() - 1.0).max(0.0);
        let mut item = json!({"format":"raw","file":header[1],"line":line,"column":column,"severity":header[4],"message":text});
        if let Some(kind) = header.get(5).filter(|m| !m.as_str().is_empty()) {
            item["code"] = json!(kind.as_str());
        }
        if let Some(goals) = goals(text) {
            item["goalText"] = json!(goals);
        }
        messages.push(item);
    }
}

fn json_message(line: &str) -> Option<Value> {
    // Most compiler output is plain text. Only objects can carry Lean diagnostics.
    if !line.trim_start().starts_with('{') {
        return None;
    }
    let event: Value = serde_json::from_str(line).ok()?;
    let message = event["data"].as_str()?;
    let severity = match event["severity"].as_str()? {
        severity @ ("error" | "warning" | "info") => severity,
        "information" => "info",
        _ => return None,
    };
    let mut item = json!({"format":"lean-json","severity":severity,"message":message});
    if let Some(file) = event["fileName"].as_str() {
        item["file"] = json!(file);
    }
    let position = |v: &Value| {
        v.as_f64()
            .filter(|n| (0.0..=9_007_199_254_740_991.0).contains(n) && n.fract() == 0.0)
            .map(|n| n as u64)
    };
    for (pos, ln, col) in [
        ("pos", "line", "column"),
        ("endPos", "endLine", "endColumn"),
    ] {
        if let (Some(line), Some(column)) = (
            position(&event[pos]["line"]),
            position(&event[pos]["column"]),
        ) {
            item[ln] = json!(line);
            item[col] = json!(column);
        }
    }
    if let Some(code) = event["kind"].as_str().filter(|s| *s != "[anonymous]") {
        item["code"] = json!(code);
    }
    if let Some(goals) = goals(message) {
        item["goalText"] = json!(goals);
    }
    Some(item)
}

pub fn parse_lean_diagnostic_output(output: String) -> Value {
    let mut pending = Vec::new();
    let mut raw = Vec::new();
    let mut messages = Vec::new();
    let mut unlocated = Vec::new();
    for line in output.split('\n') {
        if let Some(message) = json_message(line) {
            raw_messages(&mut pending, &mut messages, &mut unlocated);
            messages.push(message);
        } else {
            raw.push(line);
            pending.push(line);
        }
    }
    raw_messages(&mut pending, &mut messages, &mut unlocated);
    json!({"messages":messages,"raw":raw.join("\n"),"unlocated":unlocated})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_messages_preserve_locations_and_unstructured_output() {
        let output = "lake log\nA.lean:10:4: error(test): unsolved goals\n⊢ True\n{\"data\":\"next\",\"severity\":\"information\",\"pos\":{\"line\":1,\"column\":0}}\nend";
        let parsed = parse_lean_diagnostic_output(output.into());
        let first = &parsed["messages"][0];
        assert_eq!(first["goalText"], "⊢ True");
        assert_eq!(first["column"].as_f64(), Some(3.0));
        assert_eq!(parsed["messages"][1]["column"], 0);
        assert_eq!(parsed["messages"][1]["severity"], "info");
        assert_eq!(parsed["unlocated"], json!(["lake log", "end"]));
        assert_eq!(
            parsed["raw"],
            "lake log\nA.lean:10:4: error(test): unsolved goals\n⊢ True\nend"
        );
    }
}
