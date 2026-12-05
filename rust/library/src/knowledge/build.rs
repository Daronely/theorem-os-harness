//! Build new catalogs from explicit archives, preserving recorded identities across merges.
use super::{
    Result, accepted,
    archive::{Archive, COLLATOR, V1, digest_json},
};
use crate::{author::frozen, catalog::hash, io};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, path::Path};
use theoremos_lean::configuration::canonical_json;

pub(super) struct Builder {
    base: Value,
    entries: BTreeMap<String, Value>,
    pub count: usize,
    pub finding_count: usize,
    pub skipped: Vec<Value>,
}
impl Builder {
    pub(super) fn new(previous: Option<&str>) -> Result<Self> {
        Ok(Self::with_catalog(
            previous
                .map(|file| Archive::open(file, None)?.materialize())
                .transpose()?,
        ))
    }
    pub(super) fn with_catalog(previous: Option<Value>) -> Self {
        let mut base = previous.unwrap_or_else(|| {
            json!({"schema":V1,"evidence":"recorded-not-replayed","requiresFreshCheck":true,"entries":[],"contexts":{},"sources":{}})
        });
        let entries = std::mem::take(base["entries"].as_array_mut().unwrap())
            .into_iter()
            .map(|v| (v["id"].as_str().unwrap().into(), v))
            .collect();
        Self {
            base,
            entries,
            count: 0,
            finding_count: 0,
            skipped: vec![],
        }
    }
    pub fn context(&mut self, files: &Map<String, Value>) -> String {
        let mut context = Map::new();
        for (file, text) in files {
            let sha = hash(text.as_str().unwrap());
            context.insert(file.clone(), sha.clone().into());
            self.base["sources"]
                .as_object_mut()
                .unwrap()
                .entry(sha)
                .or_insert_with(|| text.clone());
        }
        let context = Value::Object(context);
        let sha = digest_json(&context);
        self.base["contexts"]
            .as_object_mut()
            .unwrap()
            .entry(sha.clone())
            .or_insert(context);
        sha
    }
    pub fn add(&mut self, mut details: Value, context: &str, declaration: &str, origin: &Value) {
        details["contextDigest"] = context.into();
        if let Some(env) = origin["environmentDigest"]
            .as_str()
            .filter(|v| !v.is_empty())
        {
            details["environmentDigest"] = env.into();
        }
        details["declaration"] = declaration.into();
        let id = digest_json(&details);
        let entry = self.entries.entry(id.clone()).or_insert_with(|| {
            details["id"] = id.into();
            details["provenance"] = json!([]);
            details
        });
        let origins = entry["provenance"].as_array_mut().unwrap();
        if !origins.contains(origin) {
            origins.push(origin.clone());
        }
        self.count += 1;
    }
    pub fn finding(&mut self, mut value: Value, origin: Value) -> Result<()> {
        let mut scope = value["scope"].clone();
        scope["dependencies"]
            .as_array_mut()
            .ok_or("math_knowledge_run_finding_invalid")?
            .sort_by(|a, b| COLLATOR.compare(&canonical_json(a), &canonical_json(b)));
        value["scopeDigest"] = digest_json(&scope).into();
        value["id"] = digest_json(&value).into();
        value["provenance"] = json!([origin]);
        let mut parsed = super::schema::parse_root("finding", &value)
            .ok_or("math_knowledge_run_finding_invalid")?;
        // The archive writer computes identity after the schema normalizes nested fields.
        let mut identity = parsed.clone();
        identity.as_object_mut().unwrap().shift_remove("id");
        identity.as_object_mut().unwrap().shift_remove("provenance");
        parsed["id"] = digest_json(&identity).into();
        if self.base.get("routeFindings").is_none() {
            self.base["routeFindings"] = json!([]);
        }
        let rows = self.base["routeFindings"].as_array_mut().unwrap();
        if let Some(record) = rows.iter_mut().find(|r| r["id"] == parsed["id"]) {
            let origin = &parsed["provenance"][0];
            let existing = record["provenance"].as_array_mut().unwrap();
            if !existing.contains(origin) {
                existing.push(origin.clone());
            }
        } else {
            rows.push(parsed);
        }
        self.finding_count += 1;
        Ok(())
    }
    pub(super) fn finish(mut self) -> Value {
        for entry in self.entries.values_mut() {
            entry["provenance"]
                .as_array_mut()
                .unwrap()
                .sort_by(|a, b| COLLATOR.compare(&canonical_json(a), &canonical_json(b)));
        }
        if let Some(findings) = self
            .base
            .get_mut("routeFindings")
            .and_then(Value::as_array_mut)
        {
            findings.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
            for finding in findings {
                finding["provenance"]
                    .as_array_mut()
                    .unwrap()
                    .sort_by(|a, b| COLLATOR.compare(&canonical_json(a), &canonical_json(b)));
            }
        }
        self.base["entries"] = Value::Array(self.entries.into_values().collect());
        self.base
    }
}
pub(super) fn run(o: &Value) -> Result<Value> {
    let arg = |name: &str| o[name].as_str().filter(|v| !v.is_empty());
    for (enrichment, manifest) in [
        ("acceptedEnrichment", "acceptedManifest"),
        ("submittedEnrichment", "submittedManifest"),
    ] {
        if arg(enrichment).is_some() && arg(manifest).is_none() {
            return Err("enrichment requires its corresponding explicit manifest".into());
        }
    }
    if o["includeFindings"] == true && o.get("state").is_none() {
        return Err("--include-findings requires explicit --state inputs".into());
    }
    if o.get("state").is_none()
        && arg("acceptedManifest").is_none()
        && arg("submittedManifest").is_none()
    {
        return Err("--state, --accepted-manifest or --submitted-manifest is required".into());
    }
    let output = io::resolve(Path::new(
        arg("output")
            .filter(|v| !v.trim().is_empty())
            .ok_or("--output is required")?,
    ))?;
    if super::exists(&output)? {
        return Err("math_knowledge_output_exists".into());
    }
    let report = arg("report")
        .map(|p| io::resolve(Path::new(p)))
        .transpose()?;
    if let Some(report) = &report
        && (*report == output || super::exists(report)?)
    {
        return Err("math_knowledge_report_exists_or_conflicts".into());
    }
    let format = o["format"].as_str().unwrap_or("v2");
    if !matches!(format, "v1" | "v2") {
        return Err("--format must be v1 or v2".into());
    }
    let mut builder = Builder::new(arg("merge"))?;
    if let Some(ids) = o["teamDelivery"].as_array() {
        super::runs::team::import(
            o["state"][0].as_str().ok_or("missing --state")?,
            ids,
            &mut builder,
        )?;
    } else if let Some(inputs) = o["state"].as_array() {
        super::runs::import(inputs, o["includeFindings"] == true, &mut builder)?;
    }
    for (manifest, enrichment) in [
        ("acceptedManifest", "acceptedEnrichment"),
        ("submittedManifest", "submittedEnrichment"),
    ] {
        if let Some(file) = arg(manifest) {
            accepted::import(file, arg(enrichment), &mut builder)?;
        }
    }
    let count = builder.count;
    let finding_count = builder.finding_count;
    let skipped = std::mem::take(&mut builder.skipped);
    let archive = Archive::validated(output.clone(), builder.finish(), String::new())?;
    let mut summary = if format == "v2" {
        archive.publish_packed(output.to_str().unwrap(), None)?
    } else {
        let text = canonical_json(&archive.base) + "\n";
        if text.len() > super::LIMIT {
            return Err("math_knowledge_too_large".into());
        }
        super::mkdir(output.parent().unwrap(), true)?;
        frozen(&output, &text)?;
        let mut summary = json!({"file":output,"sha256":hash(&text)});
        summary
            .as_object_mut()
            .unwrap()
            .extend(archive.stats().as_object().unwrap().clone());
        summary
    };
    summary["inputCandidates"] = count.into();
    summary["inputFindings"] = finding_count.into();
    summary["skippedRecords"] = skipped.len().into();
    if let Some(report) = report {
        let mut contents = summary.clone();
        contents["skipped"] = skipped.into();
        super::mkdir(report.parent().unwrap(), true)?;
        frozen(
            &report,
            &(serde_json::to_string_pretty(&contents).unwrap() + "\n"),
        )?;
        summary["report"] = json!(report);
    }
    Ok(summary)
}
