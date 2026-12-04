use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, Output};

fn call(root: &Path, action: &str, name: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_theorem-os"))
        .arg("__package")
        .arg(root.join("bin/math.ts"))
        .args(["component", action, "--name", name])
        .output()
        .unwrap()
}

fn passed(out: Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
fn rejected(out: Output, message: &str) {
    assert_eq!(out.status.code(), Some(1));
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains(message), "{error}");
}

#[test]
fn compiles_and_exercises_the_edited_source() {
    let temp = tempfile::Builder::new()
        .prefix("component with spaces-")
        .tempdir()
        .unwrap();
    let root = temp.path();
    passed(call(root, "init", "my-search"));
    let path = root.join("rust/components/my-search.rs");
    let source = fs::read_to_string(&path).unwrap();
    let report =
        || serde_json::from_str::<Value>(&passed(call(root, "check", "my-search"))).unwrap();
    let original = report();
    assert_eq!(original["component"], "my-search-v1");
    assert_eq!(original["readyTasks"], json!(["goal", "research"]));
    assert_eq!(original["checks"].as_array().unwrap().len(), 5);
    fs::write(
        &path,
        source
            .replace("!= Kind::Goal", "== Kind::Goal")
            .replace("my-search-v1", "edited-v2"),
    )
    .unwrap();
    let edited = report();
    assert_eq!(edited["component"], "edited-v2");
    assert_eq!(edited["readyTasks"], json!(["research", "goal"]));
    let order = "candidates.sort_by_key(|task| task.kind != Kind::Goal);";
    for (replacement, error) in [
        (
            "return tasks.iter().collect();",
            "each ready task exactly once",
        ),
        (
            "if !candidates.is_empty() { candidates[1] = candidates[0]; }",
            "each ready task exactly once",
        ),
        (
            "if routes[0].max_turns.is_some() { return vec![&tasks[0]]; }",
            "exhausted route",
        ),
        ("tasks[0].paused = true;", "cannot assign"),
    ] {
        fs::write(&path, source.replace(order, replacement)).unwrap();
        rejected(call(root, "check", "my-search"), error);
    }
}

#[test]
fn preserves_current_and_historical_extensions_and_rejects_path_aliases() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for dir in ["src/components", "scripts/components", "rust/components"] {
        let path = root
            .join(dir)
            .join("saved")
            .with_extension(if dir.starts_with("rust") { "rs" } else { "ts" });
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"work in progress").unwrap();
        rejected(call(root, "init", "saved"), "already exists");
        if !dir.starts_with("rust") {
            rejected(call(root, "check", "saved"), "pinned historical");
            assert!(!root.join("rust/components/saved.rs").exists());
        }
        assert_eq!(fs::read(&path).unwrap(), b"work in progress");
        fs::remove_file(path).unwrap();
    }
    for name in [
        "../escape",
        "bad/name",
        "NotLowercase",
        "bad--name",
        "trailing-",
        "",
        &"a".repeat(65),
    ] {
        rejected(call(root, "init", name), "component name");
    }
    let outside = tempfile::tempdir().unwrap();
    fs::remove_dir(root.join("rust/components")).unwrap();
    symlink(outside.path(), root.join("rust/components")).unwrap();
    rejected(call(root, "init", "saved"), "math_path_invalid");
    assert!(!outside.path().join("saved.rs").exists());
}
