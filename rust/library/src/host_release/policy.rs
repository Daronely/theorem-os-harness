use super::{
    Artifacts, Result, array, declaration_identity, json_digest, module_identity, schema, sha, text,
};
use crate::{author::pack, catalog};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) fn resolve(release: &Value, mut policy: Value, pack_bytes: &[u8]) -> Result<Value> {
    if release["environment"] != policy["environment"] {
        return Err("library_task_environment_mismatch".into());
    }
    let modules = array(&release["modules"]);
    let by_source: HashMap<_, _> = modules
        .iter()
        .map(|m| (text(&m["source_file"]), text(&m["file"])))
        .collect();
    let by_name: HashMap<_, _> = modules
        .iter()
        .map(|m| (text(&m["module"]), text(&m["file"])))
        .collect();
    let mut excluded = HashSet::new();
    if policy["selection"]["mode"] == "mapped" {
        let keys: BTreeSet<_> = array(&policy["selection"]["exclusionKeys"])
            .iter()
            .map(text)
            .collect();
        for key in &keys {
            let files = release["exclusions"]
                .get(*key)
                .ok_or("library_task_policy_unresolved")?;
            for source in array(files) {
                excluded.insert(by_source[text(source)]);
            }
        }
        policy["selection"]["exclusionKeys"] = json!(keys);
    }
    let input = &release["pack"];
    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    for item in array(&input["modules"]) {
        for import in pack::imports(text(&item["source"]))? {
            if let Some(file) = by_name.get(import.replace(['«', '»'], "").as_str()) {
                dependents
                    .entry(*file)
                    .or_default()
                    .push(text(&item["file"]));
            }
        }
    }
    let mut pending = excluded.iter().copied().collect::<Vec<_>>();
    while let Some(file) = pending.pop() {
        for &other in dependents.get(file).into_iter().flatten() {
            if excluded.insert(other) {
                pending.push(other)
            }
        }
    }
    let kept = |row: &Value, field: &str| !excluded.contains(text(&row[field]));
    let retained: Vec<_> = array(&input["modules"])
        .iter()
        .filter(|row| kept(row, "file"))
        .collect();
    let pack = if retained.is_empty() {
        Value::Null
    } else {
        let mut p = input.clone();
        p["modules"] = json!(retained);
        p
    };
    let modules: Vec<_> = modules
        .iter()
        .filter(|m| kept(m, "file"))
        .map(module_identity)
        .collect();
    let declarations: Vec<_> = array(&release["declarations"])
        .iter()
        .filter(|d| kept(d, "installed_file"))
        .collect();
    let identities: Vec<_> = declarations
        .iter()
        .map(|d| declaration_identity(d))
        .collect();
    let binding = json!({"schema":"theorem-os.effective-library-binding.v1","taskId":policy["taskId"],"manifestSha256":policy["manifestSha256"],
        "sourcePackSha256":sha(pack_bytes),"policySha256":json_digest(&policy),"environment":release["environment"],"runtimeEnvironmentDigest":policy["runtimeEnvironmentDigest"],
        "effectivePackDigest":catalog::hash(&theoremos_lean::configuration::canonical_json(&pack)),"moduleSetSha256":json_digest(&json!(modules)),"declarationSetSha256":json_digest(&json!(identities))});
    Ok(json!({"pack":pack,"binding":binding,"modules":modules,"declarations":declarations}))
}
pub fn effective(artifacts: &Artifacts, policy: &Value) -> Result<Value> {
    let policy = schema("hostPolicy", policy)?;
    let release = super::validate(artifacts, text(&policy["manifestSha256"]))?;
    resolve(&release, policy, &artifacts["pack.json"])
}
