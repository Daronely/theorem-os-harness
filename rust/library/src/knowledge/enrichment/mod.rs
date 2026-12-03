//! Reconstruct the exact Lean query and collector identities from the version recorded in a sidecar.
pub(in crate::knowledge) mod binding;
pub mod collect;
mod discovery;
mod exports;
mod query;
pub use exports::{declaration_exports, reference_commands};
pub use query::program as declaration_query;
pub mod operation;
mod reports;
pub use reports::parse as parse_reference_report;
mod source;
mod validate;
use super::{Result, archive::arr};
use crate::{catalog::hash, terms::re};
use serde_json::{Value, json};
use std::sync::LazyLock;
use theoremos_lean::configuration::canonical_json;
pub use validate::validate;

static COLLECTORS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("collectors.json")).unwrap());
fn template(version: &str) -> Result<&'static Value> {
    COLLECTORS
        .get(version)
        .ok_or_else(|| "math_knowledge_enrichment_collector_changed".into())
}
pub fn identity(version: &str) -> Result<Value> {
    let source = canonical_json(template(version)?);
    Ok(json!({"version":version,"digest":hash(&source),"source":source}))
}
pub fn query(root: &Value, modules: &[Value], index: usize, version: &str) -> Result<Value> {
    let template = template(version)?;
    let bad = "math_knowledge_enrichment_module_invalid";
    let module = modules
        .iter()
        .find(|m| m["file"] == root["file"])
        .and_then(|m| m["module"].as_str())
        .ok_or(bad)?;
    let allowed = re!(
        r"^(?:[\p{L}_][\p{L}\p{M}\p{N}_']*|«[^»\r\n]+»)(?:\.(?:[\p{L}_][\p{L}\p{M}\p{N}_']*|«[^»\r\n]+»))*$"
    );
    if modules
        .iter()
        .any(|m| !m["module"].as_str().is_some_and(|s| allowed.is_match(s)))
    {
        return Err(bad.into());
    }
    let modules_digest = hash(
        &json!(
            modules
                .iter()
                .map(|m| json!([m["module"], m["file"]]))
                .collect::<Vec<_>>()
        )
        .to_string(),
    );
    let generated_digest = hash(r#"[["__MODULE__","__FILE__"]]"#);
    let names = modules
        .iter()
        .map(|m| m["module"].to_string())
        .collect::<Vec<_>>()
        .join(",");
    let pairs = modules
        .iter()
        .map(|m| format!("({}, {})", m["module"], m["file"]))
        .collect::<Vec<_>>()
        .join(", ");
    let prefix = format!("KnowledgeEnrichment{index}");
    let marker = format!("KNOWLEDGE_REFERENCES_{index}:");
    let context = format!(".lake/{prefix}-context.json");
    let full_type = format!(".lake/{prefix}-type.json");
    let commands = std::iter::once(template["fullType"].as_str().unwrap())
        .chain(
            arr(&template["references"])
                .iter()
                .map(|line| line.as_str().unwrap()),
        )
        .chain([template["context"].as_str().unwrap()])
        .collect::<Vec<_>>()
        .join("\n");
    // Scan the frozen template once, so a user's name or filename containing a placeholder stays literal.
    let marker_re = re!(
        r#"\("__MODULE__", "__FILE__"\)|"__MODULE__"|"__ROOT__"|"__ID__"|"__CONTEXT__"|"__FULL_TYPE__"|__REFERENCES__|[0-9a-f]{64}"#
    );
    let rendered = marker_re.replace_all(&commands, |matched: &regex::Captures<'_>| match &matched
        [0]
    {
        r#"("__MODULE__", "__FILE__")"# => pairs.clone(),
        r#""__MODULE__""# => names.clone(),
        r#""__ROOT__""# => root["name"].to_string(),
        r#""__ID__""# => root["id"].to_string(),
        r#""__CONTEXT__""# => json!(context).to_string(),
        r#""__FULL_TYPE__""# => json!(full_type).to_string(),
        "__REFERENCES__" => marker.clone(),
        value if value == generated_digest => modules_digest.clone(),
        other => other.to_owned(),
    });
    Ok(
        json!({"source":format!("import Lean\nimport {module}\n{rendered}\n"),
        "queryFile":format!("{prefix}.lean"),"referenceMarker":marker,"contextOutput":context,"typeOutput":full_type}),
    )
}
