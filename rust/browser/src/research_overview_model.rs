use js_sys::{Array, JSON, JsString, Object, Reflect, encode_uri_component};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::UrlSearchParams;

fn field(item: &JsValue, key: &str) -> JsValue {
    if item.is_object() {
        Reflect::get(item, &key.into()).unwrap_or(JsValue::UNDEFINED)
    } else {
        JsValue::UNDEFINED
    }
}

fn string(item: &JsValue, key: &str) -> String {
    field(item, key).as_string().unwrap_or_default()
}

fn records(item: &JsValue, key: &str) -> impl Iterator<Item = JsValue> {
    field(item, key)
        .dyn_into::<Array>()
        .unwrap_or_default()
        .into_iter()
}

fn object(fields: &[(&str, JsValue)]) -> Result<Object, JsValue> {
    let result = Object::new();
    for (key, value) in fields {
        Reflect::set(&result, &(*key).into(), value)?;
    }
    Ok(result)
}

fn encode(value: &str) -> String {
    encode_uri_component(value).into()
}

#[wasm_bindgen]
pub fn research_overview_project_href(
    project_id: &str,
    run_id: Option<String>,
    version: Option<String>,
    feedback_id: Option<String>,
    task: &JsValue,
) -> Result<String, JsValue> {
    let parameters = UrlSearchParams::new()?;
    parameters.append("id", project_id);
    if let Some(run) = run_id.filter(|run| !run.is_empty()) {
        parameters.append("run", &run);
    }
    if let Some(version) = version.filter(|version| !version.is_empty()) {
        parameters.append("version", &version);
    }
    if task.is_truthy() {
        parameters.append("task", &string(task, "id"));
        parameters.append("taskVersion", &string(task, "version"));
    }
    let fragment = feedback_id
        .filter(|id| !id.is_empty())
        .map(|id| format!("#feedback-{}", encode(&id)))
        .unwrap_or_default();
    Ok(format!(
        "theorems.html?{}{fragment}",
        String::from(parameters.to_string())
    ))
}

/// Keep the exact source and frozen evidence identity so existing personal organization keys match.
#[wasm_bindgen]
pub fn research_statement_identity(run: &JsValue) -> Result<String, JsValue> {
    let formalization = field(run, "formalization");
    let identity = if formalization.is_truthy() {
        Array::of2(
            &field(&formalization, "id"),
            &field(&formalization, "evidenceSha256"),
        )
        .into()
    } else {
        field(run, "formalizationId")
    };
    let values = Array::of3(&field(run, "environment"), &field(run, "source"), &identity);
    JSON::stringify(&values).map(String::from)
}

pub(crate) fn accepted_run(run: &JsValue) -> bool {
    field(run, "status") == "completed"
        && field(&field(run, "result"), "status") == "evaluated_passed"
}

#[derive(Default)]
struct Dates {
    locales: Array,
    options: Object,
}

impl Dates {
    fn compare(&self, left: &str, right: &str) -> Ordering {
        JsString::from(left)
            .locale_compare(right, &self.locales, &self.options)
            .cmp(&0)
    }

    fn order(&self, records: &mut [JsValue], field: &str, newest: bool) {
        records.sort_by(|left, right| {
            let first = string(left, field);
            let second = string(right, field);
            if newest {
                self.compare(&second, &first)
            } else {
                self.compare(&first, &second)
            }
        });
    }
}

/// Keep each statement version's newest readable proof, even if a later version has no proof.
#[wasm_bindgen]
pub fn research_overview_verified_runs(card: &JsValue) -> Result<Array, JsValue> {
    let project = field(card, "project");
    let bindings: Vec<_> = records(&project, "runs").collect();
    let versions: Vec<_> = records(&project, "versions").collect();
    let mut newest: Vec<_> = records(card, "runs").filter(accepted_run).collect();
    Dates::default().order(&mut newest, "updatedAt", true);
    let mut seen = HashSet::new();
    let result = Array::new();
    for run in newest {
        let id = field(&run, "id");
        let version = bindings
            .iter()
            .find(|item| field(item, "runId") == id)
            .map(|item| string(item, "statementVersionId"))
            .unwrap_or_default();
        if !seen.insert(version.clone()) {
            continue;
        }
        let item = object(&[("run", run)])?;
        if let Some(index) = versions
            .iter()
            .position(|item| field(item, "id") == version)
        {
            Reflect::set(
                &item,
                &"version".into(),
                &JsValue::from_f64((index + 1) as f64),
            )?;
        }
        result.push(&item);
    }
    Ok(result)
}

struct Card {
    id: String,
    title: JsValue,
    updated_at: String,
    project: JsValue,
    runs: Vec<JsValue>,
    conversations: Vec<JsValue>,
    formalizations: Vec<JsValue>,
    actions: Vec<JsValue>,
}

impl Card {
    fn new(kind: &str, record: &JsValue, title: JsValue, project: JsValue) -> Self {
        Self {
            id: format!("{kind}:{}", string(record, "id")),
            title,
            updated_at: string(record, "updatedAt"),
            project,
            runs: Vec::new(),
            conversations: Vec::new(),
            formalizations: Vec::new(),
            actions: Vec::new(),
        }
    }

    fn touch(&mut self, record: &JsValue) {
        let updated_at = string(record, "updatedAt");
        if updated_at > self.updated_at {
            self.updated_at = updated_at;
        }
    }

    fn into_js(self) -> Result<JsValue, JsValue> {
        object(&[
            ("id", self.id.into()),
            ("title", self.title),
            ("updatedAt", self.updated_at.into()),
            ("project", self.project),
            ("runs", self.runs.into_iter().collect::<Array>().into()),
            (
                "conversations",
                self.conversations.into_iter().collect::<Array>().into(),
            ),
            (
                "formalizations",
                self.formalizations.into_iter().collect::<Array>().into(),
            ),
            (
                "actions",
                self.actions.into_iter().collect::<Array>().into(),
            ),
        ])
        .map(Into::into)
    }
}

#[derive(Default)]
struct Overview {
    cards: Vec<Card>,
    by_run: HashMap<String, usize>,
    by_formalization: HashMap<String, usize>,
    by_project: HashMap<String, usize>,
    unbound: HashMap<String, usize>,
    action_ids: HashSet<String>,
    actions: Vec<JsValue>,
}

impl Overview {
    fn add_card(&mut self, card: Card) -> usize {
        let index = self.cards.len();
        self.cards.push(card);
        index
    }

    fn add_project(&mut self, project: JsValue) {
        let card = self.add_card(Card::new(
            "project",
            &project,
            field(&project, "title"),
            project.clone(),
        ));
        self.by_project
            .entry(string(&project, "id"))
            .or_insert(card);
        for binding in records(&project, "runs") {
            self.by_run.entry(string(&binding, "runId")).or_insert(card);
        }
        for version in records(&project, "versions") {
            let formalization = string(&version, "formalizationId");
            if !formalization.is_empty() {
                self.by_formalization.entry(formalization).or_insert(card);
            }
        }
    }

    fn act(
        &mut self,
        card: Option<usize>,
        id: String,
        kind: &str,
        title: JsValue,
        href: JsValue,
        updated_at: JsValue,
        target: Option<(&str, String)>,
    ) -> Result<(), JsValue> {
        if self.action_ids.insert(id.clone()) {
            let action = object(&[
                ("id", id.into()),
                ("kind", kind.into()),
                ("title", title),
                ("updatedAt", updated_at),
                ("href", href),
            ])?;
            if let Some((field, id)) = target {
                Reflect::set(&action, &field.into(), &id.into())?;
            }
            let action: JsValue = action.into();
            if let Some(card) = card {
                self.cards[card].actions.push(action.clone());
            }
            self.actions.push(action);
        }
        Ok(())
    }

    fn add_run(&mut self, run: JsValue) -> Result<(), JsValue> {
        let id = string(&run, "id");
        let formalization = field(&run, "formalization");
        let title = field(&formalization, "original");
        let title = if title.is_undefined() || title.is_null() {
            field(&run, "title")
        } else {
            title
        };
        let card = if let Some(&index) = self.by_run.get(&id) {
            index
        } else {
            // Process unbound attempts oldest first to keep their group's key stable.
            let identity = research_statement_identity(&run)?;
            if let Some(&index) = self.unbound.get(&identity) {
                index
            } else {
                let index = self.add_card(Card::new("statement", &run, title, JsValue::UNDEFINED));
                self.unbound.insert(identity, index);
                index
            }
        };
        self.by_run.insert(id.clone(), card);
        self.cards[card].touch(&run);
        let formal_id = field(&formalization, "id")
            .as_string()
            .unwrap_or_else(|| string(&run, "formalizationId"));
        if !formal_id.is_empty() {
            self.by_formalization.insert(formal_id, card);
        }
        let approval = field(
            &field(&field(&run, "observation"), "inspection"),
            "planApproval",
        );
        if field(&run, "status") == "running"
            && field(&approval, "status") == "pending"
            && !field(&approval, "leadRevising").is_truthy()
        {
            self.act(
                Some(card),
                format!("plan:{id}"),
                "plan",
                field(&run, "title"),
                format!("?run={}", encode(&id)).into(),
                field(&run, "updatedAt"),
                Some(("runId", id)),
            )?;
        }
        self.cards[card].runs.push(run);
        Ok(())
    }

    fn bound_run(&self, item: &JsValue) -> Option<usize> {
        let run_id = string(item, "runId");
        if run_id.is_empty() {
            None
        } else {
            self.by_run.get(&run_id).copied()
        }
    }

    fn add_formalization(&mut self, record: JsValue) {
        let id = string(&record, "id");
        let card = self
            .bound_run(&record)
            .or_else(|| self.by_formalization.get(&id).copied())
            .unwrap_or_else(|| {
                self.add_card(Card::new(
                    "formalization",
                    &record,
                    field(&record, "original"),
                    JsValue::UNDEFINED,
                ))
            });
        self.by_formalization.insert(id, card);
        self.cards[card].touch(&record);
        self.cards[card].formalizations.push(record);
    }

    fn add_conversation(&mut self, conversation: JsValue) {
        let card = self
            .bound_run(&conversation)
            .or_else(|| {
                let formal_id = string(&conversation, "formalizationId");
                if formal_id.is_empty() {
                    None
                } else {
                    self.by_formalization.get(&formal_id).copied()
                }
            })
            .unwrap_or_else(|| {
                self.add_card(Card::new(
                    "conversation",
                    &conversation,
                    field(&conversation, "title"),
                    JsValue::UNDEFINED,
                ))
            });
        self.cards[card].touch(&conversation);
        self.cards[card].conversations.push(conversation);
    }

    fn add_statement_actions(&mut self, dates: &Dates) -> Result<(), JsValue> {
        for index in 0..self.cards.len() {
            let card = &mut self.cards[index];
            dates.order(&mut card.runs, "updatedAt", true);
            dates.order(&mut card.conversations, "updatedAt", true);
            dates.order(&mut card.formalizations, "updatedAt", true);
            for record_index in 0..card.formalizations.len() {
                let card = &self.cards[index];
                let record = &card.formalizations[record_index];
                let status = string(record, "status");
                if field(record, "runId").is_truthy()
                    || !field(record, "humanReview").is_truthy()
                    || !matches!(status.as_str(), "review" | "confirmed")
                {
                    continue;
                }
                let id = string(record, "id");
                let conversation = card
                    .conversations
                    .iter()
                    .find(|item| field(item, "formalizationId") == id)
                    .map(|item| string(item, "id"));
                let href = if let Some(conversation) = &conversation {
                    format!("?chat={}", encode(conversation))
                } else {
                    format!("formalize.html?id={}", encode(&id))
                };
                self.act(
                    Some(index),
                    format!("statement:{id}"),
                    if status == "confirmed" {
                        "research"
                    } else {
                        "statement"
                    },
                    field(record, "original"),
                    href.into(),
                    field(record, "updatedAt"),
                    conversation.map(|id| ("conversationId", id)),
                )?;
            }
        }
        Ok(())
    }

    fn add_notification(&mut self, update: JsValue) -> Result<(), JsValue> {
        let feedback_id = field(&update, "feedbackId").as_string();
        if field(&update, "read").is_truthy()
            || feedback_id.as_ref().is_some_and(|id| {
                !id.is_empty() && self.action_ids.contains(&format!("feedback:{id}"))
            })
        {
            return Ok(());
        }
        let project_id = string(&update, "projectId");
        let asset_id = string(&update, "assetId");
        let href = if !asset_id.is_empty() {
            let query = UrlSearchParams::new()?;
            query.append("entry", &asset_id);
            let version = string(&update, "assetVersion");
            if !version.is_empty() {
                query.append("version", &version);
            }
            format!("library.html?{}", String::from(query.to_string()))
        } else if !project_id.is_empty() {
            research_overview_project_href(
                &project_id,
                field(&update, "runId").as_string(),
                field(&update, "statementVersionId").as_string(),
                feedback_id,
                &JsValue::UNDEFINED,
            )?
        } else {
            return Ok(());
        };
        self.act(
            self.by_project.get(&project_id).copied(),
            format!("update:{}", string(&update, "id")),
            "update",
            field(&update, "summary"),
            href.into(),
            field(&update, "createdAt"),
            None,
        )
    }
}

#[wasm_bindgen]
pub fn build_research_overview(input: &JsValue) -> Result<Object, JsValue> {
    let dates = Dates::default();
    let mut overview = Overview::default();
    let research = field(input, "research");
    for project in records(&research, "projects") {
        overview.add_project(project);
    }
    // The collaboration inbox owns responsibility, permissions and candidate lifecycle.
    for feedback in records(&research, "feedbackActions") {
        overview.act(
            overview
                .by_project
                .get(&string(&feedback, "projectId"))
                .copied(),
            format!("feedback:{}", string(&feedback, "feedbackId")),
            "feedback",
            field(&feedback, "title"),
            field(&feedback, "href"),
            field(&feedback, "updatedAt"),
            None,
        )?;
    }
    let mut runs: Vec<_> = records(input, "runs").collect();
    dates.order(&mut runs, "createdAt", false);
    for run in runs {
        overview.add_run(run)?;
    }
    for record in records(input, "formalizations") {
        overview.add_formalization(record);
    }
    for conversation in records(input, "conversations") {
        overview.add_conversation(conversation);
    }
    overview.add_statement_actions(&dates)?;
    for update in records(&research, "notifications") {
        overview.add_notification(update)?;
    }
    for card in &mut overview.cards {
        dates.order(&mut card.actions, "updatedAt", true);
    }
    overview.cards.sort_by(|left, right| {
        left.actions
            .is_empty()
            .cmp(&right.actions.is_empty())
            .then_with(|| dates.compare(&right.updated_at, &left.updated_at))
    });
    dates.order(&mut overview.actions, "updatedAt", true);
    let cards = overview
        .cards
        .into_iter()
        .map(Card::into_js)
        .collect::<Result<Array, JsValue>>()?;
    object(&[
        ("cards", cards.into()),
        (
            "actions",
            overview.actions.into_iter().collect::<Array>().into(),
        ),
    ])
}
