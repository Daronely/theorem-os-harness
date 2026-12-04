//! Render the saved comparison of the original text, compiled statement and recorded reviews.
mod correspondences;
pub mod page;
use super::{Result, compilation, text};
use crate::{catalog::hash, knowledge::archive::arr};
use serde_json::{Value, json};
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{self, Mode, whitespace},
};
fn fields(v: &Value, names: &[&str]) -> Value {
    Value::Object(
        names
            .iter()
            .filter_map(|&k| Some((k.into(), v.get(k)?.clone())))
            .collect(),
    )
}
fn plan(v: &Value) -> Value {
    let mut result = fields(v, &["taskKind"]);
    for key in ["conclusions", "assumptions", "definitions", "unresolved"] {
        result[key] = arr(&v[key])
            .iter()
            .map(|item| {
                let mut section = fields(item, &["mathematics", "description"]);
                if key == "conclusions" {
                    section["targets"] = item["targetNames"].clone()
                }
                if key == "definitions" {
                    section["names"] = item["leanNames"].clone()
                }
                section["quotes"] = arr(&item["spanIds"])
                    .iter()
                    .filter_map(|id| {
                        arr(&v["spans"])
                            .iter()
                            .find(|s| s["id"] == *id)
                            .map(|s| s["text"].clone())
                    })
                    .collect();
                section
            })
            .collect();
    }
    result
}
fn reviewer(id: &str, v: &Value) -> Value {
    let structured = v.get("correspondences").is_some();
    let checks = v["checks"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, val)| {
            let value = if structured {
                val.clone()
            } else {
                Value::String(
                    val.as_str()
                        .map(String::from)
                        .unwrap_or_else(|| val.to_string()),
                )
            };
            json!({"name":key,"value":value})
        })
        .collect::<Vec<_>>();
    let mut result = json!({"reviewer":id,"verdict":v["verdict"],"summary":v["summary"],"checks":checks,"issues":v.get("issues").cloned().unwrap_or_else(||json!([]))});
    if let Some(f) = v.get("fidelity") {
        result["fidelity"]=arr(&f["targets"]).iter().map(|t|json!({"target":t["targetName"],"original":t["originalFragment"],"sourceClaim":t["sourceClaim"],"candidateClaim":t["candidateClaim"]})).collect();
    }
    result
}
fn reviews(e: &Value) -> Vec<(&str, &Value)> {
    if let Some(w) = e.get("workflow") {
        arr(&w["reviews"])
            .iter()
            .map(|v| (text(&v["reviewerId"]), &v["review"]))
            .collect::<Vec<_>>()
    } else {
        e.get("review")
            .map(|v| ("reviewer", v))
            .into_iter()
            .collect()
    }
}
/// Place the accepted statement's quoted fragments only in the matching declarations of the proof.
pub(crate) fn problem(e: &Value, proof: &str) -> Value {
    let candidate =
        declarations::without_comments(&text(&e["candidate"]["source"]).replace("\r\n", "\n"));
    let names: std::collections::HashSet<_> =
        declarations::qualified_names(&candidate, &declarations::scan(&candidate, Mode::Named))
            .into_iter()
            .collect();
    let masked = declarations::without_comments(proof);
    let declarations = declarations::scan(&masked, Mode::Named);
    let regions = declarations::qualified_names(&masked, &declarations)
        .into_iter()
        .zip(declarations)
        .filter(|(name, _)| names.contains(name))
        .map(|(_, region)| {
            let end = if region.kind == "theorem" {
                region.body
                    - if masked[..region.body].ends_with(":=") {
                        2
                    } else {
                        0
                    }
            } else {
                region.end
            };
            region.start..end
        })
        .collect::<Vec<_>>();
    let original = text(&e["request"]["statement"]);
    json!({"problemId":e["request"]["problemId"], "original":original,
        "correspondences":correspondences::collect(original, proof, &masked, &reviews(e), &regions)})
}
pub fn data(e: &Value) -> Result<Value> {
    let r = &e["request"];
    let environment = compilation::environment(r)?;
    let statement = text(&e["candidate"]["source"]).replace("\r\n", "\n");
    let original = text(&r["statement"]);
    let masked = declarations::without_comments(&statement);
    let regions = declarations::scan(&masked, Mode::Named);
    let names = declarations::qualified_names(&masked, &regions);
    let line = |at| {
        1 + masked.as_bytes()[..at]
            .iter()
            .filter(|&&b| b == b'\n')
            .count()
    };
    let original_u16: Vec<_> = statement.encode_utf16().collect();
    let targets = arr(&e["targets"])
        .iter()
        .map(|t| {
            let mut start = 1;
            let mut end = line(masked.len());
            if let Some(i) = names.iter().position(|name| t["name"] == name.as_str()) {
                let region = &regions[i];
                start = line(region.start);
                let raw_end = masked[..region.end].encode_utf16().count();
                let mut trim = raw_end;
                while trim > 0
                    && char::from_u32(original_u16[trim - 1] as u32).is_some_and(whitespace)
                {
                    trim -= 1;
                }
                end = original_u16[..trim.saturating_sub(1)]
                    .iter()
                    .filter(|&&n| n == 10)
                    .count()
                    + 1;
            }
            json!({"name":t["name"],"lines":{"start":start,"end":end}})
        })
        .collect::<Vec<_>>();
    let reviews = reviews(e);
    let all = 0..masked.len();
    let mut result = json!({"schema":"theorem-os.web-formalization-report.v1","problemId":r["problemId"],"original":original,"statement":statement,"environment":r["environment"],"toolchain":environment["toolchain"],"mathlibRevision":environment["mathlibRevision"],"targets":targets,
    "correspondences":correspondences::collect(original,&statement,&masked,&reviews,std::slice::from_ref(&all))});
    if e["schema"] == "theorem-os.formalization-evidence.v4" {
        result["semanticReview"] = "not-performed".into()
    }
    result["backtranslation"] = e.get("translation").map_or(Value::Null, |v| {
        let mut translation = fields(v, &["mathematics", "assumptions", "definitions"]);
        translation["targets"] = arr(&v["targets"])
            .iter()
            .map(|v| fields(v, &["name", "mathematics"]))
            .collect();
        translation
    });
    result["coverage"]=arr(&e["candidate"]["coverage"]).iter().map(|v|{
        let quote=text(&v["originalText"]);json!({"original":quote,"originalStart":original.find(quote).map(|i|original[..i].encode_utf16().count()),"targets":v["targetNames"],"explanation":v["explanation"]})
    }).collect();
    if let Some(p) = e["workflow"]["plan"].get("output") {
        result["plan"] = plan(p)
    }
    result["reviews"] = reviews
        .into_iter()
        .map(|(name, v)| reviewer(name, v))
        .collect();
    for k in ["model", "effort"] {
        result[k] = r[k].clone()
    }
    result["rounds"] = e["round"].clone();
    result["evidenceSha256"] = hash(&canonical_json(e)).into();
    result["approvedAt"] = e["approvedAt"].clone();
    Ok(result)
}
