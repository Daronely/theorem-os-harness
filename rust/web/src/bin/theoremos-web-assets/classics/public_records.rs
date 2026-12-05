//! Read the original Lean-Eval publication catalog and its archived evidence.
use super::{hash, invalid, read_json};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs, io,
    path::{Component, Path},
    sync::LazyLock,
};

const REPOSITORY: &str = "https://github.com/HuggingMath/TheoremOS";
const ACCEPTED: &str = "official_accepted";
const PENDING: &str = "local_verified_pending_official";
const IN_PROGRESS: &str = "in_progress_not_officially_accepted";

#[derive(Deserialize)]
struct Submission {
    problem_id: String,
    directory: String,
    statement_revision: u64,
    model: String,
    status: String,
    submission_url: String,
    original_source_url: String,
    original_source_commit: String,
    source_sha256: Map<String, Value>,
}

#[derive(Deserialize)]
struct Accepted {
    #[serde(flatten)]
    submission: Submission,
    result_url: String,
    result_reported_at: String,
    result_body: String,
}

#[derive(Deserialize)]
struct OfficialResults {
    schema: String,
    submission_manifest_sha256: String,
    submission_url: String,
    result_url: String,
    result_reported_at: String,
    result_author: String,
    result_body: String,
    problems: Vec<OfficialProblem>,
}

#[derive(Deserialize)]
struct OfficialProblem {
    problem_id: String,
    statement_revision: u64,
    status: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    schema: String,
    status: String,
    capture_finished_at: String,
    problems: Vec<SnapshotProblem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotProblem {
    problem_id: String,
    directory: String,
    run_id: String,
    phase: String,
    turns: u64,
    workers: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotManifest {
    problem_id: String,
    run_id: String,
    status: String,
    captured_at: String,
    model: String,
    project_relative: String,
    task_statuses: Map<String, Value>,
    files: Vec<SnapshotFile>,
}

#[derive(Deserialize)]
struct SnapshotFile {
    file: String,
    sha256: String,
}

#[derive(Deserialize)]
struct LegacyEvidence {
    problem_id: String,
    source_proof_commit: Option<String>,
    #[serde(default)]
    source_sha256: Map<String, Value>,
    local_evaluation: Evaluation,
    production: Option<Production>,
}

#[derive(Deserialize)]
struct Evaluation {
    status: String,
    kernel_verified: bool,
    official_comparator: Option<String>,
    kernel_receipt: Option<String>,
    #[serde(default)]
    axioms: Vec<String>,
}

#[derive(Deserialize)]
struct Production {
    mode: String,
    human_direction: Option<String>,
    fresh_from_zero: Option<bool>,
}

#[derive(Deserialize)]
struct PublishedEvidence {
    problem_id: String,
    candidate_commit: String,
    files: Map<String, Value>,
    kernel_acceptance: Vec<String>,
    local_official_comparator: Comparator,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Comparator {
    status: String,
    exit_code: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmissionProvenance {
    problem_id: String,
    solver_commit: String,
    files: Map<String, Value>,
    local_official_receipt: ComparatorReceipt,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ComparatorReceipt {
    problem_id: String,
    proof_hash: String,
    receipt_id: String,
    status: String,
    verifier: String,
    exit_code: i64,
    timed_out: bool,
}

fn id(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

fn digest(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| matches!(b, b'a'..=b'f' | b'0'..=b'9'))
}

fn date(value: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(value).is_ok()
}

fn https_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| url.scheme() == "https")
}

fn uuid(value: &str) -> bool {
    static UUID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[a-fA-F0-9]{8}(?:-[a-fA-F0-9]{4}){3}-[a-fA-F0-9]{12}$").unwrap()
    });
    UUID.is_match(value)
}

fn checksums(value: &Map<String, Value>) -> bool {
    value
        .values()
        .all(|v| v.as_str().is_some_and(|s| digest(s, 64)))
}

fn published_checksums(files: Map<String, Value>) -> io::Result<Map<String, Value>> {
    files
        .into_iter()
        .map(|(name, record)| {
            if record["bytes"].as_u64().is_none()
                || !record["sha256"].as_str().is_some_and(|s| digest(s, 64))
            {
                return Err(invalid(format!("Invalid published file evidence: {name}")));
            }
            Ok((name, record["sha256"].clone()))
        })
        .collect()
}

impl Submission {
    fn validate(&self, status: &str) -> io::Result<()> {
        if !id(&self.problem_id)
            || !id(&self.directory)
            || self.statement_revision == 0
            || self.model.is_empty()
            || self.status != status
            || !https_url(&self.submission_url)
            || !https_url(&self.original_source_url)
            || !digest(&self.original_source_commit, 40)
            || !checksums(&self.source_sha256)
        {
            return Err(invalid(format!(
                "Invalid archive submission: {}",
                self.problem_id
            )));
        }
        Ok(())
    }
}

fn checked_file(repo: &Path, relative: &str, expected: &str) -> io::Result<Vec<u8>> {
    let relative_path = Path::new(relative);
    if relative.contains('\\')
        || relative_path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(invalid(format!("Invalid archive path: {relative}")));
    }
    let path = repo.join(relative_path).canonicalize()?;
    if !path.starts_with(repo) {
        return Err(invalid(format!("Invalid archive path: {relative}")));
    }
    let bytes = fs::read(path)?;
    if hash(&bytes) != expected {
        return Err(invalid(format!("Archive checksum mismatch: {relative}")));
    }
    Ok(bytes)
}

fn source_url(relative: &str) -> String {
    format!("{REPOSITORY}/blob/main/{relative}")
}

fn source(relative: &str, name: &str, expected: &str, bytes: Vec<u8>) -> io::Result<Value> {
    let code = String::from_utf8(bytes).map_err(invalid)?;
    let lines = code.bytes().filter(|&b| b == b'\n').count() + usize::from(!code.ends_with('\n'));
    Ok(json!({
        "name": name, "path": relative, "url": source_url(relative),
        "sha256": expected, "lines": lines, "code": code,
    }))
}

fn description(descriptions: &Value, id: &str) -> Value {
    descriptions.get(id).cloned().unwrap_or_else(|| {
        json!({
            "title": id.replace('_', " "), "subtitle": id, "area": "数学", "summary": "Lean-Eval 证明档案。",
            "en": {"subtitle": id, "area": "Mathematics", "summary": "A Lean-Eval proof archive."}
        })
    })
}

fn evidence(raw: Value) -> io::Result<LegacyEvidence> {
    let evidence = match raw["schema"].as_str() {
        Some("theorem-os.leaneval.submission-evidence.v1") => {
            let published: PublishedEvidence = serde_json::from_value(raw).map_err(invalid)?;
            let comparator = published.local_official_comparator;
            let kernel_verified = comparator.status == "official_verified"
                && comparator.exit_code == 0
                && ["nanoda", "Lean default kernel"].iter().all(|name| {
                    published
                        .kernel_acceptance
                        .iter()
                        .any(|value| value == name)
                });
            LegacyEvidence {
                problem_id: published.problem_id,
                source_proof_commit: Some(published.candidate_commit),
                source_sha256: published_checksums(published.files)?,
                local_evaluation: Evaluation {
                    status: comparator.status.clone(),
                    official_comparator: Some(comparator.status),
                    kernel_verified,
                    kernel_receipt: None,
                    axioms: vec![],
                },
                production: None,
            }
        }
        Some("theoremos.lean-eval-submission-provenance.v1") => {
            let problem: SubmissionProvenance =
                serde_json::from_value(raw["problem"].clone()).map_err(invalid)?;
            let receipt = problem.local_official_receipt;
            let source_sha256 = published_checksums(problem.files)?;
            if receipt.problem_id != problem.problem_id
                || source_sha256.get("Submission.lean").and_then(Value::as_str)
                    != Some(&receipt.proof_hash)
                || receipt.receipt_id.is_empty()
            {
                return Err(invalid(
                    "Local receipt does not match the published problem and proof",
                ));
            }
            LegacyEvidence {
                problem_id: problem.problem_id,
                source_proof_commit: Some(problem.solver_commit),
                source_sha256,
                local_evaluation: Evaluation {
                    kernel_verified: receipt.status == "official_verified"
                        && receipt.verifier == "official-comparator"
                        && receipt.exit_code == 0
                        && !receipt.timed_out,
                    status: receipt.status.clone(),
                    official_comparator: Some(receipt.status),
                    kernel_receipt: Some(receipt.receipt_id),
                    axioms: vec![],
                },
                production: None,
            }
        }
        _ => serde_json::from_value(raw).map_err(invalid)?,
    };
    if !id(&evidence.problem_id)
        || evidence
            .source_proof_commit
            .as_ref()
            .is_some_and(|commit| !digest(commit, 40))
        || !checksums(&evidence.source_sha256)
    {
        return Err(invalid(format!(
            "Invalid local evidence: {}",
            evidence.problem_id
        )));
    }
    Ok(evidence)
}

fn evaluation(local: LegacyEvidence, published: &Map<String, Value>, relative: &str) -> Value {
    let check = local.local_evaluation;
    let binding = if local.source_sha256.is_empty() {
        "unrecorded"
    } else if local
        .source_sha256
        .iter()
        .all(|(name, digest)| published.get(name) == Some(digest))
    {
        "matches"
    } else {
        "differs"
    };
    let mut value = json!({
        "status": check.status, "kernelVerified": check.kernel_verified, "sourceBinding": binding,
        "axioms": check.axioms, "url": source_url(relative),
    });
    if let Some(comparator) = check.official_comparator {
        value["comparator"] = json!(comparator);
    }
    if let Some(receipt) = check.kernel_receipt {
        value["receipt"] = json!(receipt);
    }
    if let Some(commit) = local.source_proof_commit {
        value["sourceProofCommit"] = json!(commit);
    }
    if let Some(production) = local.production {
        let mut summary = json!({"mode": production.mode});
        if let Some(direction) = production.human_direction {
            summary["humanDirection"] = json!(direction);
        }
        if let Some(fresh) = production.fresh_from_zero {
            summary["freshFromZero"] = json!(fresh);
        }
        value["production"] = summary;
    }
    value
}

fn accepted_record(
    repo: &Path,
    base: &str,
    descriptions: &Value,
    accepted: Accepted,
) -> io::Result<Value> {
    let entry = accepted.submission;
    entry.validate(ACCEPTED)?;
    if entry.directory != entry.problem_id {
        return Err(invalid(format!(
            "Archive identity mismatch: {}",
            entry.problem_id
        )));
    }
    if !https_url(&accepted.result_url) || !date(&accepted.result_reported_at) {
        return Err(invalid(format!(
            "Invalid result record: {}",
            entry.problem_id
        )));
    }
    let base = format!("{base}/{}", entry.directory);
    let mut sources = vec![];
    let mut local = None;
    for (name, expected) in &entry.source_sha256 {
        let expected = expected.as_str().unwrap();
        let relative = format!("{base}/{name}");
        let bytes = checked_file(repo, &relative, expected)?;
        if name.ends_with(".lean") {
            sources.push(source(&relative, name, expected, bytes)?);
        } else if name == "verification.json" {
            let verified = evidence(serde_json::from_slice(&bytes).map_err(invalid)?)?;
            if verified.problem_id != entry.problem_id {
                return Err(invalid(format!(
                    "Evaluation identity mismatch: {}",
                    entry.problem_id
                )));
            }
            local = Some(evaluation(verified, &entry.source_sha256, &relative));
        }
    }
    if !sources.iter().any(|file| file["name"] == "Submission.lean") {
        return Err(invalid(format!(
            "Missing proof source: {}",
            entry.problem_id
        )));
    }
    let mut record = description(descriptions, &entry.problem_id);
    record["id"] = json!(entry.problem_id);
    record["status"] = json!(entry.status);
    record["model"] = json!(entry.model);
    record["updatedAt"] = json!(accepted.result_reported_at);
    record["archiveUrl"] = json!(format!("{REPOSITORY}/tree/main/{base}"));
    record["sources"] = json!(sources);
    record["official"] = json!({
        "statementRevision": entry.statement_revision, "submissionUrl": entry.submission_url,
        "resultUrl": accepted.result_url, "resultBody": accepted.result_body,
        "sourceUrl": entry.original_source_url, "sourceCommit": entry.original_source_commit,
        "checksums": entry.source_sha256,
    });
    if let Some(local) = local {
        record["local"] = local;
    }
    Ok(record)
}

fn submitted_records(
    repo: &Path,
    descriptions: &Value,
    records: &mut Vec<Value>,
) -> io::Result<()> {
    let result_file = repo.join("submitted/official-results.json");
    if !result_file.try_exists()? {
        return Ok(());
    }
    let result: OfficialResults =
        serde_json::from_value(read_json(&result_file)?).map_err(invalid)?;
    if result.schema != "theoremos.lean-eval-official-results.v1"
        || !digest(&result.submission_manifest_sha256, 64)
        || !https_url(&result.submission_url)
        || !https_url(&result.result_url)
        || !date(&result.result_reported_at)
        || result.result_author != "github-actions[bot]"
        || result.result_body.is_empty()
    {
        return Err(invalid("Invalid official results manifest"));
    }
    let submitted: Vec<Submission> = serde_json::from_slice(&checked_file(
        repo,
        "submitted/submitted.json",
        &result.submission_manifest_sha256,
    )?)
    .map_err(invalid)?;
    for entry in &submitted {
        entry.validate(PENDING)?;
    }
    let mut entries = submitted.into_iter().map(Some).collect::<Vec<_>>();
    for official in result.problems {
        let entry = entries.iter_mut().find(|entry| {
            entry
                .as_ref()
                .is_some_and(|entry| entry.problem_id == official.problem_id)
        });
        let identity_error = || {
            invalid(format!(
                "Official result identity mismatch: {}",
                official.problem_id
            ))
        };
        let mut entry = entry.and_then(Option::take).ok_or_else(identity_error)?;
        if official.status != ACCEPTED
            || entry.statement_revision != official.statement_revision
            || entry.submission_url != result.submission_url
        {
            return Err(identity_error());
        }
        entry.status = official.status;
        records.push(accepted_record(
            repo,
            "submitted",
            descriptions,
            Accepted {
                submission: entry,
                result_url: result.result_url.clone(),
                result_reported_at: result.result_reported_at.clone(),
                result_body: result.result_body.clone(),
            },
        )?);
    }
    Ok(())
}

fn snapshot_record(repo: &Path, descriptions: &Value, entry: SnapshotProblem) -> io::Result<Value> {
    let base = format!("in-progress/{}", entry.directory);
    let manifest: SnapshotManifest =
        serde_json::from_value(read_json(&repo.join(&base).join("manifest.json"))?)
            .map_err(invalid)?;
    if entry.problem_id != entry.directory
        || manifest.problem_id != entry.problem_id
        || manifest.run_id != entry.run_id
        || manifest.status != IN_PROGRESS
        || !date(&manifest.captured_at)
        || manifest.model.is_empty()
        || !manifest
            .project_relative
            .strip_prefix("generated/")
            .is_some_and(id)
        || manifest
            .task_statuses
            .values()
            .any(|count| count.as_u64().is_none())
        || manifest.files.iter().any(|file| !digest(&file.sha256, 64))
    {
        return Err(invalid(format!(
            "Snapshot identity mismatch: {}",
            entry.problem_id
        )));
    }
    let project = format!("workers/solver/{}", manifest.project_relative);
    let mut sources = vec![];
    for name in [
        "Submission.lean",
        "Challenge.lean",
        "Submission/Helpers.lean",
    ] {
        let selected = format!("{project}/{name}");
        if let Some(file) = manifest.files.iter().find(|file| file.file == selected) {
            let relative = format!("{base}/{}", file.file);
            sources.push(source(
                &relative,
                name,
                &file.sha256,
                checked_file(repo, &relative, &file.sha256)?,
            )?);
        }
    }
    if sources.is_empty() {
        return Err(invalid(format!(
            "Missing snapshot source: {}",
            entry.problem_id
        )));
    }
    let mut record = description(descriptions, &entry.problem_id);
    record["id"] = json!(entry.problem_id);
    record["status"] = json!(IN_PROGRESS);
    record["model"] = json!(manifest.model);
    record["updatedAt"] = json!(manifest.captured_at);
    record["archiveUrl"] = json!(format!("{REPOSITORY}/tree/main/{base}"));
    record["sources"] = json!(sources);
    record["snapshot"] = json!({
        "runId": entry.run_id, "phase": entry.phase, "turns": entry.turns, "workers": entry.workers,
        "taskStatuses": manifest.task_statuses,
    });
    Ok(record)
}

pub(super) fn read(repo: &Path) -> io::Result<(String, Vec<Value>)> {
    let repo = repo.canonicalize()?;
    let descriptions = read_json(&repo.join("docs/web/public-archive-descriptions.json"))?;
    let accepted: Vec<Accepted> =
        serde_json::from_value(read_json(&repo.join("accepted/accepted.json"))?)
            .map_err(invalid)?;
    let mut records = accepted
        .into_iter()
        .map(|entry| accepted_record(&repo, "accepted", &descriptions, entry))
        .collect::<io::Result<Vec<_>>>()?;
    submitted_records(&repo, &descriptions, &mut records)?;
    let snapshot: Snapshot =
        serde_json::from_value(read_json(&repo.join("in-progress/snapshot.json"))?)
            .map_err(invalid)?;
    if snapshot.schema != "lean-eval.in-progress-snapshot.v1"
        || snapshot.status != IN_PROGRESS
        || !date(&snapshot.capture_finished_at)
        || snapshot.problems.iter().any(|entry| {
            !id(&entry.problem_id)
                || !id(&entry.directory)
                || !uuid(&entry.run_id)
                || entry.workers == 0
        })
    {
        return Err(invalid("Invalid research snapshot manifest"));
    }
    let accepted_ids: HashSet<_> = records
        .iter()
        .map(|record| record["id"].as_str().unwrap().to_owned())
        .collect();
    for entry in snapshot.problems {
        if !accepted_ids.contains(&entry.problem_id) {
            records.push(snapshot_record(&repo, &descriptions, entry)?);
        }
    }
    Ok((snapshot.capture_finished_at, records))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_official_precedence_and_local_proof_binding() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (captured, records) = read(&repo).unwrap();
        assert!(date(&captured));
        let by_id = |id| records.iter().filter(move |record| record["id"] == id);
        let dimitrov: Vec<_> = by_id("dimitrov").collect();
        assert_eq!(dimitrov.len(), 1);
        assert_eq!(dimitrov[0]["status"], ACCEPTED);
        let sunflower = by_id("annals_improved_bounds_sunflower_lemma")
            .next()
            .unwrap();
        assert_eq!(sunflower["status"], ACCEPTED);
        assert_eq!(sunflower["local"]["sourceBinding"], "matches");
        assert_eq!(sunflower["local"]["kernelVerified"], true);
        let equiangular = by_id("annals_equiangular_lines_fixed_angle")
            .next()
            .unwrap();
        assert_eq!(equiangular["local"]["sourceBinding"], "differs");
        let szemeredi = by_id("szemeredi").next().unwrap();
        assert_eq!(szemeredi["status"], IN_PROGRESS);
        assert!(szemeredi["official"].is_null());
        assert!(
            szemeredi["sources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|source| source["name"] == "Challenge.lean")
        );
    }
}
