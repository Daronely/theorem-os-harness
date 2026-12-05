use super::{
    INVALID, ReadError, Result, Value, json,
    mutations::{commit, expected_revision, now, operation, owned, request_id, revision, touch},
    object, read_record,
    reads::{names, rows, stored_release, view},
    segment, text,
};
use crate::record_file::write_record;
use std::path::Path;

pub(crate) fn withdraw(
    data: &Path,
    owner: &str,
    id: &str,
    version: Option<&str>,
    mut input: Value,
) -> Result<Value> {
    if let Some(version) = version {
        object(&input, &["requestId", "expectedRevision"])?;
        input["version"] = version.into();
    }
    object(&input, &["requestId", "expectedRevision", "version"])?;
    let expected = expected_revision(&input["expectedRevision"])?;
    input["expectedRevision"] = expected.into();
    let request = request_id(&input["requestId"])?;
    let version = input.get("version").map(text).transpose()?;
    if version.is_some_and(|version| !segment(version, true)) {
        return Err(INVALID);
    }
    let action = json!({"action":"withdraw", "value": input});
    let mut asset = owned(data, owner, id)?;
    let result = if let Some(result) = operation(&asset, request, &action)? {
        result
    } else {
        revision(&asset, expected)?;
        let selected = if let Some(version) = version {
            if !rows(&asset["versions"])
                .iter()
                .any(|registered| registered == version)
            {
                return Err(ReadError::Http(404, "发布版本不存在。"));
            }
            vec![Value::from(version)]
        } else {
            let mut selected = rows(&asset["versions"]).to_vec();
            for filename in names(&data.join("research/assets").join(id).join("releases"))? {
                if let Some(version) = filename.strip_suffix(".json").filter(|v| segment(v, true)) {
                    selected.push(stored_release(data, id, version)?["version"].clone());
                }
            }
            asset["visibility"] = "private".into();
            selected
        };
        let mut withdrawn = rows(&asset["withdrawn"]).to_vec();
        for entry in selected {
            if !withdrawn.contains(&entry) {
                withdrawn.push(entry);
            }
        }
        asset["withdrawn"] = json!(withdrawn);
        touch(&mut asset)?;
        let result = view(data, &asset, owner)?;
        if asset["operations"]
            .as_object()
            .is_some_and(|ops| ops.len() >= 1024)
        {
            return Err(ReadError::Http(
                409,
                "此资产的修改记录已达上限，请派生新资产。",
            ));
        }
        // Mark pending requests failed first so a restart cannot publish a withdrawn draft.
        cancel_pending(data, id, version, &result["updatedAt"])?;
        commit(data, &mut asset, request, &action, result)?
    };
    Ok(result)
}

fn cancel_pending(data: &Path, id: &str, version: Option<&str>, time: &Value) -> Result<()> {
    // Cancel persisted requests as well as those already claimed by a worker.
    let publications = data.join("research/publications");
    for filename in names(&publications)? {
        if !filename
            .strip_suffix(".json")
            .is_some_and(|key| segment(key, false))
        {
            continue;
        }
        let path = publications.join(filename);
        let Some(mut publication) = read_record(&path)? else {
            continue;
        };
        let view = &mut publication["view"];
        if view["assetId"] == id
            && version.is_none_or(|version| view["version"] == version)
            && view["createdAt"].as_str() <= time.as_str()
            && matches!(view["status"].as_str(), Some("queued" | "validating"))
        {
            view["status"] = "failed".into();
            view["reason"] = "发布已撤回。".into();
            view["updatedAt"] = now().into();
            write_record(&path, &publication)?;
        }
    }
    Ok(())
}
