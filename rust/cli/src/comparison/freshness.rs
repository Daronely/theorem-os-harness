use super::*;

pub fn check(current: &Value, saved: &Value) -> Result<Value> {
    let raw = rows(&saved["runs"]);
    let saved_rows: Vec<_> = raw.iter().filter(|r| r.is_object()).collect();
    let hash = saved["reportHash"].as_str();
    let invalid = saved["schema"] != current["schema"]
        || saved_rows.len() != raw.len()
        || hash.is_some_and(|h| h != digest(&obj_without(saved, &["reportHash"])));
    let bound = hash.is_some()
        && saved["sourcePlanDigest"].is_string()
        && saved["sourceBatchDigest"].is_string()
        && saved_rows.iter().all(|r| r.get("sourceSnapshot").is_some());
    let mut out = vec![];
    for row in rows(&current["runs"]) {
        let prev = saved_rows.iter().copied().find(|r| {
            ["arm", "repetition", "result"]
                .iter()
                .all(|k| r.get(k) == row.get(k))
        });
        // The legacy JS encoder rejects an undefined root value. A report predating source snapshots is unbound.
        let changed = prev.is_some_and(|p| {
            ["sourceSnapshot", "status", "error", "accepted"]
                .iter()
                .any(|k| p.get(k) != row.get(k))
                || canonical_json(&p["knowledgeFunnel"]) != canonical_json(&row["knowledgeFunnel"])
        });
        let freshness = if invalid {
            "invalid"
        } else if !bound || prev.is_none() {
            "unknown"
        } else if changed {
            "stale"
        } else if row["sourceSnapshot"].is_null() && row["status"] == "invalid" {
            "unknown"
        } else {
            "current"
        };
        let mut previous = Value::Null;
        if let Some(r) = prev {
            previous = json!({});
            present(&mut previous, r, &["status", "accepted", "sourceSnapshot"]);
        }
        let mut observed = json!({"observation":row["currentObservation"]});
        present(
            &mut observed,
            row,
            &[
                "status",
                "accepted",
                "error",
                "comparisonIdentityMatches",
                "sourceSnapshot",
            ],
        );
        let mut item = json!({"freshness":freshness,"previous":previous,"current":observed});
        present(&mut item, row, &["arm", "repetition", "result"]);
        out.push(item);
    }
    let freshness = if invalid {
        "invalid"
    } else if !bound {
        "unknown"
    } else if saved["sourcePlanDigest"] != current["sourcePlanDigest"]
        || saved["sourceBatchDigest"] != current["sourceBatchDigest"]
        || saved_rows.len() != out.len()
        || out.iter().any(|r| r["freshness"] == "stale")
    {
        "stale"
    } else if out.iter().any(|r| r["freshness"] == "unknown") {
        "unknown"
    } else {
        "current"
    };
    Ok(json!({
        "schema": "theoremos.comparison-report-freshness.v1",
        "evidence": "recorded-not-replayed",
        "checkedAt": now(),
        "freshness": freshness,
        "savedGeneratedAt": saved["generatedAt"],
        "note": "A continuation may change the stored observation or budget. It is not counted as a solve under different frozen comparison inputs.",
        "runs": out,
    }))
}
