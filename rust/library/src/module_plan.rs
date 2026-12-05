//! The effective identity shared by the comparison runner and workbench plans.
use serde_json::{Value, json};
use std::{collections::HashSet, sync::LazyLock};
use theoremos_lean::{configuration::canonical_json, image::hash};

fn s(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn digest(value: &Value) -> String {
    hash(canonical_json(value))
}
fn shape(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|fields| {
        fields.len() == keys.len() && keys.iter().all(|key| fields.contains_key(*key))
    })
}
fn unique<'a>(values: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = HashSet::new();
    values.into_iter().all(|value| seen.insert(value))
}
fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub fn direct() -> Value {
    BASE.clone()
}
static BASE: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str::<Value>(include_str!("../../cli/src/startup/method.json")).unwrap()["configuration"]
        .clone()
});
pub const SLOTS: [&str; 5] = ["M1", "M2", "M3", "M4", "M5"];
pub fn ascii_id(id: &str, max: usize, variant: bool) -> bool {
    !id.is_empty()
        && id.len() <= max
        && (!variant || id.as_bytes()[0].is_ascii_lowercase())
        && id.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || b == b'-'
                || !variant && (b.is_ascii_uppercase() || b == b'_')
        })
}
pub fn valid_plan(p: &Value) -> bool {
    if !shape(p, &["scheduler", "context", "custom"])
        || !matches!(
            s(&p["scheduler"]),
            "plan" | "critical-path" | "continuation"
        )
        || !matches!(s(&p["context"]), "full" | "essential")
    {
        return false;
    }
    let Some(rules) = p["custom"].as_array().filter(|a| a.len() <= 8) else {
        return false;
    };
    let mut replaced = HashSet::new();
    let mut bytes = 0;
    for r in rules {
        let name = s(&r["name"]);
        let instructions = s(&r["instructions"]);
        let slot = s(&r["slot"]);
        let id = s(&r["id"]);
        if !shape(
            r,
            &["id", "name", "slot", "mode", "enabled", "instructions"],
        ) || !ascii_id(id, 64, false)
            || matches!(id, "__proto__" | "prototype" | "constructor")
            || name
                .trim_matches(theoremos_lean::declarations::whitespace)
                .is_empty()
            || name.encode_utf16().count() > 40
            || name.contains('\0')
            || !matches!(slot, "M1" | "M3" | "M4" | "M5")
            || !r["enabled"].is_boolean()
            || !matches!(s(&r["mode"]), "append" | "replace")
            || !r["instructions"].is_string()
            || instructions.len() > 4000
            || instructions.contains('\0')
        {
            return false;
        }
        if r["enabled"] == true
            && (instructions
                .trim_matches(theoremos_lean::declarations::whitespace)
                .is_empty()
                || r["mode"] == "replace" && !replaced.insert(slot))
        {
            return false;
        }
        bytes += instructions.len();
    }
    bytes <= 16000 && unique(rules.iter().map(|r| s(&r["id"])))
}
pub fn append(identity: &mut Value, slot: &str, suffix: &str) {
    identity["versions"][slot] = format!("{}{suffix}", s(&identity["versions"][slot])).into();
}
pub fn configuration(p: &Value) -> Value {
    configured(p, false)
}

pub fn solo_configuration(p: &Value) -> Value {
    configured(p, true)
}

pub fn web_identity(mut identity: Value) -> Value {
    identity["id"] = format!("{}/web-byok-v1", s(&identity["id"])).into();
    append(&mut identity, "M1", "/web-byok-v1");
    identity
}

pub fn method_digest(identity: &Value, independent: bool) -> String {
    let versions: Vec<_> = SLOTS
        .iter()
        .map(|slot| json!([slot, identity["versions"][slot]]))
        .collect();
    let mut method = json!({"id":identity["id"],"versions":versions});
    if independent {
        method["coordination"] = "independent".into();
    }
    digest(&method)
}

fn configured(p: &Value, solo: bool) -> Value {
    let mut base = direct();
    let scheduler = s(&p["scheduler"]);
    if scheduler != "plan" {
        append(
            &mut base,
            "M3",
            if scheduler == "critical-path" {
                "/critical-path-v1"
            } else {
                "/continuation-v5/original-goal-frontier-v3/ready-consumers-v1"
            },
        );
        append(&mut base, "M5", "/shared-work-v1");
    }
    let rules: Vec<_> = rows(&p["custom"])
        .iter()
        .filter(|r| r["enabled"] == true && (!solo || r["slot"] != "M5"))
        .collect();
    if !rules.is_empty() || p["context"] != "full" {
        let hash = digest(&json!({
            "schema": "theorem-os.research-module-plan.v1",
            "scheduler": scheduler,
            "context": p["context"],
            "custom": rules,
        }));
        base["id"] = format!("{}/custom-plan-v1:{hash}", s(&base["id"])).into();
        for slot in ["M1", "M3", "M5"] {
            let selected: Vec<_> = rules.iter().filter(|r| r["slot"] == slot).collect();
            if !selected.is_empty() {
                append(
                    &mut base,
                    slot,
                    &format!("/custom-rules-v1:{}", digest(&json!(selected))),
                );
            }
        }
        append(&mut base, "M4", &format!("/custom-context-v1:{hash}"));
    }
    base
}
