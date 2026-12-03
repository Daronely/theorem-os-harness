use super::{
    policy::{ordered, positive, s, shape, unique},
    *,
};
use std::collections::HashSet;
use theoremos_library::module_plan::{SLOTS, append, ascii_id, configuration, valid_plan};
fn method(mut identity: Value, harness: &Value) -> String {
    if !harness.is_null() && harness["id"] != "codex" {
        append(&mut identity, "M1", &format!(":{}:v1", s(&harness["id"])));
    }
    let versions: Vec<_> = SLOTS
        .iter()
        .map(|slot| json!([slot, identity["versions"][slot]]))
        .collect();
    digest(&json!({"id":identity["id"],"versions":versions}))
}
pub fn describe(plan: &Value) -> Result<Option<Value>> {
    let e = &plan["moduleExperiment"];
    if e.is_null() {
        return Ok(None);
    }
    let vs = rows(&e["variants"]);
    if !shape(e, &["schema", "baseline", "variants"])
        || e["schema"] != "theorem-os.module-experiment.v1"
        || !(2..=8).contains(&vs.len())
        || !unique(vs.iter().map(|v| s(&v["id"])))
        || !vs.iter().any(|v| v["id"] == e["baseline"])
    {
        return Err("module_experiment_invalid".into());
    }
    let mut variants = vec![];
    let mut seen = HashSet::new();
    for v in vs {
        let label = s(&v["label"]).trim_matches(theoremos_lean::declarations::whitespace);
        if !shape(v, &["id", "label", "plan"])
            || !ascii_id(s(&v["id"]), 48, true)
            || label.is_empty()
            || label.encode_utf16().count() > 80
            || label.contains(['\r', '\n', '\0', '|'])
            || !valid_plan(&v["plan"])
        {
            return Err("module_experiment_invalid".into());
        }
        let mut v = v.clone();
        let cfg = configuration(&v["plan"]);
        let method = method(cfg.clone(), &Value::Null);
        if !seen.insert(method.clone()) {
            return Err("module_experiment_duplicate_effective_configuration".into());
        }
        v["label"] = label.into();
        v["moduleConfiguration"] = cfg;
        v["methodDigest"] = method.into();
        variants.push(v);
    }
    let cfg = &plan["configuration"];
    if cfg["method"] != "direct"
        || cfg["scheduler"] != "plan"
        || positive(&cfg["workers"]).is_none_or(|n| !(3..=8).contains(&n))
    {
        return Err("comparison_module_configuration_mismatch".into());
    }
    let reps = positive(&cfg["repetitions"]).ok_or("comparison_module_repetitions_missing")?;
    let names: Vec<_> = variants.iter().map(|v| v["id"].clone()).collect();
    let jobs = rows(&plan["jobs"]);
    if !ordered(jobs, &names, reps)
        || jobs.iter().any(|j| {
            let v = variants.iter().find(|v| v["id"] == j["arm"]);
            v.is_none_or(|v| {
                j["methodDigest"] != method(v["moduleConfiguration"].clone(), &plan["agentHarness"])
            }) || s(&j["modulePlan"]).is_empty()
                || s(&j["modulePlanDigest"]).is_empty()
        })
    {
        return Err("comparison_module_plan_identity_mismatch".into());
    }
    let base=variants.iter().find(|v|v["id"]==e["baseline"]).unwrap()["moduleConfiguration"]["versions"].clone();
    for v in &mut variants {
        v["changedComponents"] = json!(
            SLOTS
                .iter()
                .filter(|s| v["moduleConfiguration"]["versions"][s] != base[s])
                .collect::<Vec<_>>()
        );
    }
    Ok(Some(json!({"baseline":e["baseline"],"variants":variants})))
}
pub fn pairs(e: &Value, results: &[Value]) -> Value {
    let baseline = &e["baseline"];
    let observed = |r: &Value| {
        !matches!(
            s(&r["status"]),
            "missing" | "invalid" | "unfinished" | "prepared"
        )
    };
    let reports = rows(&e["variants"])
        .iter()
        .filter(|v| v["id"] != *baseline)
        .map(|variant| {
            let pairs: Vec<_> = results
                .iter()
                .filter(|b| b["arm"] == *baseline)
                .map(|b| {
                    let t = results
                        .iter()
                        .find(|r| r["arm"] == variant["id"] && r["repetition"] == b["repetition"]);
                    let complete = observed(b) && t.is_some_and(observed);
                    let delta = |k: &str| -> Option<f64> {
                        if !complete {
                            return None;
                        }
                        Some(t?[k].as_f64()? - b[k].as_f64()?)
                    };
                    json!({
                        "repetition": b["repetition"],
                        "baselineStatus": b["status"],
                        "treatmentStatus": t.map_or(json!("missing"),|r|r["status"].clone()),
                        "complete": complete,
                        "baselineAccepted": b["accepted"],
                        "treatmentAccepted": t.is_some_and(|r|r["accepted"]==true),
                        "tokenDelta": delta("totalTokens"),
                        "solveWallDeltaMs": delta("solveWallMs"),
                    })
                })
                .collect();
            let count = |b: bool, t: bool| {
                pairs
                    .iter()
                    .filter(|p| {
                        p["complete"] == true
                            && p["baselineAccepted"] == b
                            && p["treatmentAccepted"] == t
                    })
                    .count()
            };
            let mean = |k: &str| {
                let numbers: Vec<_> = pairs.iter().filter_map(|p| p[k].as_f64()).collect();
                (
                    numbers.len(),
                    if numbers.is_empty() {
                        None
                    } else {
                        Some(numbers.iter().sum::<f64>() / numbers.len() as f64)
                    },
                )
            };
            let (tokens, token_mean) = mean("tokenDelta");
            let (times, time_mean) = mean("solveWallDeltaMs");
            let complete = pairs.iter().filter(|p| p["complete"] == true).count();
            let delta = pairs
                .iter()
                .map(|p| {
                    i64::from(p["treatmentAccepted"] == true)
                        - i64::from(p["baselineAccepted"] == true)
                })
                .sum::<i64>();
            json!({
                "baseline": baseline,
                "treatment": variant["id"],
                "plannedPairs": pairs.len(),
                "observedPairs": complete,
                "incompletePairs": pairs.len()-complete,
                "wins": count(false,true),
                "losses": count(true,false),
                "bothAccepted": count(true,true),
                "neitherAccepted": count(false,false),
                "acceptanceRateDelta": (!pairs.is_empty()).then(||delta as f64/pairs.len() as f64),
                "tokenPairs": tokens,
                "meanTokenDelta": token_mean,
                "timePairs": times,
                "meanSolveWallDeltaMs": time_mean,
                "pairs": pairs,
            })
        })
        .collect::<Vec<_>>();
    json!(reports)
}
