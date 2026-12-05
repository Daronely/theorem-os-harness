//! Check accepted campaign inputs and prepare the public reader's lazy records.
use super::{array, hash, invalid, read_json, source_route, string};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs, io,
    path::{Component, Path},
};

pub(super) struct Catalog {
    pub snapshot: String,
    pub records: Vec<Value>,
}

fn fields(value: &Value, keys: &[&str]) -> Value {
    let mut result = serde_json::Map::new();
    for &key in keys {
        if let Some(v) = value.get(key) {
            result.insert(key.to_owned(), v.clone());
        }
    }
    Value::Object(result)
}

fn valid_digest(digest: &str, length: usize) -> bool {
    digest.len() == length
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn read(repo: &Path) -> io::Result<Catalog> {
    let base = repo.join("research/openai-math");
    let input = read_json(&base.join("manifest.json"))?;
    let walkthroughs = read_json(&repo.join("docs/web/proof-walkthroughs.json"))?;
    let figures = read_json(&repo.join("docs/web/proof-figure-markup.json"))?;
    let snapshot = string(&input["capturedAt"]);
    if input["schema"] != "theoremos.campaign-archive.v1"
        || chrono::DateTime::parse_from_rfc3339(snapshot).is_err()
    {
        return Err(invalid("Invalid campaign archive manifest"));
    }
    let id_pattern = Regex::new(r"^openai_[a-z0-9_]+$").unwrap();
    let directory_pattern = Regex::new(r"^[A-Za-z0-9_-]+$").unwrap();
    let uuid = Regex::new(r"^[a-fA-F0-9]{8}(-[a-fA-F0-9]{4}){3}-[a-fA-F0-9]{12}$").unwrap();
    let entries = array(&input["records"]);
    let mut records = Vec::with_capacity(entries.len());
    let mut seen = HashSet::new();
    for entry in entries {
        let id = string(&entry["id"]);
        let directory = string(&entry["directory"]);
        let campaign = &entry["campaign"];
        let fail = |detail: &str| invalid(format!("Campaign {detail}: {id}"));
        if !id_pattern.is_match(id)
            || !seen.insert(id)
            || !directory_pattern.is_match(directory)
            || campaign["target"] != directory
            || !uuid.is_match(string(&campaign["runId"]))
            || !valid_digest(string(&campaign["proofCommit"]), 40)
            || !valid_digest(string(&campaign["proofSha256"]), 64)
            || array(&campaign["targets"]).is_empty()
            || array(&campaign["kernelReceiptIds"]).is_empty()
            || campaign["comparatorExitCode"] != 0
            || entry["status"] != "locally_verified"
            || entry["processSummary"]["runs"]
                .as_u64()
                .is_none_or(|runs| runs == 0)
            || entry["processSummary"]["tasks"].as_u64().is_none()
            || chrono::DateTime::parse_from_rfc3339(string(&entry["updatedAt"])).is_err()
            || [
                "title",
                "subtitle",
                "area",
                "summary",
                "model",
                "declaration",
            ]
            .iter()
            .any(|key| !entry[*key].is_string())
            || ["subtitle", "area", "summary"]
                .iter()
                .any(|key| !entry["en"][*key].is_string())
            || ["attribution", "evidenceUrl"]
                .iter()
                .any(|key| !campaign[*key].is_string())
            || ["reviewStatus", "attributionEn"]
                .iter()
                .any(|key| campaign.get(*key).is_some_and(|v| !v.is_string()))
            || ["targets", "kernelReceiptIds"]
                .iter()
                .any(|key| array(&campaign[*key]).iter().any(|v| !v.is_string()))
        {
            return Err(fail("identity mismatch"));
        }
        let files = entry["files"]
            .as_object()
            .ok_or_else(|| fail("files missing"))?;
        if files.get("Submission.lean") != Some(&campaign["proofSha256"])
            || !files.contains_key("Challenge.lean")
        {
            return Err(fail("proof mismatch"));
        }
        let mut sources = Vec::new();
        let (mut process, mut verification) = (Value::Null, Value::Null);
        let directory_path = base.join(directory).canonicalize()?;
        for (name, digest) in files {
            let expected = string(digest);
            let relative = Path::new(name);
            if !valid_digest(expected, 64)
                || !relative
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
                || name.contains('\\')
                || name.is_empty()
            {
                return Err(fail(&format!("invalid file {name}")));
            }
            let path = directory_path.join(name).canonicalize()?;
            if !path.starts_with(&directory_path) {
                return Err(fail(&format!("invalid file {name}")));
            }
            let bytes = fs::read(path)?;
            if hash(&bytes) != expected {
                return Err(fail(&format!("checksum mismatch for {name}")));
            }
            if name == "verification.json" {
                verification = serde_json::from_slice(&bytes)?;
            } else if name == "process.json" {
                process = serde_json::from_slice(&bytes)?;
            } else if name.ends_with(".lean") {
                let code = String::from_utf8(bytes).map_err(invalid)?;
                let lines = code.bytes().filter(|&b| b == b'\n').count()
                    + usize::from(!code.ends_with('\n'));
                sources.push(json!({
                    "name": name, "code": code,
                    "path": format!("research/openai-math/{directory}/{name}"),
                    "url": format!("data/proofs/{id}/{name}"),
                    "sha256": expected, "lines": lines,
                }));
            }
        }
        if verification["runId"] != campaign["runId"]
            || verification["proofSha256"] != campaign["proofSha256"]
            || verification["status"] != "evaluated_passed"
            || verification["kernelStatus"] != "kernel_verified"
            || verification["comparatorExitCode"] != 0
        {
            return Err(fail("acceptance mismatch"));
        }
        if accepted_run(&process, campaign).is_none() {
            return Err(fail("process missing accepted run"));
        }
        if let Some(walkthrough) = array(&walkthroughs).iter().find(|w| w["recordId"] == id) {
            attach_walkthrough(id, &mut process, campaign, walkthrough, &figures)?;
        }
        let sources = json!(sources);
        process["sourceRoute"] = source_route::build(&sources, &process)?;
        records.push(json!({
            "id": id, "title": entry["title"], "subtitle": entry["subtitle"],
            "area": entry["area"], "summary": entry["summary"],
            "en": fields(&entry["en"], &["subtitle", "area", "summary"]),
            "status": entry["status"], "model": entry["model"], "updatedAt": entry["updatedAt"],
            "declaration": entry["declaration"],
            "campaign": fields(campaign, &["target", "runId", "targets", "proofCommit", "proofSha256",
                "kernelReceiptIds", "comparatorExitCode", "reviewStatus", "attribution", "attributionEn", "evidenceUrl"]),
            "processSummary": fields(&entry["processSummary"], &["runs","tasks"]),
            "process": process, "archiveUrl": format!("data/proofs/{id}/process.json"), "sources": sources,
        }));
    }
    if records.is_empty() {
        return Err(invalid(
            "No verified classic problems. Import campaign results before building the workbench.",
        ));
    }
    records.sort_by(|a, b| string(&b["updatedAt"]).cmp(string(&a["updatedAt"])));
    Ok(Catalog {
        snapshot: snapshot.to_owned(),
        records,
    })
}

fn accepted_run<'a>(process: &'a Value, campaign: &Value) -> Option<&'a Value> {
    array(&process["runs"])
        .iter()
        .find(|run| run["runId"] == campaign["runId"] && run["resultStatus"] == "evaluated_passed")
}

fn original_check(run: &Value, campaign: &Value) -> bool {
    array(&run["checks"]).iter().any(|check| {
        check["scope"] == "original"
            && check["status"] == "kernel_verified"
            && check["sourceDigest"] == campaign["proofSha256"]
    })
}

fn explanation_matches(item: &Value, campaign: &Value) -> bool {
    ["runId", "proofCommit", "proofSha256"]
        .iter()
        .all(|&key| item[key] == campaign[key])
}

fn attach_walkthrough(
    id: &str,
    process: &mut Value,
    campaign: &Value,
    walkthrough: &Value,
    figures: &Value,
) -> io::Result<()> {
    let fail = |detail: &str| invalid(format!("Proof walkthrough mismatch: {id}/{detail}"));
    if walkthrough["runId"] != campaign["runId"]
        || walkthrough["proofSha256"] != campaign["proofSha256"]
    {
        return if array(&process["explanations"])
            .iter()
            .any(|item| explanation_matches(item, campaign))
        {
            Ok(())
        } else {
            Err(fail("accepted identity"))
        };
    }
    let run = accepted_run(process, campaign).ok_or_else(|| fail("checked run"))?;
    let digest = string(&campaign["proofSha256"]);
    let source = &process["sources"][digest];
    let code = string(&source["code"]);
    if source["sha256"] != digest || hash(code) != digest || !original_check(run, campaign) {
        return Err(fail("checked source"));
    }
    let line_count = code.split('\n').count() as u64;
    let stages = array(&walkthrough["stages"]);
    let steps = array(&walkthrough["steps"]);
    if stages.is_empty()
        || stages
            .iter()
            .any(|stage| array(&stage["stepIds"]).is_empty())
        || !stages
            .iter()
            .flat_map(|stage| array(&stage["stepIds"]))
            .eq(steps.iter().map(|step| &step["id"]))
    {
        return Err(fail("reading stages"));
    }
    let id_pattern = Regex::new(r"^[a-z0-9-]+$").unwrap();
    let mut seen = HashSet::new();
    for step in steps {
        let step_id = string(&step["id"]);
        if !id_pattern.is_match(step_id)
            || seen.contains(step_id)
            || array(&step["dependsOn"])
                .iter()
                .any(|dep| !seen.contains(string(dep)))
            || array(&step["derivation"]).is_empty()
        {
            return Err(fail(step_id));
        }
        seen.insert(step_id);
        let evidence = &step["evidence"];
        let excerpt = &evidence["source"];
        let line = excerpt["line"].as_u64().unwrap_or(0);
        let end = excerpt["endLine"].as_u64().unwrap_or(0);
        if excerpt["name"] != "Submission.lean"
            || line == 0
            || end < line
            || end > line_count
            || array(&evidence["theorems"]).iter().any(|theorem| {
                !code.contains(string(theorem).rsplit('.').next().unwrap_or_default())
            })
        {
            return Err(fail(step_id));
        }
        for (key, collection) in [
            ("taskIds", "tasks"),
            ("deliveryIds", "deliveries"),
            ("checkIds", "checks"),
        ] {
            if array(&evidence[key])
                .iter()
                .any(|id| !array(&run[collection]).iter().any(|item| item["id"] == *id))
            {
                return Err(fail(step_id));
            }
        }
    }
    let mut walkthrough = walkthrough.clone();
    for step in walkthrough["steps"].as_array_mut().unwrap() {
        if let Some(figure) = step["figure"].as_str() {
            let markup = figures.get(figure).ok_or_else(|| fail("proof figure"))?;
            step["figureHtml"] = markup.clone();
        }
    }
    process["walkthrough"] = walkthrough;
    Ok(())
}

pub(super) fn packet(snapshot: &str, revision: &str, records: Vec<Value>) -> Value {
    json!({
        "schema": "theoremos.public-archive.v1", "repository": "https://github.com/HuggingMath/TheoremOS",
        "archiveRevision": revision, "snapshotAt": snapshot, "records": records,
    })
}

pub(super) fn portable(record: &Value) -> Value {
    let mut record = record.clone();
    if let Some(process) = record.get_mut("process").and_then(Value::as_object_mut) {
        process.shift_remove("sourceRoute");
    }
    record
}

pub(super) fn source_script(record: &Value) -> String {
    let sources = array(&record["sources"])
        .iter()
        .map(|file| (string(&file["name"]).to_owned(), file["code"].clone()))
        .collect::<serde_json::Map<_, _>>();
    format!(
        "(window.theoremosSources??={{}})[{}]={};\n",
        record["id"],
        Value::Object(sources)
    )
}

pub(super) fn process_script(record: &Value) -> String {
    format!(
        "(window.theoremosProcesses??={{}})[{}]={};\n",
        record["id"], record["process"]
    )
}

pub(super) fn reading_script(record: &Value) -> Option<String> {
    let campaign = &record["campaign"];
    let digest = string(&campaign["proofSha256"]);
    let process = &record["process"];
    let run = accepted_run(process, campaign)?;
    let source = process["sources"].get(digest)?;
    let mut result = json!({});
    if let Some(walkthrough) = selected_walkthrough(record) {
        result["walkthrough"] = walkthrough.clone();
    }
    let explanations = array(&process["explanations"]);
    if !explanations.is_empty() {
        result["explanations"] = process["explanations"].clone();
    }
    let mut sources = serde_json::Map::new();
    sources.insert(digest.to_owned(), source.clone());
    for item in explanations.iter().flat_map(|item| array(&item["sources"])) {
        let digest = string(&item["sha256"]);
        if let Some(source) = process["sources"].get(digest) {
            sources.insert(digest.to_owned(), source.clone());
        }
    }
    result["sources"] = json!(sources);
    result["runs"] = json!([run]);
    if let Some(file) = accepted_route_file(record) {
        let mut file = file.clone();
        file["code"] = json!("");
        for declaration in file["declarations"].as_array_mut().unwrap() {
            for step in declaration["steps"].as_array_mut().unwrap() {
                step["code"] = json!("");
            }
        }
        result["sourceRoute"] = json!({ "files": [file] });
    }
    Some(format!(
        "(window.theoremosReadingProcesses??={{}})[{}]={result};\n",
        record["id"]
    ))
}

fn selected_walkthrough(record: &Value) -> Option<&Value> {
    let walkthrough = &record["process"]["walkthrough"];
    (walkthrough["recordId"] == record["id"]
        && walkthrough["runId"] == record["campaign"]["runId"]
        && walkthrough["proofSha256"] == record["campaign"]["proofSha256"])
        .then_some(walkthrough)
}

fn accepted_route_file(record: &Value) -> Option<&Value> {
    array(&record["process"]["sourceRoute"]["files"])
        .iter()
        .find(|file| file["sha256"] == record["campaign"]["proofSha256"])
}

fn accepted_reading(record: &Value) -> Option<(&Value, &Value)> {
    let campaign = &record["campaign"];
    let process = &record["process"];
    let digest = &campaign["proofSha256"];
    let run = accepted_run(process, campaign)?;
    let source = process["sources"].get(string(digest))?;
    (source["sha256"] == *digest
        && original_check(run, campaign)
        && array(&record["sources"])
            .iter()
            .any(|file| file["name"] == "Submission.lean" && file["sha256"] == *digest))
    .then_some((run, source))
}

pub(super) fn index_record(record: &Value, process: Option<&str>, reading: Option<&str>) -> Value {
    let mut index = record.clone();
    index.as_object_mut().unwrap().shift_remove("process");
    if accepted_reading(record).is_some() {
        let files = array(&record["sources"]);
        let process = &record["process"];
        let campaign = &record["campaign"];
        let derived = array(&process["explanations"]).iter().any(|item| {
            explanation_matches(item, campaign)
                && array(&campaign["targets"]).contains(&item["target"])
                && array(&item["sources"]).iter().all(|source| {
                    files.iter().any(|file| {
                        file["name"] == source["name"] && file["sha256"] == source["sha256"]
                    }) && process["sources"][string(&source["sha256"])]["sha256"]
                        == source["sha256"]
                })
                && array(&item["sections"]).iter().all(|section| {
                    array(&item["sources"]).iter().any(|source| {
                        source["name"] == section["file"] && source["sha256"] == section["sha256"]
                    })
                })
        });
        index["readingMode"] = json!(if derived || selected_walkthrough(record).is_some() {
            "derivation"
        } else {
            "source"
        });
    }
    if let Some(process) = process {
        index["processSummary"]["version"] = json!(&hash(process)[..16]);
        if let Some(reading) = reading {
            index["processSummary"]["readingVersion"] = json!(&hash(reading)[..16]);
        }
    }
    let sources = array(&record["sources"]);
    let filename = if record["status"] == "in_progress_not_officially_accepted" {
        "Challenge.lean"
    } else {
        "Submission.lean"
    };
    let main = sources
        .iter()
        .find(|file| file["name"] == filename)
        .unwrap_or(&sources[0]);
    let lines = string(&main["code"]).split('\n').collect::<Vec<_>>();
    let declaration = string(&record["declaration"]);
    let start = if declaration.is_empty() {
        0
    } else {
        lines
            .iter()
            .position(|line| line.starts_with(declaration))
            .unwrap_or(0)
    };
    index["excerpt"] = json!(lines[start..lines.len().min(start + 7)].join("\n"));
    for file in index["sources"].as_array_mut().unwrap() {
        file.as_object_mut().unwrap().shift_remove("code");
    }
    index
}

pub(super) fn reading_context(record: &Value) -> Option<Value> {
    let (run, source) = accepted_reading(record)?;
    let campaign = &record["campaign"];
    let file = accepted_route_file(record);
    let declarations = file
        .map(|file| array(&file["declarations"]))
        .unwrap_or_default();
    let reference = |id: &Value| {
        declarations
            .iter()
            .find(|decl| decl["id"] == *id)
            .map(|decl| &decl["name"])
    };
    let mut positions = serde_json::Map::new();
    if let Some(walkthrough) = selected_walkthrough(record) {
        let steps = array(&walkthrough["steps"]);
        for step in steps {
            let mut used = vec![];
            for name in array(&step["dependsOn"])
                .iter()
                .flat_map(|id| {
                    steps
                        .iter()
                        .find(|candidate| candidate["id"] == *id)
                        .into_iter()
                        .flat_map(|step| array(&step["evidence"]["theorems"]))
                })
                .chain(
                    declarations
                        .iter()
                        .filter(|item| array(&step["evidence"]["theorems"]).contains(&item["name"]))
                        .flat_map(|item| array(&item["references"]).iter().filter_map(reference)),
                )
            {
                if !used.contains(&name) {
                    used.push(name);
                }
            }
            positions.insert(
                format!("proof-derivation-{}", string(&step["id"])),
                json!({
                    "title": step["title"], "given": step["given"], "claim": step["claim"],
                    "derivation": step["derivation"], "uses": used,
                }),
            );
        }
    } else {
        let lines = string(&source["code"]).split('\n').collect::<Vec<_>>();
        for (group, is_target) in [("target", true), ("helper", false)] {
            for (i, decl) in declarations
                .iter()
                .filter(|decl| array(&campaign["targets"]).contains(&decl["name"]) == is_target)
                .enumerate()
            {
                let mut context = json!({
                    "title": {"zh": decl["name"], "en": decl["name"]},
                    "claim": {"zh": decl["type"], "en": decl["type"]},
                    "uses": array(&decl["references"]).iter().filter_map(reference).collect::<Vec<_>>(),
                });
                if decl["kind"] == "definition" {
                    let start = decl["line"].as_u64().unwrap() as usize - 1;
                    let end = decl["endLine"].as_u64().unwrap() as usize;
                    context["definition"] = json!(lines[start..end.min(lines.len())].join("\n"));
                }
                positions.insert(format!("proof-source-{group}-{}", i + 1), context);
            }
        }
    }
    Some(
        json!({"recordId": record["id"], "proofSha256": campaign["proofSha256"], "runId": run["runId"], "positions": positions}),
    )
}
