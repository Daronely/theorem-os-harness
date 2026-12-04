//! Manual searches of archived advisory findings use their recorded text and scope.
use super::{Result, archive::arr};
use crate::{terms::re, trim};
use serde_json::{Value, json};
use std::collections::HashSet;

fn words(text: &str) -> Vec<String> {
    let lowered = text.to_lowercase();
    let mut distinct = HashSet::new();
    re!(r"[\p{L}\p{N}_']{2,}")
        .find_iter(&lowered)
        .filter(|m| distinct.insert(m.as_str()))
        .map(|m| m.as_str().to_owned())
        .collect()
}
fn preview(text: &str, limit: usize) -> String {
    if text.encode_utf16().count() <= limit {
        return text.to_owned();
    }
    let mut accepted = 0;
    let mut end = 0;
    for (p, c) in text.char_indices() {
        accepted += c.len_utf16();
        if accepted >= limit {
            break;
        }
        end = p + c.len_utf8();
    }
    format!("{}…", &text[..end])
}
pub fn search(base: &Value, query: &str, goal: &str, options: &Value) -> Result<Value> {
    if ["problemId", "environmentDigest", "problemReceiptDigest"]
        .iter()
        .any(|k| {
            options.get(*k).is_some_and(|v| {
                v.as_str()
                    .is_none_or(|s| trim(s).is_empty() || s.len() > 256)
            })
        })
    {
        return Err("math_knowledge_invalid_query".into());
    }
    let terms = words(&format!("{query}\n{goal}"));
    let mut hits = Vec::new();
    for entry in arr(&base["routeFindings"]) {
        let scope = &entry["scope"];
        if options["problemId"]
            .as_str()
            .is_some_and(|problem| scope["problemId"] != problem)
        {
            continue;
        }
        let mut statements = vec![scope["source"]["statement"].as_str().unwrap()];
        statements.extend(
            arr(&scope["dependencies"])
                .iter()
                .map(|v| v["statement"].as_str().unwrap()),
        );
        if let Some(s) = scope["originalConsumer"]["statement"].as_str() {
            statements.push(s);
        }
        let exact = !goal.is_empty() && statements.contains(&goal);
        let summary = entry["summary"].as_str().unwrap();
        statements.push(summary);
        let lexical: HashSet<_> = words(&statements.join("\n")).into_iter().collect();
        let matched: Vec<_> = terms.iter().filter(|t| lexical.contains(*t)).collect();
        if !exact && matched.is_empty() {
            continue;
        }
        let preference = |k: &str| {
            if options.get(k).is_none() {
                "unknown"
            } else if options[k] == scope[k] {
                "match"
            } else {
                "different"
            }
        };
        let env = preference("environmentDigest");
        let receipt = preference("problemReceiptDigest");
        hits.push(json!({"id":entry["id"],"scopeDigest":entry["scopeDigest"],"conclusion":entry["conclusion"],"summary":preview(summary,1200),"problemId":scope["problemId"],
            "environmentMatch":env,"problemReceiptMatch":receipt,"statementMatch":if exact{"exact-recorded-text"}else{"lexical-only"},
            "scopeMatch":if exact&&env=="match"&&receipt=="match"{"statement-and-recorded-environment"}else{"not-established"},
            "evidence":entry["evidence"],"acceptance":entry["acceptance"],"score":matched.len()+if exact{1000}else{0},"matched":matched,
            "requiresScopeReview":true,"readWith":{"command":"knowledge finding","id":entry["id"]}}));
    }
    hits.sort_by(|a, b| {
        b["score"]
            .as_u64()
            .cmp(&a["score"].as_u64())
            .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
    });
    let total = hits.len();
    hits.truncate(options["limit"].as_f64().unwrap_or(10.) as usize);
    Ok(
        json!({"schema":"theorem-os.knowledge-route-search.v1","evidence":"recorded-advisory-not-replayed","acceptance":"not-assessed","advisoryOnly":true,"total":total,"hits":hits}),
    )
}
