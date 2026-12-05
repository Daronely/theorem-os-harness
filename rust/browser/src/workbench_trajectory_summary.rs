use crate::{
    archive_markup::escape_html as escape,
    workbench_trajectory_markup::{Names, label, name, with_chips},
};
use js_sys::Function;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    sync::LazyLock,
};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
struct TrajectoryConfig {
    limits: Limits,
}

#[derive(Deserialize)]
struct Limits {
    versions: usize,
    checks: usize,
}

static CONFIG: LazyLock<TrajectoryConfig> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../web/trajectory.json")).unwrap());

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    task_id: String,
    commit: String,
    checks: Vec<Check>,
}

#[derive(Deserialize)]
struct Check {
    at: f64,
    theorems: Vec<String>,
}

#[derive(Deserialize)]
struct Plan {
    observation: u64,
    added: Vec<PlanItem>,
    changed: Vec<Change>,
}

#[derive(Deserialize)]
struct PlanItem {
    id: String,
    name: Option<String>,
}

#[derive(Deserialize)]
struct Change {
    after: PlanItem,
}

#[derive(Deserialize)]
struct Worker {
    id: String,
}

#[derive(Deserialize)]
struct Context {
    workers: Vec<Worker>,
}

#[derive(Deserialize)]
struct Data {
    versions: Vec<Version>,
    plans: Vec<Plan>,
    context: Context,
    dropped: HashMap<String, u64>,
}

fn short_name(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// Latest plan names take precedence over unambiguous names from recorded checks.
fn task_names(data: &Data) -> Vec<(&str, &str)> {
    let mut names = Vec::new();
    let mut named = HashMap::new();
    let mut plans: Vec<_> = data.plans.iter().collect();
    plans.sort_by_key(|plan| plan.observation);
    for plan in plans {
        for item in plan
            .added
            .iter()
            .chain(plan.changed.iter().map(|change| &change.after))
        {
            let Some(name) = item.name.as_deref().filter(|name| !name.is_empty()) else {
                continue;
            };
            let id = item.id.as_str();
            let position = named.entry(id).or_insert(names.len());
            if *position == names.len() {
                names.push((id, short_name(name)));
            } else {
                names[*position].1 = short_name(name);
            }
        }
    }

    let mut checked: Vec<(&str, Option<&str>)> = Vec::new();
    let mut positions = HashMap::new();
    for version in &data.versions {
        let id = version.task_id.as_str();
        if named.contains_key(id) {
            continue;
        }
        for check in &version.checks {
            let [name] = check.theorems.as_slice() else {
                continue;
            };
            let position = positions.entry(id).or_insert(checked.len());
            if *position == checked.len() {
                checked.push((id, Some(name.as_str())));
            } else if checked[*position].1 != Some(name.as_str()) {
                checked[*position].1 = None;
            }
        }
    }
    names.extend(
        checked
            .into_iter()
            .filter_map(|(id, name)| name.map(|name| (id, short_name(name)))),
    );
    names
}

#[derive(Deserialize)]
struct Recheck {
    #[serde(rename = "ref")]
    reference: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct Delivery {
    producer: Option<String>,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum Step {
    Attempt {
        task_id: String,
        worker_id: Option<String>,
        outcome: String,
        #[serde(rename = "ref")]
        reference: Option<serde::de::IgnoredAny>,
        #[serde(default)]
        reused: bool,
    },
    Proof {
        worker_id: Option<String>,
        outcome: String,
        #[serde(rename = "ref")]
        reference: Option<serde::de::IgnoredAny>,
        #[serde(default)]
        assembled: bool,
    },
    Recheck {
        results: Vec<Recheck>,
    },
    Edit {
        results: Vec<Recheck>,
    },
    Plan {
        worker_id: Option<String>,
    },
    Delivery {
        delivery: Delivery,
    },
    #[serde(other)]
    Other,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Agent<'a> {
    id: &'a str,
    tasks: Vec<&'a str>,
    passed: usize,
    conditional: usize,
    attempts: usize,
    proofs: usize,
    proved_proofs: usize,
    assembled: usize,
    plans: usize,
    reports: usize,
    #[serde(skip)]
    last: HashMap<&'a str, &'a str>,
}

#[derive(Serialize)]
struct Tally<'a> {
    checks: usize,
    attempts: usize,
    partial: bool,
    agents: Vec<Agent<'a>>,
}

fn agent<'a, 'b>(
    agents: &'b mut Vec<Agent<'a>>,
    positions: &mut HashMap<&'a str, usize>,
    id: Option<&'a str>,
) -> Option<&'b mut Agent<'a>> {
    let id = id.filter(|id| !id.is_empty())?;
    let position = *positions.entry(id).or_insert(agents.len());
    if position == agents.len() {
        agents.push(Agent {
            id,
            ..Agent::default()
        });
    }
    agents.get_mut(position)
}

fn tally<'a>(steps: &'a [Step], data: &Data) -> Tally<'a> {
    // An assembled check can appear under more than one goal task.
    let mut seen = HashSet::new();
    let mut partial = data.dropped.values().any(|&count| count != 0)
        || data.versions.len() >= CONFIG.limits.versions;
    for version in &data.versions {
        partial |= version.checks.len() >= CONFIG.limits.checks;
        for check in &version.checks {
            let timestamp = if check.at == 0.0 {
                0
            } else {
                check.at.to_bits()
            };
            seen.insert((version.commit.as_str(), timestamp));
        }
    }
    let mut checks = seen.len();
    let mut attempts = 0;
    let mut agents = Vec::new();
    let mut positions = HashMap::new();
    for step in steps {
        match step {
            Step::Attempt {
                task_id,
                worker_id,
                outcome,
                reference,
                reused: false,
            } => {
                checks += usize::from(reference.is_none());
                attempts += 1;
                if let Some(item) = agent(&mut agents, &mut positions, worker_id.as_deref()) {
                    item.attempts += 1;
                    if item.last.insert(task_id, outcome).is_none() {
                        item.tasks.push(task_id);
                    }
                }
            }
            Step::Proof {
                worker_id,
                outcome,
                reference,
                assembled,
            } => {
                checks += usize::from(reference.is_none());
                attempts += usize::from(!assembled);
                if let Some(item) = agent(&mut agents, &mut positions, worker_id.as_deref()) {
                    if *assembled {
                        item.assembled += 1;
                    } else {
                        item.proofs += 1;
                        item.proved_proofs += usize::from(outcome == "passed");
                    }
                }
            }
            Step::Recheck { results } | Step::Edit { results } => {
                checks += results
                    .iter()
                    .filter(|result| result.reference.is_none())
                    .count();
            }
            Step::Plan { worker_id } => {
                if let Some(item) = agent(&mut agents, &mut positions, worker_id.as_deref()) {
                    item.plans += 1;
                }
            }
            Step::Delivery { delivery } => {
                if let Some(item) = agent(&mut agents, &mut positions, delivery.producer.as_deref())
                {
                    item.reports += 1;
                }
            }
            _ => {}
        }
    }
    // The configured workers come first. Stable sorting preserves the order of other workers.
    agents.sort_by_key(|item| {
        data.context
            .workers
            .iter()
            .position(|worker| worker.id == item.id)
            .unwrap_or(data.context.workers.len())
    });
    for item in &mut agents {
        for &outcome in item.last.values() {
            item.passed += usize::from(outcome == "passed");
            item.conditional += usize::from(outcome == "conditional");
        }
    }
    Tally {
        checks,
        attempts,
        partial,
        agents,
    }
}

fn serde_error(error: serde_json::Error) -> JsValue {
    JsValue::from_str(&error.to_string())
}

#[wasm_bindgen]
pub fn workbench_trajectory_tally(steps: &str, data: &str) -> Result<String, JsValue> {
    let steps: Vec<Step> = serde_json::from_str(steps).map_err(serde_error)?;
    let data: Data = serde_json::from_str(data).map_err(serde_error)?;
    serde_json::to_string(&tally(&steps, &data)).map_err(serde_error)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TallyView {
    duration: String,
    planned: usize,
    simple: bool,
    names: Names,
    tasks: Names,
}

impl Agent<'_> {
    fn render(&self, view: &TallyView, translator: &Function) -> String {
        let count = |key, n: usize| label(translator, key, &[&n.to_string()]);
        let mut parts = Vec::new();
        if self.plans > 0 {
            parts.push(count("写了 {0} 版计划", self.plans));
        }
        if !self.tasks.is_empty() {
            parts.push(with_chips(translator, "做了 {0}", &self.tasks, |id| {
                name(&view.tasks, id)
            }));
            parts.push(count("通过 {0} 个", self.passed));
            if self.conditional > 0 {
                parts.push(count("有条件通过 {0} 个", self.conditional));
            }
            parts.push(count("尝试 {0} 次", self.attempts));
        }
        if self.proofs > 0 {
            parts.push(label(
                translator,
                "交了 {0} 份完整证明，通过 {1} 份",
                &[&self.proofs.to_string(), &self.proved_proofs.to_string()],
            ));
        }
        if self.assembled > 0 {
            parts.push(count("组装完整证明 {0} 次", self.assembled));
        }
        if self.reports > 0 {
            parts.push(count("提交 {0} 份报告", self.reports));
        }
        if parts.is_empty() {
            return String::new();
        }
        let parts = parts
            .into_iter()
            .map(|part| format!(r#"<span class="trajectory-tally-part">{part}</span>"#))
            .collect::<Vec<_>>()
            .join(" · ");
        format!(
            r#"<li data-tally-agent="{}"><strong>{}</strong> {parts}</li>"#,
            escape(self.id),
            escape(name(&view.names, self.id))
        )
    }
}

#[wasm_bindgen]
pub fn workbench_trajectory_tally_markup(
    steps: &str,
    data: &str,
    view: &str,
    translator: &Function,
) -> Result<String, JsValue> {
    let steps: Vec<Step> = serde_json::from_str(steps).map_err(serde_error)?;
    let data: Data = serde_json::from_str(data).map_err(serde_error)?;
    let view: TallyView = serde_json::from_str(view).map_err(serde_error)?;
    let tally = tally(&steps, &data);
    if tally.checks == 0 && tally.attempts == 0 {
        return Ok(String::new());
    }

    let mut summary = Vec::new();
    if !view.duration.is_empty() {
        summary.push(label(translator, "用时 {0}", &[&view.duration]));
    }
    let count = |key, n: usize| label(translator, key, &[&n.to_string()]);
    let (checks, attempts) = if tally.partial {
        ("Lean 检查至少 {0} 次", "尝试至少 {0} 次")
    } else {
        ("Lean 检查 {0} 次", "尝试 {0} 次")
    };
    summary.push(count(checks, tally.checks));
    summary.push(count(attempts, tally.attempts));
    if view.planned > 0 {
        summary.push(count("任务 {0} 个", view.planned));
    }
    let mut html = format!(
        r#"<h4 id="trajectory-tally-heading">{}</h4><p class="trajectory-tally-line" data-tally-line>{}</p>"#,
        label(translator, "全程合计", &[]),
        summary.join(" · ")
    );
    if !view.simple {
        let agents: String = tally
            .agents
            .iter()
            .map(|agent| agent.render(&view, translator))
            .collect();
        if !agents.is_empty() {
            let _ = write!(html, r#"<ul class="trajectory-tally-agents">{agents}</ul>"#);
        }
    }
    Ok(html)
}

#[wasm_bindgen]
pub fn workbench_trajectory_task_names(data: &str) -> Result<String, JsValue> {
    let data: Data = serde_json::from_str(data).map_err(serde_error)?;
    serde_json::to_string(&task_names(&data)).map_err(serde_error)
}
