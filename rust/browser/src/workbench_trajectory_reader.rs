use crate::workbench_trajectory_page::field;
use js_sys::{Array, Number};
use std::collections::{HashMap, HashSet};
use wasm_bindgen::{JsCast, prelude::*};

fn text(object: &JsValue, name: &str) -> Result<Option<String>, JsValue> {
    Ok(field(object, name)?.as_string())
}

fn elements(object: &JsValue, name: &str) -> Result<Array, JsValue> {
    let value = field(object, name)?;
    Ok(if value.is_undefined() {
        Array::new()
    } else {
        value.unchecked_into()
    })
}

fn unique(ids: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.into_iter()
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

fn plan_tasks(plan: &JsValue, ids: &mut Vec<String>) -> Result<(), JsValue> {
    if plan.is_undefined() {
        return Ok(());
    }
    for name in ["added", "changed", "removed"] {
        for task in elements(plan, name)?.iter() {
            let task = if name == "changed" {
                field(&task, "after")?
            } else {
                task
            };
            ids.extend(text(&task, "id")?);
        }
    }
    Ok(())
}

fn step_tasks(step: &JsValue, kind: &str) -> Result<Vec<String>, JsValue> {
    let mut ids = Vec::new();
    match kind {
        "attempt" => ids.extend(text(step, "taskId")?),
        "plan" => {
            plan_tasks(&field(step, "plan")?, &mut ids)?;
            ids = unique(ids);
        }
        "recheck" | "edit" => {
            if kind == "edit" {
                ids.extend(
                    elements(&field(step, "edit")?, "affectedTasks")?
                        .iter()
                        .filter_map(|id| id.as_string()),
                );
                plan_tasks(&field(step, "plan")?, &mut ids)?;
            }
            for result in elements(step, "results")?.iter() {
                ids.extend(text(&result, "taskId")?);
            }
            if kind == "edit" {
                ids = unique(ids);
            }
        }
        "notice" => {
            let details = field(&field(step, "event")?, "details")?;
            if !details.is_undefined() {
                ids.extend(text(&details, "taskId")?.filter(|id| !id.is_empty()));
            }
        }
        "guidance" => {
            let recipient = field(&field(step, "guidance")?, "recipient")?;
            if text(&recipient, "kind")?.as_deref() == Some("task") {
                ids.extend(text(&recipient, "id")?.filter(|id| !id.is_empty()));
            }
        }
        "delivery" => {
            ids.extend(text(&field(step, "delivery")?, "taskId")?.filter(|id| !id.is_empty()));
        }
        _ => {}
    }
    Ok(ids)
}

#[wasm_bindgen]
pub fn workbench_trajectory_step_tasks(step: &JsValue) -> Result<Array, JsValue> {
    let kind = text(step, "kind")?.unwrap_or_default();
    Ok(step_tasks(step, &kind)?
        .into_iter()
        .map(JsValue::from)
        .collect())
}

fn key_part(value: &JsValue) -> Result<String, JsValue> {
    let raw = if let Some(text) = value.as_string() {
        text
    } else if let Some(number) = value.as_f64() {
        String::from(Number::from(number).to_string_with_radix(10)?)
    } else {
        String::new()
    };
    Ok(raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect())
}

fn step_key(step: &JsValue, kind: &str) -> Result<String, JsValue> {
    let nested = |section, key| nested_field(step, section, key);
    let anchor = || -> Result<String, JsValue> {
        let reference = field(step, "ref")?;
        if !reference.is_null() && !reference.is_undefined() {
            let commit = nested_field(&reference, "version", "commit")?;
            if !commit.is_null() && !commit.is_undefined() {
                return key_part(&commit);
            }
        }
        key_part(&field(step, "at")?)
    };
    let flag =
        |name| -> Result<bool, JsValue> { Ok(field(step, name)?.as_bool().unwrap_or_default()) };
    let suffix = match kind {
        "attempt" => format!(
            "{}-{}-{}",
            key_part(&field(step, "taskId")?)?,
            anchor()?,
            if flag("reused")? { "r" } else { "c" }
        ),
        "proof" => format!(
            "{}-{}",
            anchor()?,
            if flag("assembled")? { "a" } else { "d" }
        ),
        "plan" => key_part(&nested("plan", "observation")?)?,
        "edit" | "guidance" | "delivery" => key_part(&nested(kind, "id")?)?,
        "notice" | "stop" | "approval" => key_part(&nested("event", "sequence")?)?,
        _ => key_part(&field(step, "at")?)?,
    };
    Ok(format!("{kind}-{suffix}"))
}

fn nested_field(object: &JsValue, section: &str, key: &str) -> Result<JsValue, JsValue> {
    field(&field(object, section)?, key)
}

struct Attempt {
    task: String,
    outcome: String,
    reused: bool,
    saved: bool,
}

struct ReadingStep {
    kind: String,
    at: f64,
    tasks: Vec<String>,
    attempt: Option<Attempt>,
}

impl ReadingStep {
    fn matches_task(&self, task: &str) -> bool {
        task.is_empty()
            || matches!(
                self.kind.as_str(),
                "problem" | "proof" | "evaluation" | "stop" | "end" | "live"
            )
            || self.tasks.iter().any(|id| id == task)
    }
}

/// Stable keys and filter data for one projection of the saved run.
#[wasm_bindgen]
pub struct TrajectoryReading {
    steps: Vec<ReadingStep>,
    keys: Vec<String>,
    tasks: Vec<String>,
    compact: Vec<u32>,
    last_proof: Option<u32>,
    submitted_proofs: u32,
}

#[wasm_bindgen]
impl TrajectoryReading {
    #[wasm_bindgen(constructor)]
    pub fn new(steps: &Array) -> Result<Self, JsValue> {
        let mut reading = Self {
            steps: Vec::with_capacity(steps.length() as usize),
            keys: Vec::with_capacity(steps.length() as usize),
            tasks: Vec::new(),
            compact: Vec::new(),
            last_proof: None,
            submitted_proofs: 0,
        };
        let mut keys = HashMap::new();
        let mut seen_tasks = HashSet::new();
        for (index, step) in (0..steps.length()).zip(steps.iter()) {
            let kind = text(&step, "kind")?.unwrap_or_default();
            let base = step_key(&step, &kind)?;
            let count = keys.entry(base.clone()).or_insert(0);
            reading.keys.push(if *count == 0 {
                base
            } else {
                format!("{base}-{count}")
            });
            *count += 1;

            let tasks = step_tasks(&step, &kind)?;
            for id in &tasks {
                if seen_tasks.insert(id.clone()) {
                    reading.tasks.push(id.clone());
                }
            }
            let attempt = if kind == "attempt" {
                let reference = field(&step, "ref")?;
                Some(Attempt {
                    task: text(&step, "taskId")?.unwrap_or_default(),
                    outcome: text(&step, "outcome")?.unwrap_or_default(),
                    reused: field(&step, "reused")?.as_bool().unwrap_or_default(),
                    saved: !reference.is_undefined()
                        && !reference.is_null()
                        && !nested_field(&reference, "version", "source")?.is_undefined(),
                })
            } else {
                None
            };
            if kind == "proof" {
                reading.last_proof = Some(index);
                if !field(&step, "assembled")?.as_bool().unwrap_or_default() {
                    reading.submitted_proofs += 1;
                }
            }
            reading.steps.push(ReadingStep {
                kind,
                at: field(&step, "at")?.as_f64().unwrap_or(f64::NAN),
                tasks,
                attempt,
            });
        }

        // The compact view drops repeated checks and superseded failures, even when filtered.
        let mut later = HashSet::new();
        for (index, step) in reading.steps.iter().enumerate().rev() {
            if step.kind == "notice" {
                continue;
            }
            if let Some(attempt) = &step.attempt {
                if attempt.reused || (attempt.outcome == "failed" && later.contains(&attempt.task))
                {
                    continue;
                }
                later.insert(attempt.task.clone());
            }
            reading.compact.push(index as u32);
        }
        reading.compact.reverse();
        Ok(reading)
    }

    pub fn keys(&self) -> Vec<String> {
        self.keys.clone()
    }

    pub fn tasks(&self) -> Vec<String> {
        self.tasks.clone()
    }

    pub fn readable_count(&self, simple: bool) -> usize {
        if simple {
            self.compact.len()
        } else {
            self.steps.len()
        }
    }

    #[wasm_bindgen(getter)]
    pub fn last_proof(&self) -> Option<u32> {
        self.last_proof
    }

    #[wasm_bindgen(getter)]
    pub fn submitted_proofs(&self) -> u32 {
        self.submitted_proofs
    }

    pub fn matches_task(&self, index: usize, task: &str) -> bool {
        self.steps
            .get(index)
            .is_some_and(|step| step.matches_task(task))
    }

    pub fn select(
        &self,
        simple: bool,
        task: &str,
        start: Option<f64>,
        end: Option<f64>,
    ) -> Vec<u32> {
        let accepts = |index: u32| {
            let step = &self.steps[index as usize];
            step.matches_task(task)
                && (step.kind == "live"
                    || start
                        .zip(end)
                        .is_none_or(|(start, end)| start <= step.at && step.at <= end))
        };
        if simple {
            self.compact
                .iter()
                .copied()
                .filter(|index| accepts(*index))
                .collect()
        } else {
            (0..self.steps.len() as u32)
                .filter(|index| accepts(*index))
                .collect()
        }
    }

    pub fn latest_attempt(&self, tasks: Vec<String>, outcome: &str, saved: bool) -> Option<u32> {
        let tasks: HashSet<_> = tasks.iter().collect();
        self.steps
            .iter()
            .rposition(|step| {
                step.attempt.as_ref().is_some_and(|attempt| {
                    !attempt.reused
                        && attempt.outcome == outcome
                        && (!saved || attempt.saved)
                        && tasks.contains(&attempt.task)
                })
            })
            .map(|index| index as u32)
    }
}

/// Keep retries at their last appearance and preserve the browser's original row objects.
#[wasm_bindgen]
pub fn workbench_trajectory_retry_runs(items: &Array) -> Result<Array, JsValue> {
    let mut open = HashMap::new();
    let mut runs: Vec<(u32, Array)> = Vec::new();
    let mut memberships = Vec::with_capacity(items.length() as usize);
    for (index, item) in (0..items.length()).zip(items.iter()) {
        let step = field(&item, "step")?;
        let kind = text(&step, "kind")?.unwrap_or_default();
        if kind == "attempt" {
            let id = text(&step, "taskId")?.unwrap_or_default();
            let run = *open.entry(id).or_insert_with(|| {
                runs.push((index, Array::new()));
                runs.len() - 1
            });
            runs[run].0 = index;
            runs[run].1.push(&item);
            memberships.push(Some(run));
        } else {
            if kind != "notice" {
                for id in step_tasks(&step, &kind)? {
                    open.remove(&id);
                }
            }
            memberships.push(None);
        }
    }
    let groups = Array::new();
    for (index, membership) in (0..items.length()).zip(memberships) {
        match membership {
            Some(run) if runs[run].0 == index => {
                groups.push(&runs[run].1);
            }
            Some(_) => {}
            None => {
                groups.push(&Array::of1(&items.get(index)));
            }
        }
    }
    Ok(groups)
}

#[wasm_bindgen]
pub fn workbench_trajectory_same_words(a: &str, b: &str) -> Option<String> {
    fn words(text: &str) -> impl Iterator<Item = &str> {
        text.split(|ch: char| ch == '\u{feff}' || (ch != '\u{85}' && ch.is_whitespace()))
            .filter(|word| !word.is_empty())
    }
    if words(a).eq(words(b)) {
        return Some("whole".into());
    }
    let a = words(a.strip_suffix('…')?).collect::<Vec<_>>().join(" ");
    let b = words(b.strip_suffix('…')?).collect::<Vec<_>>().join(" ");
    (a.starts_with(&b) || b.starts_with(&a)).then(|| "shown".into())
}
