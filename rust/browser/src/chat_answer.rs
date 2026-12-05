use crate::browser::translated;
use js_sys::{Array, Function, Object, Promise, Reflect, encode_uri_component};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::UrlSearchParams;

fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn set(value: &Object, name: &str, data: &JsValue) {
    let _ = Reflect::set(value.as_ref(), &name.into(), data);
}

fn items(value: &JsValue, name: &str) -> Array {
    field(value, name).dyn_into().unwrap_or_default()
}

#[wasm_bindgen]
pub fn chat_explanation_step(
    section: &JsValue,
    index: u32,
    source: &str,
    language: &str,
    statement: &str,
    displayed_step: Option<String>,
) -> String {
    let step = items(section, "steps").get(index);
    if step.is_undefined() {
        return String::new();
    }
    let zh = language == "zh";
    let title = field(section, "title")
        .as_string()
        .filter(|title| !title.is_empty())
        .or_else(|| field(section, "name").as_string())
        .unwrap_or_default();
    let number = index + 1;
    let step_title = if zh {
        format!("第 {number} 步")
    } else {
        format!("Step {number}")
    };
    let mut blocks = vec![
        if zh {
            "请解释以下证明步骤，并说明所用引理的适用条件。"
        } else {
            "Explain this proof step and the conditions required by its lemmas."
        }
        .to_owned(),
        format!("{title} · {step_title}"),
        statement.to_owned(),
        displayed_step
            .or_else(|| field(&step, "text").as_string())
            .unwrap_or_default(),
    ];
    let citations = items(&step, "uses");
    if citations.length() != 0 {
        let names = citations
            .iter()
            .map(|citation| field(&citation, "name").as_string().unwrap_or_default())
            .collect::<Vec<_>>()
            .join(", ");
        let label = if zh { "用到" } else { "Uses" };
        blocks.push(format!("{label}: {names}"));
    }
    let origin = if zh {
        "讲解来源"
    } else {
        "Explanation source"
    };
    blocks.push(format!("{origin}: {source}"));
    blocks.retain(|block| !block.is_empty());
    blocks.join("\n\n")
}

struct Entry {
    id: String,
    proof: JsValue,
    reviewed: Cell<bool>,
    value: Object,
    revision: Cell<u64>,
    document_version: RefCell<Option<String>>,
}

impl Entry {
    fn new(id: String, proof: JsValue, reviewed: bool, titles: Object) -> Self {
        let value = Object::new();
        set(&value, "runId", &JsValue::from_str(&id));
        set(&value, "target", &"".into());
        set(&value, "loading", &true.into());
        set(&value, "targetTitles", titles.as_ref());
        Self {
            id,
            proof,
            value,
            reviewed: Cell::new(reviewed),
            revision: Cell::new(0),
            document_version: RefCell::new(None),
        }
    }

    fn field(&self, name: &str) -> JsValue {
        field(self.value.as_ref(), name)
    }

    fn set(&self, name: &str, value: &JsValue) {
        set(&self.value, name, value);
    }

    fn discard_document(&self) {
        self.set("document", &JsValue::UNDEFINED);
        self.document_version.borrow_mut().take();
    }
}

struct Answers {
    entries: RefCell<HashMap<String, Rc<Entry>>>,
    request: Function,
    changed: Function,
    translate: Function,
    language: String,
}

#[wasm_bindgen]
pub struct ChatAnswers(Rc<Answers>);

#[wasm_bindgen]
impl ChatAnswers {
    #[wasm_bindgen(constructor)]
    pub fn new(
        request: Function,
        language: String,
        changed: Function,
        translate: Function,
    ) -> Self {
        Self(Rc::new(Answers {
            entries: RefCell::new(HashMap::new()),
            request,
            changed,
            translate,
            language,
        }))
    }

    pub fn clear(&self) {
        self.0.entries.borrow_mut().clear();
    }

    pub fn generating(&self, id: Option<String>) -> bool {
        id.and_then(|id| self.0.entry(&id))
            .is_some_and(|entry| queued(&entry.field("explanation")))
    }

    pub fn sync(&self, run: &JsValue) -> Option<Object> {
        self.0.sync(run).map(|entry| entry.value.clone())
    }

    pub fn refresh(&self, run: &JsValue) {
        if let Some(entry) = self.0.sync(run)
            && !entry.field("loading").is_truthy()
        {
            self.0.load(entry, true);
        }
    }

    pub fn select(&self, id: &str, target: &str) {
        if let Some(entry) = self.0.entry(id)
            && entry.field("target") != target
            && has_target(&items(&entry.field("overview"), "targets"), &target.into())
        {
            entry.set("target", &target.into());
            entry.set("explanation", &JsValue::UNDEFINED);
            entry.set("error", &JsValue::UNDEFINED);
            entry.discard_document();
            self.0.load(entry, false);
        }
    }
}

fn queued(value: &JsValue) -> bool {
    let status = field(value, "status");
    status == "queued" || status == "running"
}

fn has_target(targets: &Array, name: &JsValue) -> bool {
    targets.iter().any(|target| field(&target, "name") == *name)
}

impl Answers {
    fn entry(&self, id: &str) -> Option<Rc<Entry>> {
        self.entries.borrow().get(id).cloned()
    }

    fn current(&self, entry: &Rc<Entry>, revision: u64) -> bool {
        entry.revision.get() == revision
            && self
                .entry(&entry.id)
                .is_some_and(|current| Rc::ptr_eq(entry, &current))
    }

    fn sync(self: &Rc<Self>, run: &JsValue) -> Option<Rc<Entry>> {
        let result = field(run, "result");
        let proof = field(&result, "proof");
        if field(run, "status") != "completed"
            || field(&result, "status") != "evaluated_passed"
            || !proof.is_truthy()
        {
            return None;
        }
        let id = field(run, "id").as_string()?;
        let formalization = field(run, "formalization");
        let confirmation = field(&formalization, "confirmation");
        let reviewed = !formalization.is_truthy()
            || (field(&formalization, "evidenceSha256").is_truthy()
                && field(&formalization, "confirmedAt").is_truthy()
                && (confirmation.is_undefined()
                    || confirmation == "automatic"
                    || confirmation == "manual"));
        if !reviewed && confirmation != "pending" {
            return None;
        }
        if let Some(entry) = self.entry(&id).filter(|entry| entry.proof == proof) {
            if entry.reviewed.replace(reviewed) != reviewed {
                entry.discard_document();
                self.load(entry.clone(), true);
            }
            return Some(entry);
        }
        let titles = Array::new();
        let inspection = field(&field(run, "observation"), "inspection");
        for task in items(&inspection, "tasks").iter() {
            let theorem = field(&task, "theorem");
            let title = field(&task, "informalStatement");
            if theorem.is_truthy() && title.is_truthy() {
                titles.push(Array::of2(&theorem, &title).as_ref());
            }
        }
        let entry = Rc::new(Entry::new(
            id.clone(),
            proof,
            reviewed,
            Object::from_entries(titles.as_ref()).unwrap_or_default(),
        ));
        self.entries.borrow_mut().insert(id, entry.clone());
        self.load(entry.clone(), true);
        Some(entry)
    }

    fn read(&self, url: &str) -> Result<JsFuture, JsValue> {
        self.request
            .call1(&JsValue::UNDEFINED, &url.into())
            .map(|value| JsFuture::from(Promise::resolve(&value)))
    }

    fn notify(&self) {
        let _ = self.changed.call0(&JsValue::UNDEFINED);
    }

    fn finish(&self, entry: &Rc<Entry>, revision: u64, result: Result<(), JsValue>) {
        if self.current(entry, revision) {
            let error = result
                .err()
                .map(|error| {
                    if error.is_instance_of::<js_sys::Error>() {
                        field(&error, "message")
                    } else {
                        js_sys::JsString::from(error).into()
                    }
                })
                .unwrap_or(JsValue::UNDEFINED);
            entry.set("error", &error);
            entry.set("loading", &false.into());
            self.notify();
        }
    }

    fn load(self: &Rc<Self>, entry: Rc<Entry>, overview: bool) {
        let revision = entry.revision.get() + 1;
        entry.revision.set(revision);
        entry.set("loading", &true.into());
        self.notify();
        let id = String::from(encode_uri_component(&entry.id));
        let base = format!("/api/runs/{id}/explanations");
        if overview {
            let response = self.read(&base);
            let answers = self.clone();
            spawn_local(async move {
                let result = async {
                    let overview = response?.await?;
                    if !answers.current(&entry, revision) {
                        return Ok(());
                    }
                    answers.accept_overview(&entry, overview)?;
                    if let Some((item, response)) = answers.request_item(&entry, &base)? {
                        let reply = response.await?;
                        if answers.current(&entry, revision) {
                            answers.accept_item(&entry, &item, reply)?;
                        }
                    }
                    Ok(())
                }
                .await;
                answers.finish(&entry, revision, result);
            });
        } else {
            match self.request_item(&entry, &base) {
                Ok(Some((item, response))) => {
                    let answers = self.clone();
                    spawn_local(async move {
                        let result = response.await.and_then(|reply| {
                            if answers.current(&entry, revision) {
                                answers.accept_item(&entry, &item, reply)
                            } else {
                                Ok(())
                            }
                        });
                        answers.finish(&entry, revision, result);
                    });
                }
                result => self.finish(&entry, revision, result.map(|_| ())),
            }
        }
    }

    fn error(&self, message: &str) -> JsValue {
        translated(&self.translate, message, &[]).into()
    }

    fn accept_overview(&self, entry: &Entry, overview: JsValue) -> Result<(), JsValue> {
        let run = field(&overview, "run");
        if field(&run, "id") != entry.id.as_str() || field(&run, "proof") != entry.proof {
            entry.discard_document();
            entry.set("overview", &JsValue::UNDEFINED);
            entry.set("explanation", &JsValue::UNDEFINED);
            return Err(self.error("讲解与当前验收证明不一致。"));
        }
        entry.set("overview", &overview);
        let targets = items(&overview, "targets");
        if !has_target(&targets, &entry.field("target")) {
            let explanations = items(&overview, "explanations");
            let mut approved = explanations.iter().filter(|item| {
                field(item, "status") == "approved" && has_target(&targets, &field(item, "target"))
            });
            let first = approved.next();
            let preferred = first
                .as_ref()
                .filter(|item| field(item, "language") == self.language.as_str())
                .cloned()
                .or_else(|| {
                    approved.find(|item| field(item, "language") == self.language.as_str())
                });
            entry.discard_document();
            let target = preferred
                .or(first)
                .map(|item| field(&item, "target"))
                .or_else(|| (targets.length() > 0).then(|| field(&targets.get(0), "name")))
                .unwrap_or_else(|| "".into());
            entry.set("target", &target);
        }
        Ok(())
    }

    fn request_item(
        &self,
        entry: &Entry,
        base: &str,
    ) -> Result<Option<(JsValue, JsFuture)>, JsValue> {
        let target = entry.field("target");
        let candidates: Vec<_> = items(&entry.field("overview"), "explanations")
            .iter()
            .filter(|item| field(item, "target") == target)
            .collect();
        let item = candidates
            .iter()
            .find(|item| field(item, "language") == self.language.as_str())
            .or_else(|| {
                candidates
                    .iter()
                    .find(|item| field(item, "status") == "approved")
            })
            .or_else(|| candidates.iter().find(|item| queued(item)))
            .or_else(|| candidates.first());
        entry.set("explanation", item.unwrap_or(&JsValue::UNDEFINED));
        let Some(item) =
            item.filter(|item| entry.reviewed.get() && field(item, "status") == "approved")
        else {
            entry.discard_document();
            return Ok(None);
        };
        let language = field(item, "language");
        let document = entry.field("document");
        if document.is_truthy()
            && (field(&document, "target") != target || field(&document, "language") != language)
        {
            entry.discard_document();
        }
        if entry.field("document").is_truthy()
            && entry.document_version.borrow().as_deref() == Some(&version(item))
        {
            return Ok(None);
        }
        let query = UrlSearchParams::new()?;
        query.append("target", &target.as_string().unwrap_or_default());
        query.append("language", &language.as_string().unwrap_or_default());
        let url = format!("{base}/item?{}", String::from(query.to_string()));
        Ok(Some((item.clone(), self.read(&url)?)))
    }

    fn accept_item(&self, entry: &Entry, item: &JsValue, reply: JsValue) -> Result<(), JsValue> {
        let explanation = field(&reply, "explanation");
        let document = field(&explanation, "document");
        let target = entry.field("target");
        let language = field(item, "language");
        if field(&explanation, "runId") != entry.id.as_str()
            || field(&explanation, "status") != "approved"
            || field(&explanation, "id") != field(item, "id")
            || field(&explanation, "target") != target
            || field(&explanation, "language") != language
            || field(&document, "target") != target
            || field(&document, "language") != language
        {
            entry.discard_document();
            return Err(self.error("这份讲解尚不可用，请重新读取。"));
        }
        entry.set("document", &document);
        *entry.document_version.borrow_mut() = Some(version(item));
        let titles = entry.field("targetTitles");
        for section in items(&document, "sections").iter() {
            let title = field(&section, "title");
            if field(&section, "target").is_truthy() && title.is_truthy() {
                let _ = Reflect::set(&titles, &field(&section, "name"), &title);
            }
        }
        Ok(())
    }
}

fn version(item: &JsValue) -> String {
    let id = field(item, "id").as_string().unwrap_or_default();
    let updated = field(item, "updatedAt").as_string().unwrap_or_default();
    format!("{id}:{updated}")
}
