use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("/usr/bin/git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}
fn check(project: &Path, commit: &str, file: &str) -> Output {
    check_with_args(project, commit, file, &[])
}

fn check_with_args(project: &Path, commit: &str, file: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_theorem-os"))
        .env("PATH", "/no-runtime")
        .args(["run", "check-statement", "--workspace"])
        .arg(project)
        .args([
            "--commit",
            commit,
            "--file",
            file,
            "--timeout-seconds",
            "15",
        ])
        .args(args)
        .output()
        .unwrap()
}

#[test]
#[ignore = "requires Linux Bubblewrap and installed Lean 4.36.0"]
fn elaborates_only_committed_inputs_in_an_offline_namespace() {
    let f = tempfile::tempdir().unwrap();
    let project = f.path().join("nested");
    fs::create_dir(&project).unwrap();
    for (name, source) in [
        (
            "lakefile.toml",
            "name = \"fixture\"\n[[lean_lib]]\nname = \"Helper\"\n",
        ),
        (
            "lake-manifest.json",
            r#"{"version":"1.1.0","packagesDir":".lake/packages","packages":[],"name":"fixture","lakeDir":".lake"}"#,
        ),
        ("lean-toolchain", "leanprover/lean4:v4.36.0\n"),
        ("Helper.lean", "def claim := True\n"),
        (
            "Goal.lean",
            "import Helper\ntheorem primary : claim := by sorry\n",
        ),
    ] {
        fs::write(project.join(name), source).unwrap();
    }
    git(f.path(), &["init", "-q"]);
    let save = || {
        git(f.path(), &["add", "nested"]);
        git(
            f.path(),
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@localhost",
                "commit",
                "--no-gpg-sign",
                "-qm",
                "fixture",
            ],
        );
        git(f.path(), &["rev-parse", "HEAD"])
    };
    let valid = save();
    fs::write(
        project.join("Goal.lean"),
        "import Helper\ntheorem primary : MissingType := by sorry\n",
    )
    .unwrap();
    let bad = save();
    fs::write(project.join("Goal.lean"), "untracked edit\n").unwrap();
    let old = check(&project, &valid, "Goal.lean");
    assert!(
        old.status.success(),
        "{} {}",
        String::from_utf8_lossy(&old.stdout),
        String::from_utf8_lossy(&old.stderr)
    );
    let old: Value = serde_json::from_slice(&old.stdout).unwrap();
    assert_eq!(old["commit"], valid);
    assert_eq!(old["authority"], "advisory-lean-process");
    assert_eq!(old["messages"][0]["severity"], "warning");
    assert_eq!(old["phases"][0]["file"], "Helper.lean");
    assert_eq!(old["phases"][1]["file"], "Goal.lean");
    let failed = check(&project, &bad, "Goal.lean");
    assert_eq!(failed.status.code(), Some(1));
    let failed: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(failed["reason"], "math_statement_check_failed");
    assert!(
        failed["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["severity"] == "error"
                && m["file"] == "Goal.lean"
                && m["message"].as_str().unwrap().contains("MissingType"))
    );
    assert!(!project.join(".lake").exists());
    assert_eq!(
        fs::read_to_string(project.join("Goal.lean")).unwrap(),
        "untracked edit\n"
    );
    let invalid = check(&project, "HEAD", "Goal.lean");
    assert!(!invalid.status.success());
    assert!(!check(&project, &valid, "../Goal.lean").status.success());
    fs::write(
        project.join("lakefile.toml"),
        "name = \"fixture\"\n[[require]]\nname = \"fixturelib\"\n",
    )
    .unwrap();
    let external = check(&project, &save(), "Goal.lean");
    assert!(!external.status.success());
    assert!(
        String::from_utf8_lossy(&external.stderr)
            .contains("math_statement_requires_git_pinned_packages")
    );

    // Lake's root DSL can use distinct package and library source directories.
    fs::remove_file(project.join("lakefile.toml")).unwrap();
    let lakefile = project.join("lakefile.lean");
    fs::write(
        &lakefile,
        "import Lake\nopen Lake DSL\npackage fixture where\n  srcDir := \"theories\"\nlean_lib Local where\n  srcDir := \"proofs\"\n",
    )
    .unwrap();
    fs::create_dir_all(project.join("theories/proofs")).unwrap();
    fs::write(
        project.join("theories/proofs/Local.lean"),
        "def localValue := 37\n",
    )
    .unwrap();
    fs::write(
        project.join("Goal.lean"),
        "import Local\nexample : localValue = 37 := rfl\n",
    )
    .unwrap();
    let committed = save();
    fs::write(&lakefile, "uncommitted config edit\n").unwrap();
    let checked = check(&project, &committed, "Goal.lean");
    assert!(
        checked.status.success(),
        "{} {}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["commit"], committed);
    assert_eq!(report["phases"][0]["file"], "theories/proofs/Local.lean");
    assert_eq!(report["phases"][1]["file"], "Goal.lean");
    assert_eq!(
        fs::read_to_string(&lakefile).unwrap(),
        "uncommitted config edit\n"
    );
    assert!(!project.join("lakefile.toml").exists());
}

#[test]
#[ignore = "requires Linux Bubblewrap and installed Lean 4.36.0"]
fn builds_a_committed_lake_target_before_elaborating_the_statement() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path();
    for (file, source) in [
        ("lean-toolchain", "leanprover/lean4:v4.36.0\n"),
        (
            "lake-manifest.json",
            r#"{"version":"1.2.0","packagesDir":".lake/packages","packages":[],"name":"fixture","lakeDir":".lake"}"#,
        ),
        (
            "lakefile.lean",
            r#"import Lake
open Lake DSL
package fixture

target prepare pkg : System.FilePath := Job.async do
  let path := pkg.buildDir / "prepared.txt"
  IO.FS.createDirAll path.parent.get!
  IO.FS.writeFile path "prepared"
  return path
"#,
        ),
        (
            "Goal.lean",
            r#"import Lean
open Lean Elab Command in
run_cmd do
  unless (← IO.FS.readFile ".lake/build/prepared.txt") == "prepared" do
    throwError "incorrect prerequisite"
theorem goal : True := by sorry
"#,
        ),
    ] {
        fs::write(project.join(file), source).unwrap();
    }
    git(project, &["init", "-q"]);
    git(project, &["add", "."]);
    git(
        project,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@localhost",
            "commit",
            "--no-gpg-sign",
            "-qm",
            "fixture",
        ],
    );
    let commit = git(project, &["rev-parse", "HEAD"]);
    fs::write(project.join("lakefile.lean"), "uncommitted config edit\n").unwrap();

    let without_build = check(project, &commit, "Goal.lean");
    assert_eq!(without_build.status.code(), Some(1));
    let without_build: Value = serde_json::from_slice(&without_build.stdout).unwrap();
    assert_eq!(without_build["phases"][0]["file"], "Goal.lean");

    let checked = check_with_args(project, &commit, "Goal.lean", &["--lake-build", "prepare"]);
    assert!(
        checked.status.success(),
        "{} {}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["sourceDigest"], without_build["sourceDigest"]);
    assert_eq!(report["lakeBuildTargets"], serde_json::json!(["prepare"]));
    assert_eq!(report["phases"][0]["file"], "lakefile.lean");
    assert_eq!(report["phases"][1]["file"], "Goal.lean");

    let failed = check_with_args(
        project,
        &commit,
        "Goal.lean",
        &["--lake-build", "missingTarget"],
    );
    assert_eq!(failed.status.code(), Some(1));
    let failed: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(failed["phases"].as_array().unwrap().len(), 1);
    assert!(failed["stderr"].as_str().unwrap().contains("missingTarget"));
    assert!(!project.join(".lake").exists());
    assert_eq!(
        fs::read_to_string(project.join("lakefile.lean")).unwrap(),
        "uncommitted config edit\n"
    );
}

#[test]
#[ignore = "requires Bubblewrap, the sealed image tools and installed Lean 4.36.0"]
fn elaborates_with_a_local_dependency_at_the_committed_revision() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let package = project.join(".lake/packages/pinned");
    fs::create_dir_all(&package).unwrap();
    let toolchain = "leanprover/lean4:v4.36.0";
    fs::write(package.join("lean-toolchain"), toolchain).unwrap();
    fs::write(
        package.join("lakefile.toml"),
        "name = \"pinned\"\n[[lean_lib]]\nname = \"Pinned\"\n",
    )
    .unwrap();
    fs::write(package.join("Pinned.lean"), "def pinnedValue : Nat := 37\n").unwrap();
    fs::write(package.join(".gitignore"), "/.lake/\n").unwrap();
    let elan = std::env::var_os("ELAN_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().unwrap().join(".elan"));
    let compiled = Command::new(elan.join("toolchains/leanprover--lean4---v4.36.0/bin/lake"))
        .current_dir(&package)
        .args(["build", "Pinned"])
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let commit = |root: &Path| {
        git(root, &["add", "."]);
        git(
            root,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@localhost",
                "commit",
                "-qm",
                "fixture",
            ],
        );
        git(root, &["rev-parse", "HEAD"])
    };
    git(&package, &["init", "-q"]);
    let rev = commit(&package);
    fs::write(project.join(".gitignore"), "/.lake/\n").unwrap();
    fs::write(project.join("lean-toolchain"), toolchain).unwrap();
    fs::write(project.join("lakefile.toml"),format!("name = \"checker\"\n[[require]]\nname = \"pinned\"\ngit = \"https://example.invalid/pinned.git\"\nrev = \"{rev}\"\n")).unwrap();
    fs::write(project.join("lake-manifest.json"),serde_json::json!({
        "version":"1.2.0","name":"checker","packagesDir":".lake/packages","lakeDir":".lake",
        "packages":[{"name":"pinned","type":"git","url":"https://example.invalid/pinned.git","rev":rev,
          "inputRev":rev, "configFile":"lakefile.toml","manifestFile":"lake-manifest.json","inherited":false,"scope":""}]
    }).to_string()).unwrap();
    fs::write(
        project.join("Goal.lean"),
        "import Pinned\nexample : pinnedValue = 37 := rfl\n",
    )
    .unwrap();
    git(&project, &["init", "-q"]);
    let pin = commit(&project);
    let checked = check(&project, &pin, "Goal.lean");
    assert!(
        checked.status.success(),
        "{} {}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["exitCode"], 0);
    assert_eq!(
        report["packageEnvironmentDigest"].as_str().unwrap().len(),
        64
    );
    fs::remove_file(project.join("lakefile.toml")).unwrap();
    fs::write(
        project.join("lakefile.lean"),
        format!(
            "import Lake\nopen Lake DSL\npackage checker\nrequire pinned from git \"https://example.invalid/pinned.git\" @ \"{rev}\"\n\ntarget prepare : Unit := Job.async (pure ())\n"
        ),
    )
    .unwrap();
    let pin = commit(&project);
    let checked = check(&project, &pin, "Goal.lean");
    assert!(
        checked.status.success(),
        "{} {}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let dsl: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(dsl["commit"], pin);
    assert_ne!(dsl["sourceDigest"], report["sourceDigest"]);
    let built = check_with_args(&project, &pin, "Goal.lean", &["--lake-build", "prepare"]);
    assert!(
        built.status.success(),
        "{} {}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let built: Value = serde_json::from_slice(&built.stdout).unwrap();
    assert_eq!(built["sourceDigest"], dsl["sourceDigest"]);
    let digest = built["packageEnvironmentDigest"].as_str().unwrap();
    assert!(digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(built["lakeBuildTargets"], serde_json::json!(["prepare"]));
    assert_eq!(built["phases"][0]["file"], "lakefile.lean");
    assert_eq!(built["phases"][1]["file"], "Goal.lean");
    assert_eq!(fs::read_dir(project.join(".lake")).unwrap().count(), 1);
    // A moving branch (or a local source change at the same HEAD) is not the frozen package.
    let lock_file = project.join("lake-manifest.json");
    let mut moving: Value = serde_json::from_slice(&fs::read(&lock_file).unwrap()).unwrap();
    moving["packages"][0]["rev"] = "main".into();
    fs::write(&lock_file, moving.to_string()).unwrap();
    let not_pinned = commit(&project);
    assert!(
        String::from_utf8_lossy(&check(&project, &not_pinned, "Goal.lean").stderr)
            .contains("math_statement_requires_git_pinned_packages")
    );
    fs::write(package.join("Pinned.lean"), "def pinnedValue : Nat := 0\n").unwrap();
    let dirty = check_with_args(&project, &pin, "Goal.lean", &["--lake-build", "prepare"]);
    assert!(!dirty.status.success());
    assert!(
        String::from_utf8_lossy(&dirty.stderr)
            .contains("math_statement_pinned_packages_unavailable")
    );
    commit(&package);
    assert!(
        String::from_utf8_lossy(&check(&project, &pin, "Goal.lean").stderr)
            .contains("math_statement_pinned_packages_unavailable")
    );
    fs::rename(&package, temp.path().join("removed")).unwrap();
    assert!(
        String::from_utf8_lossy(&check(&project, &pin, "Goal.lean").stderr)
            .contains("math_statement_pinned_packages_unavailable")
    );
}
