//! Reconstruct an authorized catalog from the modules and configuration already authenticated by host policy.
use super::{
    Result,
    archive::{Locations, allowed, arr},
    build::Builder,
};
use serde_json::{Value, json};
use std::collections::HashMap;

pub fn build(input: Value) -> Result<Value> {
    let invalid = "library_knowledge_installation_changed";
    let files = input["files"].as_object().ok_or(invalid)?;
    let installed = input["installed"].as_object().ok_or(invalid)?;
    if files
        .iter()
        .any(|(file, content)| !allowed(file) || !content.is_string())
    {
        return Err(invalid.into());
    }
    let mut metadata = HashMap::new();
    for row in arr(&input["declarations"]) {
        metadata.insert(
            (
                row["installed_file"].as_str().ok_or(invalid)?,
                row["name"].as_str().ok_or(invalid)?,
            ),
            row,
        );
    }
    let origin = json!({
        "kind":"frozen-library-pack","problemId":input["problemId"],"source":input["receipt"],"sourceDigest":input["receiptDigest"],
        "problemReceiptDigest":input["receiptDigest"],"environmentDigest":input["environmentDigest"],"receiptIds":[]
    });
    let mut catalog = Builder::new(None)?;
    let mut context = None;
    for file in installed.keys() {
        let source = files.get(file).and_then(Value::as_str).ok_or(invalid)?;
        let locations = Locations::new(source);
        let module = file.strip_suffix(".lean").ok_or(invalid)?.replace('/', ".");
        for declaration in &locations.entries {
            if !matches!(declaration.kind.as_str(), "theorem" | "definition")
                || locations.find(&declaration.qualified_name).is_err()
            {
                continue;
            }
            let context = context.get_or_insert_with(|| catalog.context(files));
            let mut details = json!({"name":declaration.qualified_name,"file":file,"type":declaration.declaration_type,"typeKind":"source-header",
                "kind":if declaration.kind=="definition" {"definition"} else {"lemma"},
                "description":format!("Frozen library declaration from {module}."),"premises":[],
                "dependencies":{"statement":[],"proof":[],"tasks":[],"coverage":"unavailable"}});
            if let Some(row) = metadata.get(&(file.as_str(), declaration.qualified_name.as_str())) {
                details["libraryMetadata"] = (*row).clone();
            }
            catalog.add(
                details,
                context,
                &source[declaration.start..declaration.end],
                &origin,
            );
        }
    }
    Ok(catalog.finish())
}
