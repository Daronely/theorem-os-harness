//! Validate worker observations and resolve the source references on one transport stream.
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

const MAX_HYDRATED_SOURCE_BYTES: usize = 15 * 1024 * 1024;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

fn lower_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn digest(value: &Value) -> bool {
    value.as_str().is_some_and(|text| lower_hex(text, 64))
}

fn commit(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|text| lower_hex(text, 40) || lower_hex(text, 64))
}

fn length(value: &Value, min: usize, max: usize) -> bool {
    value
        .as_str()
        .is_some_and(|s| (min..=max).contains(&s.encode_utf16().count()))
}

fn integral(value: &Value, min: f64, max: f64) -> bool {
    value
        .as_f64()
        .is_some_and(|n| n.fract() == 0.0 && (min..=max).contains(&n))
}

fn date(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        DateTime::parse_from_rfc3339(text).is_ok()
            || DateTime::parse_from_rfc2822(text).is_ok()
            || NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f").is_ok()
            || NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M").is_ok()
            || NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok()
    })
}

fn fields(value: &Value, required: &[&str], optional: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        required.iter().all(|key| object.contains_key(*key))
            && object
                .keys()
                .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
    })
}

fn strings(value: &Value, keys: &[&str]) -> bool {
    keys.iter().all(|key| value[*key].is_string())
}

fn arrays(value: &Value, keys: &[&str]) -> bool {
    keys.iter().all(|key| value[*key].is_array())
}

fn bounded_array(value: &Value, valid: impl Fn(&Value) -> bool) -> bool {
    value
        .as_array()
        .is_some_and(|array| array.len() <= 128 && array.iter().all(valid))
}

fn declaration(value: &Value) -> bool {
    fields(
        value,
        &[
            "id",
            "file",
            "name",
            "type",
            "premises",
            "sourceCommit",
            "checkedCommit",
            "environmentDigest",
            "receiptIds",
        ],
        &["elaboratedType"],
    ) && digest(&value["id"])
        && length(&value["file"], 1, 1_000)
        && length(&value["name"], 1, 1_000)
        && length(&value["type"], 1, 24_000)
        && value
            .get("elaboratedType")
            .is_none_or(|v| length(v, 0, 24_000))
        && bounded_array(&value["premises"], |v| length(v, 0, 8_000))
        && commit(&value["sourceCommit"])
        && commit(&value["checkedCommit"])
        && digest(&value["environmentDigest"])
        && bounded_array(&value["receiptIds"], |v| length(v, 1, 1_000))
}

fn declarations(value: &Value) -> bool {
    const EVIDENCE: [&str; 4] = ["evidence", "acceptance", "requiresFreshCheck", "status"];
    if value["evidence"] != "recorded-not-replayed"
        || value["acceptance"] != "not-assessed"
        || value["requiresFreshCheck"] != true
    {
        return false;
    }
    match value["status"].as_str() {
        Some("absent") => fields(value, &EVIDENCE, &[]),
        Some("unknown") => {
            fields(value, &EVIDENCE, &["reason"]) && length(&value["reason"], 1, 200)
        }
        Some("recorded") => {
            fields(value, &EVIDENCE, &["digest", "omitted", "declarations"])
                && digest(&value["digest"])
                && integral(&value["omitted"], 0.0, f64::MAX)
                && bounded_array(&value["declarations"], declaration)
        }
        _ => false,
    }
}

fn inspection(value: &Value, solver: &Value) -> bool {
    if value["runId"] != *solver || !arrays(value, &["tasks", "workers"]) {
        return false;
    }
    if let Some(team) = value.get("nativeTeam")
        && (team["schema"] != "theorem-os.web-native-team.v1"
            || team["runId"] != *solver
            || !team
                .get("transport")
                .is_none_or(|v| matches!(v.as_str(), Some("native-agent-control" | "host-tools")))
            || !arrays(team, &["tasks", "findings", "deliveries", "adoptions"]))
    {
        return false;
    }
    let config = &value["configuration"];
    if let Some(harness) = config.get("agentHarness")
        && (!fields(
            harness,
            &["id", "executableDigest", "configurationDigest"],
            &[],
        ) || !matches!(
            harness["id"].as_str(),
            Some("codex" | "claude-code" | "opencode" | "cli")
        ) || !digest(&harness["executableDigest"])
            || !digest(&harness["configurationDigest"]))
    {
        return false;
    }
    match config.get("researchMode") {
        None => true,
        Some(mode) if mode == "legacy" => true,
        Some(mode) if mode == "skill" => {
            let skill = &config["researchSkill"];
            fields(skill, &["name", "digest", "loading"], &[])
                && skill["name"].as_str().is_some_and(|s| !s.is_empty())
                && digest(&skill["digest"])
                && matches!(skill["loading"].as_str(), Some("native" | "file"))
        }
        Some(_) => false,
    }
}

fn sources_valid(value: &Value) -> bool {
    value.as_array().is_some_and(|sources| {
        sources.iter().all(|s| {
            s["scope"] == "owned-file"
                && strings(
                    s,
                    &[
                        "taskId",
                        "taskVersion",
                        "commit",
                        "sourceDigest",
                        "environmentDigest",
                        "file",
                        "source",
                    ],
                )
                && s.get("dependencySources").is_none_or(|deps| {
                    deps.as_array().is_some_and(|deps| {
                        deps.iter().all(|dep| strings(dep, &["file", "source"]))
                    })
                })
        })
    })
}

fn checks_valid(value: &Value) -> bool {
    value.as_array().is_some_and(|checks| {
        checks.iter().all(|check| {
            check["record"].is_object()
                && strings(
                    check,
                    &[
                        "id",
                        "taskId",
                        "taskVersion",
                        "commit",
                        "sourceDigest",
                        "environmentDigest",
                    ],
                )
        })
    })
}

fn valid(value: &Value, run_id: &str) -> bool {
    let solver = &value["solverRunId"];
    let snapshot = &value["snapshot"];
    value["schema"] == "theorem-os.web-observation.v1"
        && value["evidence"] == "recorded-not-replayed"
        && value["acceptance"] == "not-assessed"
        && value["webRunId"] == run_id
        && solver.is_string()
        && date(&value["observedAt"])
        && integral(&value["sequence"], 1.0, MAX_SAFE_INTEGER)
        && snapshot["runId"] == *solver
        && digest(&snapshot["stateDigest"])
        && inspection(&value["inspection"], solver)
        && value["coverage"].is_object()
        && value["guidance"].is_array()
        && value.get("declarations").is_none_or(declarations)
        && sources_valid(&value["sources"])
        && checks_valid(&value["checks"])
}

pub(super) fn read(
    mut observation: Value,
    supplied: Option<&Value>,
    run_id: &str,
    sources: &mut HashMap<String, String>,
) -> Option<Value> {
    if observation["webRunId"] != run_id {
        return None;
    }
    let Some(supplied) = supplied else {
        return valid(&observation, run_id).then_some(observation);
    };
    let supplied = supplied.as_object()?;
    let mut current = HashMap::new();
    let mut remaining = MAX_HYDRATED_SOURCE_BYTES;
    let mut hydrate = |source: &mut Value| -> Option<()> {
        if let Some(text) = source.as_str() {
            remaining = remaining.checked_sub(text.len())?;
            return Some(());
        }
        let sha = source["sha256"].as_str().filter(|s| lower_hex(s, 64))?;
        if !current.contains_key(sha) {
            let text = match supplied.get(sha) {
                Some(value) => {
                    let text = value.as_str()?;
                    if format!("{:x}", Sha256::digest(text)) != sha {
                        return None;
                    }
                    text
                }
                None => sources.get(sha)?.as_str(),
            };
            if text.len() > remaining {
                return None;
            }
            current.insert(sha.to_owned(), text.to_owned());
        }
        let text = current.get(sha)?;
        // The next process receives an inline frame. Repeated references also expand.
        remaining = remaining.checked_sub(text.len())?;
        *source = Value::String(text.clone());
        Some(())
    };
    for source in observation.get_mut("sources")?.as_array_mut()? {
        hydrate(source.get_mut("source")?)?;
        if let Some(deps) = source.get_mut("dependencySources") {
            for dep in deps.as_array_mut()? {
                hydrate(dep.get_mut("source")?)?;
            }
        }
    }
    if !valid(&observation, run_id) {
        return None;
    }
    *sources = current;
    Some(observation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn observation(text: Value) -> Value {
        json!({
            "schema":"theorem-os.web-observation.v1", "webRunId":"run", "solverRunId":"solver",
            "evidence":"recorded-not-replayed", "acceptance":"not-assessed", "sequence":1,
            "observedAt":"2026-12-04T01:02:03.456Z", "coverage":{}, "guidance":[],
            "snapshot":{"runId":"solver", "stateDigest":"a".repeat(64)},
            "inspection":{"runId":"solver", "tasks":[], "workers":[]},
            "sources":[{"scope":"owned-file", "taskId":"goal", "taskVersion":"v1", "commit":"git",
                "sourceDigest":"source", "environmentDigest":"env", "file":"Proof.lean", "source":text}],
            "checks":[{"id":"check", "taskId":"goal", "taskVersion":"v1", "commit":"git",
                "sourceDigest":"source", "environmentDigest":"env", "record":{}}]
        })
    }

    #[test]
    fn restores_live_and_standalone_frames_and_rejects_invalid_updates() {
        let source = "theorem goal : True := by trivial -- 证明\n";
        let sha = format!("{:x}", Sha256::digest(source));
        let reference = json!({"sha256": sha});
        let mut frame = observation(reference.clone());
        frame["sources"][0]["dependencySources"] = json!([{"file":"Dep.lean", "source":reference}]);
        let supplied = json!({sha.clone(): source, "unused": false});
        let mut cache = HashMap::new();
        let hydrated = read(frame.clone(), Some(&supplied), "run", &mut cache).unwrap();
        assert_eq!(hydrated["sources"][0]["source"], source);
        assert_eq!(
            hydrated["sources"][0]["dependencySources"][0]["source"],
            source
        );
        assert_eq!(cache.len(), 1);
        assert!(read(frame.clone(), Some(&json!({})), "run", &mut HashMap::new()).is_none());
        assert!(read(frame.clone(), Some(&supplied), "other", &mut cache).is_none());
        assert!(
            read(
                frame.clone(),
                Some(&json!({sha.clone(): "wrong"})),
                "run",
                &mut cache
            )
            .is_none()
        );
        assert_eq!(
            read(frame.clone(), Some(&json!({})), "run", &mut cache),
            Some(hydrated.clone())
        );
        assert_eq!(
            read(hydrated.clone(), None, "run", &mut cache),
            Some(hydrated)
        );
        assert!(
            read(
                observation(json!("inline")),
                Some(&json!({})),
                "run",
                &mut cache
            )
            .is_some()
        );
        assert!(cache.is_empty());
        assert!(read(frame, Some(&json!({})), "run", &mut cache).is_none());
    }

    #[test]
    fn bounds_the_total_size_of_hydrated_sources() {
        let source = "λ".repeat(MAX_HYDRATED_SOURCE_BYTES / 2);
        let sha = format!("{:x}", Sha256::digest(&source));
        let mut cache = HashMap::from([(sha.clone(), source)]);
        let extra = "a";
        let extra_sha = format!("{:x}", Sha256::digest(extra));
        let mut frame = observation(json!({"sha256": sha}));
        frame["sources"][0]["dependencySources"] = json!([
            {"file":"Dep.lean", "source":{"sha256":extra_sha}}
        ]);
        assert!(
            read(
                frame.clone(),
                Some(&json!({extra_sha: extra})),
                "run",
                &mut cache
            )
            .is_none()
        );
        frame["sources"][0]["dependencySources"][0]["source"] = json!({"sha256":sha});
        assert!(read(frame, Some(&json!({})), "run", &mut cache).is_none());
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn validates_run_binding_team_and_declaration_metadata() {
        let mut frame = observation(json!("text"));
        frame["inspection"]["nativeTeam"] = json!({
            "schema":"theorem-os.web-native-team.v1", "runId":"solver", "transport":"native-agent-control",
            "tasks":[], "findings":[], "deliveries":[], "adoptions":[]
        });
        frame["inspection"]["configuration"] = json!({
            "researchMode":"skill", "researchSkill":{"name":"theoremos", "digest":"b".repeat(64), "loading":"native"}
        });
        frame["declarations"] = json!({
            "status":"recorded", "evidence":"recorded-not-replayed", "acceptance":"not-assessed",
            "requiresFreshCheck":true, "digest":"a".repeat(64), "omitted":0,
            "declarations":[{"id":"b".repeat(64), "file":"Proof.lean", "name":"goal", "type":"True",
                "premises":[], "sourceCommit":"c".repeat(40), "checkedCommit":"c".repeat(64),
                "environmentDigest":"d".repeat(64), "receiptIds":["one"]}]
        });
        let mut cache = HashMap::new();
        assert!(read(frame.clone(), None, "run", &mut cache).is_some());
        for (pointer, bad) in [
            ("/snapshot/runId", json!("another solver")),
            ("/checks/0/record", json!([])),
            ("/inspection/nativeTeam/transport", json!("unknown")),
            (
                "/inspection/configuration/researchSkill/loading",
                json!("other"),
            ),
            ("/declarations/omitted", json!(-1)),
            (
                "/declarations/declarations/0/type",
                json!("😀".repeat(12_001)),
            ),
            (
                "/declarations/declarations/0/premises",
                json!(vec!["P"; 129]),
            ),
        ] {
            let mut invalid = frame.clone();
            *invalid.pointer_mut(pointer).unwrap() = bad;
            assert!(
                read(invalid, None, "run", &mut cache).is_none(),
                "{pointer}"
            );
        }
    }
}
