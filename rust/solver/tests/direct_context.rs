use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use theoremos_solver::direct_context;

#[test]
#[ignore = "compares the Rust implementation against the Bun reference with a disposable tutorial"]
fn hosted_context_and_permissions() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    fs::create_dir(&home).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("bun")
        .current_dir(root)
        .arg("tests/helpers/nativeDirectContext.ts")
        .arg(directory.path())
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    let field = |k: &str| v[k].as_str().unwrap();
    let path = |k: &str| Path::new(field(k));
    for (expected, feedback) in [
        ("expected", None),
        ("withFeedback", Some(field("feedback"))),
    ] {
        let actual = direct_context::build(
            &v["state"],
            field("taskText"),
            path("worktree"),
            path("tools"),
            path("envFile"),
            feedback,
        )
        .unwrap();
        for k in ["instructions", "message", "manifest"] {
            if let (Some(actual), Some(expected)) = (actual[k].as_str(), v[expected][k].as_str())
                && actual != expected
            {
                let index = actual
                    .chars()
                    .zip(expected.chars())
                    .take_while(|(a, b)| a == b)
                    .count();
                panic!(
                    "{k} first difference at {index}: Rust {:?}, hosted {:?}",
                    actual.chars().skip(index).take(220).collect::<String>(),
                    expected.chars().skip(index).take(220).collect::<String>()
                );
            }
            assert_eq!(actual[k], v[expected][k]);
        }
    }
    let plan = json!({
        "scheduler": "critical-path",
        "context": "essential",
        "custom": [
            {"id": "write", "name": "写作", "slot": "M1", "mode": "replace", "enabled": true, "instructions": "Prefer a short constructive proof. {{worktree}}"},
            {"id": "repair", "name": "Repair", "slot": "M3", "mode": "append", "enabled": true, "instructions": "Use one diagnostic at a time."},
            {"id": "notes", "name": "Notes", "slot": "M4", "mode": "replace", "enabled": true, "instructions": "Summarize the remaining gaps."},
            {"id": "organize", "name": "Organize", "slot": "M5", "mode": "replace", "enabled": true, "instructions": "TEAM_ONLY_GUIDANCE"},
            {"id": "disabled", "name": "Disabled", "slot": "M3", "mode": "replace", "enabled": false, "instructions": "DISABLED_GUIDANCE"},
        ]
    });
    let customized = direct_context::build_with_module_plan(
        &v["state"],
        field("taskText"),
        path("worktree"),
        path("tools"),
        path("envFile"),
        Some(field("feedback")),
        Some(&plan),
        None,
    )
    .unwrap();
    let instructions = customized["instructions"].as_str().unwrap();
    assert!(instructions.contains("Strategy M1 replace {\"id\":\"write\",\"name\":\"写作\"}"));
    assert!(instructions.contains("Prefer a short constructive proof. {{worktree}}"));
    assert!(
        !instructions.contains("Use installed library lemmas and test uncertain bridges early.")
    );
    assert!(instructions.contains("Repair the earliest error; avoid rebuilding dependencies"));
    assert!(instructions.contains("Use one diagnostic at a time."));
    assert!(instructions.contains("Summarize the remaining gaps."));
    assert!(!instructions.contains("Keep this file as a concise current checkpoint"));
    assert!(!instructions.contains("TEAM_ONLY_GUIDANCE"));
    assert!(!instructions.contains("DISABLED_GUIDANCE"));
    assert!(instructions.contains("Preserve original declaration kinds, names, parameters, types"));
    assert!(
        instructions
            .contains("The host freezes the sources and performs independent Lean acceptance")
    );
    let message = customized["message"].as_str().unwrap();
    assert!(message.contains(field("feedback")));
    assert!(message.contains("Frozen source context and immutable retrieval references:"));
    assert_eq!(customized["manifest"]["maxOptionalBytes"], 0);
    assert_eq!(
        customized["manifest"]["usedBytes"],
        instructions.len() + message.len()
    );
    assert_ne!(
        customized["manifest"]["contentDigest"],
        v["withFeedback"]["manifest"]["contentDigest"]
    );
    let paths = |key: &str| {
        v[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| PathBuf::from(p.as_str().unwrap()))
            .collect::<Vec<_>>()
    };
    // This integration binary runs only this test. Set the home before the synchronous mask calculation.
    unsafe { std::env::set_var("HOME", &home) };
    let permissions = direct_context::permissions(
        path("worktree"),
        path("profile"),
        &v["env"],
        path("executable"),
        &paths("hidden"),
        &paths("readable"),
    )
    .unwrap();
    assert_eq!(permissions, v["expectedPermissions"]);
}
