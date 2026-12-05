//! Exercise a checkout entry reached through a package manager's symlink.
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
};

#[test]
fn checkout_entry_requires_rust_unless_compatibility_is_explicit() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("package with spaces");
    let bin = root.join("bin");
    let release = root.join("target/release");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(&release).unwrap();
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::copy(project.join("bin/theorem-os"), bin.join("theorem-os")).unwrap();
    let entry = temp.path().join("deepscientist-math");
    symlink("package with spaces/bin/theorem-os", &entry).unwrap();
    let mock_bin = temp.path().join("mock-bin");
    fs::create_dir(&mock_bin).unwrap();
    let call = |args: &[&str]| {
        Command::new(&entry)
            .args(args)
            .current_dir(temp.path())
            .env("PATH", &mock_bin)
            .env_remove("THEOREMOS_LIBRARY_HOST_CONFIG")
            .output()
            .unwrap()
    };

    let native = release.join("theorem-os");
    symlink(env!("CARGO_BIN_EXE_theorem-os"), &native).unwrap();
    let help = call(&["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Native Rust commands"));
    let compatibility_help = call(&["--compatibility", "--help"]);
    assert!(compatibility_help.status.success());
    assert_eq!(
        compatibility_help.stdout,
        fs::read(project.join("bin/math-help.txt")).unwrap()
    );
    let json = r#"{"schema":"theorem-os.finite-boolean-cnf.v1","variables":["A"],"clauses":[]}"#;
    let output = call(&["check-finite", "--json", json]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["satisfyingCount"],
        2
    );

    // Record legacy invocations without running a real solver or depending on Bun.
    let bun = mock_bin.join("bun");
    fs::write(&bun, "#!/bin/sh\nprintf '%s\\n' \"$PWD\" \"$@\"\nexit 42\n").unwrap();
    fs::set_permissions(&bun, fs::Permissions::from_mode(0o755)).unwrap();
    let check_fallback = |args: &[&str]| {
        let result = call(&[&["--compatibility"], args].concat());
        assert_eq!(result.status.code(), Some(42), "{args:?}");
        let output = String::from_utf8(result.stdout).unwrap();
        let lines = output.lines().collect::<Vec<_>>();
        assert_eq!(lines[0], temp.path().to_str().unwrap());
        assert_eq!(Path::new(lines[1]), bin.join("math.ts"));
        assert_eq!(&lines[2..], args);
    };
    let component = call(&["component", "check", "--name", "literal $x"]);
    assert_eq!(component.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&component.stderr).contains("component name"));
    check_fallback(&["run", "--agent-team", "3"]);
    let run = call(&["run", "--agent-team", "3"]);
    assert_eq!(run.status.code(), Some(1));
    assert!(run.stdout.is_empty());
    assert!(call(&["knowledge", "--help"]).status.success());
    for args in [
        &["inspect", "--format", "json", "--run", "saved result"][..],
        &["inspect", "--format", "plan", "--run", "missing"][..],
        &[
            "recover",
            "--recheck",
            "saved result",
            "--packages",
            "pinned packages",
        ][..],
    ] {
        let result = call(args);
        assert_eq!(result.status.code(), Some(1), "{args:?}");
        assert!(result.stdout.is_empty());
    }
    let error = call(&["check-finite", "--json", "{}"]);
    assert_eq!(error.status.code(), Some(1));
    assert!(error.stdout.is_empty());
    let knowledge = call(&["knowledge", "stats", "--catalog", "missing file"]);
    assert_eq!(knowledge.status.code(), Some(1));
    assert!(knowledge.stdout.is_empty());

    fs::remove_file(native).unwrap();
    let missing = call(&["check-finite", "--json", json]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(missing.stdout.is_empty());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("cargo build --locked --release"));
    check_fallback(&["check-finite", "--json", json]);
}
