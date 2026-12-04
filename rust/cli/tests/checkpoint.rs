use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Output};

const LOG: &str =
    "DELIVERIES-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.jsonl";

fn checkpoint(root: &Path, log: &str, id: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_theorem-os"))
        .args(["checkpoint", "--log", log, "--request-id", id])
        .current_dir(root)
        .output()
        .unwrap()
}
fn assert_err(out: Output, msg: &str) {
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({"status":"error","error":msg})
    );
}
#[test]
fn appends_exact_events_without_overwriting_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let notes = "  Notes + unresolved inference\n";
    fs::write(root.join("RESEARCH.md"), notes).unwrap();
    let digest = format!("{:x}", Sha256::digest(notes));
    for id in ["first", "line\nwith\tcontrols"] {
        let out = checkpoint(root, LOG, id);
        assert!(out.status.success());
        assert!(out.stderr.is_empty());
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
            json!({"status":"queued","file":LOG})
        );
    }
    let log = fs::read_to_string(root.join(LOG)).unwrap();
    let events: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        events,
        ["first", "line\nwith\tcontrols"]
            .map(|id| json!({"kind":"checkpoint","requestId":id,"notesDigest":digest}))
    );
    assert_eq!(
        fs::metadata(root.join(LOG)).unwrap().permissions().mode() & 0o777,
        0o600
    );
}
#[test]
fn notes_and_logs_cannot_redirect_writes_or_acknowledge_empty_notes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let notes = root.join("RESEARCH.md");
    let err =
        "Save your current research in a nonempty RESEARCH.md before acknowledging the checkpoint.";
    fs::write(&notes, "\u{feff} \n").unwrap();
    assert_err(checkpoint(root, LOG, "req"), err);
    fs::write(&notes, vec![b'a'; 1_000_001]).unwrap();
    assert_err(checkpoint(root, LOG, "req"), err);
    let target = root.join("target");
    fs::write(&target, "private").unwrap();
    fs::remove_file(&notes).unwrap();
    symlink(&target, &notes).unwrap();
    assert_err(checkpoint(root, LOG, "req"), err);
    fs::remove_file(&notes).unwrap();
    fs::write(&notes, "valid").unwrap();
    assert_err(
        checkpoint(root, "../escape", "req"),
        "math_delivery_log_invalid",
    );
    fs::hard_link(&target, root.join(LOG)).unwrap();
    assert_err(checkpoint(root, LOG, "req"), "math_delivery_log_invalid");
    fs::remove_file(root.join(LOG)).unwrap();
    symlink(&target, root.join(LOG)).unwrap();
    assert_err(checkpoint(root, LOG, "req"), "math_path_invalid");
    assert_eq!(fs::read_to_string(target).unwrap(), "private");
}
