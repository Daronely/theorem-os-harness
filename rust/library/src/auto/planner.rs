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

pub fn theorems(source: &str) -> Vec<String> {
    let regions = declarations::scan(source, Mode::Named);
    declarations::qualified_names(source, &regions)
        .into_iter()
        .zip(&regions)
        .filter_map(|(n, r)| (r.kind == "theorem").then_some(n))
        .collect()
}

pub fn validate(
    value: &Value,
    input: &Value,
    target_names: &Value,
) -> (Option<Value>, Vec<String>) {
    let fields = [
        "name",
        "summary",
        "sources",
        "lean",
        "target",
        "application",
        "remaining",
    ];
    let invalid = || {
        (
            None,
            vec!["OUTPUT.json does not match OUTPUT.schema.json".into()],
        )
    };
    if fields.iter().any(|key| value.get(key).is_none()) {
        return invalid();
    }
    // State keeps the same plan schema with defaults for historical rounds.
    let Some(state) = crate::knowledge::schema::parse_root(
        "autoState",
        &json!({
            "schema":"theorem-os.auto-library-state.v1", "requestDigest":hash(""),
            "status":"running", "sessions":[], "elapsedMs":0,
            "modules":[{"index":0,"status":"open","openedAtMs":0,"rounds":[
                {"round":1,"phase":"plan","pool":[],"taken":[],"plan":value}
            ]}]
        }),
    ) else {
        return invalid();
    };
    let plan = state["modules"][0]["rounds"][0]["plan"].clone();
    let lean = super::s(&plan["lean"]);
    let name = super::s(&plan["name"]);
    let qualified = theorems(lean);
    let source = super::s(&input["challenge"]["source"]);
    let regions = declarations::scan(source, Mode::Named);
    let target = &plan["target"];
    let problem = if plan["inputDigest"] != input["inputDigest"] {
        Some("inputDigest must be copied from INPUT.json".into())
    } else if plan["decision"] == "none" {
        fields.iter().any(|&key| !plan[key].is_null()).then(||
            "decision none requires name, summary, sources, lean, target, application and remaining to be null".into())
    } else if fields.iter().any(|&key| plan[key].is_null()) {
        Some("decision module requires name, summary, sources, lean, target, application and remaining".into())
    } else if !declarations::qualified_names(source, &regions)
        .iter()
        .zip(&regions)
        .any(|(n, r)| {
            target == n
                && (r.kind == "theorem"
                    || crate::knowledge::archive::arr(target_names).contains(target))
        })
    {
        Some(
            "target must name a theorem or explicit definition target in INPUT.challenge.source"
                .into(),
        )
    } else if !qualified
        .iter()
        .any(|n| super::s(&plan["application"]).contains(n))
    {
        Some("application must name a theorem stated in the proposed module".into())
    } else if let Some(consumer) = plan.get("consumerApplication").filter(|v| !v.is_null())
        && (!qualified
            .iter()
            .any(|n| consumer["declaration"] == n.as_str())
            || consumer["application"]["context"]["file"] != "Submission.lean"
            || consumer["application"]["context"]["declaration"] != *target)
    {
        Some("consumerApplication must name a stated module theorem and the selected original target context".into())
    } else if crate::knowledge::archive::arr(&input["takenNames"])
        .iter()
        .any(|taken| super::s(taken).eq_ignore_ascii_case(name))
    {
        Some(format!("name {name} is taken; choose another"))
    } else {
        None
    };
    let problems = if let Some(problem) = problem {
        vec![problem]
    } else if plan["decision"] != "none" {
        let modules = crate::knowledge::archive::arr(&input["library"])
            .iter()
            .map(|m| super::s(&m["module"]).to_owned())
            .collect();
        crate::host_release::auto_source::inspect(name, lean, &modules, true)
    } else {
        vec![]
    };
    (Some(plan), problems)
}
