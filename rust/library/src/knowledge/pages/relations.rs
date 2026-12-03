//! Historical reference closures: only identical contexts and environments can be linked.
use super::{Archive, Result, arr, hash, integer};
use crate::knowledge::archive::allowed;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::LazyLock,
};
use theoremos_lean::configuration::canonical_json;

fn text<'a>(entry: &'a Value, field: &str) -> &'a str {
    entry[field].as_str().unwrap_or("")
}
fn key<'a>(
    e: &'a Value,
    file: &'a str,
    name: &'a str,
) -> (&'a str, Option<&'a str>, &'a str, &'a str) {
    (
        text(e, "contextDigest"),
        e["environmentDigest"].as_str(),
        file,
        name,
    )
}
pub fn dependencies(c: &Archive, id: &str, o: &Value) -> Result<Value> {
    let bad = "math_knowledge_invalid_dependency_options";
    let depth = integer(o, "depth", 2, 0, 8, bad)?;
    let max_nodes = integer(o, "maxNodes", 64, 1, 128, bad)?;
    let max_refs = integer(o, "maxReferences", 256, 1, 512, bad)?;
    let root = c.entry(id)?;
    let mut index = HashMap::new();
    for item in arr(&c.base["entries"]) {
        index
            .entry(key(item, text(item, "file"), text(item, "name")))
            .or_insert_with(Vec::new)
            .push(item);
    }
    let mut nodes = vec![];
    let mut references = vec![];
    let mut queue = VecDeque::from([(root, 0)]);
    let mut queued = HashSet::from([id]);
    let mut truncated =
        json!({"depth":false,"nodes":false,"references":false,"targets":false,"tasks":false});
    while let Some((item, level)) = queue.pop_front() {
        let files = &c.base["contexts"][text(item, "contextDigest")];
        let dep = &item["dependencies"];
        let tasks = arr(&dep["tasks"]);
        let mut node = json!({"id":item["id"],"name":item["name"],"file":item["file"],"contextDigest":item["contextDigest"]});
        if let Some(env) = item.get("environmentDigest") {
            node["environmentDigest"] = env.clone();
        }
        super::extend(
            &mut node,
            &json!({"sourceSha256":files[text(item,"file")],"depth":level,"coverage":dep["coverage"],"tasks":&tasks[..tasks.len().min(8)],"tasksTruncated":tasks.len()>8}),
        );
        nodes.push(node);
        if tasks.len() > 8 {
            truncated["tasks"] = true.into();
        }
        if level >= depth {
            if ["statement", "proof"]
                .iter()
                .any(|k| !arr(&dep[*k]).is_empty())
            {
                truncated["depth"] = true.into();
            }
            continue;
        }
        for kind in ["statement", "proof"] {
            for r in arr(&dep[kind]) {
                if references.len() >= max_refs {
                    truncated["references"] = true.into();
                    break;
                }
                let file = text(r, "file");
                let name = text(r, "name");
                let sha = allowed(file).then(|| files[file].as_str()).flatten();
                let targets = sha
                    .and_then(|_| index.get(&key(item, file, name)))
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let resolution = match (sha, targets) {
                    (None, _) => "missing-source",
                    (_, []) => "source-available",
                    (_, [_]) => "indexed",
                    _ => "ambiguous",
                };
                let ids = targets.iter().take(8).map(|e| &e["id"]).collect::<Vec<_>>();
                let mut edge = json!({"from":item["id"],"kind":kind,"file":file,"name":name,"resolution":resolution,"targetIds":ids,"targetsTruncated":targets.len()>8});
                if let Some(sha) = sha {
                    edge["source"] = json!({"theoremId":item["id"],"file":file,"sha256":sha});
                }
                references.push(edge);
                if targets.len() > 8 {
                    truncated["targets"] = true.into();
                }
                if let [target] = targets {
                    let target_id = text(target, "id");
                    if queued.contains(target_id) {
                        continue;
                    }
                    if queued.len() >= max_nodes {
                        truncated["nodes"] = true.into();
                        continue;
                    }
                    queued.insert(target_id);
                    queue.push_back((target, level + 1));
                }
            }
        }
    }
    Ok(
        json!({"schema":"theorem-os.theorem-knowledge-dependencies.v1","evidence":c.base["evidence"],"requiresFreshCheck":true,"rootId":id,
        "nodes":nodes,"references":references,"truncated":truncated,"hasUnavailableDependencies":nodes.iter().any(|n|n["coverage"]=="unavailable"),
        "interpretation":"Recorded references are advisory. source-available identifies an archived file, not a resolved declaration. Missing coverage is unknown, not an empty dependency set. Only identical complete contexts and environments are linked; check all applications with Lean."}),
    )
}
static COLLATOR: LazyLock<icu_collator::CollatorBorrowed<'static>> = LazyLock::new(|| {
    icu_collator::Collator::try_new(Default::default(), Default::default()).unwrap()
});
fn bare_name(s: &str) -> &str {
    s.strip_prefix("_root_.").unwrap_or(s)
}
fn field_text(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| canonical_json(v))
}
const FIELDS: [&str; 5] = ["name", "file", "type", "premises", "elaboration"];
fn row(c: &Archive, e: &Value, uses: &[&str]) -> Value {
    let mut fields = json!({});
    for k in FIELDS {
        let v = &e[k];
        let source = field_text(v);
        let mut field = json!({"format":if v.is_string(){"text"}else{"json"},"bytes":source.len(),"sha256":hash(&source),"complete":false});
        if let Some(a) = v.as_array() {
            field["count"] = a.len().into();
        }
        field["read"] = json!({"field":k,"startOffset":0});
        fields[k] = field;
    }
    let mut source = json!({"command":"knowledge source","id":e["id"]});
    if text(e, "file").len() + text(e, "name").len() <= 512 {
        source["file"] = e["file"].clone();
        source["name"] = e["name"].clone();
    }
    json!({"id":e["id"],"uses":uses,
        "referenceCoverage":if e["dependencies"]["coverage"]=="recorded"{"recorded"}else{"unknown"},
        "typeKind":e["typeKind"],"fields":fields,
        "elaborationCoverage":if e.get("elaboration").is_some(){"recorded"}else{"unknown"},
        "context":{"digest":e["contextDigest"],"read":{"field":"files","startOffset":0}},
        "read":{"metadata":{"command":"knowledge get","id":e["id"],"metadata":true},"source":source},
        "sourceSha256":c.base["contexts"][text(e,"contextDigest")][text(e,"file")]})
}
pub fn consumers(c: &Archive, id: &str, o: &Value) -> Result<Value> {
    let bad = "math_knowledge_consumers_options_invalid";
    let offset = integer(
        o,
        if o.get("offset").is_some() {
            "offset"
        } else {
            "startOffset"
        },
        0,
        0,
        9_007_199_254_740_991,
        bad,
    )?;
    let limit = integer(o, "limit", 8, 1, 32, bad)?;
    let budget = integer(o, "maxBytes", 16000, 1024, 65536, bad)?;
    let root = c.entry(id)?;
    let entries = arr(&c.base["entries"])
        .iter()
        .filter(|e| e["contextDigest"] == root["contextDigest"]);
    let has_env = |e: &Value| !text(e, "environmentDigest").trim().is_empty();
    let known = has_env(root);
    let unknown = entries.clone().filter(|e| !has_env(e)).count();
    let scope = entries
        .filter(|e| known && e["environmentDigest"] == root["environmentDigest"])
        .collect::<Vec<_>>();
    let recorded = scope
        .iter()
        .filter(|e| e["dependencies"]["coverage"] == "recorded")
        .count();
    let mut matches = vec![];
    for e in &scope {
        let uses = [("statement", "statement-use"), ("proof", "proof-use")]
            .into_iter()
            .filter(|(k, _)| {
                arr(&e["dependencies"][*k]).iter().any(|r| {
                    r["file"] == root["file"]
                        && bare_name(text(r, "name")) == bare_name(text(root, "name"))
                })
            })
            .map(|(_, label)| label)
            .collect::<Vec<_>>();
        if !uses.is_empty() {
            matches.push((*e, uses));
        }
    }
    matches.sort_by(|(a, _), (b, _)| {
        ["name", "file", "id"]
            .iter()
            .map(|k| COLLATOR.compare(text(a, k), text(b, k)))
            .find(|x| !x.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let total = matches.len();
    if offset > total {
        return Err("math_knowledge_consumers_position_invalid".into());
    }
    let packet = |rows: &[Value]| {
        let next = offset + rows.len();
        let mut v = json!({"schema":"theorem-os.theorem-knowledge-consumers.v1","rootId":id,"contextDigest":root["contextDigest"],"evidence":c.base["evidence"],"requiresFreshCheck":true,
            "environmentMatch":if known{"exact"}else{"unknown"},"coverage":{"status":if !known||recorded<scope.len()||unknown>0{"unknown"}else{"recorded"},
            "scopedEntries":scope.len(),"recordedEntries":recorded,"unavailableEntries":scope.len()-recorded,"unknownEnvironmentEntries":unknown},
            "referenceSemantics":"local-transitive-closure","applicationArguments":"not-recorded","use":"historical-advisory","absence":"not-evidence-of-no-consumers",
            "total":total,"offset":offset,"consumers":rows,"truncated":next<total});
        if next < total {
            v["nextOffset"] = next.into();
        }
        v
    };
    let fits = |rows: &[Value]| packet(rows).to_string().len() < budget;
    let mut rows = vec![];
    let too_small = "math_knowledge_consumers_budget_too_small";
    if !fits(&rows) {
        return Err(too_small.into());
    }
    for (e, uses) in matches.iter().skip(offset).take(limit) {
        let i = rows.len();
        rows.push(row(c, e, uses));
        if !fits(&rows) {
            rows.pop();
            if rows.is_empty() {
                return Err(too_small.into());
            }
            break;
        }
        for k in FIELDS {
            let value = &e[k];
            if rows[i]["fields"][k]["bytes"].as_u64().unwrap()
                <= if k == "type" { 1024 } else { 512 }
            {
                rows[i]["fields"][k]["value"] = value.clone();
                rows[i]["fields"][k]["complete"] = true.into();
                if fits(&rows) {
                    continue;
                }
                rows[i]["fields"][k]
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("value");
                rows[i]["fields"][k]["complete"] = false.into();
            }
            let mut units = 0;
            let preview = field_text(value)
                .chars()
                .take_while(|c| {
                    units += c.len_utf16();
                    units <= 160
                })
                .collect::<String>();
            rows[i]["fields"][k]["preview"] = preview.into();
            if !fits(&rows) {
                rows[i]["fields"][k]
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("preview");
            }
        }
    }
    Ok(packet(&rows))
}
