use js_sys::{Array, Object, Reflect};
use wasm_bindgen::{JsCast, prelude::*};

fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn present(value: JsValue) -> Option<JsValue> {
    (!value.is_undefined() && !value.is_null()).then_some(value)
}

struct Attempt {
    solver_id: JsValue,
    round: JsValue,
    sequence: JsValue,
}

impl Attempt {
    fn from_record(record: &JsValue, round: JsValue) -> Self {
        Self {
            solver_id: field(record, "solverRunId"),
            round,
            sequence: field(record, "sequence"),
        }
    }

    fn follows(&self, previous: &Self) -> bool {
        self.sequence.ge(&previous.sequence)
            && if self.solver_id == previous.solver_id {
                self.round == previous.round
            } else {
                self.round.gt(&previous.round)
            }
    }
}

fn ended(run: &JsValue) -> bool {
    let status = field(run, "status");
    status != JsValue::from_str("queued") && status != JsValue::from_str("running")
}

fn last_event(run: &JsValue) -> JsValue {
    field(run, "events")
        .dyn_into::<Array>()
        .ok()
        .and_then(|events| events.iter().next_back())
        .and_then(|event| present(field(&event, "sequence")))
        .unwrap_or_else(|| JsValue::from_f64(0.0))
}

#[wasm_bindgen]
pub fn retain_latest_run(run: JsValue, previous: JsValue) -> Result<JsValue, JsValue> {
    if previous.is_falsy() || field(&previous, "id") != field(&run, "id") {
        return Ok(run);
    }

    let previous_attempt = field(&previous, "solverAttempt");
    let previous_observation = field(&previous, "observation");
    let before = present(previous_attempt.clone())
        .map(|attempt| Attempt::from_record(&attempt, field(&attempt, "round")))
        .or_else(|| {
            present(previous_observation.clone())
                .map(|observation| Attempt::from_record(&observation, JsValue::from_f64(0.0)))
        });
    let declared = field(&run, "solverAttempt");
    // A different solver requires a host-declared restart with a newer round and a continuous sequence.
    let accepted = declared.is_truthy()
        && before.as_ref().is_none_or(|before| {
            Attempt::from_record(&declared, field(&declared, "round")).follows(before)
        });
    let attempt = if accepted { declared } else { previous_attempt };
    let current_observation = field(&run, "observation");
    let solver_id = present(field(&attempt, "solverRunId"))
        .or_else(|| before.and_then(|attempt| present(attempt.solver_id)))
        .unwrap_or_else(|| field(&current_observation, "solverRunId"));
    let mut observation = if field(&current_observation, "solverRunId") == solver_id {
        current_observation
    } else {
        JsValue::UNDEFINED
    };
    if previous_observation.is_truthy()
        && field(&previous_observation, "solverRunId") == solver_id
        && (observation.is_falsy()
            || field(&previous_observation, "sequence").ge(&field(&observation, "sequence")))
    {
        observation = previous_observation;
    }

    let previous_time = field(&previous, "updatedAt");
    let incoming_time = field(&run, "updatedAt");
    // Several host events can share a millisecond. Terminal status wins over active status in that tie.
    let same_time_older = previous_time == incoming_time
        && if ended(&previous) != ended(&run) {
            ended(&previous)
        } else {
            last_event(&previous).gt(&last_event(&run))
        };
    let latest = if previous_time.gt(&incoming_time) || same_time_older {
        previous
    } else {
        run
    };
    let result = Object::from_entries(&Object::entries(latest.unchecked_ref()))?;
    Reflect::set(&result, &"solverAttempt".into(), &attempt)?;
    Reflect::set(&result, &"observation".into(), &observation)?;
    Ok(result.into())
}
