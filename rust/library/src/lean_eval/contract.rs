//! Normalize the public statement and independently recompute its binding hashes.
use super::{Result, Value, digest, json};
use crate::trim;
use std::collections::HashSet;

fn required<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value
        .as_str()
        .map(trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Mathematics problemContract.{field} is required"))
}
fn list(value: &Value, field: &str) -> Result<Value> {
    let array = value
        .as_array()
        .ok_or_else(|| format!("Mathematics problemContract.{field} must be an array"))?;
    let mut seen = HashSet::new();
    let mut values = Vec::new();
    for (i, v) in array.iter().enumerate() {
        let s = required(v, &format!("{field}[{i}]"))?;
        values.push(s);
        seen.insert(s);
    }
    if values.len() != seen.len() {
        return Err(format!(
            "Mathematics problemContract.{field} must be unique"
        ));
    }
    if field == "acceptanceCriteria" && values.is_empty() {
        return Err("Mathematics problemContract.acceptanceCriteria must not be empty".into());
    }
    Ok(json!(values))
}
fn hash(value: &Value, field: &str) -> Result<String> {
    let s = required(value, field)?.to_lowercase();
    if !crate::catalog::digest(&s) {
        return Err(format!(
            "Mathematics problemContract.{field} must be SHA-256"
        ));
    }
    Ok(s)
}
fn normalize(input: &Value) -> Result<Value> {
    let mut out = json!({});
    for field in ["problemId", "informalStatement", "formalStatement"] {
        out[field] = json!(required(&input[field], field)?);
    }
    let optional = |field: &str| input[field].as_str().map(trim).filter(|s| !s.is_empty());
    if let Some(negation) = optional("formalNegationStatement") {
        out["formalNegationStatement"] = json!(negation);
    }
    out["assumptions"] = list(&input["assumptions"], "assumptions")?;
    for field in ["statementHash", "leanStatementHash"] {
        out[field] = json!(hash(&input[field], field)?);
    }
    if optional("formalNegationStatement").is_some() != optional("leanNegationHash").is_some() {
        return Err("Mathematics problemContract formal negation statement and hash must be supplied together".into());
    }
    if optional("leanNegationHash").is_some() {
        out["leanNegationHash"] = json!(hash(&input["leanNegationHash"], "leanNegationHash")?)
    }
    for field in ["knownTraps", "acceptanceCriteria"] {
        out[field] = list(&input[field], field)?;
    }
    let manifest = |field: &str| -> Result<Option<&str>> {
        if let Some(v) = input.get(field)
            && !v.is_null()
            && !v.is_string()
        {
            return Err(format!("input.{field}?.trim is not a function"));
        }
        Ok(optional(field))
    };
    let id = manifest("officialManifestId")?;
    let pin = manifest("officialManifestHash")?;
    if id.is_some() != pin.is_some() {
        return Err(
            "Mathematics problemContract official manifest id and hash must be supplied together"
                .into(),
        );
    }
    out["officialVerificationCommand"] = json!(required(
        &input["officialVerificationCommand"],
        "officialVerificationCommand"
    )?);
    if let Some(id) = id {
        out["officialManifestId"] = json!(id);
        out["officialManifestHash"] = json!(hash(
            &input["officialManifestHash"],
            "officialManifestHash"
        )?);
    }
    Ok(out)
}
pub(super) fn verify(input: &Value, problem: &Value) -> Result<Value> {
    let contract = normalize(input)
        .map_err(|e| format!("LeanEval bootstrap receipt contract is invalid: {e}"))?;
    for (kind, statement, hash) in [
        ("informal-statement", "informalStatement", "statementHash"),
        ("lean-statement", "formalStatement", "leanStatementHash"),
        (
            "lean-negation",
            "formalNegationStatement",
            "leanNegationHash",
        ),
    ] {
        if let Some(s) = contract.get(statement) {
            let payload = json!({"schema":format!("deepscientist.mathematics.{kind}.v1"),"statement":s,"assumptions":contract["assumptions"]});
            if contract[hash] != digest(payload.to_string()) {
                return Err(if kind == "lean-negation" {
                    "LeanEval bootstrap receipt contract negation hash is not canonical"
                } else {
                    "LeanEval bootstrap receipt contract statement hashes are not canonical"
                }
                .into());
            }
        }
    }
    if &contract["problemId"] != problem {
        return Err(
            "LeanEval bootstrap receipt contract problemId does not match the receipt problemId"
                .into(),
        );
    }
    Ok(contract)
}
