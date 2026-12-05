use crate::{
    browser_translate::translated, markup_text::escape_html as escape,
    workbench_task_source::workbench_task_source_key,
};
use js_sys::Function;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{collections::HashSet, fmt::Write};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SnapshotIdentity {
    pub(super) task_id: String,
    pub(super) task_version: String,
    pub(super) commit: String,
    source_digest: String,
    environment_digest: String,
}

#[derive(Deserialize)]
pub(super) struct Source {
    #[serde(flatten)]
    pub(super) identity: SnapshotIdentity,
    pub(super) file: String,
}

impl Source {
    pub(super) fn key(&self) -> String {
        let identity = &self.identity;
        workbench_task_source_key(
            &identity.task_id,
            &identity.task_version,
            &identity.commit,
            &identity.source_digest,
            &identity.environment_digest,
            &self.file,
        )
    }
}

#[derive(Deserialize)]
pub(super) struct Check {
    #[serde(flatten)]
    pub(super) identity: SnapshotIdentity,
    pub(super) id: String,
}

impl Check {
    pub(super) fn key(&self) -> String {
        let identity = &self.identity;
        workbench_task_check_key(
            &self.id,
            &identity.task_id,
            &identity.task_version,
            &identity.commit,
            &identity.source_digest,
            &identity.environment_digest,
        )
    }
}

#[wasm_bindgen]
pub fn workbench_task_check_key(
    id: &str,
    task_id: &str,
    task_version: &str,
    commit: &str,
    source_digest: &str,
    environment_digest: &str,
) -> String {
    serde_json::to_string(&[
        id,
        task_id,
        task_version,
        commit,
        source_digest,
        environment_digest,
    ])
    .expect("strings serialize as JSON")
}

#[derive(Deserialize)]
struct Task {
    id: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Observation {
    environment: Option<String>,
    tasks: Vec<Task>,
    sources: Vec<Source>,
    checks: Vec<Check>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    kind: String,
    task_id: Option<String>,
    task_digest: Option<String>,
    commit: Option<String>,
    source_digest: Option<String>,
    evidence: Option<Evidence>,
}

#[derive(Deserialize)]
struct Evidence {
    verification: Option<Verification>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Verification {
    target_commit: String,
    results: Vec<CheckReference>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckReference {
    receipt_id: String,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeliveryLinks {
    markup: String,
    has_sources: bool,
    has_checks: bool,
    environment: Option<String>,
}

fn parse<T: DeserializeOwned>(json: &str) -> Result<T, JsValue> {
    serde_json::from_str(json).map_err(|error| js_sys::Error::new(&error.to_string()).into())
}

fn nonempty(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

fn delivery_links(
    delivery: Delivery,
    observation: Observation,
    translator: &Function,
) -> DeliveryLinks {
    let mut links = DeliveryLinks::default();
    let (Some(task), Some(version), Some(commit), Some(source_digest), Some(environment)) = (
        nonempty(&delivery.task_id),
        nonempty(&delivery.task_digest),
        nonempty(&delivery.commit),
        nonempty(&delivery.source_digest),
        nonempty(&observation.environment),
    ) else {
        return links;
    };
    if matches!(
        delivery.kind.as_str(),
        "statement-review" | "backtranslation"
    ) || !observation
        .tasks
        .iter()
        .any(|record| record.id == task && record.version == version)
    {
        return links;
    }
    let matches = |identity: &SnapshotIdentity| {
        identity.task_id == task
            && identity.task_version == version
            && identity.commit == commit
            && identity.source_digest == source_digest
            && identity.environment_digest == environment
    };
    for source in observation
        .sources
        .iter()
        .filter(|source| matches(&source.identity))
    {
        let key = source.key();
        let short_commit: String = commit.chars().take(8).collect();
        let label = translated(
            translator,
            "已保存源码 · {0} · {1}",
            &[&source.file, &short_commit],
        );
        write!(
            links.markup,
            r#"<button type="button" class="button" data-collab-source="{}" data-source-version="{}" data-source-snapshot="{key}" data-focus-key="delivery-source-{key}">{}</button>"#,
            escape(task),
            escape(version),
            escape(&label),
            key = escape(&key),
        ).unwrap();
        links.has_sources = true;
    }
    let referenced: HashSet<_> = delivery
        .evidence
        .and_then(|evidence| evidence.verification)
        .filter(|verification| verification.target_commit == commit)
        .into_iter()
        .flat_map(|verification| {
            verification
                .results
                .into_iter()
                .map(|result| result.receipt_id)
        })
        .collect();
    for check in observation
        .checks
        .iter()
        .filter(|check| matches(&check.identity) && referenced.contains(&check.id))
    {
        let label = translated(translator, "关联检查 · {0}", &[&check.id]);
        write!(
            links.markup,
            r#"<button type="button" class="button" data-collab-check="{}" data-check-identity="{key}" data-focus-key="delivery-check-{key}">{}</button>"#,
            escape(&check.id),
            escape(&label),
            key = escape(&check.key()),
        ).unwrap();
        links.has_checks = true;
    }
    if links.has_sources || links.has_checks {
        links.environment = Some(environment.to_owned());
    }
    links
}

#[wasm_bindgen]
pub fn workbench_delivery_links(
    delivery: &str,
    observation: &str,
    translator: &Function,
) -> Result<String, JsValue> {
    let links = delivery_links(parse(delivery)?, parse(observation)?, translator);
    Ok(serde_json::to_string(&links).expect("delivery links serialize as JSON"))
}

#[derive(Deserialize)]
struct Receipt {
    #[serde(flatten)]
    check: Check,
    record: Value,
}

#[wasm_bindgen]
pub fn workbench_task_check_markup(
    receipt: &str,
    id: &str,
    selected_identity: &str,
    translator: &Function,
) -> Result<Option<String>, JsValue> {
    let Receipt { check, record } = parse(receipt)?;
    if check.id != id || (!selected_identity.is_empty() && check.key() != selected_identity) {
        return Ok(None);
    }
    let identity = &check.identity;
    let mut html = String::from(r#"<dl class="collab-facts">"#);
    for (label, value) in [
        ("任务", identity.task_id.as_str()),
        ("任务版本", &identity.task_version),
        ("commit", &identity.commit),
        ("源码摘要", &identity.source_digest),
        ("环境摘要", &identity.environment_digest),
    ] {
        write!(
            html,
            "<div><dt>{}</dt><dd>{}</dd></div>",
            escape(&translated(translator, label, &[])),
            escape(value),
        )
        .unwrap();
    }
    write!(
        html,
        r#"</dl><pre class="collab-code" tabindex="0">{}</pre>"#,
        escape(&serde_json::to_string_pretty(&record).expect("receipt record serializes as JSON"))
    )
    .unwrap();
    Ok(Some(html))
}
