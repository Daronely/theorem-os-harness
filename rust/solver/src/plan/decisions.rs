use super::*;

fn kind(v: Option<&Value>) -> &str {
    match v {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}
fn type_error(v: Option<&Value>, expected: &str) -> String {
    if v.is_none() {
        "Required".into()
    } else {
        format!("Expected {expected}, received {}", kind(v))
    }
}
fn bounded_text(v: Option<&Value>, max: usize, strip: bool) -> std::result::Result<String, String> {
    let raw = v
        .and_then(Value::as_str)
        .ok_or_else(|| type_error(v, "string"))?;
    let value = if strip { trim(raw) } else { raw };
    match len(value) {
        0 => Err("String must contain at least 1 character(s)".into()),
        n if n > max => Err(format!("String must contain at most {max} character(s)")),
        _ => Ok(value.to_owned()),
    }
}
fn unknown(v: &Value, keys: &[&str]) -> Option<String> {
    let extra = v
        .as_object()?
        .keys()
        .filter(|k| !keys.contains(&k.as_str()))
        .map(|k| format!("'{k}'"))
        .collect::<Vec<_>>();
    (!extra.is_empty()).then(|| format!("Unrecognized key(s) in object: {}", extra.join(", ")))
}
fn hash(v: &Value) -> bool {
    let h = s(v);
    h.len() == 64
        && h.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn checked_string(
    v: Option<&Value>,
    valid: fn(&Value) -> bool,
) -> std::result::Result<Value, String> {
    match v {
        Some(value) if value.is_string() && valid(value) => Ok(value.clone()),
        Some(value) if value.is_string() => Err("Invalid".into()),
        v => Err(type_error(v, "string")),
    }
}

pub(super) fn retire(v: &Value) -> Result<Option<Value>> {
    let Some(raw) = v.get("retireRoutes") else {
        return Ok(None);
    };
    let code = "math_plan_invalid_retire_routes";
    let root = "retireRoutes";
    let Some(routes) = raw.as_array() else {
        return Err(failure(code, root, type_error(Some(raw), "array")));
    };
    let mut issues = Vec::new();
    let mut result = Vec::new();
    let mut issue = |path: String, msg: String| issues.push(json!({"path":path,"message":msg}));
    if routes.is_empty() {
        issue(
            root.into(),
            "Array must contain at least 1 element(s)".into(),
        )
    }
    if routes.len() > 32 {
        issue(
            root.into(),
            "Array must contain at most 32 element(s)".into(),
        )
    }
    for (i, r) in routes.iter().enumerate() {
        let field = format!("retireRoutes[{i}]");
        if !r.is_object() {
            issue(field, type_error(Some(r), "object"));
            continue;
        }
        let mut next = json!({});
        match checked_string(r.get("routeId"), valid_id) {
            Ok(x) => next["routeId"] = x,
            Err(m) => issue(format!("{field}.routeId"), m),
        }
        match bounded_text(r.get("reason"), 3000, true) {
            Ok(x) => next["reason"] = x.into(),
            Err(m) => issue(format!("{field}.reason"), m),
        }
        if let Some(refs) = r.get("evidenceRefs") {
            if let Some(refs) = refs.as_array() {
                let mut out = Vec::new();
                if refs.len() > 16 {
                    issue(
                        format!("{field}.evidenceRefs"),
                        "Array must contain at most 16 element(s)".into(),
                    )
                }
                for (j, item) in refs.iter().enumerate() {
                    match bounded_text(Some(item), 1000, true) {
                        Ok(x) => out.push(x),
                        Err(m) => issue(format!("{field}.evidenceRefs[{j}]"), m),
                    }
                }
                next["evidenceRefs"] = json!(out);
            } else {
                issue(
                    format!("{field}.evidenceRefs"),
                    type_error(Some(refs), "array"),
                )
            }
        }
        if let Some(msg) = unknown(r, &["routeId", "reason", "evidenceRefs"]) {
            issue(field, msg)
        }
        result.push(next)
    }
    if !issues.is_empty() {
        return Err(json!({"ok":false,"error":code,"issues":issues}));
    }
    let mut seen = HashSet::new();
    for (i, r) in result.iter().enumerate() {
        if !seen.insert(s(&r["routeId"])) {
            return Err(failure(
                code,
                format!("retireRoutes[{i}].routeId"),
                "Each retired route ID may appear only once.",
            ));
        }
    }
    Ok(Some(result.into()))
}
fn execution(v: &Value) -> Option<Value> {
    match s(&v["kind"]) {
        "application" if keys_only(v, &["kind", "expression", "expectedType", "context"]) => {
            let c = &v["context"];
            if !keys_only(c, &["file", "declaration"])
                || ["file", "declaration"]
                    .iter()
                    .any(|k| bounded_text(c.get(k), 1000, false).is_err())
            {
                return None;
            }
            Some(
                json!({"kind":"application","expression":bounded_text(v.get("expression"),12000,true).ok()?,"expectedType":bounded_text(v.get("expectedType"),12000,true).ok()?,"context":c}),
            )
        }
        "proof-search"
            if keys_only(
                v,
                &[
                    "kind",
                    "taskId",
                    "taskDigest",
                    "checkpoint",
                    "basis",
                    "node",
                ],
            ) && valid_id(&v["taskId"])
                && hash(&v["taskDigest"])
                && ["basis", "node"].iter().all(|k| !has(v, k) || hash(&v[k])) =>
        {
            if let Some(c) = v.get("checkpoint")
                && (!keys_only(c, &["path", "digest"])
                    || bounded_text(c.get("path"), 4096, false).is_err()
                    || s(&c["path"]).contains('\0')
                    || !hash(&c["digest"]))
            {
                return None;
            }
            Some(v.clone())
        }
        _ => None,
    }
}
fn progress_check(v: &Value) -> Option<Value> {
    if !keys_only(
        v,
        &[
            "action",
            "objective",
            "expectedEvidence",
            "targetTaskId",
            "execution",
        ],
    ) || !matches!(
        s(&v["action"]),
        "feasibility" | "apply-lemma" | "construction-check"
    ) || !valid_id(&v["targetTaskId"])
    {
        return None;
    }
    let mut result = pick(v, &["action", "targetTaskId"]);
    for key in ["objective", "expectedEvidence"] {
        result[key] = bounded_text(v.get(key), 2000, true).ok()?.into()
    }
    if let Some(x) = v.get("execution") {
        result["execution"] = execution(x)?
    }
    Some(result)
}
pub(super) fn progress(v: &Value) -> Result<Option<Value>> {
    let Some(d) = v.get("progressReview") else {
        return Ok(None);
    };
    let code = "math_plan_progress_review_invalid";
    if !d.is_object() || !nonempty(&d["id"]) || !nonempty(&d["reason"]) {
        return Err(exception(format!(
            "{code}: provide the presented id, reason and nextChecks."
        )));
    }
    let length = len(s(&d["reason"]));
    if length > 2000 {
        return Err(failure(
            code,
            "progressReview.reason",
            format!("Shorten the reason to at most 2000 characters (received {length})."),
        ));
    }
    let checks = list(&d["nextChecks"]);
    let parsed = checks
        .iter()
        .map(progress_check)
        .collect::<Option<Vec<_>>>()
        .filter(|v| (1..=32).contains(&v.len()))
        .ok_or_else(|| {
            exception(format!(
                "{code}: nextChecks require action, objective, expectedEvidence and targetTaskId."
            ))
        })?;
    Ok(Some(
        json!({"id":d["id"],"reason":trim(s(&d["reason"])),"nextChecks":parsed}),
    ))
}
pub(super) fn next_checks(v: &Value) -> Result<Option<Value>> {
    let Some(d) = v.get("nextCheckDecisions") else {
        return Ok(None);
    };
    let code = "math_plan_next_check_decisions_invalid";
    let Some(items) = d.as_array().filter(|x| x.len() <= 32) else {
        return Err(exception(format!(
            "{code}: nextCheckDecisions must be an array of at most 32 decisions"
        )));
    };
    let mut result = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let fail = |field: &str, msg: String| {
            exception(format!("{code}: nextCheckDecisions[{i}]{field}: {msg}"))
        };
        if !item.is_object() {
            return Err(fail("", type_error(Some(item), "object")));
        }
        let mut out = json!({});
        out["checkId"] =
            checked_string(item.get("checkId"), hash).map_err(|m| fail(".checkId", m))?;
        out["outcomeDeliveryId"] = bounded_text(item.get("outcomeDeliveryId"), usize::MAX, false)
            .map_err(|m| fail(".outcomeDeliveryId", m))?
            .into();
        let field = item.get("action");
        let options = "'continue' | 'revise' | 'stop'";
        if !matches!(
            field.and_then(Value::as_str),
            Some("continue" | "revise" | "stop")
        ) {
            let msg = if let Some(name) = field.and_then(Value::as_str) {
                format!("Invalid enum value. Expected {options}, received '{name}'")
            } else {
                type_error(field, options)
            };
            return Err(fail(".action", msg));
        }
        out["action"] = item["action"].clone();
        out["reason"] = bounded_text(item.get("reason"), 2000, true)
            .map_err(|m| fail(".reason", m))?
            .into();
        if has(item, "counterEvidenceDeliveryId") {
            out["counterEvidenceDeliveryId"] =
                bounded_text(item.get("counterEvidenceDeliveryId"), 2000, true)
                    .map_err(|m| fail(".counterEvidenceDeliveryId", m))?
                    .into()
        }
        if let Some(m) = unknown(
            item,
            &[
                "checkId",
                "outcomeDeliveryId",
                "action",
                "reason",
                "counterEvidenceDeliveryId",
            ],
        ) {
            return Err(fail("", m));
        }
        result.push(out)
    }
    let mut ids = HashSet::new();
    if result.iter().any(|r| !ids.insert(s(&r["checkId"]))) {
        return Err(exception(format!(
            "{code}: each checkId must appear once in nextCheckDecisions"
        )));
    }
    Ok(Some(result.into()))
}
