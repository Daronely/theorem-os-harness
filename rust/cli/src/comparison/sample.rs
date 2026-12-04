use super::*;
mod manifest;

pub fn run(directory: &Path, check: bool) -> Result<Value> {
    let manifest = manifest::load(directory)?;
    let sample = &manifest["sample"];
    let observations = rows(&manifest["observations"]);
    let file = directory.join("report.json");
    if check {
        let saved = read(&file)?;
        let mut children = vec![];
        let mut changed = false;
        let previous = rows(&saved["problems"]);
        for item in observations {
            let path = Path::new(
                item["reportFile"]
                    .as_str()
                    .ok_or("putnam_sample_identity_mismatch")?,
            );
            let child = read(path)?;
            let report = current(path.parent().unwrap(), &item["plan"])?;
            let status = freshness::check(&report, &child)?;
            changed |= previous
                .iter()
                .find(|p| p["problem"] == item["problem"])
                .and_then(|p| p["report"].get("reportHash"))
                != child.get("reportHash");
            children.push(json!({"problem":item["problem"],"reportFile":path,"report":status}));
        }
        let hash = saved["reportHash"].as_str();
        let status = if saved["schema"] != "theorem-os.putnambench-sample-report.v1"
            || hash.is_some_and(|s| s != digest(&obj_without(&saved, &["reportHash"])))
        {
            "invalid"
        } else if hash.is_none() {
            "unknown"
        } else if changed
            || previous.len() != children.len()
            || children
                .iter()
                .any(|c| c["report"]["freshness"] != "current")
        {
            "stale"
        } else {
            "current"
        };
        return Ok(json!({
            "schema": "theoremos.putnambench-report-freshness.v1",
            "evidence": "recorded-not-replayed",
            "freshness": status,
            "problems": children,
            "invokesModel": false,
        }));
    }
    let mut reports = vec![];
    let mut all_runs = vec![];
    let mut names = vec![];
    for item in observations {
        let path = Path::new(
            item["reportFile"]
                .as_str()
                .ok_or("putnam_sample_identity_mismatch")?,
        );
        let report = current(path.parent().unwrap(), &item["plan"])?;
        publish(path, &report)?;
        if reports.is_empty() {
            names = rows(&report["totals"])
                .iter()
                .map(|t| t["arm"].clone())
                .collect();
        }
        for row in rows(&report["runs"]) {
            let mut r = row.clone();
            if r.get("problem").is_none() {
                r["problem"] = item["problem"].clone();
            }
            all_runs.push(r);
        }
        reports.push(json!({"problem":item["problem"],"reportFile":path,"report":report}));
    }
    let summary = json!({
        "reportFile": file,
        "problems": reports.len(),
        "plannedRuns": all_runs.len(),
        "missingResults": all_runs.iter().filter(|r|r["status"]=="missing").count(),
        "invokesModel": false,
    });
    let mut report = json!({
        "schema": "theorem-os.putnambench-sample-report.v1",
        "generatedAt": now(),
        "official": false,
        "evidence": "recorded-not-replayed",
        "totals": totals(&all_runs,&names),
        "problems": reports,
        "runs": all_runs,
    });
    present(
        &mut report,
        sample,
        &[
            "selection",
            "repositoryUrl",
            "sourceCommit",
            "environment",
            "configuration",
            "knowledge",
        ],
    );
    report["reportHash"] = digest(&report).into();
    publish(&file, &report)?;
    Ok(summary)
}
