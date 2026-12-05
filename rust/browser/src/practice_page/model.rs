use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(super) const STORAGE_KEY: &str = "theorem-os.research-practice.v1";
pub(super) const NOTE_LIMIT: usize = 600;
const GUIDANCE_LIMIT: usize = 40;
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Route {
    #[default]
    Direct,
    Split,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Instruction {
    #[default]
    UseLemma,
    DropGoal,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Plan {
    pub route: Route,
    pub note: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Guidance {
    pub id: u64,
    pub revision: u64,
    pub instruction: Instruction,
    pub note: String,
    pub at: String,
    pub accepted: bool,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Receipt {
    pub revision: u64,
    pub at: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct State {
    schema: u8,
    pub plan: Plan,
    pub revision: u64,
    approved_revision: Option<u64>,
    pub guidance: Vec<Guidance>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_receipt: Option<Receipt>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            schema: 1,
            plan: Plan::default(),
            revision: 1,
            approved_revision: None,
            guidance: Vec::new(),
            saved_receipt: None,
        }
    }
}

pub(super) fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| {
        matches!(c, '\u{0009}'..='\u{000d}' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
    })
}

fn note(text: &str) -> String {
    let mut left = NOTE_LIMIT;
    trim(text)
        .chars()
        .take_while(|ch| match left.checked_sub(ch.len_utf16()) {
            Some(remaining) => {
                left = remaining;
                true
            }
            None => false,
        })
        .collect()
}

impl State {
    pub fn restore(raw: Option<&str>) -> Self {
        raw.and_then(|value| serde_json::from_str::<Self>(value).ok())
            .filter(Self::valid)
            .unwrap_or_default()
    }

    fn valid(&self) -> bool {
        self.schema == 1
            && (1..=MAX_SAFE_INTEGER).contains(&self.revision)
            && self
                .approved_revision
                .is_none_or(|rev| rev == self.revision)
            && self.plan.note.encode_utf16().count() <= NOTE_LIMIT
            && self.guidance.len() <= GUIDANCE_LIMIT
            && self.guidance.iter().all(|item| {
                item.id <= MAX_SAFE_INTEGER
                    && item.revision <= self.revision
                    && item.note.encode_utf16().count() <= NOTE_LIMIT
                    && item.accepted == (item.instruction == Instruction::UseLemma)
            })
            && self
                .saved_receipt
                .as_ref()
                .is_none_or(|receipt| receipt.revision == self.revision && self.repaired())
    }

    pub fn approved(&self) -> bool {
        self.approved_revision == Some(self.revision)
    }

    pub fn repaired(&self) -> bool {
        self.approved() && self.current_guidance().any(|item| item.accepted)
    }

    pub fn current_guidance(&self) -> impl Iterator<Item = &Guidance> {
        self.guidance
            .iter()
            .filter(|item| item.revision == self.revision)
    }

    pub fn is_dirty(&self, draft: &Plan) -> bool {
        self.plan.route != draft.route || trim(&draft.note) != self.plan.note
    }

    pub fn revise(&mut self, draft: &Plan) {
        let plan = Plan {
            route: draft.route,
            note: note(&draft.note),
        };
        if self.plan != plan {
            self.plan = plan;
            self.revision += 1;
            self.approved_revision = None;
            self.saved_receipt = None;
        }
    }

    pub fn approve(&mut self) {
        self.approved_revision = Some(self.revision);
    }

    pub fn guide(&mut self, instruction: Instruction, body: &str, at: String) -> bool {
        if !self.approved() || self.repaired() {
            return false;
        }
        let id = self.guidance.last().map_or(1, |item| item.id + 1);
        if self.guidance.len() == GUIDANCE_LIMIT {
            self.guidance.remove(0);
        }
        self.guidance.push(Guidance {
            id,
            revision: self.revision,
            instruction,
            note: note(body),
            at,
            accepted: instruction == Instruction::UseLemma,
        });
        self.saved_receipt = None;
        true
    }

    pub fn save_receipt(&mut self, at: String) {
        if self.repaired() {
            self.saved_receipt = Some(Receipt {
                revision: self.revision,
                at,
            });
        }
    }
}

pub(super) struct Recording {
    pub evidence: Value,
    pub failed: String,
    pub accepted: String,
}

impl Recording {
    pub fn load() -> Result<Self, serde_json::Error> {
        #[derive(Deserialize)]
        struct Tutorial {
            replay: Replay,
        }

        #[derive(Deserialize)]
        struct Replay {
            candidates: [String; 2],
        }

        let tutorial: Tutorial =
            serde_json::from_str(include_str!("../../../cli/src/startup/tutorial.json"))?;
        let [failed, accepted] = tutorial.replay.candidates;
        Ok(Self {
            evidence: serde_json::from_str(include_str!("../../../../docs/assets/replay.json"))?,
            failed,
            accepted,
        })
    }

    pub fn count(&self) -> usize {
        self.evidence["targets"].as_array().map_or(0, Vec::len)
    }

    pub fn export(&self, state: &State) -> String {
        serde_json::to_string_pretty(&json!({
            "schema": "theoremos.research-practice.v1",
            "mode": "recorded-practice",
            "modelInvoked": false,
            "leanInvoked": false,
            "exercise": state,
            "originalRecording": { "evidence": self.evidence, "proof": self.accepted },
            "note": "Exercise choices are local practice. The Lean receipts belong to the original recording and do not certify exercise inputs."
        }))
        .expect("practice state contains JSON data")
    }
}
