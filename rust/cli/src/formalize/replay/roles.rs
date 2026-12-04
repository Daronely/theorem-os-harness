//! Original tutorial role scripts. Every reply is checked against the input for this run.
use super::{CONTRACTS, Job, PRESET, Result, digest, durable, project, text};
use serde_json::{Value, json};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::{
    formal_eval::structured,
    formalization::{role::Protocol, run},
};

impl Job<'_> {
    pub(super) fn role(
        &mut self,
        role: &str,
        input: &Value,
        output: &Value,
        reviewer: Option<&str>,
    ) -> Result<Value> {
        self.running()?;
        let id = self.state["sessions"].as_array().unwrap().len() + 1;
        let slot = match reviewer {
            Some(id) => format!("compare-{id}"),
            None if role == "plan" => "plan-1".into(),
            None => role.into(),
        };
        let round = text(&self.state["activeRound"]["directory"]);
        let input_digest = if role == "backtranslate" {
            text(&input["snapshotDigest"]).to_owned()
        } else {
            digest(input)
        };
        let mut schema = CONTRACTS[role]["outputSchema"].clone();
        if role == "compare" {
            schema["properties"]["caseId"]["const"] = input["caseId"].clone();
            schema["properties"]["inputDigest"]["const"] = json!(input_digest);
        }
        let instructions = text(&CONTRACTS[role]["instructions"]);
        let protocol = Protocol::new(
            canonical_json(input),
            instructions.into(),
            canonical_json(&schema),
        );
        let workspace = protocol.prepare(&self.dir.join(round), &slot)?;
        let relative = workspace
            .strip_prefix(self.dir)
            .map_err(|e| e.to_string())?;
        let mut record = json!({"role":role,"round":self.state["rounds"],"inputDigest":input_digest,"model":self.request["model"],"effort":self.request["effort"],
            "workspace":relative,"configurationDigest":run::config_digest(&self.request),"roleContract":protocol.contract(),"status":"running","threadId":format!("preset-role-{id}"),
            "turnId":format!("preset-turn-{id}"),"turns":1,"usageAccounting":{"startedTurns":1,"reportedTurns":0,"pending":true,"incomplete":false}});
        if let Some(reviewer) = reviewer {
            record["reviewerId"] = reviewer.into();
        }
        self.state["sessions"]
            .as_array_mut()
            .unwrap()
            .push(record.clone());
        self.save(true)?;
        durable(&workspace.join("OUTPUT.json"), output)?;
        record["status"] = "completed".into();
        record["outputDigest"] = digest(output).into();
        record["usage"] = json!({"inputTokens":0,"outputTokens":0,"totalTokens":0});
        record["usageAccounting"] =
            json!({"startedTurns":1,"reportedTurns":1,"pending":false,"incomplete":false});
        self.state["sessions"][id - 1] = record.clone();
        self.save(true)?;
        Ok(project(
            &record,
            &[
                "role",
                "threadId",
                "turnId",
                "status",
                "inputDigest",
                "outputDigest",
                "model",
                "effort",
                "usage",
                "configurationDigest",
                "reviewerId",
            ],
        ))
    }
}

pub(super) fn translate(snapshot: &Value, snapshot_digest: &Value, script: &str) -> Result<Value> {
    let mut output = PRESET["translations"][script].clone();
    output["snapshotDigest"] = snapshot_digest.clone();
    output["targets"] = snapshot["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| json!({"name":t["name"],"mathematics":t["context"]["type"]}))
        .collect();
    structured::output::translation(
        &json!({"snapshotDigest":snapshot_digest,"snapshot":snapshot}),
        &output,
    )
}

pub(super) fn review(input: &Value, script: &str) -> Result<Value> {
    let mut output = PRESET["reviews"][script].clone();
    output["caseId"] = input["caseId"].clone();
    output["inputDigest"] = digest(input).into();
    for item in output["correspondences"].as_array_mut().unwrap() {
        item["originalFragment"] = input["original"].clone();
        item["candidateFragment"] = input["candidate"].clone();
    }
    structured::output::review(input, &output)
}

pub(in crate::formalize) fn rejection(reviews: &[Value]) -> String {
    let messages = reviews
        .iter()
        .filter(|r| r["review"]["verdict"] != "approved")
        .map(|r| {
            let review = &r["review"];
            let mut message = format!(
                "{}: {}: {}",
                text(&r["reviewerId"]),
                text(&review["verdict"]),
                text(&review["summary"])
            );
            for item in review["correspondences"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["relation"] == "mismatch" || c["relation"] == "unresolved")
            {
                message.push_str(&format!(
                    "\n{}: {}",
                    text(&item["aspect"]),
                    text(&item["explanation"])
                ));
                if let Some(e) = item.get("mismatchEvidence").filter(|v| !v.is_null()) {
                    message.push('\n');
                    message.push_str(
                        &project(e, &["sourceClaim", "candidateClaim", "separationArgument"])
                            .to_string(),
                    );
                }
            }
            message
        })
        .collect::<Vec<_>>();
    format!(
        "formalization_semantic_changes_requested: {}",
        messages.join("\n")
    )
}
