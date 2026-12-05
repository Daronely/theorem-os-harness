use js_sys::Date;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cmp::Ordering, collections::HashMap};
use wasm_bindgen::prelude::*;

const MATCH_BEFORE: f64 = 5_000.0;
const MATCH_AFTER: f64 = 2_000.0;
const EDIT_RECHECK_WINDOW: f64 = 60_000.0;
const EDIT_PLAN_WINDOW: f64 = 5_000.0;
const HOST_PROOF_NOTE: &str =
    "Fixed declaration checked; unresolved lemma assumptions remain obligations.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    data: Data,
    status: String,
    created_at: Value,
    finished_at: Option<Value>,
    live: Option<Vec<Value>>,
}

#[derive(Deserialize)]
struct Data {
    events: Vec<Value>,
    versions: Vec<Value>,
    plans: Vec<Value>,
    deliveries: Vec<Value>,
    guidance: Vec<Value>,
    edits: Vec<Value>,
    context: Context,
}

#[derive(Deserialize)]
struct Context {
    workers: Vec<Value>,
    targets: Vec<String>,
}

#[derive(Serialize)]
struct Step<'a> {
    at: f64,
    #[serde(flatten)]
    kind: StepKind<'a>,
}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum StepKind<'a> {
    Problem {
        targets: &'a [String],
    },
    Plan {
        plan: &'a Value,
        first: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        worker_id: Option<&'a str>,
    },
    Attempt {
        task_id: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        worker_id: Option<&'a str>,
        number: usize,
        outcome: &'static str,
        #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
        reference: Option<Receipt<'a>>,
        reused: bool,
        integrated: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        previous: Option<Receipt<'a>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<&'a str>,
    },
    Proof {
        assembled: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        worker_id: Option<&'a str>,
        number: usize,
        outcome: &'static str,
        #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
        reference: Option<Receipt<'a>>,
    },
    Recheck {
        results: Vec<Recheck<'a>>,
    },
    Edit {
        edit: &'a Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        plan: Option<&'a Value>,
        results: Vec<Recheck<'a>>,
    },
    Guidance {
        guidance: &'a Value,
    },
    Approval {
        event: &'a Value,
    },
    Delivery {
        delivery: &'a Value,
    },
    Evaluation {
        outcome: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        status: Option<&'a Value>,
    },
    Notice {
        event: &'a Value,
        count: usize,
    },
    Stop {
        event: &'a Value,
    },
    End {
        status: &'a str,
    },
    Live {
        workers: Vec<&'a Value>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Recheck<'a> {
    task_id: &'a str,
    passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    conditional: Option<bool>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    reference: Option<Receipt<'a>>,
}

#[derive(Clone, Copy, Serialize)]
struct Receipt<'a> {
    version: &'a Value,
    check: &'a Value,
}

impl Receipt<'_> {
    fn matches_commit(&self, commit: Option<&Value>) -> bool {
        commit.is_none_or(|commit| self.version.get("commit") == Some(commit))
    }

    fn task_check(&self, task: &str, details: &Value, passed: Option<bool>) -> bool {
        self.version["taskId"] == task
            && self.matches_commit(details.get("commit"))
            && details
                .get("taskDigest")
                .is_none_or(|digest| self.check.get("taskVersion") == Some(digest))
            && self.check.get("originalProblemPassed").is_none()
            && passed.is_none_or(|passed| self.check["passed"] == passed)
    }

    fn passed(&self) -> Option<bool> {
        self.check["passed"].as_bool()
    }
}

struct Slot<'a> {
    at: f64,
    receipt: Receipt<'a>,
    used: bool,
}

struct Timeline<'a> {
    steps: Vec<Step<'a>>,
    slots: Vec<Slot<'a>>,
    targets: &'a [String],
    deliveries: HashMap<(&'a str, &'a str), Vec<&'a Value>>,
    lead: Option<&'a str>,
    owners: HashMap<&'a str, &'a str>,
    last_attempt: HashMap<&'a str, usize>,
    assembly: Option<Option<&'a str>>,
    last_proof: Option<usize>,
    evaluation: Option<usize>,
    edit: Option<usize>,
    edit_steps: HashMap<&'a str, usize>,
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| !value.is_empty())
}

fn time(value: &Value) -> f64 {
    value
        .as_f64()
        .or_else(|| value.as_str().map(Date::parse))
        .unwrap_or(f64::NAN)
}

fn edit_time(value: &Value) -> Option<f64> {
    value["appliedAt"]
        .as_f64()
        .or_else(|| value["receivedAt"].as_f64())
}

fn plan_event(event: &Value) -> bool {
    matches!(
        text(&event["type"]),
        "plan_updated" | "plan_published" | "initial_plan_published" | "initial_plan_fallback"
    )
}

fn chronology(at: f64, other: f64) -> Ordering {
    at.partial_cmp(&other).unwrap_or(Ordering::Equal)
}

fn outcome(passed: bool, conditional: bool) -> &'static str {
    match (passed, conditional) {
        (true, true) => "conditional",
        (true, false) => "passed",
        (false, _) => "failed",
    }
}

pub(crate) fn index_proof_deliveries(deliveries: &[Value]) -> HashMap<(&str, &str), Vec<&Value>> {
    let mut index: HashMap<_, Vec<_>> = HashMap::new();
    for delivery in deliveries {
        if delivery["kind"] == "proof"
            && let (Some(task), Some(commit)) =
                (nonempty(&delivery["taskId"]), nonempty(&delivery["commit"]))
        {
            index.entry((task, commit)).or_default().push(delivery);
        }
    }
    index
}

/// Match an already selected task and commit to the submission identified by its check receipts.
pub(crate) fn matching_proof_delivery<'a>(
    candidates: &[&'a Value],
    check: Option<&Value>,
) -> Option<&'a Value> {
    let receipts = check.map_or(&[][..], |check| list(&check["receiptIds"]));
    let results: fn(&Value) -> &[Value] =
        |candidate| list(&candidate["evidence"]["verification"]["results"]);
    let mut matches = candidates.iter().copied().filter(|candidate| {
        results(candidate).iter().any(|result| {
            result
                .get("receiptId")
                .is_some_and(|id| receipts.contains(id))
        })
    });
    match matches.next() {
        Some(delivery) if matches.next().is_none() => Some(delivery),
        None if candidates.len() == 1
            && (receipts.is_empty() || results(candidates[0]).is_empty()) =>
        {
            // Historical deliveries without receipt links can identify a unique commit.
            Some(candidates[0])
        }
        _ => None,
    }
}

impl<'a> Timeline<'a> {
    fn new(data: &'a Data) -> Self {
        let mut slots = Vec::new();
        for version in &data.versions {
            for check in list(&version["checks"]) {
                slots.push(Slot {
                    at: time(&check["at"]),
                    receipt: Receipt { version, check },
                    used: false,
                });
            }
        }
        slots.sort_by(|left, right| chronology(left.at, right.at));
        Self {
            steps: Vec::new(),
            slots,
            targets: &data.context.targets,
            deliveries: index_proof_deliveries(&data.deliveries),
            lead: data
                .context
                .workers
                .iter()
                .find(|worker| worker["role"] == "lead")
                .and_then(|worker| worker["id"].as_str()),
            owners: HashMap::new(),
            last_attempt: HashMap::new(),
            assembly: None,
            last_proof: None,
            evaluation: None,
            edit: None,
            edit_steps: HashMap::new(),
        }
    }

    fn add(&mut self, at: f64, kind: StepKind<'a>) -> usize {
        let index = self.steps.len();
        self.steps.push(Step { at, kind });
        index
    }

    fn first_check_at(&self, at: f64) -> usize {
        self.slots.partition_point(|slot| slot.at < at)
    }

    /// Each new event consumes the closest matching check before it, or the first just after it.
    fn claim(&mut self, at: f64, accept: impl Fn(Receipt<'a>) -> bool) -> Option<Receipt<'a>> {
        let mut before = None;
        let mut after = None;
        for (index, slot) in self
            .slots
            .iter()
            .enumerate()
            .skip(self.first_check_at(at - MATCH_BEFORE))
            .take_while(|(_, slot)| slot.at <= at + MATCH_AFTER)
        {
            if !slot.used && accept(slot.receipt) {
                if slot.at <= at {
                    before = Some(index);
                } else {
                    after = Some(index);
                    break;
                }
            }
        }
        let found = &mut self.slots[before.or(after)?];
        found.used = true;
        Some(found.receipt)
    }

    fn latest_check(&self, at: f64, accept: impl Fn(Receipt<'a>) -> bool) -> Option<Receipt<'a>> {
        self.slots[..self.first_check_at(at + 1.0)]
            .iter()
            .rev()
            .find(|slot| accept(slot.receipt))
            .map(|slot| slot.receipt)
    }

    fn claim_assembly(
        &mut self,
        at: f64,
        passed: bool,
        commit: Option<&Value>,
    ) -> Option<Receipt<'a>> {
        let batch = |receipt: Receipt<'a>| {
            receipt.matches_commit(commit) && receipt.check["originalProblemPassed"] == passed
        };
        let targets = self.targets;
        let found = self
            .claim(at, |receipt| {
                batch(receipt) && receipt.passed() == Some(passed)
            })
            .or_else(|| self.claim(at, batch))
            .or_else(|| {
                self.claim(at, |receipt| {
                    receipt.matches_commit(commit)
                        && receipt.check.get("originalProblemPassed").is_none()
                        && receipt.passed() == Some(passed)
                        && targets.iter().all(|name| {
                            list(&receipt.check["theorems"])
                                .iter()
                                .any(|theorem| theorem == name.as_str())
                        })
                })
            })?;
        // Older observations can repeat the same batch receipt under each target.
        if found.check.get("originalProblemPassed").is_none() {
            let time = time(&found.check["at"]);
            let start = self.first_check_at(time);
            for slot in self.slots[start..]
                .iter_mut()
                .take_while(|slot| slot.at == time)
            {
                if slot.receipt.check.get("originalProblemPassed").is_none()
                    && slot.receipt.version["commit"] == found.version["commit"]
                {
                    slot.used = true;
                }
            }
        }
        Some(found)
    }

    fn note(&self, task: &str, receipt: Option<Receipt<'a>>) -> Option<&'a str> {
        let receipt = receipt?;
        let commit = receipt.version["commit"].as_str()?;
        let candidates = self.deliveries.get(&(task, commit))?;
        let delivery = matching_proof_delivery(candidates, Some(receipt.check))?;
        nonempty(&delivery["summary"]).filter(|summary| *summary != HOST_PROOF_NOTE)
    }

    fn attempt(&mut self, at: f64, event: &'a Value) {
        let details = &event["details"];
        let Some(task) = nonempty(&details["taskId"]) else {
            return;
        };
        let reused = event["type"] != "task_checked";
        let mut passed = details["passed"].as_bool();
        let reference = if reused {
            if event["type"] == "task_failure_check_reused" {
                passed = passed.or(Some(false));
            }
            // Reuse references the earlier receipt without taking it from the original check.
            let previous =
                self.latest_check(at, |receipt| receipt.task_check(task, details, passed));
            passed = passed.or_else(|| previous.and_then(|receipt| receipt.passed()));
            previous
        } else {
            self.claim(at, |receipt| receipt.task_check(task, details, passed))
        };
        let Some(passed) = passed else {
            return;
        };
        let outcome = outcome(passed, details["conditional"] == true);
        if reused
            && self.last_attempt.get(task).copied() == self.steps.len().checked_sub(1)
            && let Some(Step {
                kind:
                    StepKind::Attempt {
                        reference: previous,
                        outcome: previous_outcome,
                        ..
                    },
                ..
            }) = self.steps.last()
            && *previous_outcome == outcome
            && match (previous, reference) {
                (Some(previous), Some(current)) => std::ptr::eq(previous.version, current.version),
                (None, None) => true,
                _ => false,
            }
        {
            return;
        }

        let index = self.add(
            at,
            StepKind::Attempt {
                task_id: task,
                worker_id: details["workerId"]
                    .as_str()
                    .or_else(|| self.owners.get(task).copied()),
                number: 0,
                outcome,
                reference,
                reused,
                integrated: false,
                previous: None,
                note: self.note(task, reference),
            },
        );
        self.last_attempt.insert(task, index);
    }

    fn integrated(&mut self, at: f64, details: &'a Value) {
        let Some(task) = nonempty(&details["taskId"]) else {
            return;
        };
        // Integration consumes its check on the main line without adding another attempt.
        self.claim(at, |receipt| receipt.task_check(task, details, Some(true)));
        if let Some(index) = self.last_attempt.get(task)
            && let StepKind::Attempt { integrated, .. } = &mut self.steps[*index].kind
        {
            *integrated = true;
        }
    }

    fn recheck(&mut self, at: f64, event: &'a Value) {
        let details = &event["details"];
        let Some(task) = nonempty(&details["taskId"]) else {
            return;
        };
        let passed = details["passed"].as_bool();
        let reference = self.claim(at, |receipt| receipt.task_check(task, details, passed));
        let result = Recheck {
            task_id: task,
            passed: passed
                .or_else(|| reference.and_then(|receipt| receipt.passed()))
                .unwrap_or(false),
            conditional: (event["type"] == "task_conditional_recheck_finished").then_some(true),
            reference,
        };
        let linked_edit = self.edit.filter(|&index| {
            let step = &self.steps[index];
            if let StepKind::Edit { edit, .. } = &step.kind {
                at - edit_time(edit).unwrap_or(step.at) <= EDIT_RECHECK_WINDOW
                    && list(&edit["affectedTasks"]).iter().any(|item| item == task)
            } else {
                false
            }
        });
        let index = if let Some(index) = linked_edit {
            index
        } else if matches!(
            self.steps.last().map(|step| &step.kind),
            Some(StepKind::Recheck { .. })
        ) {
            self.steps.len() - 1
        } else {
            self.add(
                at,
                StepKind::Recheck {
                    results: Vec::new(),
                },
            )
        };
        let (StepKind::Edit { results, .. } | StepKind::Recheck { results }) =
            &mut self.steps[index].kind
        else {
            unreachable!("recheck is attached to an edit or standalone recheck");
        };
        if let Some(existing) = results.iter_mut().find(|item| item.task_id == task) {
            *existing = result;
        } else {
            results.push(result);
        }
    }

    fn proof(&mut self, at: f64, details: &'a Value) {
        let passed = details["passed"] == true;
        let outcome = outcome(passed, false);
        let assembly = self.assembly.take();
        if details["reused"] == true
            && self.last_proof.is_none_or(|index| {
                matches!(
                    &self.steps[index].kind,
                    StepKind::Proof { outcome: previous, .. } if *previous == outcome
                )
            })
        {
            return;
        }
        let reference = self.claim_assembly(at, passed, details.get("commit"));
        self.last_proof = Some(self.add(
            at,
            StepKind::Proof {
                assembled: assembly.is_some(),
                worker_id: details["workerId"].as_str().or(assembly.flatten()),
                number: 0,
                outcome,
                reference,
            },
        ));
    }

    fn evaluate(&mut self, at: f64, event: &'a Value) {
        if event["type"] == "evaluation_started" {
            self.evaluation = Some(self.add(
                at,
                StepKind::Evaluation {
                    outcome: "running",
                    status: None,
                },
            ));
            return;
        }
        let status = event["details"].get("status");
        let outcome = outcome(status.is_some_and(|status| status == "passed"), false);
        if let Some(index) = self.evaluation
            && matches!(
                self.steps[index].kind,
                StepKind::Evaluation {
                    outcome: "running",
                    ..
                }
            )
        {
            self.steps[index].kind = StepKind::Evaluation { outcome, status };
        } else {
            self.evaluation = Some(self.add(at, StepKind::Evaluation { outcome, status }));
        }
    }

    fn notice(&mut self, at: f64, event: &'a Value) {
        if let Some(Step {
            kind:
                StepKind::Notice {
                    event: previous,
                    count,
                },
            ..
        }) = self.steps.last_mut()
            && previous["type"] == event["type"]
            && previous["details"].get("taskId") == event["details"].get("taskId")
        {
            *count += 1;
        } else {
            self.add(at, StepKind::Notice { event, count: 1 });
        }
    }

    fn event(&mut self, at: f64, event: &'a Value) {
        let details = &event["details"];
        match text(&event["type"]) {
            "task_assigned" => {
                if let (Some(task), Some(worker)) =
                    (nonempty(&details["taskId"]), nonempty(&details["workerId"]))
                {
                    self.owners.insert(task, worker);
                }
            }
            "task_checked" | "task_check_reused" | "task_failure_check_reused" => {
                self.attempt(at, event)
            }
            "task_integrated" => self.integrated(at, details),
            "task_recheck_finished" | "task_conditional_recheck_finished" => {
                self.recheck(at, event)
            }
            "assembly_started" => self.assembly = Some(details["workerId"].as_str()),
            "proof_checked" => self.proof(at, details),
            "evaluation_started" | "evaluation_finished" => self.evaluate(at, event),
            "ready" | "solve_started" | "review_assigned" | "review_completed" => {}
            _ if plan_event(event) => {}
            "error" | "cancelled" | "interrupted" | "preparation_failed" => {
                self.add(at, StepKind::Stop { event });
            }
            "plan_approval_requested" | "plan_approved" | "plan_approval_unanswered" => {
                self.add(at, StepKind::Approval { event });
            }
            _ => self.notice(at, event),
        }
    }
}

enum Record<'a> {
    Event(&'a Value),
    Edit(&'a Value),
    Plan {
        plan: &'a Value,
        anchor: Option<&'a Value>,
        first: bool,
        folded: Option<&'a Value>,
    },
    Guidance(&'a Value),
    Delivery(&'a Value),
}

struct TimedRecord<'a> {
    at: f64,
    record: Record<'a>,
}

impl TimedRecord<'_> {
    fn order(&self) -> u8 {
        match self.record {
            Record::Event(_) => 0,
            Record::Edit(_) => 1,
            Record::Plan { .. } => 2,
            Record::Guidance(_) | Record::Delivery(_) => 3,
        }
    }

    fn sequence(&self) -> f64 {
        let event = match self.record {
            Record::Event(event)
            | Record::Plan {
                anchor: Some(event),
                ..
            } => event,
            _ => return 0.0,
        };
        event["sequence"].as_f64().unwrap_or_default()
    }
}

fn timed_records(data: &Data) -> Vec<TimedRecord<'_>> {
    let events: Vec<_> = data
        .events
        .iter()
        .map(|event| (time(&event["at"]), event))
        .collect();
    let anchors = events
        .iter()
        .copied()
        .filter(|(_, event)| plan_event(event));
    let edits: Vec<_> = data
        .edits
        .iter()
        .filter_map(|edit| edit_time(edit).map(|at| (at, edit)))
        .collect();
    let mut records: Vec<_> = events
        .iter()
        .map(|&(at, event)| TimedRecord {
            at,
            record: Record::Event(event),
        })
        .chain(edits.iter().map(|&(at, edit)| TimedRecord {
            at,
            record: Record::Edit(edit),
        }))
        .collect();
    let mut plans: Vec<_> = data.plans.iter().collect();
    plans.sort_by_key(|plan| plan["observation"].as_u64().unwrap_or_default());
    for (position, plan) in plans.into_iter().enumerate() {
        let observed_at = time(&plan["at"]);
        let previous_at = plan["previousAt"].as_f64().unwrap_or(f64::NEG_INFINITY);
        let anchor = anchors
            .clone()
            .find(|&(at, _)| at > previous_at && at <= observed_at);
        let at = anchor.map_or(observed_at, |(at, _)| at);
        let first = position == 0;
        let folded = if first {
            None
        } else {
            edits
                .iter()
                .find(|&&(edit_at, _)| (-1_000.0..=EDIT_PLAN_WINDOW).contains(&(at - edit_at)))
                .map(|&(_, edit)| edit)
        };
        records.push(TimedRecord {
            at,
            record: Record::Plan {
                plan,
                anchor: anchor.map(|(_, event)| event),
                first,
                folded,
            },
        });
    }
    for guidance in &data.guidance {
        let at = time(&guidance["createdAt"]);
        if at.is_finite() {
            records.push(TimedRecord {
                at,
                record: Record::Guidance(guidance),
            });
        }
    }
    for delivery in &data.deliveries {
        if delivery["kind"] != "proof" {
            records.push(TimedRecord {
                at: time(&delivery["createdAt"]),
                record: Record::Delivery(delivery),
            });
        }
    }
    records.sort_by(|left, right| {
        chronology(left.at, right.at)
            .then_with(|| left.order().cmp(&right.order()))
            .then_with(|| chronology(left.sequence(), right.sequence()))
    });
    records
}

impl<'a> Timeline<'a> {
    fn record(&mut self, entry: TimedRecord<'a>) {
        let at = entry.at;
        match entry.record {
            Record::Event(event) => self.event(at, event),
            Record::Edit(edit) => {
                let index = self.add(
                    at,
                    StepKind::Edit {
                        edit,
                        plan: None,
                        results: Vec::new(),
                    },
                );
                self.edit = Some(index);
                self.edit_steps.insert(text(&edit["id"]), index);
            }
            Record::Plan {
                plan,
                anchor,
                first,
                folded,
            } => {
                if let Some(index) = folded.and_then(|edit| self.edit_steps.get(text(&edit["id"])))
                    && let StepKind::Edit { plan: existing, .. } = &mut self.steps[*index].kind
                {
                    *existing = Some(plan);
                    return;
                }
                let worker_id = anchor
                    .and_then(|event| event["details"]["workerId"].as_str())
                    .or_else(|| {
                        if anchor.is_some_and(|event| event["type"] == "initial_plan_fallback") {
                            None
                        } else {
                            self.lead
                        }
                    });
                self.add(
                    at,
                    StepKind::Plan {
                        plan,
                        first,
                        worker_id,
                    },
                );
            }
            Record::Guidance(guidance) => {
                self.add(at, StepKind::Guidance { guidance });
            }
            Record::Delivery(delivery) => {
                self.add(at, StepKind::Delivery { delivery });
            }
        }
    }

    fn unclaimed(&mut self) {
        // Unconsumed task checks survive when their events are missing from older trajectory pages.
        for slot in &self.slots {
            let receipt = slot.receipt;
            if slot.used || receipt.check.get("originalProblemPassed").is_some() {
                continue;
            }
            let task = text(&receipt.version["taskId"]);
            self.steps.push(Step {
                at: slot.at,
                kind: StepKind::Attempt {
                    task_id: task,
                    worker_id: self.owners.get(task).copied(),
                    number: 0,
                    outcome: outcome(receipt.passed().unwrap_or(false), false),
                    reference: Some(receipt),
                    reused: false,
                    integrated: false,
                    previous: None,
                    note: self.note(task, Some(receipt)),
                },
            });
        }
    }

    fn finish(mut self, input: &'a Input) -> Vec<Step<'a>> {
        self.unclaimed();
        self.steps
            .sort_by(|left, right| chronology(left.at, right.at));
        let mut attempts = HashMap::new();
        let mut versions: HashMap<&str, Receipt<'a>> = HashMap::new();
        let mut proofs = 0;
        for step in &mut self.steps {
            match &mut step.kind {
                StepKind::Attempt {
                    task_id,
                    number,
                    reference,
                    previous,
                    ..
                } => {
                    let attempts = attempts.entry(*task_id).or_insert(0);
                    *attempts += 1;
                    *number = *attempts;
                    if let Some(receipt) = *reference
                        && let Some(older) = versions.insert(task_id, receipt)
                        && (older.version["commit"] != receipt.version["commit"]
                            || older.check.get("taskVersion") != receipt.check.get("taskVersion"))
                    {
                        *previous = Some(older);
                    }
                }
                StepKind::Proof {
                    assembled: false,
                    number,
                    ..
                } => {
                    proofs += 1;
                    *number = proofs;
                }
                _ => {}
            }
        }

        let opening = input
            .data
            .events
            .iter()
            .find(|event| matches!(text(&event["type"]), "ready" | "solve_started"));
        let created = time(&input.created_at);
        if opening.is_some() || !self.targets.is_empty() {
            self.steps.insert(
                0,
                Step {
                    at: opening.map_or(created, |event| time(&event["at"])),
                    kind: StepKind::Problem {
                        targets: self.targets,
                    },
                },
            );
        }
        let last = self.steps.last().map_or(created, |step| step.at);
        if matches!(input.status.as_str(), "completed" | "cancelled" | "error") {
            let stopped = self
                .steps
                .iter()
                .any(|step| matches!(step.kind, StepKind::Stop { .. }));
            let evaluated = self.steps.iter().any(|step| {
                matches!(&step.kind, StepKind::Evaluation { outcome, .. } if *outcome != "running")
            });
            if !stopped && !(input.status == "completed" && evaluated) {
                let at = input
                    .finished_at
                    .as_ref()
                    .filter(|value| !matches!(value, Value::String(value) if value.is_empty()))
                    .map_or(last, time);
                self.add(
                    at,
                    StepKind::End {
                        status: &input.status,
                    },
                );
            }
        } else if input.status == "running" {
            let workers: Vec<_> = input
                .live
                .iter()
                .flatten()
                .filter(|worker| {
                    matches!(
                        text(&worker["phase"]),
                        "running" | "checking" | "evaluating"
                    )
                })
                .collect();
            if !workers.is_empty() {
                self.add(last, StepKind::Live { workers });
            }
        }
        self.steps
    }
}

#[wasm_bindgen]
pub fn workbench_trajectory_build(input: &str) -> Result<String, JsValue> {
    let error = |cause: serde_json::Error| JsValue::from_str(&cause.to_string());
    let input: Input = serde_json::from_str(input).map_err(error)?;
    let mut timeline = Timeline::new(&input.data);
    for record in timed_records(&input.data) {
        timeline.record(record);
    }
    serde_json::to_string(&timeline.finish(&input)).map_err(error)
}
