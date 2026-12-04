//! Create the verifier manifest from a pinned Git tree. Protected solutions are compared by object ID.
use super::{Result, digest, git, git_text, new_file, repo_relative};
use crate::list_lean_eval::REPOSITORY;
use icu_collator::Collator;
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::Path};
use theoremos_lean::declarations::whitespace;

pub(super) struct Binding {
    pub contract: Value,
    pub obligations: Value,
}

pub(super) fn bind(root: &Path, problem: &Value, pin: &str, notes: &str) -> Result<Binding> {
    let url = git_text(root, &["config", "--get", "remote.origin.url"])?;
    let url = url.trim_end_matches('/').trim_end_matches(".git");
    if !url.eq_ignore_ascii_case(REPOSITORY) {
        return Err("LeanEval repositoryUrl does not match remote.origin.url.".into());
    }
    let project = problem["generatedPath"]
        .as_str()
        .ok_or("Missing generated path")?;
    let id = problem["id"].as_str().ok_or("Missing id")?;
    let tree = git(root, &["ls-tree", "-r", "-z", pin, "--", project])?;
    let tree = std::str::from_utf8(&tree).map_err(|e| e.to_string())?;
    let mut sources = HashMap::new();
    let mut tracked = Vec::new();
    let prefix = format!("{project}/");
    for line in tree.split_terminator('\0') {
        let (meta, file) = line.split_once('\t').ok_or("Invalid LeanEval Git entry")?;
        let relative = file
            .strip_prefix(&prefix)
            .filter(|f| repo_relative(f))
            .ok_or("Invalid LeanEval tree path")?;
        let fields: Vec<_> = meta.split_whitespace().collect();
        let [mode, "blob", object] = fields.as_slice() else {
            return Err("Unsupported LeanEval Git entry".into());
        };
        if !matches!(*mode, "100644" | "100755") {
            return Err(format!(
                "LeanEval baseline must not contain symlinks: {file}"
            ));
        }
        if relative.starts_with("Submission/") && !relative.ends_with(".lean") {
            return Err(format!(
                "LeanEval Submission directory contains a non-Lean file: {relative}"
            ));
        }
        let owned = relative == "Submission.lean" || relative.starts_with("Submission/");
        if !owned {
            let path = root.join(file);
            if !path.symlink_metadata().is_ok_and(|m| m.is_file())
                || path.canonicalize().ok().as_ref() != Some(&path)
                || git_text(root, &["hash-object", "--no-filters", "--", file])? != *object
            {
                return Err(format!(
                    "LeanEval trusted file differs from the selected baseline: {file}"
                ));
            }
        }
        // Avoid reading the evaluator's protected sources into the solver or manifest payload.
        if relative == "Solution.lean" {
            sources.insert(relative, Vec::new());
            continue;
        }
        let bytes = git(root, &["cat-file", "blob", object])?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err(format!(
                "LeanEval baseline file exceeds 16777216 bytes: {file}"
            ));
        }
        if !owned {
            tracked.push(json!({"path":file,"sha256":digest(&bytes)}));
        }
        sources.insert(relative, bytes);
    }
    if !sources.contains_key("Solution.lean") || !sources.contains_key("WorkspaceTest.lean") {
        return Err("LeanEval baseline lacks required evaluator files".into());
    }
    if tracked.len() > 1024 {
        return Err("LeanEval problem has more than 1024 trusted files.".into());
    }
    let collator =
        Collator::try_new(Default::default(), Default::default()).map_err(|e| e.to_string())?;
    tracked
        .sort_by(|a, b| collator.compare(a["path"].as_str().unwrap(), b["path"].as_str().unwrap()));
    let contents = |file: &str| {
        sources
            .get(file)
            .map(|bytes| String::from_utf8_lossy(bytes))
            .ok_or_else(|| format!("LeanEval baseline is missing {file}."))
    };
    let challenge = contents("Challenge.lean")?;
    let challenge = challenge.trim_matches(whitespace);
    let bound = theoremos_lean::lean_eval::public_obligations(
        id,
        &contents("config.json")?,
        &contents("holes.json")?,
        challenge,
        &contents("Submission.lean")?,
        &contents("lakefile.toml")?,
        &contents("lean-toolchain")?,
    )?;
    let hole_names: Vec<_> = bound["holeNames"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let informal = if notes.is_empty() {
        problem["title"].as_str().unwrap_or(id)
    } else {
        notes
    };
    let statement_digest = |kind: &str, s: &str| {
        digest(json!({"schema":format!("deepscientist.mathematics.{kind}-statement.v1"),"statement":s,"assumptions":[]}).to_string())
    };
    let identity = json!({"problemId":id,"informalStatement":informal,"formalStatement":challenge,"assumptions":[],"statementHash":statement_digest("informal",informal),"leanStatementHash":statement_digest("lean",challenge)});
    let manifest_id = format!("lean-eval:{id}:r{}:{pin}", problem["statementRevision"]);
    let mut manifest =
        json!({"schema":"deepscientist.mathematics.official-manifest.v1","manifestId":manifest_id});
    manifest
        .as_object_mut()
        .unwrap()
        .extend(identity.as_object().unwrap().clone());
    let policy = json!({"officialVerificationCommand":"lake test","repositoryUrl":REPOSITORY,"baselineCommit":pin,"benchmarkAdapterId":"lean-eval","benchmarkAdapterVersion":"1"});
    manifest
        .as_object_mut()
        .unwrap()
        .extend(policy.as_object().unwrap().clone());
    manifest["trackedFiles"] = tracked.into();
    let manifest_hash = digest(manifest.to_string());
    let mut official =
        json!({"schema":manifest["schema"],"manifestId":manifest_id,"manifestHash":manifest_hash});
    official
        .as_object_mut()
        .unwrap()
        .extend(manifest.as_object().unwrap().clone());
    let mut authority = json!({"schema":"deepscientist.mathematics.official-manifest-authority.v1","manifestHash":manifest_hash,"manifestId":manifest_id,"problemId":id,"statementHash":identity["statementHash"],"leanStatementHash":identity["leanStatementHash"]});
    authority
        .as_object_mut()
        .unwrap()
        .extend(policy.as_object().unwrap().clone());
    let dir = root.join(".deepscientist/math");
    super::mkdir(&dir)?;
    for (file, record) in [
        ("official-manifest.json", official),
        ("official-manifest.authority.json", authority),
    ] {
        let bytes = serde_json::to_string_pretty(&record).map_err(|e| e.to_string())? + "\n";
        let path = dir.join(file);
        if path.exists()
            && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
            && fs::read(&path).is_ok_and(|b| b == bytes.as_bytes())
        {
            continue;
        }
        new_file(&path, bytes.as_bytes(), 0o600)?;
    }
    let mut contract = identity;
    contract["knownTraps"] = json!([
        "Do not edit Challenge.lean, Solution.lean, config.json, lakefile.toml, or WorkspaceTest.lean.",
        "Solution.lean is protected evaluator material: do not read, search, quote, copy, or import it.",
        "LeanEval rejects sorry, admit, native_decide, and axioms outside its fixed foundational allowlist.",
        "A missing Mathlib theorem or high-level API is a solver-owned proof dependency, not an infrastructure blocker; implement the smallest required helper under Submission.lean or Submission/**/*.lean.",
        "Use targeted lake builds while constructing the proof. Reserve lake test and the official comparator for the final unchanged reviewed revision."
    ]);
    contract["acceptanceCriteria"] = json!([
        format!(
            "Define every configured hole in namespace Submission: {}.",
            hole_names.join(", ")
        ),
        "Keep solver source within Submission.lean and Submission/**/*.lean.",
        "Pass lake test, including comparator and independent nanoda replay."
    ]);
    contract["officialVerificationCommand"] = "lake test".into();
    contract["officialManifestId"] = manifest_id.into();
    contract["officialManifestHash"] = manifest_hash.into();
    let obligations = bound["publicObligations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| json!({"name":row["name"],"declarationHash":row["declarationHash"]}))
        .collect();
    Ok(Binding {
        contract,
        obligations,
    })
}
