//! Preserve the original task and its budgets when a proof requests another library.
use super::{Input, Result, err, read_json, string};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, time::Duration};
use theoremos_lean::{configuration::canonical_json, image::hash};
use theoremos_library::{continuation, formal_eval::frozen, io};
use theoremos_solver::{
    budget::{BudgetObservation, build_token_budget},
    git,
};

const INVALID: &str = "math_library_request_run_identity_changed";
const MATERIAL_LIMIT: usize = 16_000_000;

#[derive(Default)]
pub(super) struct History {
    pub rounds: Vec<Value>,
    pub turns: u64,
    pub wall: u64,
    pub execution: u64,
    usage: BTreeMap<String, u64>,
    budget_records: Vec<BudgetObservation>,
    materials: BTreeMap<String, Material>,
}

struct Material {
    kind: String,
    text: String,
    provenance: Value,
}

pub(super) fn contract(seed: &Value) -> Result<(Value, String, String)> {
    let receipt = read_json(
        Path::new(string(seed, "activeProblemPath")?),
        super::MAX_RECORD,
    )?;
    let task = io::text(Path::new(string(seed, "taskFile")?), 500_000)?;
    let digest = hash(canonical_json(&receipt));
    Ok((receipt["contract"].clone(), task, digest))
}

impl History {
    pub fn record(
        &mut self,
        raw: &Value,
        state: &Value,
        digest: &str,
        previous: Option<(&str, &Value)>,
    ) -> Result<()> {
        if raw["runId"] != state["runId"] || state["problem"]["receiptDigest"] != digest {
            return Err(INVALID.into());
        }
        let number = |key: &str| raw[key].as_u64().unwrap_or_default();
        let turns = number("turns");
        let wall = number("solveWallMs");
        let execution = number("solveExecutionMs");
        self.turns += turns;
        self.wall += wall;
        self.execution += execution.min(wall);
        let budget = &raw["tokenBudget"];
        let tokens = budget["reportedTotalTokens"].as_f64();
        self.budget_records.push(BudgetObservation {
            started: turns as f64,
            reported: if budget["usageComplete"] == true {
                turns as f64
            } else {
                0.
            },
            incomplete: budget["usageComplete"] != true,
            pending: 0.,
            requests: true,
            tokens,
        });
        for key in [
            "inputTokens",
            "outputTokens",
            "totalTokens",
            "cachedInputTokens",
            "reasoningOutputTokens",
        ] {
            if let Some(amount) = raw["usage"][key].as_u64() {
                *self.usage.entry(key.into()).or_default() += amount;
            }
        }
        let mut installed = state["problem"]["frozenFiles"]
            .as_object()
            .map(|files| files.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        installed.sort();
        let mut summary = json!({
            "round":self.rounds.len(),"runId":state["runId"],"problemReceiptDigest":digest,
            "status":raw["status"],"turns":turns,"solveWallMs":wall,"installedModules":installed,
        });
        if let Some((id, names)) = previous {
            summary["previousSolverRunId"] = id.into();
            summary["requestedNames"] = names.clone();
        }
        self.rounds.push(summary);
        Ok(())
    }

    pub fn budget(&self, limit: u64) -> Value {
        build_token_budget(
            limit as f64,
            self.budget_records
                .iter()
                .map(|r| BudgetObservation {
                    started: r.started,
                    reported: r.reported,
                    pending: r.pending,
                    incomplete: r.incomplete,
                    requests: r.requests,
                    tokens: r.tokens,
                })
                .collect(),
            "provider-observed-upstream-request-limit".into(),
        )
    }

    pub fn next<'a>(&self, input: &Input<'a>) -> std::result::Result<Input<'a>, String> {
        let mut next = input.clone();
        if input.max_turns > 0 {
            next.max_turns = input
                .max_turns
                .checked_sub(self.turns)
                .filter(|n| *n > 0)
                .ok_or("math_turn_limit_reached")?;
        }
        if input.max_seconds > 0 {
            next.max_seconds = (input.max_seconds * 1000).saturating_sub(self.execution) / 1000;
            if next.max_seconds == 0 {
                return Err("math_run_stopped".into());
            }
        }
        let budget = self.budget(input.max_tokens);
        if let Some(reason) = budget["reason"].as_str() {
            return Err(reason.into());
        }
        if input.max_tokens > 0 {
            next.max_tokens = input.max_tokens
                - budget["reportedTotalTokens"]
                    .as_f64()
                    .ok_or("math_model_usage_unavailable")? as u64;
        }
        next.approve_plan = false;
        Ok(next)
    }

    pub fn report(&self, raw: &mut Value, max_tokens: u64) {
        raw["turns"] = self.turns.into();
        raw["solveWallMs"] = self.wall.into();
        raw["solveExecutionMs"] = self.execution.into();
        raw["solveWaitingMs"] = self.wall.saturating_sub(self.execution).into();
        raw["tokenBudget"] = self.budget(max_tokens);
        if !self.usage.is_empty() {
            raw["usage"] = json!(self.usage);
        }
        raw["libraryResearch"] =
            json!({"schema":"theorem-os.library-research.v1","rounds":self.rounds});
    }

    fn remember(&mut self, kind: String, text: String, provenance: Value) {
        if !text.is_empty() {
            self.materials.entry(hash(&text)).or_insert(Material {
                kind,
                text,
                provenance,
            });
        }
    }

    pub async fn collect(
        &mut self,
        directory: &Path,
        runtime: &Path,
        state: &Value,
        approved: bool,
    ) -> Result<()> {
        let run_id = string(state, "runId")?;
        if self.rounds.len() == 1
            && let Some(digest) = state["continuationDigest"].as_str()
        {
            let manifest = runtime.join("continuation.json");
            let input = continuation::load(manifest.to_str().ok_or(INVALID)?, digest)?;
            for item in input.attachments {
                let mut provenance = json!({"evidence":item.evidence});
                for (key, value) in [
                    ("source", item.source),
                    ("runId", item.run_id),
                    ("commit", item.commit),
                ] {
                    if let Some(value) = value {
                        provenance[key] = value.into();
                    }
                }
                self.remember(item.kind, item.text, provenance);
            }
        }
        if approved {
            let plan = &state["cooperation"];
            let version = string(plan, "planVersion")?;
            if plan["planApproval"]["approvedVersion"] != version
                || plan["planApproval"]["approvedId"].as_str().is_none()
            {
                return Err("math_library_request_plan_not_approved".into());
            }
            let objectives: Vec<_> = plan["tasks"]
                .as_array()
                .ok_or(INVALID)?
                .iter()
                .map(|record| {
                    let task = &record["task"];
                    let mut brief = json!({"objective":task["objective"]});
                    if let Some(name) = task["theoremName"].as_str() {
                        brief["theoremName"] = name.into();
                    }
                    brief
                })
                .collect();
            self.remember(
                "research-notes".into(),
                format!("This route was approved before proof work began. Continue the research with the installed library.\n{}", canonical_json(&json!(objectives))),
                json!({"source":format!("Approved initial route, version {version}"),"evidence":"recorded-not-replayed","runId":run_id}),
            );
        }
        let env = std::collections::HashMap::from([
            (
                "PATH".into(),
                std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()),
            ),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
            ("GIT_NO_REPLACE_OBJECTS".into(), "1".into()),
        ]);
        let problem = &state["problem"];
        let trees = std::iter::once(state).chain(state["workers"].as_array().into_iter().flatten());
        for (index, worker) in trees.enumerate() {
            let tree = string(worker, "worktree")?;
            let path = Path::new(tree);
            if !path.starts_with(directory) || io::resolve(path)? != path {
                return Err("math_library_request_worktree_outside_run".into());
            }
            let command = git::run(
                tree,
                &["rev-parse".into(), "--verify".into(), "HEAD".into()],
                &env,
                &[],
                8192,
                Duration::from_secs(3),
            )
            .await;
            if command.error.is_some() || !command.status.is_some_and(|status| status.success()) {
                return Err(INVALID.into());
            }
            let commit = String::from_utf8(command.stdout)
                .map_err(err)?
                .trim()
                .to_owned();
            let provenance = |description| {
                json!({"source":format!("Library continuation, worker {index}. {description}"),
                "evidence":"recorded-not-replayed","runId":run_id,"commit":commit})
            };
            let mut source = String::new();
            for file in problem["ownedFiles"].as_array().ok_or(INVALID)? {
                let file = file.as_str().ok_or(INVALID)?;
                if problem["frozenFiles"].get(file).is_some() {
                    continue;
                }
                let full = path.join(string(problem, "projectRelative")?).join(file);
                if !full.starts_with(path) || io::resolve(&full)? != full {
                    return Err(INVALID.into());
                }
                source.push_str(&format!(
                    "-- Saved file: {file}\n{}\n",
                    io::text(&full, MATERIAL_LIMIT.saturating_sub(source.len()))?
                ));
            }
            self.remember("proof-source".into(), source, provenance("Saved draft."));
            let notes = path.join("RESEARCH.md");
            if notes.symlink_metadata().is_ok() {
                self.remember(
                    "research-notes".into(),
                    io::text(&notes, MATERIAL_LIMIT)?,
                    provenance("Saved notes."),
                );
            }
        }
        Ok(())
    }

    pub fn freeze(&self, directory: &Path, task: &str, receipt_digest: &str) -> Result<()> {
        let mut attachments = Vec::new();
        let mut store = |kind: &str, text: &str, provenance: &Value| -> Result<()> {
            let id = format!("research-{}", attachments.len());
            let path = format!("{id}.txt");
            frozen(&directory.join(&path), text)?;
            attachments.push(json!({"id":id,"kind":kind,"path":path,"sha256":hash(text),"bytes":text.len(),"provenance":provenance}));
            Ok(())
        };
        if self.materials.len() <= 32 {
            for value in self.materials.values() {
                store(&value.kind, &value.text, &value.provenance)?;
            }
        } else {
            let mut grouped: BTreeMap<&str, String> = BTreeMap::new();
            let provenance = json!({"evidence":"unverified","source":"Saved library research with per-entry provenance."});
            for (digest, material) in &self.materials {
                let part = format!(
                    "\n--- Saved material {digest} ---\nProvenance: {}\n{}\n",
                    material.provenance, material.text
                );
                let group = grouped.entry(&material.kind).or_default();
                if !group.is_empty() && group.len() + part.len() > MATERIAL_LIMIT {
                    store(&material.kind, group, &provenance)?;
                    group.clear();
                }
                group.push_str(&part);
            }
            for (kind, text) in grouped {
                store(kind, &text, &provenance)?;
            }
        }
        let file = directory.join("continuation-input.json");
        let task_digest = hash(task);
        frozen(
            &file,
            &canonical_json(&json!({
                "schema":"theorem-os.continuation-input.v1", "taskDigest":task_digest,
                "problemReceiptDigest":receipt_digest, "attachments":attachments,
            })),
        )?;
        continuation::input::read(&file, &task_digest, receipt_digest)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(tokens: u64) -> Input<'static> {
        Input {
            id: "fixture",
            key: "fixture",
            model: "deepseek-flash",
            effort: "high",
            environment: "mathlib",
            provider: "sub2api",
            endpoint: "http://localhost/v1".parse().unwrap(),
            team: Some(2),
            skill: true,
            module_plan: None,
            skill_loading: None,
            preferred_profiles: None,
            expert_cards: None,
            max_turns: 4,
            max_seconds: 20,
            max_tokens: tokens,
            approve_plan: true,
        }
    }

    #[test]
    fn a_library_restart_does_not_refund_turns_time_or_provider_usage() {
        let state = json!({"runId":"first","problem":{"receiptDigest":"receipt"}});
        let mut raw = json!({"runId":"first","status":"library_requested","turns":2,
            "solveWallMs":9000,"solveExecutionMs":4250,"tokenBudget":{
                "reportedTotalTokens":12,"usageComplete":true
            }
        });
        let mut history = History::default();
        history.record(&raw, &state, "receipt", None).unwrap();
        let remaining = history.next(&input(20)).ok().unwrap();
        assert_eq!(
            (
                remaining.max_turns,
                remaining.max_seconds,
                remaining.max_tokens
            ),
            (2, 15, 8)
        );
        assert!(!remaining.approve_plan);
        assert_eq!(
            history.next(&input(12)).err().unwrap(),
            "math_total_token_limit"
        );

        raw["tokenBudget"]["usageComplete"] = false.into();
        history.record(&raw, &state, "receipt", None).unwrap();
        assert_eq!(
            history.next(&input(100)).err().unwrap(),
            "math_turn_limit_reached"
        );
        let mut allowed_turns = input(100);
        allowed_turns.max_turns = 5;
        assert_eq!(
            history.next(&allowed_turns).err().unwrap(),
            "math_model_usage_unavailable"
        );
    }
}
