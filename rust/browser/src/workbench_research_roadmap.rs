use js_sys::Function;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    status: String,
    tasks: Vec<(String, String)>,
    task_details: Vec<TaskDetail>,
    workers: Vec<Worker>,
    plans: Vec<Plan>,
    steps: Vec<Step>,
    deliveries: Vec<Delivery>,
    events: Vec<Event>,
    guidance: Vec<Guidance>,
    partial: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskDetail {
    id: String,
    kind: String,
    theorem: Option<String>,
    #[serde(rename = "type")]
    declaration: Option<String>,
    informal_statement: Option<String>,
    objective: String,
}

#[derive(Deserialize)]
struct Worker {
    id: String,
    role: String,
}

#[derive(Deserialize)]
struct LiveWorker {
    id: String,
    task: Option<String>,
}

#[derive(Deserialize)]
struct Plan {
    observation: f64,
    at: Option<f64>,
    #[serde(default)]
    added: Vec<Item>,
    changed: Vec<Change>,
    removed: Vec<Item>,
    omitted: usize,
}

impl Plan {
    fn updates(&self) -> impl Iterator<Item = &Item> {
        self.added
            .iter()
            .chain(self.changed.iter().map(|change| &change.after))
    }
}

#[derive(Deserialize)]
struct Change {
    after: Item,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: String,
    kind: String,
    name: Option<String>,
    objective: String,
    depends_on: Vec<String>,
    status: Option<String>,
}

#[derive(Deserialize)]
struct Step {
    at: Option<f64>,
    #[serde(flatten)]
    kind: StepKind,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum StepKind {
    Problem,
    Plan {
        plan: Plan,
    },
    Attempt {
        task_id: String,
        worker_id: Option<String>,
        number: usize,
        outcome: Outcome,
        reused: bool,
        integrated: bool,
        headline: Option<String>,
    },
    Proof {
        assembled: bool,
        worker_id: Option<String>,
        outcome: Outcome,
    },
    Recheck {
        results: Vec<Recheck>,
    },
    Edit {
        plan: Option<Plan>,
        results: Vec<Recheck>,
    },
    Guidance {
        guidance_id: String,
    },
    Approval {
        event_type: String,
    },
    Delivery {
        delivery: Delivery,
    },
    Evaluation {
        outcome: Outcome,
        status: Option<String>,
    },
    Notice {
        event: Event,
    },
    Stop,
    End,
    Live {
        workers: Vec<LiveWorker>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Recheck {
    task_id: String,
    passed: bool,
    conditional: Option<bool>,
    at: Option<f64>,
    headline: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Passed,
    Failed,
    Conditional,
    Running,
}

impl Outcome {
    fn state(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Conditional => "conditional",
            Self::Running => "running",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Passed => "通过",
            Self::Failed => "未通过",
            Self::Conditional => "有条件通过",
            Self::Running => "进行中",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    kind: String,
    status: String,
    created_at: Option<f64>,
    producer: String,
    task_id: Option<String>,
}

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    at: Option<f64>,
    details: Option<EventDetails>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EventDetails {
    worker_id: Option<String>,
    task_id: Option<String>,
    passed: Option<bool>,
}

impl Event {
    fn worker(&self) -> Option<&str> {
        self.details
            .as_ref()?
            .worker_id
            .as_deref()
            .filter(|id| !id.is_empty())
    }

    fn task(&self) -> Option<&str> {
        self.details
            .as_ref()?
            .task_id
            .as_deref()
            .filter(|id| !id.is_empty())
    }

    fn review(&self) -> Option<&str> {
        if matches!(self.kind.as_str(), "review_assigned" | "review_completed") {
            self.worker()
        } else {
            None
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Guidance {
    id: String,
    recipient: Recipient,
    task_ref: Option<TaskReference>,
    status: String,
    text: String,
    created_at: Option<f64>,
    updated_at: Option<f64>,
    delivered_to: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Recipient {
    kind: String,
    id: Option<String>,
}

#[derive(Deserialize)]
struct TaskReference {
    id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Attempt {
    number: usize,
    outcome: Outcome,
    step_index: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    id: String,
    kind: &'static str,
    status: &'static str,
    title: String,
    step_indexes: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    worker_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attempts: Option<Vec<Attempt>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    theorem_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    statement: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    declaration: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    objective: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    guidance_text: Option<String>,
}

impl Node {
    fn new(id: String, kind: &'static str, title: String) -> Self {
        Self {
            id,
            kind,
            status: "pending",
            title,
            step_indexes: Vec::new(),
            worker_id: None,
            task_id: None,
            detail: None,
            attempts: None,
            at: None,
            task_kind: None,
            theorem_name: None,
            statement: None,
            declaration: None,
            objective: None,
            guidance_text: None,
        }
    }

    fn reference(&mut self, index: usize) {
        if !self.step_indexes.contains(&index) {
            self.step_indexes.push(index);
        }
    }
}

#[derive(Serialize)]
struct Edge {
    id: String,
    from: String,
    to: String,
    kind: &'static str,
    active: bool,
}

#[derive(Serialize)]
struct Roadmap {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    partial: bool,
}

struct Labels<'a> {
    translate: &'a Function,
    localize: &'a Function,
    original_type: &'a Function,
}

impl Labels<'_> {
    fn call(function: &Function, value: &str) -> Option<String> {
        function
            .call1(&JsValue::UNDEFINED, &JsValue::from_str(value))
            .unwrap_or_else(|error| wasm_bindgen::throw_val(error))
            .as_string()
    }

    fn text(&self, value: &str) -> String {
        Self::call(self.translate, value).unwrap_or_else(|| value.to_owned())
    }

    fn node(&self, id: &str, kind: &'static str, title: &str) -> Node {
        Node::new(id.to_owned(), kind, self.text(title))
    }
}

#[derive(Default)]
struct Graph {
    nodes: Vec<Node>,
    indexes: HashMap<String, usize>,
    edges: Vec<Edge>,
    seen_edges: HashSet<String>,
}

impl Graph {
    fn add(&mut self, node: Node) -> usize {
        let index = self.nodes.len();
        self.indexes.insert(node.id.clone(), index);
        self.nodes.push(node);
        index
    }

    fn has(&self, id: &str) -> bool {
        self.indexes.contains_key(id)
    }

    fn connect(&mut self, from: &str, to: &str, kind: &'static str, active: bool) {
        if from == to || !self.has(from) || !self.has(to) {
            return;
        }
        let id = format!("{kind}:{from}->{to}");
        if self.seen_edges.insert(id.clone()) {
            self.edges.push(Edge {
                id,
                from: from.to_owned(),
                to: to.to_owned(),
                kind,
                active,
            });
        }
    }
}

fn time(value: Option<f64>) -> f64 {
    value.unwrap_or(f64::NAN)
}

fn earlier(times: &HashMap<String, f64>, id: &str) -> f64 {
    times.get(id).copied().unwrap_or(f64::NEG_INFINITY)
}

fn compare_times(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    time(a)
        .partial_cmp(&time(b))
        .unwrap_or(std::cmp::Ordering::Equal)
}

fn remember(times: &mut HashMap<String, f64>, id: &str, next: Option<f64>) {
    let previous = earlier(times, id);
    let next = time(next);
    times.insert(
        id.to_owned(),
        if previous.is_nan() || next.is_nan() {
            f64::NAN
        } else {
            previous.max(next)
        },
    );
}

fn task_key(id: &str) -> String {
    format!("task:{id}")
}
fn review_key(id: &str) -> String {
    format!("review:{id}")
}

#[derive(Default)]
struct Tasks<'a> {
    current: HashMap<&'a str, &'a Item>,
    order: Vec<&'a str>,
    removed: HashSet<&'a str>,
    details: HashMap<&'a str, &'a TaskDetail>,
    names: HashMap<&'a str, &'a str>,
    checked_at: HashMap<String, f64>,
    latest_work_at: HashMap<String, f64>,
    integrated_at: HashMap<String, f64>,
}

fn normalized(value: &str) -> String {
    value
        .split(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

impl<'a> Tasks<'a> {
    fn new(plans: &[&'a Plan], input: &'a Input) -> Self {
        let mut tasks = Self::default();
        for plan in plans {
            for item in plan.updates() {
                let id = item.id.as_str();
                if tasks.current.insert(id, item).is_none() {
                    tasks.order.push(id);
                }
                tasks.removed.remove(id);
            }
            for item in &plan.removed {
                let id = item.id.as_str();
                if tasks.current.remove(id).is_some() {
                    tasks.order.retain(|current| *current != id);
                }
                tasks.removed.insert(id);
            }
        }
        tasks.details.extend(
            input
                .task_details
                .iter()
                .map(|item| (item.id.as_str(), item)),
        );
        tasks.names.extend(
            input
                .tasks
                .iter()
                .map(|(id, name)| (id.as_str(), name.as_str())),
        );
        tasks
    }

    fn node<'g>(&self, graph: &'g mut Graph, labels: &Labels<'_>, id: &str) -> &'g mut Node {
        let key = task_key(id);
        let index = if let Some(&index) = graph.indexes.get(&key) {
            index
        } else {
            let item = self.current.get(id);
            let latest = self.details.get(id);
            let theorem = latest
                .and_then(|item| item.theorem.as_deref())
                .or_else(|| item.and_then(|item| item.name.as_deref()));
            let objective = latest
                .map(|item| item.objective.as_str())
                .or_else(|| item.map(|item| item.objective.as_str()));
            let kind = latest
                .map(|item| item.kind.as_str())
                .or_else(|| item.map(|item| item.kind.as_str()));
            let statement = latest.and_then(|item| item.informal_statement.as_deref());
            let statement = statement.filter(|statement| {
                let normalized_statement = normalized(statement);
                !normalized_statement.is_empty()
                    && objective
                        .is_none_or(|objective| normalized(objective) != normalized_statement)
            });
            let title = theorem
                .and_then(|theorem| theorem.rsplit('.').next())
                .filter(|title| !title.is_empty())
                .or_else(|| {
                    self.names
                        .get(id)
                        .copied()
                        .filter(|name| !name.is_empty() && *name != id)
                })
                .or_else(|| objective.filter(|value| !value.is_empty()))
                .unwrap_or(id);
            let mut node = Node::new(key, "task", title.to_owned());
            node.task_id = Some(id.to_owned());
            node.detail = Some(labels.text("待调度"));
            node.attempts = Some(Vec::new());
            node.task_kind = kind.map(str::to_owned);
            node.theorem_name = theorem.map(str::to_owned);
            node.objective = objective.map(str::to_owned);
            node.statement = statement.map(str::to_owned);
            node.declaration = latest
                .and_then(|item| item.declaration.clone())
                .or_else(|| {
                    if kind == Some("goal") {
                        theorem
                            .filter(|name| !name.is_empty())
                            .and_then(|name| Labels::call(labels.original_type, name))
                    } else {
                        None
                    }
                });
            graph.add(node)
        };
        &mut graph.nodes[index]
    }

    fn checked(&mut self, graph: &mut Graph, labels: &Labels<'_>, id: &str, context: CheckContext) {
        let node = self.node(graph, labels, id);
        node.reference(context.index);
        let checked = time(context.at);
        if checked < earlier(&self.checked_at, id) {
            return;
        }
        self.checked_at.insert(id.to_owned(), checked);
        node.status = context.outcome.state();
        node.detail = context
            .headline
            .or_else(|| Some(labels.text(context.outcome.label())));
        node.at = Some(checked);
    }
}

struct CheckContext {
    index: usize,
    outcome: Outcome,
    at: Option<f64>,
    headline: Option<String>,
}

fn matching_indexes(steps: &[Step], test: impl Fn(&StepKind) -> bool) -> Vec<usize> {
    steps
        .iter()
        .enumerate()
        .filter_map(|(index, step)| test(&step.kind).then_some(index))
        .collect()
}

fn apply_work(input: &Input, graph: &mut Graph, tasks: &mut Tasks<'_>, labels: &Labels<'_>) {
    let running = input.status == "running";
    for (index, step) in input.steps.iter().enumerate() {
        match &step.kind {
            StepKind::Attempt {
                task_id,
                worker_id,
                number,
                outcome,
                reused,
                integrated,
                headline,
            } => {
                {
                    let node = tasks.node(graph, labels, task_id);
                    if !reused {
                        node.attempts.as_mut().unwrap().push(Attempt {
                            number: *number,
                            outcome: *outcome,
                            step_index: index,
                        });
                        remember(&mut tasks.latest_work_at, task_id, step.at);
                    }
                    if let Some(worker) = worker_id.as_ref().filter(|id| !id.is_empty()) {
                        graph.nodes[graph.indexes[&task_key(task_id)]].worker_id =
                            Some(worker.clone());
                    }
                }
                tasks.checked(
                    graph,
                    labels,
                    task_id,
                    CheckContext {
                        index,
                        outcome: *outcome,
                        at: step.at,
                        headline: headline.clone(),
                    },
                );
                if *integrated {
                    remember(&mut tasks.integrated_at, task_id, step.at);
                }
            }
            StepKind::Recheck { results } | StepKind::Edit { results, .. } => {
                for result in results {
                    let at = result.at.or(step.at);
                    let outcome = if !result.passed {
                        Outcome::Failed
                    } else if result.conditional == Some(true) {
                        Outcome::Conditional
                    } else {
                        Outcome::Passed
                    };
                    tasks.checked(
                        graph,
                        labels,
                        &result.task_id,
                        CheckContext {
                            index,
                            outcome,
                            at,
                            headline: result.headline.clone(),
                        },
                    );
                    remember(&mut tasks.latest_work_at, &result.task_id, at);
                }
            }
            StepKind::Delivery { delivery } => {
                if let Some(id) = delivery.task_id.as_deref().filter(|id| !id.is_empty()) {
                    tasks.node(graph, labels, id).reference(index);
                }
            }
            _ => {}
        }
    }
    for (index, step) in input.steps.iter().enumerate() {
        let plan = match &step.kind {
            StepKind::Plan { plan } => Some(plan),
            StepKind::Edit { plan, .. } => plan.as_ref(),
            _ => None,
        };
        if let Some(plan) = plan {
            for item in plan.updates().chain(&plan.removed) {
                if let Some(&node) = graph.indexes.get(&task_key(&item.id)) {
                    let node = &mut graph.nodes[node];
                    node.reference(index);
                    node.at = node.at.or(step.at);
                }
            }
        }
    }
    let mut deliveries: Vec<_> = input
        .deliveries
        .iter()
        .filter(|delivery| {
            delivery.kind == "research"
                && matches!(delivery.status.as_str(), "advisory" | "conditional")
        })
        .collect();
    deliveries.sort_by(|a, b| compare_times(a.created_at, b.created_at));
    let mut delivered_at = HashMap::new();
    for delivery in deliveries {
        let Some(id) = delivery.task_id.as_deref().filter(|id| !id.is_empty()) else {
            continue;
        };
        delivered_at.insert(id.to_owned(), time(delivery.created_at));
        let node = tasks.node(graph, labels, id);
        node.worker_id
            .get_or_insert_with(|| delivery.producer.clone());
        if !tasks.checked_at.contains_key(id) {
            node.status = if delivery.status == "conditional" {
                "conditional"
            } else {
                "muted"
            };
            node.detail = Some(labels.text("已交付"));
            node.at = Some(time(delivery.created_at));
        }
    }
    for event in &input.events {
        let Some(id) = event.task() else {
            continue;
        };
        let at = time(event.at);
        if event.kind == "task_assigned"
            && let Some(worker) = event.worker()
        {
            let node = tasks.node(graph, labels, id);
            node.worker_id = Some(worker.to_owned());
            if running && at > earlier(&tasks.checked_at, id) && at > earlier(&delivered_at, id) {
                node.status = "running";
                node.detail = Some(labels.text("进行中"));
            }
        }
        if event.kind == "task_integrated"
            || (event.kind == "task_recheck_finished"
                && event.details.as_ref().and_then(|details| details.passed) == Some(true))
        {
            remember(&mut tasks.integrated_at, id, event.at);
        }
        if event.kind == "task_recheck_dependency_invalidated"
            && at >= earlier(&tasks.checked_at, id)
        {
            let node = tasks.node(graph, labels, id);
            node.status = "pending";
            node.detail = Some(labels.text("未验证"));
        }
    }
    if running {
        for step in &input.steps {
            if let StepKind::Live { workers } = &step.kind {
                for worker in workers {
                    if let Some(task) = worker.task.as_deref().filter(|id| !id.is_empty()) {
                        let node = tasks.node(graph, labels, task);
                        node.worker_id = Some(worker.id.clone());
                        node.status = "running";
                        node.detail = Some(labels.text("进行中"));
                    }
                }
            }
        }
    }
}

fn integrated_tasks(graph: &mut Graph, tasks: &Tasks<'_>, labels: &Labels<'_>) -> HashSet<String> {
    let mut integrated = HashSet::new();
    for node in &mut graph.nodes {
        let Some(task) = node.task_id.as_deref() else {
            continue;
        };
        let status = tasks
            .current
            .get(task)
            .and_then(|item| item.status.as_deref());
        let suspended = if tasks.removed.contains(task) {
            Some("已移除")
        } else {
            match status {
                Some("paused") => Some("已暂停"),
                Some("stopped") => Some("已停止"),
                _ => None,
            }
        };
        if let Some(reason) = suspended {
            node.status = "muted";
            node.detail = Some(labels.text(reason));
        }
        // Integrating a previous version does not integrate a newer attempt.
        if matches!(node.status, "passed" | "conditional")
            && tasks
                .integrated_at
                .get(task)
                .is_some_and(|&at| at >= earlier(&tasks.latest_work_at, task))
        {
            integrated.insert(task.to_owned());
        }
    }
    integrated
}

fn reviewer<'a>(
    input: &Input,
    graph: &'a mut Graph,
    labels: &Labels<'_>,
    id: &str,
) -> &'a mut Node {
    let key = review_key(id);
    let index = if let Some(&index) = graph.indexes.get(&key) {
        index
    } else {
        let role = input
            .workers
            .iter()
            .find(|worker| worker.id == id)
            .map(|worker| worker.role.as_str());
        let detail = role
            .and_then(|role| {
                let first = role.chars().next()?;
                (role != "reviewer").then(|| {
                    format!(
                        "{}{} → Reviewer",
                        first.to_uppercase(),
                        &role[first.len_utf8()..]
                    )
                })
            })
            .unwrap_or_else(|| "Reviewer".into());
        let mut node = Node::new(key, "review", labels.text("审阅意见"));
        node.worker_id = Some(id.to_owned());
        node.detail = Some(detail);
        graph.add(node)
    };
    &mut graph.nodes[index]
}

fn reviews(input: &Input, graph: &mut Graph, labels: &Labels<'_>) {
    let running = input.status == "running";
    let events: Vec<_> = input
        .events
        .iter()
        .filter(|event| event.review().is_some())
        .collect();
    let mut deliveries: Vec<_> = input
        .deliveries
        .iter()
        .filter(|delivery| delivery.kind == "review")
        .collect();
    deliveries.sort_by(|a, b| compare_times(a.created_at, b.created_at));
    let mut ids: Vec<_> = events
        .iter()
        .filter_map(|event| event.review())
        .chain(deliveries.iter().map(|delivery| delivery.producer.as_str()))
        .chain(input.steps.iter().filter_map(|step| match &step.kind {
            StepKind::Delivery { delivery } if delivery.kind == "review" => {
                Some(delivery.producer.as_str())
            }
            _ => None,
        }))
        .collect();
    ids.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    ids.dedup();
    for id in ids {
        reviewer(input, graph, labels, id);
    }
    for event in &events {
        let id = event.review().unwrap();
        reviewer(input, graph, labels, id)
            .at
            .get_or_insert_with(|| time(event.at));
    }
    let mut latest = HashMap::new();
    for event in events
        .into_iter()
        .filter(|event| event.kind == "review_assigned")
    {
        let id = event.review().unwrap();
        let at = time(event.at);
        latest.insert(id.to_owned(), at);
        let node = reviewer(input, graph, labels, id);
        node.at = Some(at);
        node.status = if running { "running" } else { "pending" };
    }
    // The delivery carries the verdict. The event only records that the review finished.
    for delivery in deliveries {
        if time(delivery.created_at) >= earlier(&latest, &delivery.producer) {
            let node = reviewer(input, graph, labels, &delivery.producer);
            node.status = match delivery.status.as_str() {
                "accepted" => "passed",
                "changes_requested" | "failed" => "failed",
                "superseded" => "muted",
                _ => "pending",
            };
            node.at = delivery.created_at;
        }
    }
    for (index, step) in input.steps.iter().enumerate() {
        let worker = match &step.kind {
            StepKind::Delivery { delivery } if delivery.kind == "review" => {
                Some(delivery.producer.as_str())
            }
            StepKind::Notice { event } => event.review(),
            _ => None,
        };
        if let Some(worker) = worker {
            reviewer(input, graph, labels, worker).reference(index);
        }
    }
}

fn results(
    input: &Input,
    graph: &mut Graph,
    labels: &Labels<'_>,
    lead: Option<&str>,
    has_tasks: bool,
) -> Option<f64> {
    let running = input.status == "running";
    let proof = matching_indexes(&input.steps, |step| matches!(step, StepKind::Proof { .. }));
    let last_proof = proof.last().map(|&index| &input.steps[index]);
    let assembled = last_proof.is_some_and(|step| {
        matches!(
            step.kind,
            StepKind::Proof {
                assembled: true,
                ..
            }
        )
    });
    let assembly = input
        .events
        .iter()
        .rfind(|event| event.kind == "assembly_started");
    let newest_assembly = running
        && assembly.is_some_and(|event| {
            time(event.at) > last_proof.map_or(f64::NEG_INFINITY, |step| time(step.at))
        });
    let worker = last_proof
        .and_then(|step| match &step.kind {
            StepKind::Proof { worker_id, .. } => worker_id.as_deref(),
            _ => None,
        })
        .or(lead);
    let outcome = if newest_assembly {
        Some(Outcome::Running)
    } else {
        last_proof.and_then(|step| match step.kind {
            StepKind::Proof { outcome, .. } => Some(outcome),
            _ => None,
        })
    };
    let title = if has_tasks || assembled {
        "组装完整证明"
    } else {
        "完整证明"
    };
    let mut node = labels.node("proof", "proof", title);
    node.status = outcome.map_or("pending", Outcome::state);
    node.worker_id = worker.map(str::to_owned);
    node.step_indexes = proof;
    node.at = last_proof
        .and_then(|step| step.at)
        .or_else(|| assembly.map(|event| time(event.at)));
    node.detail = Some(labels.text(outcome.map_or("尚无证明", Outcome::label)));
    graph.add(node);

    reviews(input, graph, labels);

    let evaluation = matching_indexes(&input.steps, |step| {
        matches!(step, StepKind::Evaluation { .. })
    });
    let last = evaluation.last().map(|&index| &input.steps[index]);
    let mut node = labels.node("evaluation", "evaluation", "独立验收完整原题");
    node.status = match last.map(|step| &step.kind) {
        Some(StepKind::Evaluation {
            status: Some(status),
            outcome: Outcome::Passed,
        }) if status == "passed" => "passed",
        Some(StepKind::Evaluation {
            status: Some(status),
            ..
        }) if matches!(status.as_str(), "failed" | "error") => "failed",
        Some(StepKind::Evaluation {
            outcome: Outcome::Running,
            ..
        }) if running => "running",
        _ => "pending",
    };
    node.detail = Some(labels.text(match node.status {
        "passed" => "通过",
        "failed" => "未通过",
        "running" => "验收中",
        _ if matches!(input.status.as_str(), "completed" | "error" | "cancelled") => "未记录",
        _ => "等待验收",
    }));
    node.step_indexes = evaluation;
    node.at = last.and_then(|step| step.at);
    graph.add(node);

    let end = matching_indexes(&input.steps, |step| {
        matches!(step, StepKind::Stop | StepKind::End)
    });
    if let Some(&index) = end.last() {
        let mut node = labels.node(
            "end",
            "end",
            match input.status.as_str() {
                "cancelled" => "运行已取消",
                "error" => "运行失败",
                _ => "运行结束",
            },
        );
        node.status = if input.status == "error" {
            "failed"
        } else {
            "muted"
        };
        node.at = input.steps[index].at;
        node.step_indexes = end;
        graph.add(node);
    }
    last_proof.map(|step| time(step.at))
}

fn recorded_edges(
    graph: &mut Graph,
    tasks: &Tasks<'_>,
    integrated: &HashSet<String>,
    assignments: &[&Event],
) {
    let start = if graph.has("plan") { "plan" } else { "problem" };
    if start == "plan" {
        graph.connect("problem", "plan", "flow", true);
    }
    let task_ids: Vec<_> = graph
        .nodes
        .iter()
        .filter_map(|node| node.task_id.clone())
        .collect();
    for task in &task_ids {
        let key = task_key(task);
        let assigned = assignments
            .iter()
            .any(|event| event.task() == Some(task.as_str()));
        graph.connect(start, &key, "assignment", assigned);
        graph.connect(&key, "proof", "integration", integrated.contains(task));
    }
    for id in &tasks.order {
        for dep in &tasks.current[id].depends_on {
            graph.connect(&task_key(dep), &task_key(id), "dependency", true);
        }
    }
    if task_ids.is_empty() {
        graph.connect(
            start,
            "proof",
            "flow",
            graph.nodes[graph.indexes["proof"]].status != "pending",
        );
    }
    let reviewers: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| node.kind == "review")
        .map(|node| node.id.clone())
        .collect();
    let evaluation = &graph.nodes[graph.indexes["evaluation"]];
    let checked = !evaluation.step_indexes.is_empty();
    let accepted = evaluation.status != "pending";
    if reviewers.is_empty() {
        graph.connect("proof", "evaluation", "flow", checked);
    }
    for reviewer in reviewers {
        graph.connect("proof", &reviewer, "flow", true);
        graph.connect(&reviewer, "evaluation", "flow", checked);
    }
    graph.connect("evaluation", "end", "flow", accepted);
}

fn worker_target(
    graph: &Graph,
    assignments: &[&Event],
    review_assignments: &[&Event],
    lead: Option<&str>,
    proof_at: Option<f64>,
    worker: &str,
    moment: f64,
) -> Option<String> {
    let assignment = assignments
        .iter()
        .rfind(|event| event.worker() == Some(worker) && time(event.at) <= moment);
    let review = review_assignments
        .iter()
        .rfind(|event| event.worker() == Some(worker) && time(event.at) <= moment);
    if review.is_some_and(|review| {
        assignment.is_none_or(|assignment| time(review.at) > time(assignment.at))
    }) {
        return Some(review_key(worker));
    }
    if let Some(assignment) = assignment {
        return assignment.task().map(task_key);
    }
    if lead == Some(worker) {
        return Some(
            if graph.has("plan") && proof_at.is_none_or(|proof_at| moment < proof_at) {
                "plan"
            } else {
                "proof"
            }
            .into(),
        );
    }
    let review = review_key(worker);
    graph.has(&review).then_some(review)
}

fn add_guidance(
    input: &Input,
    graph: &mut Graph,
    labels: &Labels<'_>,
    lead: Option<&str>,
    proof: Option<f64>,
    assignments: &[&Event],
) {
    let reviews: Vec<_> = input
        .events
        .iter()
        .filter(|event| event.kind == "review_assigned" && event.worker().is_some())
        .collect();
    for guidance in &input.guidance {
        let delivered = guidance.status == "delivered";
        let recipients = if delivered {
            guidance.delivered_to.as_deref().unwrap_or_default()
        } else {
            &[]
        };
        let explicit = (guidance.recipient.kind == "task")
            .then(|| guidance.recipient.id.as_deref())
            .flatten();
        let worker = (guidance.recipient.kind == "worker")
            .then(|| guidance.recipient.id.as_deref())
            .flatten();
        let id = format!("guidance:{}", guidance.id);
        let mut node = labels.node(&id, "guidance", "你的指导");
        node.status = if guidance.status == "failed" {
            "failed"
        } else if delivered {
            "human"
        } else {
            "pending"
        };
        node.task_id = if guidance.recipient.kind == "task" {
            explicit.map(str::to_owned)
        } else {
            guidance.task_ref.as_ref().map(|task| task.id.clone())
        };
        node.worker_id = recipients
            .first()
            .cloned()
            .or_else(|| worker.map(str::to_owned));
        node.step_indexes = matching_indexes(
            &input.steps,
            |step| matches!(step, StepKind::Guidance { guidance_id } if guidance_id == &guidance.id),
        );
        node.at = Some(time(guidance.created_at));
        node.detail = Some(labels.text(match guidance.status.as_str() {
            "delivered" => "已送达",
            "queued" => "排队中",
            "deferred" => "暂缓",
            _ => "失败",
        }));
        node.guidance_text = Some(guidance.text.clone());
        graph.add(node);
        let moment = time(guidance.updated_at);
        if let Some(explicit) = explicit.filter(|id| !id.is_empty()) {
            graph.connect(&id, &task_key(explicit), "guidance", delivered);
        } else if !recipients.is_empty() {
            for worker in recipients {
                if let Some(target) =
                    worker_target(graph, assignments, &reviews, lead, proof, worker, moment)
                {
                    graph.connect(&id, &target, "guidance", true);
                }
            }
        } else {
            let target = if let Some(worker) = worker.or(lead).filter(|id| !id.is_empty()) {
                worker_target(graph, assignments, &reviews, lead, proof, worker, moment)
            } else {
                Some(if graph.has("plan") {
                    "plan".into()
                } else {
                    "proof".into()
                })
            };
            if let Some(target) = target {
                graph.connect(&id, &target, "guidance", false);
            }
        }
    }
}

fn build(input: &Input, labels: &Labels<'_>) -> Roadmap {
    let mut plans: Vec<_> = input.plans.iter().collect();
    plans.sort_by(|a, b| a.observation.total_cmp(&b.observation));
    let mut graph = Graph::default();
    let problem = matching_indexes(&input.steps, |step| matches!(step, StepKind::Problem));
    let mut node = labels.node("problem", "problem", "原题");
    node.status = "muted";
    node.at = problem.first().and_then(|&index| input.steps[index].at);
    node.step_indexes = problem;
    graph.add(node);

    let lead = input
        .workers
        .iter()
        .find(|worker| worker.role == "lead")
        .map(|worker| worker.id.as_str());
    let plan_steps = matching_indexes(&input.steps, |step| {
        matches!(
            step,
            StepKind::Plan { .. } | StepKind::Approval { .. } | StepKind::Edit { .. }
        )
    });
    if !plans.is_empty() || !plan_steps.is_empty() {
        let approval = input.steps.iter().rev().find_map(|step| match &step.kind {
            StepKind::Approval { event_type } => Some(event_type.as_str()),
            _ => None,
        });
        let mut node = labels.node("plan", "plan", "研究计划");
        node.status = if approval.is_some_and(|kind| kind != "plan_approved") {
            "human"
        } else {
            "muted"
        };
        node.worker_id = lead.map(str::to_owned);
        node.at = if let Some(&index) = plan_steps.first() {
            input.steps[index].at
        } else {
            plans.first().and_then(|plan| plan.at)
        };
        node.step_indexes = plan_steps;
        node.detail = approval.map(|kind| {
            labels.text(match kind {
                "plan_approved" => "你批准了研究计划，Agent 开始工作",
                "plan_approval_requested" => "研究计划等你批准",
                _ => "运行结束时研究计划仍未批准",
            })
        });
        graph.add(node);
    }

    let mut tasks = Tasks::new(&plans, input);
    for id in &tasks.order {
        tasks.node(&mut graph, labels, id);
    }
    for detail in &input.task_details {
        tasks.node(&mut graph, labels, &detail.id);
    }
    apply_work(input, &mut graph, &mut tasks, labels);
    let integrated = integrated_tasks(&mut graph, &tasks, labels);
    let proof = results(input, &mut graph, labels, lead, !tasks.order.is_empty());
    let assignments: Vec<_> = input
        .events
        .iter()
        .filter(|event| {
            event.kind == "task_assigned" && event.task().is_some() && event.worker().is_some()
        })
        .collect();
    recorded_edges(&mut graph, &tasks, &integrated, &assignments);
    add_guidance(input, &mut graph, labels, lead, proof, &assignments);
    for node in &mut graph.nodes {
        if node.kind == "task" {
            if let Some(title) = Labels::call(labels.localize, &node.title) {
                node.title = title;
            }
        }
        node.step_indexes.sort_unstable();
    }
    Roadmap {
        nodes: graph.nodes,
        edges: graph.edges,
        partial: input.partial || plans.iter().any(|plan| plan.omitted > 0),
    }
}

#[wasm_bindgen]
pub fn build_workbench_research_roadmap(
    input: &str,
    translate: &Function,
    localize: &Function,
    original_type: &Function,
) -> Result<String, JsValue> {
    let from_error = |error: serde_json::Error| JsValue::from_str(&error.to_string());
    let input = serde_json::from_str(input).map_err(from_error)?;
    let labels = Labels {
        translate,
        localize,
        original_type,
    };
    serde_json::to_string(&build(&input, &labels)).map_err(from_error)
}
