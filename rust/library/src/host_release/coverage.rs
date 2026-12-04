//! Validate the replay inventory and bind each declaration's claimed status to its recorded tool evidence.
use super::{Result, array, check, json_digest, module_name, text};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(super) fn inventory<'a>(
    verification: &'a Value,
    library: &Value,
) -> Result<HashMap<&'a str, &'a Value>> {
    let replay = &verification["replay"];
    let Some(coverage) = replay.get("coverage") else {
        return Ok(HashMap::new());
    };
    check(
        coverage["environment"] == library["environment"],
        "environment_mismatch",
    )?;
    let control = &replay["selfTest"];
    let rejects =
        |tool: &Value| tool["exit"].as_i64().is_some_and(|n| n != 0) && tool["rejected"] == true;
    check(
        control["compiled"] == true
            && control["export"]["exit"] == 0
            && rejects(&control["leanchecker"])
            && rejects(&control["nanoda"]),
        "negative_control_failed",
    )?;
    check(
        replay["leanchecker"]["exit"] == 0
            && replay["export"]["exit"] == 0
            && replay["nanoda"]["exit"] == 0
            && replay["nanoda"]["checked"].as_i64().is_some_and(|n| n > 0),
        "replay_failed",
    )?;
    check(
        replay["nanoda"]["permittedAxioms"] == json!(["Classical.choice", "Quot.sound", "propext"]),
        "trust_policy_mismatch",
    )?;
    check(
        coverage["module_set_sha256"] == json_digest(&coverage["modules"])
            && coverage["declaration_set_sha256"] == json_digest(&coverage["declarations"]),
        "coverage_digest_mismatch",
    )?;
    let mut expected:Vec<_>=array(&library["modules"]).iter().map(|item|json!({"module":module_name(text(&item["source_file"])),"source_sha256":item["source_sha256"]})).collect();
    expected.sort_by(|a, b| text(&a["module"]).cmp(text(&b["module"])));
    let modules = array(&coverage["modules"]);
    check(
        replay["leanchecker"]["modules"] == modules.len()
            && modules.first().is_some_and(|m| m["module"] == "TheoremOS")
            && modules[1..] == expected,
        "coverage_module_mismatch",
    )?;
    let available: HashSet<_> = modules.iter().map(|m| text(&m["module"])).collect();
    let mut index = HashMap::new();
    let mut previous = None;
    for row in array(&coverage["declarations"]) {
        let module = text(&row["module"]);
        let name = text(&row["name"]);
        check(
            available.contains(module)
                && previous.is_none_or(|p| p <= (module, name))
                && index.insert(name, row).is_none(),
            "coverage_invalid",
        )?;
        previous = Some((module, name));
    }
    Ok(index)
}

pub(super) fn declaration(
    row: &Value,
    record: &Value,
    release: &Value,
    evidence: Option<&&Value>,
    verification_digest: &Value,
    coverage_digest: &Value,
) -> Result<()> {
    let name = text(&row["name"]);
    let commit = text(&release["commit"]);
    check(
        record["module"] == row["installed_module"]
            && row["id"] == format!("lean4:theorem-os-library@{commit}:{name}")
            && row["source"]
                == json!({"repository":release["repository"],"commit":commit,"file":record["source_file"],"module":module_name(text(&record["source_file"])),"sha256":record["source_sha256"]}),
        "declaration_binding_mismatch",
    )?;
    if let Some(evidence) = evidence {
        let kind = text(&evidence["kind"]);
        let valid = match text(&row["kind"]) {
            "lemma" => kind == "theorem",
            "abbrev" => kind == "def",
            "structure" | "class" => kind == "inductive",
            "instance" => matches!(kind, "def" | "theorem"),
            declared => kind == declared,
        };
        check(
            evidence["module"] == row["source"]["module"] && valid,
            "coverage_declaration_mismatch",
        )?;
        let reference = json!([{"file":"verification.json","sha256":verification_digest,"pointer":"/replay/coverage","scope":"declaration-set","declaration_set_sha256":coverage_digest}]);
        check(
            row["proof_status"] == "kernel_verified"
                && row["kernel_kind"] == kind
                && row["verification_refs"] == reference,
            "proof_evidence_mismatch",
        )?;
    } else {
        check(
            row["proof_status"] == "unknown"
                && row["kernel_kind"].is_null()
                && row["verification_refs"] == json!([]),
            "proof_evidence_mismatch",
        )?;
    }
    Ok(())
}
