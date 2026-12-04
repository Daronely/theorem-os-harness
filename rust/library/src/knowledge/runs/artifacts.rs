//! Verify inline and segmented declaration archives before reading any source object.
use super::*;
use crate::{
    knowledge::{archive::locate, schema},
    trim,
};
use theoremos_lean::declarations::{masked, whitespace, without_comments};
fn failure(code: &str) -> String {
    format!("math_declaration_artifact_{code}")
}
pub(super) fn same(v: &Value, state: &Value) -> bool {
    v["runId"] == state["runId"]
        && v["problemReceiptDigest"] == state["problem"]["receiptDigest"]
        && v["environmentDigest"] == state["environmentDigest"]
}
pub(crate) fn checked(value: &Value, state: &Value) -> Result<Value> {
    let artifact =
        schema::parse_root("artifact", value).ok_or_else(|| error("declarations_invalid"))?;
    let mut identity = artifact.clone();
    identity.as_object_mut().unwrap().shift_remove("id");
    let declaration = &artifact["declaration"];
    let mut declared = json!({"file":declaration["file"],"name":declaration["name"],"type":declaration["type"],"declarationHash":artifact["declarationHash"]});
    if let Some(kind) = declaration.get("kind") {
        declared["kind"] = kind.clone();
    }
    if digest_json(&identity) != artifact["id"]
        || digest_json(&declared) != artifact["declarationDigest"]
    {
        return Err(failure("identity_changed"));
    }
    let verification = &artifact["proof"]["verification"];
    let results = arr(&verification["results"]);
    if verification["schema"] != "deepscientist.mathematics.verification-batch/v1"
        || verification["status"] != "kernel_verified"
        || !oid(&verification["targetCommit"])
        || results.len() != 1
    {
        return Err(failure("receipt_mismatch"));
    }
    let r = &results[0];
    if r["status"] != "kernel_verified"
        || !truthy(&r["receiptId"])
        || r["targetCommit"] != verification["targetCommit"]
        || r["proofPath"] != declaration["file"]
        || r["theoremName"] != declaration["name"]
        || r["statementHash"] != artifact["declarationDigest"]
        || r["leanStatementHash"] != artifact["declarationDigest"]
        || r["claim"] != "statement"
        || r["sourceDeclarationHash"] != artifact["declarationHash"]
        || truthy(&r["cleanupError"])
        || r["sorryCount"] != 0
        || r["admitCount"] != 0
        || !r["axioms"].is_array()
        || arr(&r["axioms"]).iter().any(|a| {
            !matches!(
                a.as_str().map(trim),
                Some("Classical.choice" | "Quot.sound" | "choice" | "propext")
            )
        })
    {
        return Err(failure("receipt_mismatch"));
    }
    if let Some(refs) = artifact.get("references").filter(|r| truthy(r))
        && (refs["sourceCommit"] != artifact["proof"]["commit"]
            || refs["environmentDigest"] != artifact["environmentDigest"]
            || refs["root"]["file"] != declaration["file"]
            || refs["root"]["name"] != declaration["name"]
            || !refs["statement"].is_array()
            || !refs["proof"].is_array()
            || arr(&refs["statement"])
                .iter()
                .chain(arr(&refs["proof"]))
                .any(|r| r["file"].as_str().is_none_or(|f| !allowed(f))))
    {
        return Err(failure("references_mismatch"));
    }
    if !same(&artifact, state) {
        return Err(failure("manifest_identity_changed"));
    }
    Ok(artifact)
}
pub(crate) fn selected_records(directory: &Path, state: &Value) -> Result<Vec<Value>> {
    let file = directory.join("declarations.json");
    io::canonical(&file)?;
    if !file.exists() {
        return Ok(Vec::new());
    }
    let text = io::text(&file, LIMIT)?;
    records(&file, state, &text)
}
fn records(file: &Path, state: &Value, text: &str) -> Result<Vec<Value>> {
    let invalid = || failure("manifest_identity_changed");
    let value: Value = serde_json::from_str(text).map_err(|_| error("declarations_invalid"))?;
    if !same(&value, state) {
        return Err(invalid());
    }
    if value["schema"] == "theorem-os.declaration-artifacts.v1" {
        let items = value["artifacts"]
            .as_array()
            .filter(|v| v.len() <= 4096)
            .ok_or_else(invalid)?;
        return items.iter().map(|v| checked(v, state)).collect();
    }
    let head = schema::parse_root("artifactHead", &value).ok_or_else(invalid)?;
    let mut current = head["head"].as_str().map(str::to_owned);
    let mut seen = HashSet::new();
    let mut ids = HashSet::new();
    let mut batches = vec![];
    let mut count = 0;
    let total = head["count"].as_f64().unwrap() as usize;
    while let Some(sha) = current {
        if !seen.insert(sha.clone()) {
            return Err(failure("segment_cycle"));
        }
        let segment = file
            .with_file_name("declarations.d")
            .join(format!("{sha}.json"));
        io::canonical(&segment)?;
        if segment
            .metadata()
            .map_err(|_| error("declarations_invalid"))?
            .len()
            > LIMIT as u64
        {
            return Err(failure("segment_too_large"));
        }
        let text = io::text(&segment, LIMIT)?;
        if hash(&text) != sha {
            return Err(failure("segment_changed"));
        }
        let value = serde_json::from_str(&text).map_err(|_| error("declarations_invalid"))?;
        let segment = schema::parse_root("artifactSegment", &value)
            .filter(|s| same(s, state))
            .ok_or_else(invalid)?;
        let batch = arr(&segment["artifacts"])
            .iter()
            .map(|v| checked(v, state))
            .collect::<Result<Vec<_>>>()?;
        count += batch.len();
        if count > total
            || batch
                .iter()
                .any(|a| !ids.insert(a["id"].as_str().unwrap().to_owned()))
        {
            return Err(invalid());
        }
        batches.push(batch);
        current = segment["previous"].as_str().map(str::to_owned);
    }
    if count != total {
        return Err(invalid());
    }
    Ok(batches.into_iter().rev().flatten().collect())
}
fn signature(ty: &str, names: [&str; 3]) -> (String, bool) {
    let original = || (ty.to_owned(), false);
    let mask = masked(ty);
    let Some(start) = mask.find(|c| !whitespace(c)) else {
        return original();
    };
    let name_start = start
        + if mask[start..].starts_with("_root_.") {
            7
        } else {
            0
        };
    let name = names
        .into_iter()
        .map(|n| n.strip_prefix("_root_.").unwrap_or(n))
        .find(|n| {
            mask[name_start..].strip_prefix(n).is_some_and(|after| {
                after.starts_with(".{")
                    || after
                        .chars()
                        .next()
                        .is_some_and(|c| whitespace(c) || ":([{⦃".contains(c))
            })
        });
    let mut start = name.map_or(start, |n| name_start + n.len());
    let universe = name.is_some() && mask[start..].starts_with(".{");
    if universe {
        let Some(end) = mask[start + 2..].find('}') else {
            return original();
        };
        if !mask[start + 2..start + 2 + end]
            .split(',')
            .all(|v| crate::terms::re!(r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*$").is_match(trim(v)))
        {
            return original();
        }
        start += end + 3;
    }
    let mut close = vec![];
    for (at, c) in mask[start..].char_indices() {
        let pos = start + at;
        if close.is_empty() && c == ':' && !mask[pos..].starts_with(":=") {
            let binders = without_comments(&ty[start..pos]);
            let body = ty[pos + 1..].trim_end_matches(whitespace);
            if trim(body).is_empty() {
                return original();
            }
            let multi = body.contains(['\r', '\n']);
            let body = if multi {
                body
            } else {
                body.trim_start_matches(whitespace)
            };
            if universe {
                return (ty.to_owned(), true);
            }
            return (
                if trim(&binders).is_empty() {
                    body.to_owned()
                } else {
                    format!(
                        "∀ {},{}{body}",
                        trim(&binders),
                        if multi { "" } else { " " }
                    )
                },
                false,
            );
        }
        if close.last() == Some(&c) {
            close.pop();
        } else if let Some(closing) = match c {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '⦃' => Some('⦄'),
            '⟨' if !close.is_empty() => Some('⟩'),
            _ => None,
        } {
            close.push(closing);
        } else if close.is_empty() && !whitespace(c) {
            return original();
        }
    }
    original()
}
pub(super) struct TeamOrigin<'a> {
    pub archive: &'a str,
    pub task_id: &'a Value,
    pub provenance: Value,
}
pub(super) fn candidate(
    reader: &mut Reader,
    state: &Value,
    artifact: &Value,
    file: &Path,
    digest: &str,
    builder: &mut Builder,
    team: Option<TeamOrigin>,
) -> Result<()> {
    let declaration = &artifact["declaration"];
    let proof = &artifact["proof"];
    let name = text(declaration, "name")?;
    let path = text(declaration, "file")?;
    let files = reader.files(state, proof, path, team.as_ref().map(|t| t.archive))?;
    let source = files[path].as_str().unwrap();
    let location = locate(source, name)?;
    let definition = declaration["kind"] == "definition";
    let kind_matches = if definition {
        team.is_some()
            && crate::terms::re!(r"^(?:def|abbrev)\s")
                .is_match(&source[location.start..location.body])
    } else {
        location.kind == "theorem"
    };
    if !kind_matches || hash(&location.declaration_type) != artifact["declarationHash"] {
        return Err(error("declaration_receipt_mismatch"));
    }
    let refs = &artifact["references"];
    if arr(&refs["statement"])
        .iter()
        .chain(arr(&refs["proof"]))
        .any(|r| r["file"].as_str().is_none_or(|f| !files.contains_key(f)))
    {
        return Err(error("reference_mismatch"));
    }
    let (ty, header) = signature(
        text(declaration, "type")?,
        [name, &location.name, &location.qualified_name],
    );
    let original = arr(&state["problem"]["targets"]).iter().any(|t| {
        t["proofPath"] == path
            && t["theoremName"].as_str().is_some_and(|v| {
                v.trim_start_matches("_root_.") == name.trim_start_matches("_root_.")
            })
    });
    let description = declaration["description"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Independently checked declaration {name}"));
    let details = json!({"name":name,"file":path,"type":ty,"typeKind":if header{"source-header"}else{"closed-task-type"},"kind":if definition{"definition"}else if original{"goal"}else{"lemma"},
        "description":description,"premises":arr(&declaration["premises"]),"dependencies":{"statement":arr(&refs["statement"]),"proof":arr(&refs["proof"]),"tasks":[],
        "coverage":if truthy(refs)&&!truthy(&refs["scope"]){"recorded"}else{"unavailable"}}});
    let mut origin = json!({"kind":"solver-check","source":file,"sourceDigest":digest,"sourceCommit":proof["commit"],"checkedCommit":proof["verification"]["targetCommit"],
        "runId":state["runId"],"environmentDigest":state["environmentDigest"],"problemReceiptDigest":state["problem"]["receiptDigest"],"problemId":state["problem"]["contract"]["problemId"],
        "receiptIds":arr(&proof["verification"]["results"]).iter().map(|v|&v["receiptId"]).collect::<Vec<_>>()});
    if let Some(team) = team {
        origin["taskId"] = team.task_id.clone();
        origin["teamDelivery"] = team.provenance;
    }
    let context = builder.context(files);
    builder.add(
        details,
        &context,
        &source[location.start..location.end],
        &origin,
    );
    Ok(())
}
pub(super) fn import(reader: &mut Reader, state: &Value, file: &Path, builder: &mut Builder) {
    let items = (|| {
        let text = io::text(file, LIMIT)?;
        io::canonical(file)?;
        let records = records(file, state, &text)?;
        if io::text(file, LIMIT)? != text {
            return Err(error("declarations_changed"));
        }
        Ok((records, hash(&text)))
    })();
    match items{
        Ok((items,digest))=>for artifact in items{if let Err(reason)=candidate(reader,state,&artifact,file,&digest,builder,None){
            builder.skipped.push(json!({"source":file,"name":artifact["declaration"]["name"],"reason":if reason.starts_with("math_knowledge_"){reason}else{error("declaration_invalid")}}));
        }},
        Err(reason)=>builder.skipped.push(json!({"source":file,"reason":if reason.starts_with("math_knowledge_")||reason.starts_with("math_declaration_artifact_"){
            reason}else{error("declarations_invalid")}})),
    }
}
