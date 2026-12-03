//! Build the planner catalogue and freeze the same input identity used by previous rounds.
use crate::catalog::hash;
use serde_json::{Value, json};
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{self, Mode, whitespace},
};

fn summary(source: &str, regions: &[declarations::Region<'_>]) -> Option<String> {
    let doc = source.match_indices("/-").find_map(|(offset, _)| {
        let comment = &source[offset + 2..];
        let comment = comment.strip_prefix(['!', '-'])?;
        let (text, _) = comment.split_once("-/")?;
        Some(
            text.split(whitespace)
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        )
    });
    let summary = doc.filter(|d| !d.is_empty()).unwrap_or_else(|| {
        regions
            .iter()
            .take(12)
            .map(|region| region.name)
            .collect::<Vec<_>>()
            .join(", ")
    });
    // The legacy protocol slices at a UTF-16 offset. Delegate the isolated surrogate
    // case to its original encoder so old checkpoint digests continue to match.
    let units: Vec<_> = summary.encode_utf16().take(600).collect();
    String::from_utf16(&units).ok()
}

fn catalogue(modules: &[Value]) -> Result<Option<Vec<Value>>, String> {
    let mut result = Vec::with_capacity(modules.len());
    for module in modules {
        let file = module["file"].as_str().ok_or("auto_library_file_invalid")?;
        let source = module["source"]
            .as_str()
            .ok_or("auto_library_source_invalid")?;
        let name = file
            .strip_suffix(".lean")
            .ok_or("auto_library_file_invalid")?
            .replace('/', ".");
        let auto = file.starts_with("Submission/Library/Auto/");
        let regions = declarations::scan(source, Mode::Named);
        let count = regions.iter().filter(|r| r.kind == "theorem").count();
        let theorems: Vec<_> = if auto {
            declarations::qualified_names(source, &regions)
                .into_iter()
                .zip(&regions)
                .filter_map(|(n, r)| (r.kind == "theorem").then_some(n))
                .collect()
        } else {
            vec![]
        };
        let Some(summary) = summary(source, &regions) else {
            return Ok(None);
        };
        result.push(json!({"module":name,"file":file,"auto":auto,"declarations":count,"theorems":theorems,"summary":summary}));
    }
    Ok(Some(result))
}

pub fn input(raw: &str) -> Result<Value, String> {
    let Ok(data) = serde_json::from_str::<Value>(raw) else {
        // Legacy JS strings may contain an unpaired UTF-16 code unit.
        return Ok(Value::Null);
    };
    let mut challenge = json!({
        "id": data["challengeId"], "source": data["challenge"], "task": data["task"]
    });
    if let Some(targets) = data.get("definitionTargets") {
        challenge["definitionTargets"] = targets.clone();
    }
    let library = if let Some(modules) = data["modules"].as_array() {
        let Some(library) = catalogue(modules)? else {
            return Ok(Value::Null);
        };
        json!(library)
    } else {
        data["library"].clone()
    };
    let mut body = json!({
        "protocol": "theorem-os.auto-library-planner.v1", "challenge": challenge, "environment": data["environment"],
        "conventions": {"directory":"Submission/Library/Auto","namespace":"TheoremOS.Auto","file":"Submission/Library/Auto/<Name>.lean","maxLeanBytes":131072},
        "library":library,"takenNames":data["taken"],"module":data["module"],"round":data["round"],"maxRounds":data["maxRounds"],
        "feedback":data["feedback"],"previous":data["previous"]
    });
    if let Some(demand) = data.get("demand") {
        body["demand"] = demand.clone();
    }
    body["inputDigest"] = hash(&canonical_json(&body)).into();
    Ok(body)
}
