//! Exact, byte-bounded read packets using historical UTF-16 cursor positions.
mod relations;
use super::{
    Result,
    archive::{Archive, arr, digest_json, locate, strings},
};
use crate::catalog::hash;
use serde_json::{Value, json};
use theoremos_lean::configuration::canonical_json;

pub(super) fn integer(
    options: &Value,
    key: &str,
    default: usize,
    min: usize,
    max: usize,
    error: &str,
) -> Result<usize> {
    match options.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|n| n.fract() == 0. && *n >= min as f64 && *n <= max as f64)
            .map(|n| n as usize)
            .ok_or_else(|| error.into()),
    }
}
fn offset(text: &str, units: usize, error: &str) -> Result<usize> {
    let mut pos = 0;
    for (byte, ch) in text.char_indices() {
        if pos == units {
            return Ok(byte);
        }
        pos += ch.len_utf16();
        if pos > units {
            break;
        }
    }
    if pos == units {
        Ok(text.len())
    } else {
        Err(error.into())
    }
}
fn page(
    source: &str,
    begin: usize,
    end: usize,
    budget: usize,
    packet: impl Fn(usize) -> Value,
    error: &str,
) -> Result<Value> {
    let fits = |v: &Value| v.to_string().len() < budget;
    if end - begin <= budget {
        let whole = packet(end);
        if fits(&whole) {
            return Ok(whole);
        }
    }
    if !fits(&packet(begin)) {
        return Err(error.into());
    }
    let mut lower = begin + 1;
    let mut upper = end.min(begin + budget);
    let mut best = begin;
    while lower <= upper {
        let mid = lower + (upper - lower) / 2;
        let candidate = source.floor_char_boundary(mid);
        if fits(&packet(candidate)) {
            best = candidate;
            lower = mid + 1;
        } else {
            upper = mid - 1;
        }
    }
    if best == begin && end > begin {
        return Err(error.into());
    }
    Ok(packet(best))
}
fn extend(to: &mut Value, from: &Value) {
    to.as_object_mut()
        .unwrap()
        .extend(from.as_object().unwrap().clone());
}
fn group(e: &Value) -> String {
    digest_json(
        &json!({"name":e["name"],"type":e["type"],"declaration":e["declaration"],"typeKind":e["typeKind"]}),
    )
}
pub(crate) fn version(e: &Value, options: &Value) -> Value {
    let origins = arr(&e["provenance"]);
    let values = |k: &str| {
        strings(
            origins
                .iter()
                .filter_map(|p| p[k].as_str())
                .filter(|s| !s.is_empty()),
        )
    };
    let check = |key: &str, stored: Vec<&str>| match options[key].as_str() {
        None => "not-requested",
        Some(k) if stored.contains(&k) => "match",
        Some(_) if !stored.is_empty() => "different",
        _ => "unknown",
    };
    let mut environment = values("environmentDigest");
    if let Some(s) = e["environmentDigest"].as_str().filter(|s| !s.is_empty()) {
        environment.push(s);
    }
    let mut result = json!({"id":e["id"],"contextDigest":e["contextDigest"]});
    if let Some(env) = e.get("environmentDigest") {
        result["environmentDigest"] = env.clone();
    }
    extend(
        &mut result,
        &json!({"problemIds":values("problemId"),"sourceKinds":values("kind"),"problemReceiptDigests":values("problemReceiptDigest"),"premisesCount":arr(&e["premises"]).len(),
        "premisesDigest":digest_json(&e["premises"]),"dependenciesDigest":digest_json(&e["dependencies"]),"dependencyCoverage":e["dependencies"]["coverage"],
        "environmentMatch":check("environmentDigest",environment),"problemReceiptMatch":check("problemReceiptDigest",values("problemReceiptDigest"))}),
    );
    result
}
fn versions(c: &Archive, e: &Value) -> Vec<Value> {
    let g = group(e);
    arr(&c.base["entries"])
        .iter()
        .filter(|x| group(x) == g)
        .map(|x| version(x, &Value::Null))
        .collect()
}
fn get(c: &Archive, id: &str, source: Option<&str>) -> Result<Value> {
    let e = c.entry(id)?;
    let text = c.source(e, source)?;
    let mut result = json!({"evidence":c.base["evidence"],"requiresFreshCheck":true,
        "reuse":"Adapt the declaration and required context only in owned sources. Confirm its type and every premise with Lean; historical receipts never grant current or official acceptance."});
    extend(&mut result, e);
    result["relatedVersions"] = json!(versions(c, e));
    let files = &c.base["contexts"][e["contextDigest"].as_str().unwrap()];
    result["files"]=json!(files.as_object().unwrap().iter().map(|(file,sha)|json!({"file":file,"sha256":sha,"bytes":c.source_bytes(sha.as_str().unwrap())})).collect::<Vec<_>>());
    if let Some(file) = source {
        result["source"] = json!({"file":file,"text":text});
    }
    Ok(result)
}
const FIELDS: [&str; 13] = [
    "name",
    "file",
    "type",
    "premises",
    "environmentDigest",
    "description",
    "dependencies",
    "provenance",
    "relatedVersions",
    "files",
    "elaboration",
    "applicationHints",
    "libraryMetadata",
];
fn metadata(c: &Archive, id: &str, o: &Value) -> Result<Value> {
    let bad = "math_knowledge_metadata_options_invalid";
    let selected = o["field"].as_str();
    if selected.is_some_and(|s| !FIELDS.contains(&s))
        || (selected.is_none() && o.get("startOffset").is_some())
    {
        return Err(bad.into());
    }
    let begin = integer(o, "startOffset", 0, 0, 9_007_199_254_740_991, bad)?;
    let budget = integer(o, "maxBytes", 16000, 1024, 65536, bad)?;
    let e = c.entry(id)?;
    c.source(e, None)?;
    let files = &c.base["contexts"][e["contextDigest"].as_str().unwrap()];
    let value = |field: &str| match field {
        "files" => json!(
            strings(files.as_object().unwrap().keys().map(String::as_str))
                .into_iter()
                .map(|file| json!({"file":file,"sha256":files[file]}))
                .collect::<Vec<_>>()
        ),
        "relatedVersions" => {
            let mut vs = versions(c, e);
            vs.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
            json!(vs)
        }
        "applicationHints" if e.get(field).is_none() => json!([]),
        _ => e[field].clone(),
    };
    let measure = |v: &Value| {
        let text = v
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| canonical_json(v));
        let format = if v.is_string() { "text" } else { "json" };
        let mut info = json!({"format":format,"sha256":hash(&text),"bytes":text.len()});
        if let Some(arr) = v.as_array() {
            info["count"] = json!(arr.len());
        }
        (text, info)
    };
    let identity = json!({"schema":"theorem-os.theorem-knowledge-metadata.v1","id":e["id"],"contextDigest":e["contextDigest"],"sourceSha256":files[e["file"].as_str().unwrap()],
        "typeKind":e["typeKind"],"kind":e["kind"],"evidence":c.base["evidence"],"requiresFreshCheck":true,"contextCoverage":"metadata-only-not-complete-lean-context"});
    if let Some(key) = selected {
        let (text, info) = measure(&value(key));
        let start = offset(&text, begin, "math_knowledge_metadata_position_invalid")?;
        return page(
            &text,
            start,
            text.len(),
            budget,
            |end| {
                let displayed = &text[start..end];
                let next = begin + displayed.encode_utf16().count();
                let mut result = identity.clone();
                extend(
                    &mut result,
                    &json!({"mode":"field","field":key,"format":info["format"],"sha256":info["sha256"],"bytes":info["bytes"],"offsetEncoding":"utf16-code-unit","endOffsetExclusive":true,
            "display":{"startOffset":begin,"endOffset":next,"bytes":displayed.len()},"text":displayed,"truncated":end<text.len()}),
                );
                if end < text.len() {
                    result["nextOffset"] = json!(next);
                }
                result
            },
            "math_knowledge_metadata_budget_too_small",
        );
    }
    let mut result = identity;
    let mut fields = json!({});
    let mut values = Vec::new();
    for k in FIELDS
        .into_iter()
        .filter(|k| *k != "libraryMetadata" || e.get(*k).is_some())
    {
        let v = value(k);
        let (_, mut info) = measure(&v);
        let details = info.clone();
        info["complete"] = false.into();
        info["read"] = json!({"field":k,"startOffset":0});
        fields[k] = info;
        values.push((k, v, details));
    }
    extend(
        &mut result,
        &json!({"mode":"summary","allFieldsComplete":false,"fields":fields,"proofSource":{"readWith":"knowledge source","fileField":"file","nameField":"name"}}),
    );
    if result.to_string().len() >= budget {
        return Err("math_knowledge_metadata_budget_too_small".into());
    }
    let mut complete = true;
    for (k, v, mut info) in values {
        info["complete"] = true.into();
        info["value"] = v;
        let old = std::mem::replace(&mut result["fields"][k], info);
        if result.to_string().len() >= budget {
            result["fields"][k] = old;
            complete = false;
        }
    }
    result["allFieldsComplete"] = complete.into();
    Ok(result)
}
fn source(c: &Archive, id: &str, o: &Value) -> Result<Value> {
    let bad = "math_knowledge_source_options_invalid";
    let file = o["file"].as_str();
    let named = o["name"].as_str();
    let line = o.get("startLine").is_some();
    let cursor = o.get("startOffset").is_some();
    if file == Some("")
        || named == Some("")
        || (named.is_some() && (line || cursor))
        || (line && cursor)
    {
        return Err(bad.into());
    }
    let n = integer(o, "lines", 80, 1, 200, bad)?;
    let budget = integer(o, "maxBytes", 16000, 1024, 65536, bad)?;
    let line_number = integer(o, "startLine", 1, 1, 9_007_199_254_740_991, bad)?;
    let start = integer(o, "startOffset", 0, 0, 9_007_199_254_740_991, bad)?;
    let e = c.entry(id)?;
    let text = c.source(e, file)?;
    let file = file.unwrap_or(e["file"].as_str().unwrap());
    let sha = &c.base["contexts"][e["contextDigest"].as_str().unwrap()][file];
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let region = named.map(|s| locate(&text, s)).transpose()?;
    let position = "math_knowledge_source_position_invalid";
    let begin = if let Some(r) = &region {
        r.start
    } else if cursor {
        offset(&text, start, position)?
    } else {
        *starts.get(line_number - 1).ok_or(position)?
    };
    let selection_end = region.as_ref().map_or(text.len(), |r| r.end);
    let first_line = starts.partition_point(|s| *s <= begin);
    let end = selection_end.min(
        starts
            .get(first_line - 1 + n)
            .copied()
            .unwrap_or(text.len()),
    );
    let begin_units = text[..begin].encode_utf16().count();
    page(
        &text,
        begin,
        end,
        budget,
        |end| {
            let excerpt = &text[begin..end];
            let next = begin_units + excerpt.encode_utf16().count();
            let line_at = |p| starts.partition_point(|s| *s <= p);
            let mut result = json!({"id":e["id"],"contextDigest":e["contextDigest"],"file":file,"sha256":sha,"evidence":c.base["evidence"],"requiresFreshCheck":true,
        "contextCoverage":"source-excerpt-not-complete-context","sourceBytes":text.len(),"sourceLines":starts.len(),"offsetEncoding":"utf16-code-unit","endOffsetExclusive":true,
        "mode":if region.is_some(){"name"}else if cursor{"offset"}else{"lines"},"display":{"startOffset":begin_units,"endOffset":next,"startLine":first_line,"endLine":line_at(if end>begin{end-1}else{begin}),"bytes":excerpt.len()},"text":excerpt,"truncated":end<selection_end});
            if end < selection_end {
                result["nextOffset"] = next.into();
                result["nextStartLine"] = line_at(end).into();
            }
            if let Some(r) = &region {
                result["declaration"] = json!({"name":r.name,"qualifiedName":r.qualified_name,"namespace":r.namespace,"kind":r.kind,"startOffset":begin_units,
            "bodyOffset":text[..r.body].encode_utf16().count(),"endOffset":text[..r.end].encode_utf16().count(),"startLine":first_line,"endLine":line_at(r.end-1),"complete":end==r.end});
            }
            result
        },
        "math_knowledge_source_budget_too_small",
    )
}
fn finding(c: &Archive, id: &str, o: &Value) -> Result<Value> {
    let bad = "math_knowledge_finding_options_invalid";
    let begin = integer(o, "startOffset", 0, 0, 9_007_199_254_740_991, bad)?;
    let budget = integer(o, "maxBytes", 16000, 1024, 65536, bad)?;
    let e = arr(&c.base["routeFindings"])
        .iter()
        .find(|e| e["id"] == id)
        .ok_or("math_knowledge_finding_not_found")?;
    let mut value = json!({"schema":"theorem-os.knowledge-route-finding.v1","advisoryOnly":true,"reuse":"Review the exact assumptions, evidence and reconsideration conditions. A recorded refutation does not refute the original theorem or authorize parking a task. Recheck local Lean claims in the current environment."});
    extend(&mut value, e);
    let text = canonical_json(&value);
    let sha = hash(&text);
    let start = offset(&text, begin, "math_knowledge_finding_position_invalid")?;
    page(
        &text,
        start,
        text.len(),
        budget,
        |end| {
            let excerpt = &text[start..end];
            let next = begin + excerpt.encode_utf16().count();
            let mut packet = json!({"schema":"theorem-os.knowledge-route-finding-page.v1","id":e["id"],"scopeDigest":e["scopeDigest"],"evidence":e["evidence"],"acceptance":e["acceptance"],
            "advisoryOnly":true,"sha256":sha,"bytes":text.len(),"offsetEncoding":"utf16-code-unit","endOffsetExclusive":true,"display":{"startOffset":begin,"endOffset":next,"bytes":excerpt.len()},
            "text":excerpt,"truncated":end<text.len()});
            if end < text.len() {
                packet["nextOffset"] = next.into();
            }
            packet
        },
        "math_knowledge_finding_budget_too_small",
    )
}
pub fn read(c: &Archive, command: &str, id: &str, o: &Value) -> Result<Value> {
    match command {
        "get" if o["metadata"] == true => metadata(c, id, o),
        "get" => get(c, id, o["source"].as_str()),
        "source" => source(c, id, o),
        "finding" => finding(c, id, o),
        "dependencies" => relations::dependencies(c, id, o),
        "consumers" => relations::consumers(c, id, o),
        _ => Err(format!("Unknown knowledge read operation: {command}")),
    }
}
