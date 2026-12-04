use super::*;
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};
use theoremos_lean::declarations::whitespace;
use theoremos_library::{
    first_proof::{simple_name, targets},
    formalization,
    lean_task::environment_digest,
};
const INVALID: &str = "first_proof_formalization_manifest_invalid";
const EXISTS: &str =
    "Formalization directory already exists; preserve its review history or choose a new root.";
const NOTES: [&str; 4] = [
    "coverage",
    "assumptions",
    "assumptionsExplanation",
    "definitionsExplanation",
];
const AUDIT: &str = "automatic-evidence.json";
pub fn shape(v: &Value, required: &[&str], optional: &[&str]) -> bool {
    v.as_object().is_some_and(|o| {
        required.iter().all(|k| o.contains_key(*k))
            && o.keys()
                .all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str()))
    })
}
fn bounded(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        !s.trim_matches(whitespace).is_empty() && s.encode_utf16().count() <= 32000
    })
}
fn hash(v: &Value) -> bool {
    s(v).len() == 64
        && s(v)
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn list(v: &Value, limit: usize, empty: bool, f: impl Fn(&Value) -> bool) -> bool {
    v.as_array()
        .is_some_and(|a| (empty || !a.is_empty()) && a.len() <= limit && a.iter().all(f))
}
fn notes_valid(v: &Value) -> bool {
    bounded(&v["assumptionsExplanation"])
        && bounded(&v["definitionsExplanation"])
        && list(&v["assumptions"], 256, true, bounded)
        && list(&v["coverage"], 256, false, |c| {
            shape(c, &["originalText", "targetNames", "explanation"], &[])
                && bounded(&c["originalText"])
                && bounded(&c["explanation"])
                && list(&c["targetNames"], usize::MAX, false, |n| simple_name(s(n)))
        })
}
fn datetime(v: &Value) -> bool {
    static DT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([0-9]{4}-[0-9]{2}-[0-9]{2})T(?:[01][0-9]|2[0-3]):[0-5][0-9](?::[0-5][0-9](?:\.[0-9]+)?)?(?:Z|[+-][0-9]{2}:?[0-9]{2})$").unwrap()
    });
    DT.captures(s(v))
        .is_some_and(|m| chrono::NaiveDate::parse_from_str(&m[1], "%Y-%m-%d").is_ok())
}
fn manifest_valid(m: &Value) -> bool {
    let required = [
        "schema",
        "problemId",
        "problemSourceSha256",
        "sourceSha256",
        "environment",
        "environmentDigest",
        "targets",
        "status",
        "coverage",
        "assumptions",
        "assumptionsExplanation",
        "definitionsExplanation",
    ];
    shape(m, &required, &["automation", "review", "reviewDigest"])
        && m["schema"] == "theorem-os.first-proof.formalization.v1"
        && (1..=10).any(|n| m["problemId"] == format!("first_proof_batch3_{n:02}"))
        && ["problemSourceSha256", "sourceSha256", "environmentDigest"]
            .iter()
            .all(|k| hash(&m[*k]))
        && matches!(s(&m["environment"]), "standard" | "mathlib")
        && matches!(
            s(&m["status"]),
            "unreviewed" | "approved" | "changes_requested"
        )
        && list(&m["targets"], 256, false, |t| {
            shape(t, &["name", "declarationHash"], &[])
                && simple_name(s(&t["name"]))
                && hash(&t["declarationHash"])
        })
        && notes_valid(m)
        && m.get("automation").is_none_or(|a| {
            shape(a, &["schema", "evidenceDigest"], &[])
                && a["schema"] == "theorem-os.first-proof.automation.v1"
                && hash(&a["evidenceDigest"])
        })
        && m.get("reviewDigest").is_none_or(hash)
        && m.get("review").is_none_or(|r| {
            shape(
                r,
                &[
                    "authority",
                    "reviewer",
                    "reviewedAt",
                    "verdict",
                    "inputDigest",
                    "summary",
                ],
                &[],
            ) && matches!(s(&r["authority"]), "human" | "model")
                && matches!(s(&r["verdict"]), "approved" | "changes_requested")
                && hash(&r["inputDigest"])
                && bounded(&r["reviewer"])
                && bounded(&r["summary"])
                && datetime(&r["reviewedAt"])
        })
}
fn coverage(m: &Value, p: &Problem) -> Result<()> {
    let names: HashSet<_> = m["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| s(&t["name"]))
        .collect();
    let mut covered = HashSet::new();
    for c in m["coverage"].as_array().unwrap() {
        if !p.source.contains(s(&c["originalText"])) {
            return Err("first_proof_formalization_coverage_invalid".into());
        }
        for n in c["targetNames"].as_array().unwrap() {
            covered.insert(s(n));
        }
    }
    if names != covered {
        return Err("first_proof_formalization_coverage_invalid".into());
    }
    Ok(())
}
fn input_digest(m: &Value) -> String {
    let mut input = m.as_object().unwrap().clone();
    for key in ["status", "review", "reviewDigest"] {
        input.shift_remove(key);
    }
    digest(&Value::Object(input))
}
fn manifest(p: &Problem, source: &str, env: &str, notes: &Value, status: &str) -> Result<Value> {
    if !notes_valid(notes) {
        return Err(INVALID.into());
    }
    let mut m = json!({
        "schema": "theorem-os.first-proof.formalization.v1",
        "problemId": p.id(),
        "problemSourceSha256": p.identity["sourceSha256"],
        "sourceSha256": sha(source),
        "environment": env,
        "environmentDigest": environment_digest(env).ok_or(INVALID)?,
        "targets": targets(source)?,
    });
    for k in NOTES {
        m[k] = notes[k].clone();
    }
    m["status"] = status.into();
    Ok(m)
}
fn reviewers(e: &Value) -> String {
    e["request"]["workflow"]["reviewers"]
        .as_array()
        .map_or_else(
            || s(&e["request"]["model"]).to_owned(),
            |a| {
                a.iter()
                    .map(|v| format!("{} ({})", s(&v["id"]), s(&v["model"])))
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        )
}
fn binding(e: &Value, p: &Problem, m: &Value, source: &str) -> Result<()> {
    if e["schema"] == "theorem-os.formalization-evidence.v4" {
        return Err("first_proof_formalization_independent_review_required".into());
    }
    if e["execution"] != "model" || e["modelInvoked"] != true {
        return Err("first_proof_formalization_model_execution_required".into());
    }
    let req = &e["request"];
    let c = &e["candidate"];
    let r = &m["review"];
    if req["problemId"] != p.id()
        || req["statement"] != p.source
        || req["statementSha256"] != p.identity["sourceSha256"]
    {
        return Err("first_proof_formalization_automation_problem_mismatch".into());
    }
    if c["source"] != source
        || e["sourceSha256"] != m["sourceSha256"]
        || req["environment"] != m["environment"]
        || req["environmentDigest"] != m["environmentDigest"]
        || e["targets"] != m["targets"]
        || NOTES.iter().any(|k| c[*k] != m[*k])
    {
        return Err("first_proof_formalization_automation_input_mismatch".into());
    }
    if r["authority"] != "model"
        || r["verdict"] != "approved"
        || r["reviewer"] != reviewers(e)
        || r["reviewedAt"] != e["approvedAt"]
        || r["summary"] != e["review"]["summary"]
    {
        return Err("first_proof_formalization_automation_review_mismatch".into());
    }
    Ok(())
}
pub struct Present {
    pub source: String,
    pub manifest: Value,
    pub raw: String,
    pub input: String,
    pub audit: Option<String>,
}
pub enum Form {
    Missing(Vec<&'static str>),
    Present(Box<Present>),
}
impl Form {
    pub fn inventory(&self) -> Value {
        match self {
            Self::Missing(files) => json!({"status":"missing","ready":false,"missingFiles":files}),
            Self::Present(f) => {
                let m = &f.manifest;
                json!({
                    "status": m["status"],
                    "ready": m["status"]=="approved",
                    "formalizationSourceSha256": m["sourceSha256"],
                    "formalizationDigest": sha(&f.raw),
                    "inputDigest": f.input,
                    "reviewDigest": m["reviewDigest"],
                    "reviewAuthority": m["review"]["authority"],
                    "automaticEvidenceDigest": m["automation"]["evidenceDigest"],
                    "environment": m["environment"],
                    "targets": m["targets"],
                })
            }
        }
    }
    pub fn approved(self) -> Result<Box<Present>> {
        match self {
            Self::Missing(_) => Err("first_proof_formalization_missing".into()),
            Self::Present(f) if f.manifest["status"] == "approved" => Ok(f),
            _ => Err("first_proof_formalization_not_approved".into()),
        }
    }
}
pub fn load(root: &Path, p: &Problem) -> Result<Form> {
    let dir = root.join(p.id());
    let mut missing = vec![];
    for name in ["Statement.lean", "formalization.json"] {
        let path = dir.join(name);
        io::canonical(&path)?;
        if !path.try_exists().map_err(err)? {
            missing.push(name);
        }
    }
    if !missing.is_empty() {
        return Ok(Form::Missing(missing));
    }
    let source = read(&dir.join("Statement.lean"), 2 << 20)?;
    let raw = read(&dir.join("formalization.json"), 1 << 20)?;
    let m: Value = serde_json::from_str(&raw).map_err(|_| INVALID)?;
    if !manifest_valid(&m) {
        return Err(INVALID.into());
    }
    if m["problemId"] != p.id() || m["problemSourceSha256"] != p.identity["sourceSha256"] {
        return Err("first_proof_formalization_problem_mismatch".into());
    }
    if m["sourceSha256"] != sha(&source) {
        return Err("first_proof_formalization_source_mismatch".into());
    }
    if m["environmentDigest"].as_str() != environment_digest(s(&m["environment"])) {
        return Err("first_proof_formalization_environment_mismatch".into());
    }
    if m["targets"] != targets(&source)? {
        return Err("first_proof_formalization_targets_mismatch".into());
    }
    coverage(&m, p)?;
    let input = input_digest(&m);
    if let Some(r) = m.get("review") {
        if r["inputDigest"] != input {
            return Err("first_proof_formalization_review_input_mismatch".into());
        }
        if m["reviewDigest"] != digest(r) {
            return Err("first_proof_formalization_review_digest_mismatch".into());
        }
    } else if m.get("reviewDigest").is_some() {
        return Err("first_proof_formalization_review_digest_mismatch".into());
    }
    let audit = if let Some(a) = m.get("automation") {
        let raw = read(&dir.join(AUDIT), 16_000_000)?;
        if sha(&raw) != a["evidenceDigest"] {
            return Err("first_proof_formalization_automation_digest_mismatch".into());
        }
        let e = formalization::parse_text(&raw)?;
        if canonical_json(&e) != raw {
            return Err("first_proof_formalization_automation_digest_mismatch".into());
        }
        binding(&e, p, &m, &source)?;
        Some(raw)
    } else {
        None
    };
    if m["status"] == "approved"
        && (m["review"]["verdict"] != "approved"
            || m["review"]["authority"] != "human" && audit.is_none())
    {
        return Err("first_proof_formalization_human_review_required".into());
    }
    Ok(Form::Present(Box::new(Present {
        source,
        raw,
        manifest: m,
        input,
        audit,
    })))
}
pub fn draft(flags: &Flags, root: &Path, p: &Problem) -> Result<Value> {
    let source = io::text(
        &io::resolve(Path::new(required(flags, "statement-file")?))?,
        128 * 1024,
    )?;
    let notes = json_file(
        &io::resolve(Path::new(required(flags, "notes-file")?))?,
        4_000_000,
    )?;
    if !shape(&notes, &NOTES, &[]) {
        return Err(INVALID.into());
    }
    let m = manifest(
        p,
        &source,
        flags.get("environment").copied().unwrap_or("mathlib"),
        &notes,
        "unreviewed",
    )?;
    let dir = root.join(p.id());
    io::canonical(&dir)?;
    if dir.exists() {
        return Err(EXISTS.into());
    }
    coverage(&m, p)?;
    new_directory(&dir, EXISTS)?;
    write(&dir.join("Statement.lean"), &source, 0o600)?;
    write(&dir.join("formalization.json"), &pretty(&m), 0o600)?;
    Ok(json!({
        "directory": dir,
        "problemId": p.id(),
        "status": "unreviewed",
        "inputDigest": input_digest(&m),
        "invokesModel": false,
        "semanticApproval": false,
    }))
}
pub fn import(flags: &Flags, root: &Path, p: &Problem) -> Result<Value> {
    let evidence =
        formalization::read_artifact(&io::resolve(Path::new(required(flags, "artifact")?))?)?;
    if evidence["schema"] == "theorem-os.formalization-evidence.v4" {
        return Err("first_proof_formalization_independent_review_required".into());
    }
    let c = &evidence["candidate"];
    let source = s(&c["source"]);
    let mut m = manifest(
        p,
        source,
        s(&evidence["request"]["environment"]),
        c,
        "approved",
    )?;
    let evidence_text = canonical_json(&evidence);
    let evidence_digest = sha(&evidence_text);
    m["automation"] =
        json!({"schema":"theorem-os.first-proof.automation.v1","evidenceDigest":evidence_digest});
    let input = input_digest(&m);
    m["review"] = json!({
        "authority": "model",
        "reviewer": reviewers(&evidence),
        "reviewedAt": evidence["approvedAt"],
        "verdict": "approved",
        "inputDigest": input,
        "summary": evidence["review"]["summary"],
    });
    m["reviewDigest"] = digest(&m["review"]).into();
    if !manifest_valid(&m) {
        return Err(INVALID.into());
    }
    binding(&evidence, p, &m, source)?;
    coverage(&m, p)?;
    let manifest_text = canonical_json(&m);
    if manifest_text.len() > 1 << 20 || evidence_text.len() > 16_000_000 {
        return Err("first_proof_formalization_import_too_large".into());
    }
    let dir = root.join(p.id());
    new_directory(&dir, EXISTS)?;
    write(&dir.join("Statement.lean"), source, 0o400)?;
    write(&dir.join(AUDIT), &evidence_text, 0o400)?;
    write(&dir.join("formalization.json"), &manifest_text, 0o400)?;
    load(root, p)?.approved()?;
    Ok(json!({
        "directory": dir,
        "problemId": p.id(),
        "status": "approved",
        "reviewAuthority": "model",
        "inputDigest": input,
        "evidenceDigest": evidence_digest,
        "invokesModel": false,
        "proofVerified": false,
    }))
}
