use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn cmd(exe: &str, root: &Path) -> Command {
    let mut cmd = Command::new(exe);
    for k in ["ALLOWLIST", "ALLOWLIST_FILE", "ADMINS"] {
        cmd.env_remove(format!("THEOREMOS_WEB_{k}"));
    }
    cmd.env("THEOREMOS_WEB_DATA_ROOT", root);
    cmd
}

#[test]
fn counts_milestones_and_prints_only_aggregates() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("accounts")).unwrap();
    fs::write(
        root.join("allowlist.txt"),
        "  PRIVATE@example.invalid # event\n# comment\n",
    )
    .unwrap();
    for (i,account) in [
        json!({"email":"private@example.invalid","createdAt":"2026-01-01T00:00:00Z","firstRunAt":"2026-01-01T03:00:00Z","firstAcceptedAt":"2026-01-01T03:30:00Z"}),
        json!({"username":"inactive"}),
        json!({"username":"removed","firstLoginAt":"2026-01-01T01:00:00Z","firstRunAt":"2026-01-01T02:30:00Z"}),
    ].iter().enumerate() {
        fs::write(root.join("accounts").join(format!("{i:064x}.json")),serde_json::to_vec(account).unwrap()).unwrap();
    }
    fs::write(root.join("accounts/notes.json"), "ignored!").unwrap();
    for json_out in [false, true] {
        let mut args = vec!["--applications", "6"];
        if json_out {
            args.push("--json");
        }
        let make = |exe| {
            let mut cmd = cmd(exe, root);
            if exe == "bun" {
                cmd.arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../scripts/web-funnel.ts"
                ));
            }
            cmd.env("THEOREMOS_WEB_ALLOWLIST", " Private@example.invalid ")
                .env("THEOREMOS_WEB_ADMINS", "admin@example.invalid")
                .args(&args);
            cmd
        };
        let result = make(env!("CARGO_BIN_EXE_web-funnel")).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = std::str::from_utf8(&result.stdout).unwrap();
        assert!(!stdout.contains('@'));
        if json_out {
            let report: Value = serde_json::from_str(stdout).unwrap();
            assert_eq!(
                report,
                json!({
                "steps":[{"step":"applied","count":6},{"step":"allowlisted","count":4,"ofPrevious":66.7},
                    {"step":"logged_in","count":2,"ofPrevious":50},{"step":"submitted","count":2,"ofPrevious":100},
                    {"step":"accepted","count":1,"ofPrevious":50}],
                "medianHours":{"loginToRun":2.3,"runToAccepted":0.5}})
            );
        } else {
            assert!(stdout.contains("登录到首次提交（中位数） 2.3 小时"));
        }
        if std::env::var_os("THEOREMOS_TEST_BUN_PARITY").is_some() {
            let legacy = make("bun").output().unwrap();
            assert!(
                legacy.status.success(),
                "{}",
                String::from_utf8_lossy(&legacy.stderr)
            );
            assert_eq!(result.stdout, legacy.stdout);
        }
    }
}

#[test]
fn unknown_data_path_is_never_created() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("missing");
    let out = cmd(env!("CARGO_BIN_EXE_web-funnel"), &missing)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("No workbench accounts"));
    assert!(!missing.exists());
}

#[cfg(unix)]
#[test]
fn adds_requested_applications_without_contacting_github() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("allowlist.txt"), "").unwrap();
    let gh = root.join("gh");
    fs::write(&gh,"#!/bin/sh\n[ \"$*\" = 'issue list --repo HuggingMath/TheoremOS --label early-access --state all --limit 1000 --json number' ] || exit 9\nprintf '%s' '[{\"number\":1},{\"number\":2}]'\n").unwrap();
    fs::set_permissions(gh, fs::Permissions::from_mode(0o700)).unwrap();
    let out = cmd(env!("CARGO_BIN_EXE_web-funnel"), root)
        .env("PATH", root)
        .args(["--applications", "3", "--github", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["steps"][0], json!({"step":"applied","count":5}));
    assert!(r["steps"][2].get("ofPrevious").is_none());
    assert_eq!(r["medianHours"], json!({}));
}
