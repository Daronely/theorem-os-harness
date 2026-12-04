use serde_json::Value;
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
