//! Check the IDs, source spans and declaration coverage in a saved formalization plan.
use super::{Result, text};
use crate::knowledge::archive::arr;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use theoremos_lean::declarations::{self, Mode};

fn names(items: &Value) -> HashSet<&str> {
    arr(items).iter().map(text).collect()
}
fn unique(items: &Value) -> bool {
    names(items).len() == arr(items).len()
}
pub(super) fn integrity(plan: &Value) -> bool {
    let mut all = HashSet::new();
    let spans: HashSet<_> = arr(&plan["spans"]).iter().map(|s| text(&s["id"])).collect();
    let mut ranges = HashSet::new();
    for key in [
        "spans",
        "objects",
        "assumptions",
        "conclusions",
        "definitions",
        "unresolved",
    ] {
        for item in arr(&plan[key]) {
            if !all.insert(text(&item["id"])) {
                return false;
            }
            if key == "spans" {
                let start = item["start"].as_f64().unwrap_or(-1.);
                let end = item["end"].as_f64().unwrap_or(-1.);
                if end <= start
                    || end - start != text(&item["text"]).encode_utf16().count() as f64
                    || !ranges.insert((start as i64, end as i64))
                {
                    return false;
                }
            } else if !unique(&item["spanIds"]) || !names(&item["spanIds"]).is_subset(&spans) {
                return false;
            }
        }
    }
    let assumptions: HashSet<_> = arr(&plan["assumptions"])
        .iter()
        .map(|s| text(&s["id"]))
        .collect();
    let mut targets = HashSet::new();
    for c in arr(&plan["conclusions"]) {
        if !unique(&c["targetNames"])
            || !unique(&c["assumptionIds"])
            || !names(&c["assumptionIds"]).is_subset(&assumptions)
        {
            return false;
        }
        targets.extend(names(&c["targetNames"]));
    }
    let mut kinds = HashMap::new();
    let mut dependencies = HashMap::new();
    for d in arr(&plan["definitions"]) {
        if !unique(&d["leanNames"]) || !unique(&d["dependsOn"]) {
            return false;
        }
        let local = d["implementation"] == "new";
        for name in names(&d["leanNames"]) {
            if targets.contains(name)
                || kinds
                    .insert(name, local)
                    .is_some_and(|prior| prior || local)
            {
                return false;
            }
        }
        dependencies.insert(text(&d["id"]), names(&d["dependsOn"]));
    }
    let mut known = HashSet::new();
    while !dependencies.is_empty() {
        let next: Vec<_> = dependencies
            .iter()
            .filter(|(_, deps)| deps.is_subset(&known))
            .map(|(&id, _)| id)
            .collect();
        if next.is_empty() {
            return false;
        }
        for id in next {
            dependencies.remove(id);
            known.insert(id);
        }
    }
    true
}
fn spans<'a>(statement: &str, plan: &'a Value) -> Result<HashMap<&'a str, &'a str>> {
    let statement: Vec<_> = statement.encode_utf16().collect();
    let mut spans = HashMap::new();
    for span in arr(&plan["spans"]) {
        let range =
            span["start"].as_f64().unwrap() as usize..span["end"].as_f64().unwrap() as usize;
        if statement
            .get(range)
            .is_none_or(|s| !s.iter().copied().eq(text(&span["text"]).encode_utf16()))
        {
            return Err("formalization_plan_span_invalid".into());
        }
        spans.insert(text(&span["id"]), text(&span["text"]));
    }
    Ok(spans)
}
pub(super) fn ready<'a>(statement: &str, plan: &'a Value) -> Result<HashMap<&'a str, &'a str>> {
    let spans = spans(statement, plan)?;
    if plan["taskKind"] != "prove" {
        return Err("formalization_plan_task_kind_unsupported".into());
    }
    if !arr(&plan["unresolved"]).is_empty() {
        return Err("formalization_plan_unresolved".into());
    }
    Ok(spans)
}
pub(super) fn check(e: &Value, plan: &Value) -> Result<()> {
    let spans = ready(text(&e["request"]["statement"]), plan)?;
    let target_names: HashSet<_> = arr(&e["targets"])
        .iter()
        .map(|t| text(&t["name"]))
        .collect();
    let conclusions = arr(&plan["conclusions"]);
    let planned = conclusions
        .iter()
        .flat_map(|c| names(&c["targetNames"]))
        .collect::<HashSet<_>>();
    if planned != target_names {
        return Err("formalization_plan_targets_invalid".into());
    }
    let source = text(&e["candidate"]["source"]);
    let regions = declarations::scan(source, Mode::Named);
    let declarations = declarations::qualified_names(source, &regions)
        .into_iter()
        .zip(&regions)
        .collect::<HashMap<_, _>>();
    let mut new_names = HashSet::new();
    for definition in arr(&plan["definitions"]) {
        for name in names(&definition["leanNames"]) {
            if definition["implementation"] == "new" {
                if declarations.get(name).is_none_or(|r| r.kind == "theorem") {
                    return Err("formalization_plan_definition_missing".into());
                }
                new_names.insert(name);
            } else if declarations.contains_key(name) {
                return Err("formalization_plan_definition_implementation_invalid".into());
            }
        }
    }
    if declarations
        .iter()
        .any(|(name, r)| r.kind != "theorem" && !new_names.contains(name.as_str()))
    {
        return Err("formalization_plan_definition_unplanned".into());
    }
    let coverage = arr(&e["candidate"]["coverage"]);
    let related =
        |conclusion: &Value, name: &str| arr(&conclusion["targetNames"]).iter().any(|n| n == name);
    for item in coverage {
        let quote = text(&item["originalText"]);
        if !super::refinement("plan-text", &item["originalText"])
            || !super::refinement("plan-text", &item["explanation"])
            || names(&item["targetNames"])
                .iter()
                .any(|name| name.encode_utf16().count() > 512 || name.starts_with("_root_."))
            || !unique(&item["targetNames"])
            || names(&item["targetNames"]).iter().any(|name| {
                !conclusions.iter().filter(|c| related(c, name)).any(|c| {
                    names(&c["spanIds"]).iter().any(|id| {
                        let span = spans[id];
                        span.contains(quote) || quote.contains(span)
                    })
                })
            })
        {
            return Err("formalization_plan_coverage_invalid".into());
        }
    }
    for c in conclusions {
        for name in names(&c["targetNames"]) {
            for id in names(&c["spanIds"]) {
                if !coverage.iter().any(|item| {
                    related(item, name) && text(&item["originalText"]).contains(spans[id])
                }) {
                    return Err("formalization_plan_coverage_invalid".into());
                }
            }
        }
    }
    Ok(())
}
