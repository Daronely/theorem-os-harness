//! Module plans keep their original records and the same frozen solver identity.
use crate::{ReadError, identity::record, record_file::write_record};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use theoremos_lean::{configuration::canonical_json, declarations::whitespace, image::hash};
use theoremos_library::module_plan;

const REGISTRY: &str = "theorem-os.web-module-registry.v1";
const INVALID: ReadError = ReadError::Http(400, "模块方案无效，请检查名称、注册实现和规则。");
const MISSING: ReadError = ReadError::Http(404, "方案不存在或不属于当前会话。");

fn path(data: &Path, owner: &str) -> PathBuf {
    data.join("owners").join(owner).join("module-plans.json")
}

pub fn list(data: &Path, owner: &str) -> Result<Value, ReadError> {
    let plans = record(&path(data, owner))?
        .filter(|v| !v.is_null())
        .unwrap_or_else(|| json!([]));
    Ok(json!({"plans":plans}))
}

fn web_identity(mut identity: Value) -> Value {
    identity["id"] = format!("{}/web-byok-v1", identity["id"].as_str().unwrap()).into();
    module_plan::append(&mut identity, "M1", "/web-byok-v1");
    identity
}

pub fn registry() -> Value {
    let base = module_plan::direct();
    let web = web_identity(base.clone());
    let scheduler = |id: &str, name: &str| {
        let configured =
            module_plan::configuration(&json!({"scheduler":id,"context":"full","custom":[]}));
        json!({
            "id":format!("M3:{id}"), "slot":"M3", "name":name, "version":configured["versions"]["M3"],
            "inputs":["task-graph","proof-frontier","budgets"], "outputs":["ready-task-ranking"],
            "fixed":false, "configuration":{"scheduler":id},
        })
    };
    let context = |id: &str, name: &str| {
        let configured =
            module_plan::configuration(&json!({"scheduler":"plan","context":id,"custom":[]}));
        json!({
            "id":format!("M4:{id}"), "slot":"M4", "name":name, "version":configured["versions"]["M4"],
            "inputs":["task-contract","proof-evidence","knowledge","advice-rules"], "outputs":["role-context"],
            "fixed":false, "configuration":{"context":id},
        })
    };
    let entries = [
        json!({"id":"M1:direct","slot":"M1","name":"有界证明研究","version":web["versions"]["M1"],
            "inputs":["frozen-problem","task-contract","context"],"outputs":["research-delivery","candidate"],"fixed":true}),
        json!({"id":"M2:lean-kernel","slot":"M2","name":"Lean 局部检查","version":base["versions"]["M2"],
            "inputs":["owned-source","frozen-task-version","environment"],"outputs":["bound-check-receipt"],"fixed":true}),
        scheduler("plan", "计划顺序"),
        scheduler("critical-path", "关键路径"),
        scheduler("continuation", "延续证明前沿"),
        context("full", "完整研究上下文"),
        context("essential", "必要证明上下文"),
        json!({"id":"M5:cooperation","slot":"M5","name":"角色分工与交付","version":base["versions"]["M5"],
            "inputs":["ready-tasks","workers","review-receipts"],"outputs":["assignments","handoffs"],"fixed":true}),
        json!({"id":"S3:independent-final","slot":"S3","name":"完整原题独立验收","version":"host-final-acceptance-v1",
            "inputs":["original-problem","integrated-source","environment"],"outputs":["independent-evaluation"],"fixed":true}),
    ];
    json!({"schema":REGISTRY,"entries":entries,"scope":"next-run","adviceModes":["append","replace"]})
}

fn freeze(plan: &Value) -> Value {
    let mut identity = web_identity(module_plan::configuration(plan));
    let versions: Vec<_> = module_plan::SLOTS
        .iter()
        .map(|slot| json!([slot, identity["versions"][slot]]))
        .collect();
    identity["methodDigest"] = hash(canonical_json(
        &json!({"id":identity["id"],"versions":versions}),
    ))
    .into();
    let chosen = [
        "M1:direct",
        "M2:lean-kernel",
        "M5:cooperation",
        "S3:independent-final",
    ];
    let registry = registry();
    let implementations: Vec<_> = registry["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| {
            entry["configuration"]["scheduler"] == plan["scheduler"]
                || entry["configuration"]["context"] == plan["context"]
                || entry["id"].as_str().is_some_and(|id| chosen.contains(&id))
        })
        .map(|entry| {
            let slot = entry["slot"].as_str().unwrap();
            let version = identity["versions"].get(slot).unwrap_or(&entry["version"]);
            json!({"slot":slot,"id":entry["id"],"version":version})
        })
        .collect();
    identity["registryVersion"] = REGISTRY.into();
    identity["coordination"] = "cooperative".into();
    identity["workers"] = 4.into();
    identity["selection"] = json!({"scheduler":plan["scheduler"],"context":plan["context"],"implementations":implementations});
    identity
}

pub fn delete_id(path: &str) -> Option<&str> {
    path.strip_prefix("/api/module-plans/")
        .filter(|id| module_plan::ascii_id(id, 64, false))
}

fn save(plans: &mut Vec<Value>, body: &Value) -> Result<Value, ReadError> {
    let fields = body.as_object().ok_or(INVALID)?;
    let name = body["name"]
        .as_str()
        .ok_or(INVALID)?
        .trim_matches(whitespace);
    if !fields
        .keys()
        .all(|k| matches!(k.as_str(), "id" | "name" | "baseUpdatedAt" | "plan"))
        || name.is_empty()
        || name.encode_utf16().count() > 40
        || name.contains('\0')
        || !module_plan::valid_plan(&body["plan"])
    {
        return Err(INVALID);
    }
    let id = match fields.get("id") {
        Some(id) => id
            .as_str()
            .filter(|s| s.encode_utf16().count() <= 128)
            .ok_or(INVALID)?,
        None => "",
    };
    let base = fields
        .get("baseUpdatedAt")
        .map(|value| {
            value
                .as_str()
                .filter(|s| s.ends_with('Z') && chrono::DateTime::parse_from_rfc3339(s).is_ok())
                .ok_or(INVALID)
        })
        .transpose()?;
    let previous = if id.is_empty() {
        if plans.len() >= 12 {
            return Err(ReadError::Http(409, "方案库已达到 12 项上限。"));
        }
        None
    } else {
        let previous = plans.iter().find(|plan| plan["id"] == id).ok_or(MISSING)?;
        if base != previous["updatedAt"].as_str() {
            return Err(ReadError::Http(
                409,
                "此方案已被其他页面修改，请重新核对后保存。",
            ));
        }
        Some(previous)
    };
    let folded = name.to_lowercase();
    if plans.iter().any(|plan| {
        plan["id"] != id
            && plan["name"]
                .as_str()
                .is_some_and(|s| s.to_lowercase() == folded)
    }) {
        return Err(ReadError::Http(409, "已有同名方案，请更换名称。"));
    }
    let now = chrono::Utc::now().timestamp_millis();
    let old = previous
        .and_then(|p| p["updatedAt"].as_str())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
    let timestamp = old.map_or(now, |old| now.max(old.timestamp_millis().saturating_add(1)));
    let at = chrono::DateTime::from_timestamp_millis(timestamp)
        .ok_or_else(|| ReadError::Invalid("web_module_plan_time_invalid".into()))?
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let saved_id = if id.is_empty() {
        fs::read_to_string("/proc/sys/kernel/random/uuid")?
            .trim()
            .to_owned()
    } else {
        id.to_owned()
    };
    let plan = &body["plan"];
    let saved = json!({
        "id":saved_id, "name":name, "plan":plan, "configuration":freeze(plan),
        "createdAt":previous.and_then(|p| p["createdAt"].as_str()).unwrap_or(&at), "updatedAt":at,
    });
    plans.retain(|plan| plan["id"] != saved_id);
    plans.insert(0, saved.clone());
    Ok(json!({"plan":saved}))
}

fn delete(plans: &mut Vec<Value>, url: &url::Url) -> Result<Value, ReadError> {
    let id = delete_id(url.path()).ok_or(MISSING)?;
    let previous = plans.iter().find(|plan| plan["id"] == id).ok_or(MISSING)?;
    let at = url
        .query_pairs()
        .find_map(|(key, value)| (key == "updatedAt").then_some(value));
    if at.is_some_and(|at| previous["updatedAt"].as_str() != Some(at.as_ref())) {
        return Err(ReadError::Http(409, "此方案已被修改，请重新选择后删除。"));
    }
    plans.retain(|plan| plan["id"] != id);
    Ok(json!({"deletedId":id}))
}

pub fn write(
    data: &Path,
    owner: &str,
    url: &url::Url,
    body: Option<Value>,
) -> Result<Value, ReadError> {
    let file = path(data, owner);
    let mut plans = match record(&file)? {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(plans)) => plans,
        _ => return Err(ReadError::Invalid("web_module_plans_invalid".into())),
    };
    let result = if let Some(body) = body {
        save(&mut plans, &body)?
    } else {
        delete(&mut plans, url)?
    };
    write_record(&file, &plans)?;
    Ok(result)
}
