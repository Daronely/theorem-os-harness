use crate::community::ReadError;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::formalization;

pub const INVALID: ReadError = ReadError::Http(409, "形式化证据无效或已改变，请重新生成。");

pub fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}

pub fn value_digest(value: &Value) -> String {
    digest(&canonical_json(value))
}

pub fn bound(evidence: &Value, value: &Value) -> bool {
    let request = &evidence["request"];
    let context = value["contextProtocol"].as_str().unwrap_or("kernel-v2");
    if request["schema"] != "theorem-os.formalization-request.v3"
        || !matches!(context, "kernel-v2" | "kernel-v3")
        || request["contextProtocol"] != context
        || request["reviewMode"] != value["reviewMode"]
        || request["problemId"] != value["id"]
        || request["statement"] != value["original"]
        || request["statementSha256"] != digest(value["original"].as_str().unwrap_or_default())
        || request["environment"] != value["environment"]
        || request["model"] != value["model"]
        || request["effort"] != value["effort"]
        || request["execution"] != "model"
        || evidence["candidate"]["source"]
            .as_str()
            .is_none_or(|source| source.len() > 128 * 1024)
        || request["maxRounds"] != value.get("maxRounds").cloned().unwrap_or(json!(3))
        || request["maxRunSeconds"] != value.get("maxRunSeconds").cloned().unwrap_or(json!(1800))
        || !value.get("maxTotalTokens").map_or_else(
            || matches!(request["maxTotalTokens"].as_u64(), Some(0 | 200_000)),
            |limit| *limit == request["maxTotalTokens"],
        )
    {
        return false;
    }
    if value["reviewMode"] == "direct" {
        return true;
    }
    let workflow = &request["workflow"];
    let Some(reviewers) = workflow["reviewers"]
        .as_array()
        .filter(|value| value.len() == 2)
    else {
        return false;
    };
    request["fidelityPolicy"] == "task-preserving-v2"
        && workflow["maxPlanningRounds"]
            == value.get("maxPlanningRounds").cloned().unwrap_or(json!(2))
        && [&workflow["planner"], &workflow["backtranslator"]]
            .into_iter()
            .chain(reviewers)
            .all(|role| {
                ["model", "effort", "profile", "executable"]
                    .iter()
                    .all(|field| role[field] == request[field])
            })
}

pub fn checked(raw: &Value, saved: &Value) -> Result<Value, ReadError> {
    let value = &saved["formalization"];
    let evidence = formalization::parse(raw).map_err(|_| INVALID)?;
    if !bound(&evidence, value)
        || (evidence["schema"] == "theorem-os.formalization-evidence.v4")
            != (value["reviewMode"] == "direct")
        || evidence["execution"] != "model"
        || evidence["modelInvoked"] != true
        || saved["evidenceSha256"] != value_digest(&evidence)
    {
        return Err(INVALID);
    }
    Ok(evidence)
}
