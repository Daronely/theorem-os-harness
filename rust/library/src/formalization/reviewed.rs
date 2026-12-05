//! The original independent-review protocol and its planned, multi-reviewer successor.
use super::{Result, compilation, context, plan, text};
use crate::{catalog::hash, knowledge::archive::arr};
use serde_json::{Value, json};
use std::collections::HashSet;
use theoremos_lean::{configuration::canonical_json, formalization_source};

fn digest(v: &Value) -> String {
    hash(&canonical_json(v))
}
fn config(v: &Value) -> Value {
    let fields = ["model", "effort", "profile", "executable", "agentHarness"];
    Value::Object(
        fields
            .iter()
            .filter_map(|&key| Some((key.into(), v.get(key)?.clone())))
            .collect(),
    )
}
fn review(e: &Value, review: &Value, role: Option<(&Value, &Value)>) -> Result<String> {
    if e["request"]["schema"] == "theorem-os.formalization-request.v3" {
        return super::semantic::review(e, review, role);
    }
    if review["verdict"] != "approved"
        || !arr(&review["issues"]).is_empty()
        || review["checks"]
            .as_object()
            .is_none_or(|o| o.values().any(|v| v != true))
        || ["inputDigest", "translationDigest", "snapshotDigest"]
            .iter()
            .any(|&key| review[key] != e[key])
    {
        return Err("formalization_evidence_review_mismatch".into());
    }
    let mut input = json!({"inputDigest":e["inputDigest"],"translationDigest":e["translationDigest"],"snapshotDigest":e["snapshotDigest"]});
    if let Some((plan, reviewer)) = role {
        input["planDigest"] = plan.clone();
        input["reviewerId"] = reviewer.clone()
    }
    Ok(digest(&input))
}
pub(super) fn compiled(e: &Value, exports: &Value) -> Result<()> {
    let r = &e["request"];
    let candidate = &e["candidate"];
    if e["requestDigest"] != digest(r)
        || r["statementSha256"] != hash(text(&r["statement"]))
        || e["inputDigest"]
            != digest(&json!({"requestDigest":e["requestDigest"],"candidate":candidate}))
        || r["maxRounds"]
            .as_f64()
            .is_some_and(|n| n > 0. && e["round"].as_f64().unwrap() > n)
    {
        return Err("formalization_evidence_input_mismatch".into());
    }
    let source = text(&candidate["source"]);
    let targets = check_candidate(r, candidate)?;
    let projection = arr(&e["snapshot"]["targets"])
        .iter()
        .map(|t| json!({"name":t["name"],"declarationHash":t["declarationHash"]}))
        .collect::<Vec<_>>();
    if e["targets"] != targets
        || json!(projection) != targets
        || e["sourceSha256"] != hash(source)
        || e["snapshot"]["source"] != source
        || e["snapshot"]["sourceSha256"] != e["sourceSha256"]
        || e["snapshot"]["environment"] != r["environment"]
        || e["snapshot"]["environmentDigest"] != r["environmentDigest"]
        || e["snapshotDigest"] != digest(&e["snapshot"])
        || e["compilation"]["sourceSha256"] != e["sourceSha256"]
        || e["compilation"]["diagnostics"]["exitCode"].as_f64() != Some(0.)
        || e["compilation"]["diagnostics"]["timedOut"] != false
    {
        return Err("formalization_evidence_compilation_mismatch".into());
    }
    context::check(e, exports)
}
fn common(e: &Value, env: &Value, exports: &Value) -> Result<()> {
    let r = &e["request"];
    let candidate = &e["candidate"];
    if e["execution"] != r["execution"] || e["modelInvoked"] != (r["execution"] == "model") {
        return Err("formalization_evidence_input_mismatch".into());
    }
    compiled(e, exports)?;
    if e["schema"] != "theorem-os.formalization-evidence.v4" {
        let mut translations = arr(&e["translation"]["targets"])
            .iter()
            .map(|t| text(&t["name"]))
            .collect::<Vec<_>>();
        translations.sort_unstable();
        let mut expected = arr(&e["targets"])
            .iter()
            .map(|t| text(&t["name"]))
            .collect::<Vec<_>>();
        expected.sort_unstable();
        if e["translation"]["snapshotDigest"] != e["snapshotDigest"]
            || e["translationDigest"] != digest(&e["translation"])
            || translations != expected
        {
            return Err("formalization_evidence_review_mismatch".into());
        }
    }
    let generation = &e["generation"];
    let input = &generation["input"];
    let mut output = generation["output"].clone();
    output["source"] = formalization_source::erase(text(&output["source"]))?.into();
    if ["problemId", "statement", "environment"]
        .iter()
        .any(|&k| input[k] != r[k])
        || input["round"] != e["round"]
        || input["toolchain"] != env["toolchain"]
        || output != *candidate
        || formalization_source::erase(text(&candidate["source"]))? != candidate["source"]
    {
        return Err(if r.get("workflow").is_some() {
            "formalization_workflow_evidence_invalid"
        } else {
            "formalization_evidence_session_mismatch"
        }
        .into());
    }
    Ok(())
}
pub(super) fn check_candidate(r: &Value, candidate: &Value) -> Result<Value> {
    let source = text(&candidate["source"]);
    let targets = formalization_source::targets(source)?;
    let names: HashSet<_> = arr(&targets).iter().map(|t| text(&t["name"])).collect();
    let mut covered = HashSet::new();
    for entry in arr(&candidate["coverage"]) {
        if !text(&r["statement"]).contains(text(&entry["originalText"])) {
            return Err("formalization_coverage_invalid".into());
        }
        covered.extend(arr(&entry["targetNames"]).iter().map(text));
    }
    if covered != names {
        return Err("formalization_coverage_invalid".into());
    }
    if r["statementOnly"] == true {
        let regions =
            theoremos_lean::declarations::scan(source, theoremos_lean::declarations::Mode::Named);
        let names = theoremos_lean::declarations::qualified_names(source, &regions);
        let definition = regions
            .iter()
            .zip(names)
            .find(|(r, n)| r.kind == "definition" && n == "formalizedQuestion");
        if !source.ends_with(super::QUESTION_PROBE)
            || arr(&targets).len() != 1
            || targets[0]["name"] != "formalizedQuestionCheck"
            || !definition.is_some_and(|(r, _)| {
                crate::terms::re!(r"^def[ \t]+formalizedQuestion\s*:\s*Prop\s*:=")
                    .is_match(&source[r.start..])
            })
        {
            return Err("formalization_statement_only_shape".into());
        }
    }
    Ok(targets)
}
fn optional_inputs(e: &Value) -> Result<()> {
    let exemplars = e["request"].get("exemplars");
    // Roles receive the frozen examples in selection order, without selection scores or corpus metadata.
    let pairs = exemplars.map(|x| {
        Value::Array(arr(&x["items"]).iter().map(|item|
        json!({"id":item["id"], "statement":item["statement"], "lean":item["lean"]})
    ).collect())
    });
    if e["generation"]["input"].get("exemplars") != pairs.as_ref()
        || e["workflow"]["plan"]["input"].get("exemplars") != pairs.as_ref()
    {
        return Err("formalization_exemplar_input_mismatch".into());
    }
    Ok(())
}
pub(super) fn check(e: &Value, exports: &Value) -> Result<()> {
    let r = &e["request"];
    let w = r.get("workflow");
    let structured = r["schema"] == "theorem-os.formalization-request.v3";
    let direct = e["schema"] == "theorem-os.formalization-evidence.v4";
    super::request::workflow(r)?;
    optional_inputs(e)?;
    let version = if direct {
        "v4"
    } else if structured {
        "v3"
    } else if w.is_some() {
        "v2"
    } else {
        "v1"
    };
    if e["schema"] != format!("theorem-os.formalization-evidence.{version}")
        || w.is_some() != e.get("workflow").is_some()
        || !structured
            && (w.is_some() != (r["schema"] == "theorem-os.formalization-request.v2")
                || r.get("contextProtocol").is_some())
        || direct != (r["reviewMode"] == "direct")
        || direct && (!structured || w.is_some())
        || r["statementOnly"] == true && !direct
    {
        return Err("formalization_evidence_workflow_version_mismatch".into());
    }
    let env = compilation::environment(r)?;
    super::retrieval::check(e)?;
    common(e, env, exports)?;
    if direct {
        let input = &e["generation"]["input"];
        let session = &e["sessions"][0];
        if input.get("plan").is_some()
            || input.get("planDigest").is_some()
            || session["role"] != "generate"
            || session["model"] != r["model"]
            || session["effort"] != r["effort"]
            || session.get("reviewerId").is_some()
            || session.get("configurationDigest").is_some()
            || session["inputDigest"] != digest(input)
            || session["outputDigest"] != digest(&e["generation"]["output"])
        {
            return Err("formalization_evidence_session_mismatch".into());
        }
        return Ok(());
    }
    let mut expected = Vec::<(&str, &Value, String, String, Option<&Value>)>::new();
    let observed = &e["workflow"];
    let reviewers = arr(&r["workflow"]["reviewers"]);
    let fail = "formalization_workflow_evidence_invalid";
    if let Some(w) = w {
        if observed["schema"]
            != if structured {
                "theorem-os.formalization-workflow-evidence.v3"
            } else {
                "theorem-os.formalization-workflow-evidence.v2"
            }
        {
            return Err(fail.into());
        }
        let out = &observed["plan"]["output"];
        let input = &observed["plan"]["input"];
        plan::check(e, out)?;
        let distinct = [r, &w["planner"], &w["backtranslator"]]
            .into_iter()
            .chain(reviewers.iter())
            .map(|c| digest(&config(c)))
            .collect::<HashSet<_>>();
        if observed["distinctModelConfigurations"].as_f64() != Some(distinct.len() as f64)
            || observed["plan"]["digest"] != digest(out)
            || ["problemId", "statement", "environment"]
                .iter()
                .any(|&k| input[k] != r[k])
            || input["toolchain"] != env["toolchain"]
            || input["round"] != e["round"]
            || w["maxPlanningRounds"]
                .as_f64()
                .is_some_and(|n| n > 0. && input["planningRound"].as_f64().unwrap() > n)
            || e["generation"]["input"]["planDigest"] != observed["plan"]["digest"]
            || e["generation"]["input"]["plan"] != *out
            || arr(&observed["reviews"]).len() != reviewers.len()
            || e["review"] != observed["reviews"][0]["review"]
        {
            return Err(fail.into());
        }
        expected.push(("plan", &w["planner"], digest(input), digest(out), None));
    } else if e["generation"]["input"].get("plan").is_some()
        || e["generation"]["input"].get("planDigest").is_some()
    {
        return Err("formalization_evidence_session_mismatch".into());
    }
    expected.push((
        "generate",
        r,
        digest(&e["generation"]["input"]),
        digest(&e["generation"]["output"]),
        None,
    ));
    expected.push((
        "backtranslate",
        w.map_or(r, |w| &w["backtranslator"]),
        text(&e["snapshotDigest"]).into(),
        text(&e["translationDigest"]).into(),
        None,
    ));
    if w.is_none() {
        expected.push((
            "compare",
            r,
            review(e, &e["review"], None)?,
            digest(&e["review"]),
            None,
        ));
    } else {
        for (i, c) in reviewers.iter().enumerate() {
            let record = &observed["reviews"][i];
            if record["reviewerId"] != c["id"] {
                return Err(fail.into());
            }
            let input = review(
                e,
                &record["review"],
                Some((&observed["plan"]["digest"], &c["id"])),
            )
            .map_err(|_| fail)?;
            expected.push((
                "compare",
                c,
                input,
                digest(&record["review"]),
                Some(&c["id"]),
            ));
        }
    }
    let sessions = arr(&e["sessions"]);
    let mut threads = HashSet::new();
    if sessions.len() != expected.len()
        || sessions
            .iter()
            .zip(expected)
            .any(|(s, (role, c, i, o, id))| {
                !threads.insert(text(&s["threadId"]))
                    || s["role"] != role
                    || s["model"] != c["model"]
                    || s["effort"] != c["effort"]
                    || s.get("reviewerId") != id
                    || s["inputDigest"] != i
                    || s["outputDigest"] != o
                    || s.get("configurationDigest").and_then(Value::as_str)
                        != w.map(|_| digest(&config(c))).as_deref()
            })
    {
        return Err(if w.is_some() {
            fail
        } else {
            "formalization_evidence_session_mismatch"
        }
        .into());
    }
    Ok(())
}
