//! Rebuild the writer and auditor obligations of each accepted batch from its archived outline.
use super::{
    Result,
    alignment::{self, Quoted},
    markdown, roles, text,
};
use crate::{
    io,
    knowledge::{archive::arr, schema::parse_root},
    terms::re,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use theoremos_lean::{configuration::canonical_json, image::hash};

const INVALID: &str = "informalization_evidence_invalid";
mod publish;
pub use publish::publish_reviewed;
pub(super) fn incidental(name: &str) -> bool {
    re!(r"^(?:Lean|Mathlib\.Tactic|Mathlib\.Meta|Mathlib\.Util|Aesop|Qq|Batteries\.Tactic|Std\.Tactic|Linarith|Polyrith)(?:\.|$)").is_match(name)
}
fn fields(v: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|&k| v.get(k).map(|v| (k.to_owned(), v.clone())))
            .collect(),
    )
}
fn digest(v: &Value) -> String {
    hash(canonical_json(v))
}
struct Archive<'a> {
    evidence: &'a Value,
    outline: &'a Value,
    units: HashMap<&'a str, &'a Value>,
    accepted: HashMap<String, Value>,
    aligned: bool,
    outlined: bool,
}
impl Archive<'_> {
    fn batch_input(&self, batch: &Value) -> Result<Value> {
        let units = arr(&batch["declarations"])
            .iter()
            .map(|n| self.units.get(text(n)).copied().ok_or(INVALID))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let inside: HashSet<_> = units.iter().map(|u| text(&u["name"])).collect();
        let mut outside = HashSet::new();
        let mut used = HashSet::new();
        let mut members = Vec::new();
        for unit in &units {
            let mut member = fields(
                unit,
                &[
                    "kind",
                    "file",
                    "signature",
                    "source",
                    "statementDependencies",
                    "proofDependencies",
                    "externalTruncated",
                    "goals",
                ],
            );
            member["declaration"] = unit["name"].clone();
            for name in arr(&unit["proofDependencies"])
                .iter()
                .chain(arr(&unit["statementDependencies"]))
            {
                if !inside.contains(text(name)) {
                    outside.insert(text(name));
                }
            }
            member["mustCite"] = arr(&unit["proofDependencies"])
                .iter()
                .filter(|n| {
                    **n != unit["name"]
                        && self
                            .units
                            .get(text(n))
                            .is_some_and(|d| d["kind"] == "theorem")
                })
                .cloned()
                .collect();
            member["citableLibrary"] = arr(&unit["external"])
                .iter()
                .filter(|n| !incidental(text(n)))
                .cloned()
                .collect();
            used.extend(arr(&unit["external"]).iter().map(text));
            members.push(member);
        }
        let mut outside = outside.into_iter().collect::<Vec<_>>();
        outside.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let mut dependencies = Vec::new();
        for name in outside {
            let unit = self.units.get(name).ok_or(INVALID)?;
            let section = self.accepted.get(name).unwrap_or(&Value::Null);
            dependencies.push(json!({"declaration":name,"kind":unit["kind"],"signature":unit["signature"],"title":section["title"],"statement":section["statement"]}));
        }
        let library = arr(&self.outline["library"])
            .iter()
            .filter(|t| {
                used.contains(text(&t["name"]))
                    && t["kind"] == "theorem"
                    && !incidental(text(&t["name"]))
            })
            .take(400)
            .map(|t| fields(t, &["name", "module", "signature"]))
            .collect::<Vec<_>>();
        let files = arr(&self.evidence["sources"])
            .iter()
            .map(|s| json!({"module":s["module"],"path":format!("proof/{}",text(&s["file"]))}))
            .collect::<Vec<_>>();
        let mut body = fields(
            self.evidence,
            &[
                "protocol",
                "language",
                "alignment",
                "explanationPolicy",
                "outlinePolicy",
            ],
        );
        body["target"] = self.outline["target"].clone();
        body["units"] = json!(members);
        body["batch"] = fields(batch, &["index", "count", "final"]);
        body["dependencies"] = json!(dependencies);
        body["library"] = json!(library);
        body["files"] = json!(files);
        if self.outlined {
            body["declarations"] = arr(&self.outline["units"])
                .iter()
                .map(|u| u["name"].clone())
                .collect();
        }
        Ok(body)
    }
    fn audit_input(&self, batch: &Value, writer: &Value) -> Result<Value> {
        let mut body = self.batch_input(batch)?;
        body["schema"] = json!("theorem-os.informalization-audit-input.v1");
        body["explanation"] = fields(writer, &["sections", "overview"]);
        if self.outlined {
            body["explanation"]["route"] = writer["route"].clone();
        }
        if self.aligned {
            let head = self.evidence["alignment"] != "lean-phrase-alignment-v1";
            body["stepGoals"]=arr(&writer["sections"]).iter().map(|s|{
                let unit=self.units.get(text(&s["declaration"])).unwrap_or(&&Value::Null);
                let source=text(&unit["source"]).replace("\r\n","\n");
                let (places,_)=Quoted::new(&source).place(&s["proof"]);
                json!({"declaration":s["declaration"],"steps":places.iter().map(|p|alignment::goals(unit,&source,p,head)).collect::<Vec<_>>()})
            }).collect();
        }
        body["inputDigest"] = json!(digest(&body));
        Ok(body)
    }
}
fn role_archive<'a>(request: &'a Value, outline: &'a Value, accepted: &[Value]) -> Archive<'a> {
    Archive {
        evidence: request,
        outline,
        units: arr(&outline["units"])
            .iter()
            .map(|u| (text(&u["name"]), u))
            .collect(),
        accepted: accepted
            .iter()
            .map(|s| (text(&s["declaration"]).to_owned(), s.clone()))
            .collect(),
        aligned: request.get("alignment").is_some(),
        outlined: request.get("outlinePolicy").is_some(),
    }
}
pub fn writer_input(
    request: &Value,
    outline: &Value,
    batch: &Value,
    accepted: &[Value],
    checkpoint: &Value,
) -> Result<Value> {
    let mut body = role_archive(request, outline, accepted).batch_input(batch)?;
    body["schema"] = "theorem-os.informalization-write-input.v1".into();
    body["round"] = checkpoint["rounds"].clone();
    body["problemStatement"] = request["statement"].clone();
    body["feedback"] = checkpoint["feedback"].clone();
    body["previousOutput"] = checkpoint["previous"].clone();
    body["inputDigest"] = digest(&body).into();
    Ok(body)
}
pub fn audit_input(
    request: &Value,
    outline: &Value,
    batch: &Value,
    accepted: &[Value],
    writer: &Value,
) -> Result<Value> {
    role_archive(request, outline, accepted).audit_input(batch, writer)
}
pub fn parse_role_output(role: &str, request: &Value, output: &Value) -> Option<Value> {
    let aligned = if request.get("alignment").is_some() {
        "Aligned"
    } else {
        ""
    };
    let outlined = if request.get("outlinePolicy").is_some() {
        "Outlined"
    } else {
        ""
    };
    let kind = if role == "write" { "Writer" } else { "Audit" };
    parse_root(&format!("informal{kind}{aligned}{outlined}"), output)
}
pub fn writer_submission_rejections(input: &Value, writer: &Value) -> Vec<String> {
    if writer["inputDigest"] != input["inputDigest"] {
        return vec!["inputDigest must equal INPUT.inputDigest".into()];
    }
    let declarations = arr(&input["units"])
        .iter()
        .map(|u| text(&u["declaration"]))
        .collect::<Vec<_>>();
    if !arr(&writer["sections"])
        .iter()
        .map(|s| text(&s["declaration"]))
        .eq(declarations.iter().copied())
    {
        return vec![format!(
            "Explain exactly these declarations, in order: {}",
            declarations.join(", ")
        )];
    }
    if let Err(reason) = validate_writer(
        input,
        writer,
        &input["inputDigest"],
        input.get("alignment").is_some(),
        input.get("outlinePolicy").is_some(),
    ) {
        return vec![reason];
    }
    roles::formula_rejections(input, writer)
}
fn validate_writer(
    input: &Value,
    writer: &Value,
    expected: &Value,
    aligned: bool,
    outlined: bool,
) -> Result<()> {
    if writer["inputDigest"] != *expected
        || !arr(&writer["sections"])
            .iter()
            .map(|s| &s["declaration"])
            .eq(arr(&input["units"]).iter().map(|s| &s["declaration"]))
    {
        return Err("The output must match the current input digest and declaration order".into());
    }
    let final_batch = input["batch"]["final"] == true;
    if final_batch == writer["overview"].is_null() {
        return Err(if final_batch {
            "Set overview to a nonempty explanation because batch.final is true"
        } else {
            "Set overview to null because batch.final is false"
        }
        .into());
    }
    if outlined {
        let route = &writer["route"];
        if final_batch == route.is_null() {
            return Err(if final_batch {
                "Set route to an array of mathematical claims because batch.final is true"
            } else {
                "Set route to null because batch.final is false"
            }
            .into());
        }
        if arr(route)
            .iter()
            .flat_map(|s| arr(&s["declarations"]))
            .any(|n| !arr(&input["declarations"]).contains(n))
            || !route.is_null()
                && arr(route)
                    .last()
                    .is_none_or(|s| !arr(&s["declarations"]).contains(&input["target"]))
        {
            return Err("Route claims must cite only INPUT.declarations, and the final claim must cite INPUT.target".into());
        }
    }
    for (section, unit) in arr(&writer["sections"]).iter().zip(arr(&input["units"])) {
        let name = text(&unit["declaration"]);
        let steps = arr(&section["proof"]);
        if steps.is_empty() && unit["kind"] == "theorem" {
            return Err(format!("{name}: include at least one proof step"));
        }
        let source = text(&unit["source"]).replace("\r\n", "\n");
        let quote = Quoted::new(&source);
        let (places, _) = quote.place(&section["proof"]);
        let links = |prose: &Value, list: &Value, p: &[alignment::Span]| {
            arr(list).iter().all(|l| {
                text(prose).contains(text(&l["text"]))
                    && quote.within(text(&l["lean"]), p).is_some()
            })
        };
        if aligned {
            let end = if unit["kind"] == "theorem" {
                alignment::signature(&alignment::masked(&source))
            } else {
                source.len()
            };
            if unit["kind"] == "theorem" && arr(&section["statementLinks"]).is_empty()
                || !links(
                    &section["statement"],
                    &section["statementLinks"],
                    std::slice::from_ref(&(0..end)),
                )
            {
                return Err(format!(
                    "{name}: include a statement link whose text is copied exactly from statement and whose Lean excerpt is copied from the signature"
                ));
            }
        }
        let owned = arr(&unit["statementDependencies"])
            .iter()
            .chain(arr(&unit["proofDependencies"]))
            .map(text)
            .collect::<HashSet<_>>();
        let library = arr(&unit["citableLibrary"])
            .iter()
            .map(text)
            .collect::<HashSet<_>>();
        let mut cited = HashSet::new();
        for (index, (step, p)) in steps.iter().zip(places).enumerate() {
            if p.len() != arr(&step["lean"]).len() {
                return Err(format!(
                    "{name}: copy each Lean quote in proof step {} from the frozen source in proof order",
                    index + 1
                ));
            }
            if aligned && !links(&step["text"], &step["links"], &p) {
                return Err(format!(
                    "{name}: every link in proof step {} must quote text verbatim from that step's text field and Lean from that step's lean array. Set links to [] if no optional proof links are needed",
                    index + 1
                ));
            }
            for dependency in arr(&step["uses"]).iter().map(text) {
                let citable = owned.contains(dependency)
                    || library.contains(dependency)
                    || unit["externalTruncated"] == true
                        && crate::formalization::refinement("simple-name", &json!(dependency));
                if !citable {
                    return Err(format!(
                        "{name}: {dependency} is not a citable dependency; omit it from uses"
                    ));
                }
                cited.insert(dependency);
            }
        }
        if let Some(missing) = arr(&unit["mustCite"])
            .iter()
            .find(|n| !cited.contains(text(n)))
        {
            return Err(format!(
                "{name}: cite {} in the relevant proof step's uses",
                text(missing)
            ));
        }
    }
    Ok(())
}
fn metrics(units: &Value, sections: &[Value]) -> Value {
    let mut total = 0;
    let mut covered = 0;
    for u in arr(units) {
        let source = alignment::normalized(text(&u["source"]));
        let mut marks = vec![false; source.len()];
        if let Some(section) = sections.iter().find(|s| s["declaration"] == u["name"]) {
            for excerpt in arr(&section["proof"]).iter().flat_map(|s| arr(&s["lean"])) {
                let q = alignment::normalized(text(excerpt));
                if !q.is_empty()
                    && let Some(at) = source.find(&q)
                {
                    marks[at..at + q.len()].fill(true);
                }
            }
        }
        for (at, c) in source.char_indices().filter(|(_, c)| *c != ' ') {
            total += c.len_utf16();
            if marks[at] {
                covered += c.len_utf16();
            }
        }
    }
    let steps = sections
        .iter()
        .flat_map(|s| arr(&s["proof"]))
        .collect::<Vec<_>>();
    json!({"declarations":sections.len(),"steps":steps.len(),"citations":steps.iter().map(|s|arr(&s["uses"]).len()).sum::<usize>(),
        "excerptCoverage":if total==0{0.0}else{((covered as f64/total as f64)*1000.).round()/1000.}})
}
fn render_sections(evidence: &Value, sections: &[Value]) -> Result<String> {
    let last = &arr(&evidence["batches"]).last().ok_or(INVALID)?["writer"];
    markdown::render(&json!({
        "language": evidence["language"], "outline": evidence["outline"], "sections": sections,
        "overview": last["overview"], "route": last["route"],
        "provenance": fields(evidence, &["sources", "toolchain", "mathlibRevision"]),
    }))
}
pub fn verify(value: &Value) -> Result<(Value, String)> {
    let e = parse_root("informalEvidence", value).ok_or(INVALID)?;
    let outline = &e["outline"];
    let auditors = arr(&e["auditors"]);
    if digest(outline) != e["outlineDigest"]
        || outline["target"] != e["target"]
        || auditors
            .iter()
            .map(|a| text(&a["id"]))
            .collect::<HashSet<_>>()
            .len()
            != auditors.len()
        || e.get("formalization").is_some()
            && e["statementSha256"] != e["formalization"]["originalSha256"]
    {
        return Err(INVALID.into());
    }
    let units = arr(&outline["units"]);
    let aligned = e.get("alignment").is_some();
    let outlined = e.get("outlinePolicy").is_some();
    let suffix = format!(
        "{}{}",
        if aligned { "Aligned" } else { "" },
        if outlined { "Outlined" } else { "" }
    );
    let mut archive = Archive {
        evidence: &e,
        outline,
        units: units.iter().map(|u| (text(&u["name"]), u)).collect(),
        accepted: HashMap::new(),
        aligned,
        outlined,
    };
    let sizes = units
        .iter()
        .map(|u| (text(&u["name"]).to_owned(), text(&u["source"]).len()))
        .collect::<Vec<_>>();
    let batches = roles::batches(
        &sizes,
        alignment::u(&e["batching"]["maxUnits"]),
        alignment::u(&e["batching"]["maxSourceBytes"]),
    );
    if arr(&batches).len() != arr(&e["batches"]).len() {
        return Err(INVALID.into());
    }
    let mut sections = Vec::new();
    for (batch, record) in arr(&batches).iter().zip(arr(&e["batches"])) {
        let writer = &record["writer"];
        if record["index"] != batch["index"]
            || record["declarations"] != batch["declarations"]
            || parse_root(&format!("informalWriter{suffix}"), writer).is_none()
        {
            return Err(INVALID.into());
        }
        let audit = archive.audit_input(batch, writer)?;
        if validate_writer(
            &audit,
            writer,
            &record["writerInputDigest"],
            aligned,
            outlined,
        )
        .is_err()
            || !arr(&record["audits"])
                .iter()
                .map(|a| &a["auditorId"])
                .eq(auditors.iter().map(|a| &a["id"]))
        {
            return Err(INVALID.into());
        }
        for a in arr(&record["audits"]) {
            let v = &a["output"];
            if parse_root(&format!("informalAudit{suffix}"), v).is_none()
                || !roles::audit_rejections(&audit, v).is_empty()
                || !roles::approved(v)
            {
                return Err(INVALID.into());
            }
        }
        for s in arr(&writer["sections"]) {
            archive
                .accepted
                .insert(text(&s["declaration"]).into(), s.clone());
            sections.push(s.clone());
        }
    }
    if canonical_json(&metrics(&outline["units"], &sections)) != canonical_json(&e["metrics"]) {
        return Err(INVALID.into());
    }
    let markdown = render_sections(&e, &sections)?;
    if e["proofMarkdownSha256"] != hash(&markdown) {
        return Err(INVALID.into());
    }
    Ok((e, markdown))
}
pub fn read(directory: &Path) -> Result<(Value, String)> {
    let file = io::resolve(&directory.join("informalization.json"))?;
    let proof = io::resolve(&directory.join("proof.md"))?;
    let v = serde_json::from_str(&io::text(&file, 64_000_000)?).map_err(|e| e.to_string())?;
    let (v, md) = verify(&v)?;
    if io::text(&proof, 32_000_000)? != md {
        return Err("informalization_artifact_changed".into());
    }
    Ok((v, md))
}
