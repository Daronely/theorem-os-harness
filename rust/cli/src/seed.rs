//! Initialize an idle researcher from frozen historical sources.
use crate::{
    build,
    edit::{Lease, Run},
    report_flags::{flags, required},
    startup::write,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::MetadataExt, path::Path, time::Duration};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::{
    continuation::{self, capture, input, seed, seed_checkout, seed_documents},
    io,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HELP: &str = "Usage: theorem-os continuation-seed --source-run OLD_RESULT_OR_STATE --run NEW_RESULT_OR_STATE --build-manifest NEW_MANIFEST [--timeout-seconds N]\nInitializes an idle, zero-turn run prepared by the new build, using the same workspace, task and frozen problem receipt. Captures canonical sources, task identities and all worker drafts as advisory continuation material, then creates fresh helper receipts without a model. The source run stays unchanged. Interrupted initialization can be retried with the same arguments. Use 0 to disable the verification timeout.";
const FROZEN: &str = "continuation-single-source.json";
const REPORT: &str = "continuation-seed.json";
const INPUT_BINDING: &str = "continuation-input-binding.json";

fn sha(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn json_file(file: &Path) -> Result<Value> {
    Ok(serde_json::from_str(&io::text(file, usize::MAX)?)?)
}

fn frozen_json(file: &Path) -> Result<Value> {
    io::canonical(file)?;
    if fs::symlink_metadata(file)?.mode() & 0o777 != 0o400 {
        return Err("math_continuation_seed_source_not_frozen".into());
    }
    json_file(file)
}

fn verify_owner(state: &Value, native: bool) -> Result<()> {
    if native {
        if !seed::native_owner(state) {
            return Err("math_continuation_seed_requires_native_prepared_run".into());
        }
        Ok(())
    } else {
        pinned_skill(state)
    }
}

fn input_binding(digest: &str) -> Value {
    json!({"schema":"theorem-os.continuation-input-binding.v1","snapshotDigest":digest})
}

pub(crate) fn publish_input(directory: &Path, input: &input::Input, lease: &Lease) -> Result<()> {
    let binding_file = directory.join(INPUT_BINDING);
    let binding = input_binding(&input.digest);
    io::canonical(&binding_file)?;
    let exists = binding_file.try_exists()?;
    if directory.join(FROZEN).try_exists()?
        || directory.join(REPORT).try_exists()?
        || (exists && frozen_json(&binding_file)? != binding)
    {
        return Err("math_continuation_identity_changed".into());
    }
    lease.held()?;
    input.publish(directory)?;
    if !exists {
        write(&binding_file, &binding, 0o400, lease)?;
    }
    Ok(())
}

fn verify_snapshot(state: &Value, directory: &Path, digest: &str, changed: &str) -> Result<()> {
    let path = directory.join("continuation.json");
    let snapshot = continuation::load(path.to_str().ok_or("math_path_invalid")?, digest)?;
    if state["taskDigest"] != snapshot.task_digest
        || state["problem"]["receiptDigest"] != snapshot.problem_receipt_digest
    {
        return Err(changed.into());
    }
    Ok(())
}

/// On resume, bind the captured source and immutable attachments to this run.
/// A zero-turn run must also have the exact committed capture installed.
pub(crate) fn resume_commit(state: &Value, file: &Path, zero_turn: bool) -> Result<Option<String>> {
    let directory = file.parent().ok_or("math_path_invalid")?;
    let source_file = directory.join(FROZEN);
    let report_file = directory.join(REPORT);
    let input_file = directory.join(INPUT_BINDING);
    io::canonical(&source_file)?;
    io::canonical(&input_file)?;
    let has_source = source_file.try_exists()?;
    let has_report = report_file.try_exists()?;
    let has_input = input_file.try_exists()?;
    if state["continuationDigest"].is_null() && !has_source && !has_report && !has_input {
        return Ok(None);
    }
    if state["problem"]["libraryBinding"]
        .get("hostConfiguration")
        .is_some()
    {
        return Err("library_knowledge_history_unauthorized".into());
    }
    if has_input {
        let changed = "math_continuation_identity_changed";
        let digest = state["continuationDigest"].as_str().ok_or(changed)?;
        if has_source || has_report || frozen_json(&input_file)? != input_binding(digest) {
            return Err(changed.into());
        }
        verify_snapshot(state, directory, digest, changed)?;
        return Ok(None);
    }
    if !has_report {
        return Err("math_continuation_seed_incomplete".into());
    }
    let report = json_file(&report_file)?;
    if report["stage"] != "complete" {
        return Err("math_continuation_seed_incomplete".into());
    }
    let report = frozen_json(&report_file)?;
    let source = frozen_json(&source_file)?;
    let origin = Path::new(
        source["source"]["stateFile"]
            .as_str()
            .ok_or("math_continuation_seed_identity_changed")?,
    );
    let digest = state["continuationDigest"]
        .as_str()
        .ok_or("math_continuation_seed_identity_changed")?;
    seed::capture_identity(&source, state, file, origin)?;
    if report["schema"] != "theorem-os.continuation-seed.v1"
        || report["sourcesInstalled"] != true
        || report["stateFile"] != json!(file)
        || report["runId"] != state["runId"]
        || report["sourceRunId"] != source["source"]["runId"]
        || report["sourceStateFile"] != json!(origin)
        || report["snapshotDigest"] != digest
        || report["sourceDigest"] != sha(canonical_json(&source))
    {
        return Err("math_continuation_seed_identity_changed".into());
    }
    verify_snapshot(
        state,
        directory,
        digest,
        "math_continuation_seed_identity_changed",
    )?;
    let commit = report["canonicalCommit"]
        .as_str()
        .ok_or("math_continuation_seed_identity_changed")?;
    if zero_turn {
        seed_checkout::check_installed(state, &source, commit)?;
    }
    Ok(Some(commit.to_owned()))
}

fn pinned_skill(state: &Value) -> Result<()> {
    fn collect(directory: &Path, relative: &Path, records: &mut Vec<Value>) -> Result<()> {
        let absolute = directory.join(relative);
        io::canonical(&absolute)?;
        let mut entries = fs::read_dir(&absolute)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_cached_key(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .encode_utf16()
                .collect::<Vec<_>>()
        });
        for entry in entries {
            let name = entry.file_name();
            name.to_str().ok_or("math_codex_skill_file_invalid")?;
            let child = relative.join(name);
            let kind = entry.file_type()?;
            if kind.is_dir() {
                collect(directory, &child, records)?;
            } else if kind.is_file() {
                records.push(build::build_file(&entry.path(), &child)?);
            } else {
                return Err("math_codex_skill_file_invalid".into());
            }
        }
        Ok(())
    }
    const NAME: &str = "theoremos-research";
    let expected = &state["researchSkill"];
    if expected.is_null() {
        return Err("math_research_skill_identity_missing".into());
    }
    let worktree = Path::new(state["worktree"].as_str().ok_or("math_path_invalid")?);
    let directory = worktree.join(".agents/skills").join(NAME);
    let file = directory.join("SKILL.md");
    io::canonical(&file)?;
    let mut files = Vec::new();
    collect(&directory, Path::new(""), &mut files)?;
    let skill = io::text(&file, 16_000_000)?;
    let normalized = skill.replace("\r\n", "\n");
    let frontmatter = normalized
        .strip_prefix("---\n")
        .and_then(|text| text.split_once("\n---"))
        .filter(|(_, rest)| rest.is_empty() || rest.starts_with('\n'))
        .map(|(header, _)| header)
        .ok_or("math_codex_skill_metadata_invalid")?;
    let named = frontmatter.lines().any(|line| {
        line.strip_prefix("name:")
            .is_some_and(|v| v.trim_matches([' ', '\t']) == NAME)
    });
    let described = frontmatter.lines().any(|line| {
        line.strip_prefix("description:")
            .is_some_and(|v| v.trim_start_matches([' ', '\t']).encode_utf16().count() >= 2)
    });
    if !named || !described {
        return Err("math_codex_skill_metadata_invalid".into());
    }
    if !files
        .iter()
        .any(|v| v["path"] == "SKILL.md" && v["sha256"] == sha(&skill))
        || expected["name"] != NAME
        || !matches!(expected["loading"].as_str(), Some("native" | "file"))
        || expected["digest"] != sha(canonical_json(&json!({"name":NAME,"files":files})))
    {
        return Err("math_research_skill_changed".into());
    }
    Ok(())
}

fn install(
    run: &Run,
    captured: &Value,
    mut state: Value,
    lease: &Lease,
    seeded: bool,
    timeout: Option<Duration>,
    native: bool,
) -> Result<u8> {
    let directory = run.state.parent().ok_or("math_path_invalid")?;
    let frozen_file = directory.join(FROZEN);
    let report_file = directory.join(REPORT);
    io::canonical(&report_file)?;
    let previous = if seeded && report_file.try_exists()? {
        json_file(&report_file)?
    } else {
        Value::Null
    };
    let source_digest = sha(canonical_json(captured));
    if native && !previous.is_null() && previous["sourceDigest"] != source_digest {
        return Err("math_continuation_seed_identity_changed".into());
    }
    if native && previous["stage"] == "complete" {
        resume_commit(&state, &run.state, true)?;
        println!("{previous}");
        return Ok(0);
    }
    let previous = previous["canonicalCommit"].as_str();
    seed_checkout::check(&state, previous, seeded)?;
    if !seeded {
        write(&frozen_file, captured, 0o400, lease)?;
    }
    let declarations = captured["declarations"]
        .as_array()
        .ok_or("math_continuation_snapshot_invalid")?;
    let mut report = json!({
        "schema":"theorem-os.continuation-seed.v1",
        "sourceRunId":captured["source"]["runId"],"runId":state["runId"],"sourceStateFile":captured["source"]["stateFile"],
        "stateFile":run.state,"sourceDigest":source_digest,"stage":"frozen",
        "candidates":declarations.iter().map(|d| &d["id"]).collect::<Vec<_>>(),"checked":[],"failed":[],"evidence":"advisory-sources-require-recheck",
    });
    if let Some(commit) = previous {
        report["canonicalCommit"] = commit.into();
    }
    let result = (|| -> Result<()> {
        let snapshot = seed_documents::publish(captured, &source_digest, directory)?;
        report["snapshotDigest"] = snapshot["digest"].clone();
        if let Some(expected) = state.get("continuationDigest")
            && expected != &snapshot["digest"]
        {
            return Err("math_continuation_seed_destination_changed".into());
        }
        write(&report_file, &report, 0o600, lease)?;
        let commit = seed_checkout::prepare(&state, captured, previous)?;
        report["canonicalCommit"] = commit.clone().into();
        report["stage"] = "installing".into();
        write(&report_file, &report, 0o600, lease)?;
        state["continuationDigest"] = snapshot["digest"].clone();
        write(&run.state, &state, 0o600, lease)?;
        lease.held()?;
        seed_checkout::install(&state, &commit)?;
        report["sourcesInstalled"] = true.into();
        write(&report_file, &report, 0o600, lease)?;
        println!(
            "{}",
            json!({
                "event":"continuation_seed_installed",
                "sourceRunId":captured["source"]["runId"],"runId":state["runId"],"candidates":declarations.len(),
                "snapshotDigest":snapshot["digest"],"researchMode":if native {"native"} else {"skill"},"acceptance":"not-assessed",
            })
        );
        if !declarations.is_empty() {
            report["stage"] = "checking".into();
            write(&report_file, &report, 0o600, lease)?;
            theoremos_library::recovery::recheck::seed::recheck(
                &state,
                directory,
                &commit,
                declarations,
                timeout,
                || {
                    lease.held()?;
                    verify_owner(&state, native)?;
                    seed::prepared(&state, &run.state, true)?;
                    Ok(())
                },
                |results| {
                    for (d, error) in results {
                        let mut event = json!({"event":"continuation_seed_declaration_checked","id":d["id"],"name":d["name"],"passed":error.is_none()});
                        if let Some(error) = error {
                            report["failed"]
                                .as_array_mut()
                                .unwrap()
                                .push(d["id"].clone());
                            if report.get("declarationFailures").is_none() {
                                report["declarationFailures"] = json!([]);
                            }
                            report["declarationFailures"]
                                .as_array_mut()
                                .unwrap()
                                .push(json!({"id":d["id"],"name":d["name"],"error":error}));
                            event["error"] = error.as_str().into();
                        } else {
                            report["evidence"] = "fresh-helper-receipts".into();
                            report["checked"]
                                .as_array_mut()
                                .unwrap()
                                .push(d["id"].clone());
                        }
                        println!("{event}");
                    }
                    write(&report_file, &report, 0o600, lease)?;
                    Ok(())
                },
            )?;
        }
        seed::prepared(&state, &run.state, true)?;
        report["stage"] = "complete".into();
        write(
            &report_file,
            &report,
            if native { 0o400 } else { 0o600 },
            lease,
        )?;
        if native {
            return Ok(());
        }
        state
            .as_object_mut()
            .unwrap()
            .remove("pendingContinuationSource");
        write(&run.state, &state, 0o600, lease)?;
        Ok(())
    })();
    if let Err(error) = result {
        report["stage"] = "interrupted".into();
        report["error"] = error.to_string().into();
        write(&report_file, &report, 0o600, lease)?;
        return Err(error);
    }
    println!("{report}");
    Ok(0)
}

fn execute(args: &[String]) -> Result<Option<u8>> {
    let flags = flags(
        args,
        &["source-run", "run", "build-manifest", "timeout-seconds"],
    )?;
    if flags.contains_key("help") {
        println!("{HELP}");
        return Ok(Some(0));
    }
    if let Some(seconds) = flags.get("timeout-seconds")
        && !seconds
            .trim()
            .parse::<f64>()
            .is_ok_and(|n| (0.0..=9_007_199_254_740_991.).contains(&n) && n.fract() == 0.)
    {
        return Err("invalid --timeout-seconds".into());
    }
    let source_run = Run::open(required(&flags, "source-run")?)?;
    let run = Run::open(required(&flags, "run")?)?;
    io::canonical(&source_run.state)?;
    if source_run.state == run.state {
        return Err("math_continuation_seed_identity_changed".into());
    }
    let directory = run.state.parent().ok_or("math_path_invalid")?;
    // The archive reader checks the result binding before acquiring a lease, then
    // reads again under the lease before admitting the actual import.
    run.read_state()?;
    let lease = Lease::acquire(directory, "run.lock")?;
    let state = run.read_state()?;
    if std::env::var_os("THEOREMOS_LIBRARY_HOST_CONFIG").is_some()
        || state["problem"]["libraryBinding"]
            .get("hostConfiguration")
            .is_some()
    {
        return Err("library_knowledge_history_unauthorized".into());
    }
    let frozen_file = directory.join(FROZEN);
    io::canonical(&frozen_file)?;
    let seeded = frozen_file.try_exists()?;
    seed::prepared(&state, &run.state, seeded)?;
    let manifest = fs::canonicalize(required(&flags, "build-manifest")?)?;
    let native_manifest = build::is_native_manifest(&manifest);
    // A pinned Skill run can use the standalone CLI for maintenance.
    let native = seed::native_owner(&state) || state["researchMode"] != "skill";
    if native && !native_manifest {
        return Err("math_continuation_seed_requires_native_prepared_run".into());
    }
    verify_owner(&state, native)?;
    let root = if native_manifest {
        build::native_root()?
    } else {
        build::root(None)?
    };
    if state["buildDigest"] != sha(build::verify_solver_manifest(&manifest, &root)?) {
        return Err("math_continuation_seed_build_changed".into());
    }
    let source = if seeded {
        frozen_json(&frozen_file)?
    } else {
        capture::read(&source_run.state, &run.state, &state)?
    };
    seed::capture_identity(&source, &state, &run.state, &source_run.state)?;
    let declarations = source["declarations"]
        .as_array()
        .ok_or("math_continuation_snapshot_invalid")?;
    if !declarations.is_empty() {
        let project = Path::new(state["worktree"].as_str().ok_or("math_path_invalid")?).join(
            state["problem"]["projectRelative"]
                .as_str()
                .ok_or("math_path_invalid")?,
        );
        if !theoremos_library::recovery::recheck::seed::supported_packages(
            &project,
            &directory.join("environment-solver.json"),
        )? {
            if native_manifest {
                return Err("math_lake_packages_unavailable: install the locked packages under .lake/packages or prepare the run with DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS.".into());
            }
            return Ok(None);
        }
    }
    let timeout = flags
        .get("timeout-seconds")
        .map_or(Some(180.0), |s| s.trim().parse::<f64>().ok())
        .map(|s| s as u64)
        .filter(|s| *s != 0)
        .map(Duration::from_secs);
    if source["schema"] != "theorem-os.single-continuation-source.v1"
        || source["source"]["runId"].as_str().is_none()
        || source
            .get("canonicalNotes")
            .is_none_or(|v| !v.is_null() && !v.is_string())
    {
        return Err("math_continuation_snapshot_invalid".into());
    }
    install(&run, &source, state, &lease, seeded, timeout, native).map(Some)
}

pub fn run(args: &[String]) -> std::result::Result<Option<u8>, String> {
    execute(args).map_err(|e| e.to_string())
}
