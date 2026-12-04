//! Capture canonical Git sources and independently stable worker drafts for a fresh run.
mod drafts;
mod notes;
use super::{
    history::{inherited, sanitized, sha},
    seed::{self, digest, pick},
};
use crate::{io, knowledge, recovery::Git};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    time::SystemTime,
};
use theoremos_lean::configuration::canonical_json;
const GUIDE: &str = include_str!("guide.txt");
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn agent_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn doc(id: impl AsRef<str>, kind: &str, text: impl AsRef<str>, p: &Value) -> Value {
    json!({"id":id.as_ref(),"kind":kind,"text":text.as_ref(),"provenance":p})
}
struct Source<'a> {
    git: &'a Git,
    state: &'a Value,
    root: &'a Path,
}
impl Source<'_> {
    fn read(&self, commit: &str, name: &str) -> Result<String, String> {
        self.git
            .source(self.root, commit, name)
            .map_err(|e| e.to_string())
    }
    fn owned(&self, commit: &str, name: &str) -> Result<String, String> {
        self.read(
            commit,
            &format!("{}/{}", s(&self.state["problem"]["projectRelative"]), name),
        )
    }
    fn sources(&self, commit: &str) -> Result<Value, String> {
        let mut files = json!({});
        for f in rows(&self.state["problem"]["ownedFiles"]) {
            files[s(f)] = self.owned(commit, s(f))?.into()
        }
        Ok(files)
    }
    fn git_text(&self, root: &Path, args: &[&str]) -> Result<String, String> {
        self.git
            .run(root, args)
            .map_err(|_| format!("math_git_failed:{}", args[0]))
    }
    fn notes_blob(&self, commit: &str) -> Result<String, String> {
        self.git_text(
            self.root,
            &[
                "ls-tree",
                "--format=%(objectname)",
                commit,
                "--",
                "RESEARCH.md",
            ],
        )
    }
    fn notes(&self, commit: &str) -> Result<Value, String> {
        if self.notes_blob(commit)?.is_empty() {
            Ok(Value::Null)
        } else {
            Ok(self.read(commit, "RESEARCH.md")?.into())
        }
    }
}
fn worker_drafts(
    source: &Source<'_>,
    directory: &Path,
    p: &Value,
    docs: &mut Vec<Value>,
) -> Result<(), String> {
    let default = json!({"id":"solver","role":"lead","worktree":source.root});
    let workers = rows(&source.state["workers"]);
    let workers = if workers.is_empty() {
        std::slice::from_ref(&default)
    } else {
        workers
    };
    let text_file = |path: &Path| {
        io::canonical(path)?;
        String::from_utf8(io::bytes(path, 16_000_000)?)
            .map_err(|_| "The encoded data was not valid for encoding utf-8".to_owned())
    };
    for (i, w) in workers.iter().enumerate() {
        let id = s(&w["id"]);
        let work = directory.join(if i == 0 {
            "worktree".into()
        } else {
            format!("worktree-{}", i + 1)
        });
        if !agent_id(id) || w["worktree"].as_str() != work.to_str() {
            return Err("math_continuation_seed_worker_path_changed".into());
        }
        io::canonical(&work)?;
        let head = || source.git_text(&work, &["rev-parse", "HEAD"]);
        let before = head()?;
        let mut files = json!({});
        let problem = &source.state["problem"];
        for file in rows(&problem["ownedFiles"]) {
            files[s(file)] =
                text_file(&work.join(s(&problem["projectRelative"])).join(s(file)))?.into()
        }
        let note = work.join("RESEARCH.md");
        let notes = match fs::symlink_metadata(&note) {
            Ok(_) => text_file(&note)?.into(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
            Err(e) => return Err(e.to_string()),
        };
        let after = head()?;
        if before != after {
            return Err("math_continuation_seed_source_changed".into());
        }
        let mut captured =
            json!({"id":id,"headBefore":before,"headAfter":after,"sources":files,"notes":notes});
        if let Some(role) = w.get("role") {
            captured["role"] = role.clone()
        }
        let mut provenance = p.clone();
        provenance["commit"] = before.into();
        docs.push(doc(
            format!("draft-{id}"),
            "proof-source",
            canonical_json(&captured),
            &provenance,
        ));
    }
    Ok(())
}

fn previous(
    source: &Source<'_>,
    dir: &Path,
    path: &Path,
    docs: &mut Vec<Value>,
) -> Result<(), String> {
    let Some(hash) = source.state["continuationDigest"].as_str() else {
        return Ok(());
    };
    let snapshot = super::load(
        dir.join("continuation.json")
            .to_str()
            .ok_or("math_path_invalid")?,
        hash,
    )?;
    if snapshot.task_digest != source.state["taskDigest"]
        || snapshot.problem_receipt_digest != source.state["problem"]["receiptDigest"]
    {
        return Err("math_continuation_identity_changed".into());
    }
    for (i, a) in snapshot.attachments.into_iter().enumerate() {
        let mut provenance = json!({"source":a.source.unwrap_or_else(||format!("{}#{}",path.display(),a.id)),"runId":a.run_id.unwrap_or_else(||s(&source.state["runId"]).to_owned()),"evidence":a.evidence});
        if let Some(commit) = a.commit {
            provenance["commit"] = commit.into()
        }
        docs.push(doc(
            format!("previous-{}", i + 1),
            &a.kind,
            inherited(&a.kind, &a.text, 0)?,
            &provenance,
        ));
    }
    Ok(())
}
fn declarations(
    source: &Source<'_>,
    dir: &Path,
    p: &Value,
    docs: &mut Vec<Value>,
) -> Result<Vec<Value>, String> {
    let coop = &source.state["cooperation"];
    let mut commits = vec![];
    let mut keys = HashSet::new();
    let mut records = vec![];
    for n in rows(&coop["tasks"]).iter().chain(rows(&coop["history"])) {
        let t = &n["task"];
        for k in ["proof", "integratedCheck"] {
            if let Some(commit) = n[k]["commit"].as_str().filter(|c| !c.is_empty())
                && !commits.contains(&commit)
            {
                commits.push(commit)
            }
        }
        let passed = ["integratedCheck", "proof"]
            .iter()
            .any(|k| n[k]["passed"] == true && rows(&n[k]["conditions"]).is_empty());
        let key = canonical_json(&json!([t["proofPath"], t["theoremName"], t["type"]]));
        if t["kind"] != "lemma"
            || t["declaration"] == "definition"
            || t["conditional"] == true
            || !passed
            || ["proofPath", "theoremName", "type"]
                .iter()
                .any(|k| s(&t[k]).is_empty())
            || !keys.insert(key)
        {
            continue;
        }
        let mut row = pick(t, &["id", "type", "premises"]);
        if let Some(obj) = t.get("objective") {
            row["description"] = obj.clone()
        }
        row["file"] = t["proofPath"].clone();
        row["name"] = t["theoremName"].clone();
        records.push(row)
    }
    for (i, commit) in commits.into_iter().enumerate() {
        let valid = (40..=64).contains(&commit.len()) && super::lower_hex(commit);
        let capture = || -> Result<Value, String> {
            if !valid {
                return Err("math_continuation_seed_commit_invalid".into());
            }
            Ok(json!({
                "commit": commit,
                "sources": source.sources(commit)?,
                "notes": source.notes(commit)?,
            }))
        };
        let content =
            capture().unwrap_or_else(|error| json!({"commit":commit,"captureError":error}));
        let mut provenance = p.clone();
        if valid {
            provenance["commit"] = commit.into()
        } else {
            provenance.as_object_mut().unwrap().shift_remove("commit");
        }
        docs.push(doc(
            format!("seed-proof-snapshot-{}", i + 1),
            "proof-source",
            canonical_json(&content),
            &provenance,
        ))
    }
    let artifacts = knowledge::selected_records(dir, source.state)?;
    if !artifacts.is_empty() {
        let mut sources = json!({});
        for a in &artifacts {
            let commit = s(&a["proof"]["commit"]);
            if sources.get(commit).is_none() {
                sources[commit] = source.sources(commit)?
            }
            let d = &a["declaration"];
            let key = canonical_json(&json!([d["file"], d["name"], d["type"]]));
            if keys.insert(key) {
                let mut row = d.clone();
                row["id"] = a["id"].clone();
                records.push(row)
            }
        }
        docs.push(doc("seed-declaration-artifacts","proof-source",canonical_json(&json!({"schema":"theorem-os.continuation-declaration-archive.v2","artifacts":artifacts,"sourcesByCommit":sources})),p));
    }
    let mut ids = HashSet::new();
    for row in &mut records {
        let id = s(&row["id"]);
        if !ids.insert(id.to_owned()) {
            row["id"] = format!("{id}-{}", &digest(row)[..16]).into()
        }
    }
    Ok(records)
}
pub fn read(source_file: &Path, dest_file: &Path, state: &Value) -> Result<Value, String> {
    io::canonical(source_file)?;
    let dir = source_file.parent().ok_or("math_path_invalid")?;
    let bytes = io::bytes(source_file, usize::MAX)?;
    let raw: Value = serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes))
        .map_err(|e| e.to_string())?;
    let archived = theoremos_solver::archive::parse(&raw)?;
    let hash = sha(&bytes);
    if sha(io::bytes(source_file, usize::MAX)?) != hash {
        return Err("math_continuation_seed_source_changed".into());
    }
    let added = seed::source_identity(&archived, state, source_file)?.unwrap_or_default();
    let env = std::env::vars().collect::<HashMap<_, _>>();
    let git = Git::new(&env).map_err(|e| e.to_string())?;
    let source = Source {
        git: &git,
        state: &archived,
        root: Path::new(s(&archived["worktree"])),
    };
    let dest = Source {
        git: &git,
        state,
        root: Path::new(s(&state["worktree"])),
    };
    let canonical = match archived["cooperation"]["canonicalCommit"].as_str() {
        Some(c) => c.to_owned(),
        None => source.git_text(source.root, &["rev-parse", "HEAD"])?,
    };
    let problem = &state["problem"];
    let mut canonical_sources = json!({});
    for file in rows(&problem["ownedFiles"]) {
        let path = s(file);
        canonical_sources[path] = if added.contains(file) {
            dest.owned(s(&problem["baseCommit"]), path)
        } else {
            source.owned(&canonical, path)
        }?
        .into()
    }
    for (file, expected) in problem["trustedFiles"].as_object().into_iter().flatten() {
        if sha(source.owned(&canonical, file)?) != *expected {
            return Err("math_continuation_seed_source_policy_changed".into());
        }
    }
    let p = json!({"source":source_file,"runId":archived["runId"],"evidence":"recorded-not-replayed","commit":canonical});
    let mut documents = vec![
        doc(
            "seed-history",
            "diagnostics",
            sanitized(&archived, &hash)?,
            &p,
        ),
        doc("seed-recovery-guide", "research-notes", GUIDE, &p),
    ];
    worker_drafts(&source, dir, &p, &mut documents)?;
    drafts::collect(&source, source_file, &p, &mut documents)?;
    notes::collect(&mut documents, dir, source_file, &archived)?;
    previous(&source, dir, source_file, &mut documents)?;
    let candidates = declarations(&source, dir, &p, &mut documents)?;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as u64;
    Ok(json!({
        "schema": "theorem-os.single-continuation-source.v1",
        "taskDigest": state["taskDigest"],
        "problemReceiptDigest": problem["receiptDigest"],
        "sourcePolicyDigest": seed::source_policy(problem),
        "destination": {
            "runId": state["runId"], "stateFile": dest_file,
            "configurationDigest": seed::configuration(state),
        },
        "source": {
            "runId": archived["runId"], "stateFile": source_file, "stateDigest": hash,
            "canonicalCommit": canonical, "environmentDigest": archived["environmentDigest"], "capturedAt": now,
        },
        "canonicalSources": canonical_sources,
        "canonicalNotes": source.notes(&canonical)?,
        "documents": documents,
        "declarations": candidates,
    }))
}
