//! The workspace ledger uses the saved usage and the current project grants.
use super::{ReadError, Value, digest, json, rows, view};
use crate::{conversations, formalization_reads, proof_explanations, research_rates, run_list};
use std::collections::{HashMap, HashSet};
use url::form_urlencoded;

struct Run {
    value: Value,
    shared_via: Option<String>,
}

struct Group {
    id: String,
    title: Value,
    updated: String,
    href: Option<String>,
    runs: Vec<Run>,
    formalizations: Vec<Value>,
    attention: bool,
}

impl Group {
    fn new(id: String, title: &Value, updated: &Value) -> Self {
        Self {
            id,
            title: title.clone(),
            updated: text(updated).into(),
            href: None,
            runs: Vec::new(),
            formalizations: Vec::new(),
            attention: false,
        }
    }

    fn touch(&mut self, updated: &Value) {
        let updated = text(updated);
        if updated > self.updated.as_str() {
            self.updated = updated.into();
        }
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn href(page: &str, params: &[(&str, &str)]) -> String {
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params.iter().copied())
        .finish();
    format!("{page}?{query}")
}

fn accepted(run: &Value) -> bool {
    run["status"] == "completed" && run["result"]["status"] == "evaluated_passed"
}

fn count(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .filter(|value| *value <= 9_007_199_254_740_991)
}

fn tokens(usage: &Value) -> Option<u64> {
    count(&usage["totalTokens"])
        .or_else(|| Some(count(&usage["inputTokens"])? + count(&usage["outputTokens"])?))
}

fn duration(record: &Value) -> Option<i64> {
    let timestamp = |key| chrono::DateTime::parse_from_rfc3339(record[key].as_str()?).ok();
    Some(
        (timestamp("finishedAt")? - timestamp("createdAt")?)
            .num_milliseconds()
            .max(0),
    )
}

struct Entry<'a> {
    stage: &'static str,
    record: &'a Value,
    title: &'a Value,
    provider: Option<&'a Value>,
    href: String,
    tokens: Option<u64>,
    shared: bool,
}

impl Entry<'_> {
    fn json(self, rates: &[Value]) -> Value {
        let mut entry = json!({
            "id":format!("{}:{}", self.stage, text(&self.record["id"])),
            "stage":self.stage,"title":self.title,"href":self.href,
            "status":if self.stage == "proof" && accepted(self.record) {
                json!("accepted")
            } else {
                self.record["status"].clone()
            },
            "model":self.record["model"],"startedAt":self.record["createdAt"],
            "tokens":self.tokens,"durationMs":duration(self.record),"shared":self.shared,
        });
        if let Some(limit) = self.record.get("maxTotalTokens") {
            entry["tokenLimit"] = limit.clone();
        }
        if let Some(provider) = self.provider {
            entry["providerId"] = provider.clone();
            if let Some(tokens) = self.tokens
                && let Some(rate) = rates
                    .iter()
                    .find(|rate| rate["providerId"] == *provider && rate["model"] == entry["model"])
                && let Some(per_million) = rate["perMillion"].as_f64()
            {
                entry["estimate"] = json!({
                    "amount":(tokens as f64 / 1_000_000.0) * per_million,
                    "currency":rate["currency"],"perMillion":per_million,
                });
            }
        }
        entry
    }
}

fn group_entries(
    group: Group,
    owner_dir: &std::path::Path,
    rates: &[Value],
) -> Result<Value, ReadError> {
    let mut entries = Vec::new();
    for record in &group.formalizations {
        entries.push(
            Entry {
                stage: "formalization",
                record,
                title: &record["original"],
                provider: record.get("providerId"),
                href: href("formalize.html", &[("id", text(&record["id"]))]),
                tokens: count(&record["progress"]["tokens"]),
                shared: false,
            }
            .json(rates),
        );
    }
    for run in &group.runs {
        let record = &run.value;
        let run_id = text(&record["id"]);
        let link = match &run.shared_via {
            Some(project) => href("theorems.html", &[("id", project), ("run", run_id)]),
            None => href("./", &[("run", run_id)]),
        };
        entries.push(
            Entry {
                stage: "proof",
                record,
                title: &record["title"],
                provider: record.get("providerId"),
                href: link,
                tokens: tokens(&record["result"]["report"]["usage"])
                    .or_else(|| tokens(&record["observation"]["inspection"]["usage"])),
                shared: run.shared_via.is_some(),
            }
            .json(rates),
        );
        if run.shared_via.is_none() {
            let dir = owner_dir.join("runs").join(run_id).join("explanations");
            for record in proof_explanations::list(&dir, HashMap::new())? {
                let link = href(
                    "explain.html",
                    &[
                        ("run", run_id),
                        ("target", text(&record["target"])),
                        ("lang", text(&record["language"])),
                    ],
                );
                entries.push(
                    Entry {
                        stage: "explanation",
                        record: &record,
                        title: &record["target"],
                        provider: run.value.get("providerId"),
                        href: link,
                        tokens: count(&record["progress"]["tokens"]),
                        shared: false,
                    }
                    .json(rates),
                );
            }
        }
    }
    let link = group
        .href
        .or_else(|| entries.first().map(|entry| text(&entry["href"]).into()));
    entries.sort_by(|a, b| text(&a["startedAt"]).cmp(text(&b["startedAt"])));
    let known_tokens = entries
        .iter()
        .filter_map(|entry| entry["tokens"].as_u64())
        .sum::<u64>();
    let missing_entries = entries
        .iter()
        .filter(|entry| entry["tokens"].is_null())
        .count();
    Ok(json!({
        "id":group.id,"title":group.title,"href":link,"updatedAt":group.updated,
        "entries":entries,"knownTokens":known_tokens,"missingEntries":missing_entries,
        "attempts":group.runs.len(),"acceptedAttempts":group.runs.iter().filter(|run| accepted(&run.value)).count(),
    }))
}

pub(super) fn read(
    viewer: &view::Viewer,
    conversations: &conversations::Store,
) -> Result<Value, ReadError> {
    if viewer.owner == "public" {
        return Err(ReadError::Http(401, "请先登录。"));
    }
    let owner_hash = digest(viewer.owner);
    let owner_dir = viewer.root.join("owners").join(&owner_hash);
    let rates = research_rates::rates(&research_rates::file(viewer.root, &owner_hash))?;
    let mut runs = run_list::read_owned_runs(viewer.root, viewer.owner)?
        .into_iter()
        .map(|value| Run {
            value,
            shared_via: None,
        })
        .collect::<Vec<_>>();
    let mut seen = runs
        .iter()
        .map(|run| text(&run.value["id"]).to_owned())
        .collect::<HashSet<_>>();
    let mut groups = Vec::new();
    let (mut by_run, mut by_formalization, mut by_statement) =
        (HashMap::new(), HashMap::new(), HashMap::new());
    for (project, access) in view::visible_projects(viewer)? {
        if !access.member {
            continue;
        }
        let summary = &project.0["project"];
        let id = text(&summary["id"]);
        let index = groups.len();
        let mut group = Group::new(
            format!("project:{id}"),
            &summary["title"],
            &summary["updatedAt"],
        );
        group.href = Some(href("theorems.html", &[("id", id)]));
        groups.push(group);
        for binding in rows(&project.0["bindings"]) {
            let (Some(run_id), Some(owner)) =
                (binding["runId"].as_str(), binding["runOwner"].as_str())
            else {
                continue;
            };
            if !seen.contains(run_id) {
                let Some(value) = run_list::read_owned(viewer.root, owner, run_id)? else {
                    continue;
                };
                seen.insert(run_id.into());
                runs.push(Run {
                    value,
                    shared_via: Some(id.into()),
                });
            }
            by_run.entry(run_id.to_owned()).or_insert(index);
        }
        for version in rows(&project.0["versions"]) {
            if let Some(id) = version["formalizationId"]
                .as_str()
                .filter(|id| !id.is_empty())
            {
                by_formalization.entry(id.to_owned()).or_insert(index);
            }
        }
    }
    runs.sort_by(|a, b| text(&a.value["createdAt"]).cmp(text(&b.value["createdAt"])));
    for run in runs {
        let value = &run.value;
        let id = text(&value["id"]);
        let frozen = &value["formalization"];
        let reference = if frozen.is_object() {
            json!([frozen["id"], frozen["evidenceSha256"]])
        } else {
            value["formalizationId"].clone()
        };
        let statement = json!([value["environment"], value["source"], reference]).to_string();
        let index = by_run
            .get(id)
            .or_else(|| by_statement.get(&statement))
            .copied()
            .unwrap_or_else(|| {
                let index = groups.len();
                groups.push(Group::new(
                    format!("statement:{id}"),
                    frozen
                        .get("original")
                        .filter(|value| !value.is_null())
                        .unwrap_or(&value["title"]),
                    &value["updatedAt"],
                ));
                by_statement.insert(statement, index);
                index
            });
        by_run.insert(id.into(), index);
        if let Some(id) = frozen["id"].as_str().or(value["formalizationId"].as_str()) {
            by_formalization.insert(id.into(), index);
        }
        let group = &mut groups[index];
        group.touch(&value["updatedAt"]);
        let approval = &value["observation"]["inspection"]["planApproval"];
        group.attention |= value["status"] == "running"
            && approval["status"] == "pending"
            && approval["leadRevising"] != true;
        group.runs.push(run);
    }
    for record in formalization_reads::list(
        &owner_dir.join("formalizations"),
        &owner_hash,
        &HashMap::new(),
    )? {
        let id = text(&record["id"]);
        let index = by_run
            .get(text(&record["runId"]))
            .or_else(|| by_formalization.get(id))
            .copied()
            .unwrap_or_else(|| {
                let index = groups.len();
                groups.push(Group::new(
                    format!("formalization:{id}"),
                    &record["original"],
                    &record["updatedAt"],
                ));
                index
            });
        by_formalization.insert(id.into(), index);
        let group = &mut groups[index];
        group.touch(&record["updatedAt"]);
        group.attention |= record["runId"].is_null()
            && record["humanReview"].is_object()
            && matches!(record["status"].as_str(), Some("review" | "confirmed"));
        group.formalizations.push(record);
    }
    for link in conversations.saved_links(&owner_hash)? {
        if let Some(index) = by_run
            .get(text(&link["runId"]))
            .or_else(|| by_formalization.get(text(&link["formalizationId"])))
        {
            groups[*index].touch(&link["updatedAt"]);
        }
    }
    groups.sort_by(|a, b| {
        b.attention
            .cmp(&a.attention)
            .then_with(|| b.updated.cmp(&a.updated))
    });
    let mut ledger = Vec::new();
    for mut group in groups {
        if group.runs.is_empty() && group.formalizations.is_empty() {
            continue;
        }
        group
            .runs
            .sort_by(|a, b| text(&b.value["updatedAt"]).cmp(text(&a.value["updatedAt"])));
        group
            .formalizations
            .sort_by(|a, b| text(&b["updatedAt"]).cmp(text(&a["updatedAt"])));
        ledger.push(group_entries(group, &owner_dir, &rates)?);
    }
    let entries = ledger
        .iter()
        .flat_map(|group| rows(&group["entries"]))
        .collect::<Vec<_>>();
    let estimates = ["CNY", "USD"].into_iter().filter_map(|currency| {
        let prices = entries.iter()
            .filter(|entry| entry["estimate"]["currency"] == currency)
            .filter_map(|entry| entry["estimate"]["amount"].as_f64())
            .collect::<Vec<_>>();
        (!prices.is_empty()).then(|| json!({"currency":currency,"amount":prices.iter().sum::<f64>(),"entries":prices.len()}))
    }).collect::<Vec<_>>();
    let total = |field| {
        ledger
            .iter()
            .filter_map(|group| group[field].as_u64())
            .sum::<u64>()
    };
    Ok(json!({
        "groups":ledger,"rates":rates,"estimates":estimates,
        "knownTokens":total("knownTokens"),"missingEntries":total("missingEntries"),
        "entryCount":entries.len(),"unpricedEntries":entries.iter().filter(|entry| entry.get("estimate").is_none()).count(),
    }))
}
