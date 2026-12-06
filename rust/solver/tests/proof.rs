//! Exercise both host checkpoints against disposable linked Git worktrees.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command, time::Duration};
use theoremos_solver::proof::{CheckCache, check, current, evaluate, evaluate_with_command};
fn git(root: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().into()
}
#[tokio::test]
#[ignore = "requires Bun to prepare the public fixture, bwrap and the pinned tutorial Lean compiler"]
async fn committed_original_targets_are_replayed_twice() {
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().join("main");
    let worker = temp.path().join("worker");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture=Command::new("bun").args(["-e","import {bootstrapLocalExample} from './src/math/localExample'; bootstrapLocalExample(process.argv.at(-1))"]).arg(&ws).current_dir(repo).output().unwrap();
    assert!(
        fixture.status.success(),
        "{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    let template: Value =
        serde_json::from_str(include_str!("../../cli/src/startup/tutorial.json")).unwrap();
    let mut problem = template["problem"].clone();
    problem["baseCommit"] = git(&ws, &["rev-parse", "HEAD"]).into();
    problem["workspace"] = json!(ws);
    git(
        &ws,
        &[
            "worktree",
            "add",
            "--detach",
            worker.to_str().unwrap(),
            "HEAD",
        ],
    );
    let root = worker.join("generated/addition");
    let file = root.join("Submission.lean");
    let original = fs::read_to_string(&file).unwrap();
    let valid = original
        .replacen("by sorry", "by rfl", 1)
        .replace("by sorry", "by exact Nat.zero_add n");
    let env = json!({});
    let timeout = Duration::from_secs(60);
    let draft = check(&problem, &worker, &env, timeout).await.unwrap();
    assert_eq!(draft["passed"], false);
    assert_eq!(draft["verification"]["results"][0]["sorryCount"], 2);
    fs::write(&file, valid.replace("n + 0 = n", "n = n")).unwrap();
    assert!(
        check(&problem, &worker, &env, timeout)
            .await
            .unwrap_err()
            .contains("math_original_declaration_changed")
    );
    fs::write(&file, valid.replace("by exact Nat.zero_add n", "by rfl")).unwrap();
    let mut cache = CheckCache::default();
    let rejected = cache
        .check(&problem, &worker, &env, timeout, &draft)
        .await
        .unwrap();
    assert_eq!(rejected["verification"]["status"], "failed", "{rejected}");
    let unchanged = cache
        .check(&problem, &worker, &env, timeout, &rejected)
        .await
        .unwrap();
    assert_eq!(unchanged, rejected);
    fs::write(worker.join("RESEARCH.md"), "Tried reflexivity.\n").unwrap();
    let noted = cache
        .check(&problem, &worker, &env, timeout, &unchanged)
        .await
        .unwrap();
    assert_ne!(noted["commit"], rejected["commit"]);
    assert_eq!(noted["commit"], git(&worker, &["rev-parse", "HEAD"]));
    assert_eq!(noted["verification"], rejected["verification"]);
    fs::write(
        &file,
        valid.replace("by exact Nat.zero_add n", "by exact sorryAx _ false"),
    )
    .unwrap();
    let rejected = cache
        .check(&problem, &worker, &env, timeout, &noted)
        .await
        .unwrap();
    assert_ne!(
        rejected["verification"]["sessionId"],
        noted["verification"]["sessionId"]
    );
    assert_eq!(rejected["verification"]["status"], "failed", "{rejected}");
    assert!(
        rejected["verification"]["results"][1]["axioms"]
            .as_array()
            .unwrap()
            .contains(&json!("sorryAx")),
        "{rejected}"
    );
    fs::write(&file, &valid).unwrap();
    fs::write(worker.join("unowned"), "outside").unwrap();
    assert!(
        check(&problem, &worker, &env, timeout)
            .await
            .unwrap_err()
            .contains("math_source_outside_ownership")
    );
    fs::remove_file(worker.join("unowned")).unwrap();
    fs::write(worker.join("CONTEXT-MANIFEST.json"), "mutable journal").unwrap();
    let checked = check(&problem, &worker, &env, timeout).await.unwrap();
    assert_eq!(checked["passed"], true, "{checked}");
    assert_ne!(checked["commit"], problem["baseCommit"]);
    assert!(current(&problem, &worker, &checked).await.unwrap());
    fs::write(&file, &original).unwrap();
    assert!(!current(&problem, &worker, &checked).await.unwrap());
    fs::write(&file, &valid).unwrap();
    assert_eq!(
        git(&worker, &["ls-files", "--", "CONTEXT-MANIFEST.json"]),
        ""
    );
    let expired = evaluate(&problem, &checked, &env, Duration::from_nanos(1))
        .await
        .unwrap();
    assert_eq!(expired["reason"], "math_evaluation_timeout");
    let mut forged = checked.clone();
    forged["verification"]["results"][0]["theoremName"] = "other".into();
    assert!(evaluate(&problem, &forged, &env, timeout).await.is_err());
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), problem["baseCommit"]);
    fs::write(ws.join("generated/addition/Submission.lean"), "dirty").unwrap();
    assert!(
        evaluate(&problem, &checked, &env, timeout)
            .await
            .unwrap_err()
            .contains("math_main_workspace_changed")
    );
    git(
        &ws,
        &["restore", "--", "generated/addition/Submission.lean"],
    );
    let main_file = ws.join("generated/addition/Submission.lean");
    fs::write(ws.join("untracked-private"), "outside").unwrap();
    let shell = "test -f Challenge.lean && test ! -e /workspace/untracked-private && grep -q 'by rfl' Submission.lean && printf 'isolated' > Submission.lean && printf 'accepted'";
    for command in [None, Some(shell)] {
        let evaluated = evaluate_with_command(&problem, &checked, &env, timeout, command)
            .await
            .unwrap();
        assert_eq!(evaluated["status"], "passed", "{evaluated}");
        if command.is_some() {
            assert_eq!(evaluated["method"], "external-command");
            assert_eq!(evaluated["result"]["stdout"], "accepted");
            assert_eq!(fs::read_to_string(&main_file).unwrap(), valid);
        }
        let independent = &evaluated["verification"];
        assert_ne!(
            independent["verification"]["sessionId"],
            checked["verification"]["sessionId"]
        );
        assert_eq!(independent["commit"], checked["commit"]);
        assert_eq!(independent["sourceDigest"], checked["sourceDigest"]);
        for (index, row) in independent["verification"]["results"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            assert_eq!(
                row["receiptId"],
                checked["verification"]["results"][index]["receiptId"]
            );
            assert_eq!(
                row["sourceDeclarationHash"],
                problem["targets"][index]["declarationHash"]
            );
        }
    }
}

#[tokio::test]
#[ignore = "requires Bun fixture bootstrap, bwrap and the pinned Lean compiler"]
async fn designated_definitions_and_theorems_are_replayed_together() {
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().join("main");
    let worker = temp.path().join("worker");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = Command::new("bun")
        .args([
            "-e",
            r#"
      import path from 'node:path';
      import {bootstrapLeanTask} from './src/math/leanTask';
      import {readSolverProblem} from './src/solver/problem';
      const ws = process.argv.at(-1);
      bootstrapLeanTask(ws, {
        environment: 'standard',
        task: 'Construct the function and prove its specification.',
        definitionTargets: ['Fixture.chosen'],
        source: `namespace Fixture
def fixed (n : Nat) : Nat := n + 1
def chosen (n : Nat) : Nat := by sorry
theorem specification (n : Nat) : chosen n = fixed n := by sorry
end Fixture
`,
      });
      console.log(JSON.stringify(readSolverProblem(ws, path.join(ws, 'active-problem.json'))));
    "#,
        ])
        .arg(&ws)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(
        fixture.status.success(),
        "{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    let problem: Value = serde_json::from_slice(&fixture.stdout).unwrap();
    let base = git(&ws, &["rev-parse", "HEAD"]);
    git(
        &ws,
        &[
            "worktree",
            "add",
            "--detach",
            worker.to_str().unwrap(),
            &base,
        ],
    );
    let file = worker
        .join(problem["projectRelative"].as_str().unwrap())
        .join("Submission.lean");
    let draft = fs::read_to_string(&file).unwrap();
    let candidate = draft
        .replacen("by sorry", "fixed n", 1)
        .replace("by sorry", "by rfl");
    let env = json!({});
    let timeout = Duration::from_secs(60);

    for tampered in [
        candidate.replace(
            "fixed (n : Nat) : Nat := n + 1",
            "fixed (n : Nat) : Nat := n",
        ),
        candidate.replace("def chosen", "abbrev chosen"),
        candidate.replace("chosen (n : Nat) : Nat", "chosen (n : Nat) : Bool"),
    ] {
        fs::write(&file, tampered).unwrap();
        assert!(
            check(&problem, &worker, &env, timeout)
                .await
                .unwrap_err()
                .contains("math_original_declaration_changed")
        );
    }

    fs::write(
        &file,
        candidate.replace(
            "chosen (n : Nat) : Nat := fixed n",
            "chosen (n : Nat) : Nat := if False then sorryAx _ false else fixed n",
        ),
    )
    .unwrap();
    let unsupported_axiom = check(&problem, &worker, &env, timeout).await.unwrap();
    assert_eq!(unsupported_axiom["passed"], false, "{unsupported_axiom}");
    assert!(
        unsupported_axiom["verification"]["results"][0]["axioms"]
            .as_array()
            .unwrap()
            .contains(&json!("sorryAx")),
        "{unsupported_axiom}"
    );

    fs::write(&file, candidate).unwrap();
    let checked = check(&problem, &worker, &env, timeout).await.unwrap();
    assert_eq!(checked["passed"], true, "{checked}");
    assert!(current(&problem, &worker, &checked).await.unwrap());
    let outcome = evaluate(&problem, &checked, &env, timeout).await.unwrap();
    assert_eq!(outcome["status"], "passed", "{outcome}");
    let final_check = &outcome["verification"]["verification"];
    assert_ne!(
        final_check["sessionId"],
        checked["verification"]["sessionId"]
    );
    assert_eq!(final_check["results"][0]["theoremName"], "Fixture.chosen");
    assert_eq!(
        final_check["results"][0]["receiptId"],
        checked["verification"]["results"][0]["receiptId"]
    );
}

#[tokio::test]
#[ignore = "requires Bun fixture bootstrap, bwrap and the pinned Lean compiler"]
async fn committed_frozen_library_replays_in_independent_environments() {
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().join("main");
    let worker = temp.path().join("worker");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let init=Command::new("bun").args(["-e",r#"
      import path from 'node:path';
      import {bootstrapLeanTask} from './src/math/leanTask';
      import {readSolverProblem} from './src/solver/problem';
      const ws=process.argv.at(-1);
      const module=(file,source)=>({file,source,origin:{kind:'upstream',repository:'fixture',commit:'0'.repeat(40),file}});
      bootstrapLeanTask(ws,{environment:'standard',task:'Prove the local identity.', source:'theorem goal (n : Nat) : n + 0 = n := by sorry\n', libraryPack:{schema:'theorem-os.library-pack.v1',modules:[
        module('Submission/Library/Base.lean','namespace Fixture\ndef addZero (n : Nat) := n + 0\nend Fixture\n'),
        module('Submission/Library/Wrap.lean','import Submission.Library.Base\nnamespace Fixture\ntheorem addZero_eq (n : Nat) : addZero n = n := by rfl\nend Fixture\n')
      ]}});
      console.log(JSON.stringify(readSolverProblem(ws,path.join(ws,'active-problem.json'))));
    "#]).arg(&ws).current_dir(repo).output().unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let problem: Value = serde_json::from_slice(&init.stdout).unwrap();
    let base = git(&ws, &["rev-parse", "HEAD"]);
    git(
        &ws,
        &[
            "worktree",
            "add",
            "--detach",
            worker.to_str().unwrap(),
            &base,
        ],
    );
    let project = worker.join(problem["projectRelative"].as_str().unwrap());
    let base_file = project.join("Submission/Library/Base.lean");
    let base_source = fs::read(&base_file).unwrap();
    let file = project.join("Submission.lean");
    let draft = fs::read_to_string(&file).unwrap();
    let candidate = format!(
        "import Submission.Library.Wrap\n{}",
        draft.replace("by sorry", "by exact Fixture.addZero_eq n")
    );
    fs::write(&file, &candidate).unwrap();
    let env = json!({});
    let timeout = Duration::from_secs(90);
    fs::write(&base_file, "def changed := 1\n").unwrap();
    assert!(
        check(&problem, &worker, &env, timeout)
            .await
            .unwrap_err()
            .contains("math_library_module_changed")
    );
    fs::write(&base_file, base_source).unwrap();
    fs::write(&file, candidate.replace("n + 0 = n", "n = n")).unwrap();
    assert!(
        check(&problem, &worker, &env, timeout)
            .await
            .unwrap_err()
            .contains("math_original_declaration_changed")
    );
    fs::write(
        &file,
        candidate.replace("by exact Fixture.addZero_eq n", "by exact sorryAx _ false"),
    )
    .unwrap();
    let rejected = check(&problem, &worker, &env, timeout).await.unwrap();
    assert_eq!(rejected["passed"], false, "{rejected}");
    assert!(
        rejected["verification"]["results"][0]["axioms"]
            .as_array()
            .unwrap()
            .contains(&json!("sorryAx")),
        "{rejected}"
    );
    fs::write(&file, &candidate).unwrap();
    let checked = check(&problem, &worker, &env, timeout).await.unwrap();
    assert_eq!(checked["passed"], true, "{checked}");
    assert!(current(&problem, &worker, &checked).await.unwrap());
    let outcome = evaluate(&problem, &checked, &env, timeout).await.unwrap();
    assert_eq!(outcome["status"], "passed", "{outcome}");
    assert_ne!(
        outcome["verification"]["verification"]["sessionId"],
        checked["verification"]["sessionId"]
    );
}

#[tokio::test]
#[ignore = "requires Bun fixture bootstrap, bwrap, and Lean 4.33.0 and 4.34.1"]
async fn historical_toolchains_replay_committed_proofs() {
    for pin in ["leanprover/lean4:v4.33.0", "leanprover/lean4:v4.34.1"] {
        let temp = tempfile::tempdir().unwrap();
        let ws = temp.path().join("main");
        let worker = temp.path().join("worker");
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fixture = Command::new("bun")
            .args(["-e", "import {bootstrapLocalExample} from './src/math/localExample'; bootstrapLocalExample(process.argv.at(-1))"])
            .arg(&ws)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(
            fixture.status.success(),
            "{}",
            String::from_utf8_lossy(&fixture.stderr)
        );

        let template: Value =
            serde_json::from_str(include_str!("../../cli/src/startup/tutorial.json")).unwrap();
        let mut problem = template["problem"].clone();
        let project = "generated/addition";
        let toolchain = format!("{pin}\n");
        fs::write(ws.join(project).join("lean-toolchain"), &toolchain).unwrap();
        git(&ws, &["add", "generated/addition/lean-toolchain"]);
        git(
            &ws,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@localhost",
                "commit",
                "-qm",
                "Pin historical Lean",
            ],
        );
        problem["trustedFiles"]["lean-toolchain"] = json!(format!(
            "{:x}",
            <sha2::Sha256 as sha2::Digest>::digest(&toolchain)
        ));
        problem["baseCommit"] = git(&ws, &["rev-parse", "HEAD"]).into();
        problem["workspace"] = json!(ws);
        git(
            &ws,
            &[
                "worktree",
                "add",
                "--detach",
                worker.to_str().unwrap(),
                "HEAD",
            ],
        );

        let file = worker.join(project).join("Submission.lean");
        let original = fs::read_to_string(&file).unwrap();
        let candidate = original
            .replacen("by sorry", "by rfl", 1)
            .replace("by sorry", "by exact Nat.zero_add n");
        fs::write(&file, candidate).unwrap();
        let timeout = Duration::from_secs(60);
        let candidate = check(&problem, &worker, &json!({}), timeout).await.unwrap();
        assert_eq!(candidate["passed"], true, "{candidate}");
        assert_eq!(
            candidate["verification"]["results"][0]["toolchain"]["lean"],
            pin
        );
        let final_check = evaluate(&problem, &candidate, &json!({}), timeout)
            .await
            .unwrap();
        assert_eq!(final_check["status"], "passed", "{final_check}");
    }
}

#[test]
fn only_closed_frozen_import_graphs_are_supported() {
    use std::collections::HashMap;
    use theoremos_solver::proof::supports_frozen_imports as supported;
    let modules = |child: &str| {
        HashMap::from([
            (
                "Submission/Library/A.lean".to_owned(),
                "import Submission.Library.B".to_owned(),
            ),
            ("Submission/Library/B.lean".to_owned(), child.into()),
        ])
    };
    assert!(supported("import Submission.Library.A", &modules("import Std")).unwrap());
    assert!(!supported("import Submission.Library.A", &modules("import Mathlib")).unwrap());
    assert!(
        !supported(
            "import Submission.Library.A",
            &modules("import Submission.Library.A")
        )
        .unwrap()
    );
    assert!(!supported("import Submission.Library.Missing", &modules("")).unwrap());
}

#[tokio::test]
#[ignore = "requires Bun fixture bootstrap, sealed image tools, bwrap and Lean 4.36.0"]
async fn pinned_external_package_is_rechecked_from_its_verified_source() {
    pinned_package(false, false).await
}

#[tokio::test]
#[ignore = "requires Bun fixture bootstrap, sealed image tools, bwrap and Lean 4.36.0"]
async fn lean_lakefile_resolves_library_roots_and_options() {
    pinned_package(true, false).await
}

#[tokio::test]
#[ignore = "requires Bun fixture bootstrap, sealed image tools, bwrap and Lean 4.36.0"]
async fn lean_library_requiring_a_generated_target_is_refused() {
    pinned_package(true, true).await
}

async fn pinned_package(use_dsl: bool, needs_build: bool) {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().join("main");
    let worker = temp.path().join("worker");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let init=Command::new("bun").args(["-e", r#"
      import path from 'node:path';
      import {bootstrapLeanTask} from './src/math/leanTask';
      import {readSolverProblem} from './src/solver/problem';
      const ws=process.argv.at(-1);
      bootstrapLeanTask(ws,{environment:'standard',task:'Prove the pinned identity.',source:'import Pinned\ntheorem goal : pinnedValue = 37 := by sorry\n'});
      console.log(JSON.stringify(readSolverProblem(ws,path.join(ws,'active-problem.json'))));
    "#]).arg(&ws).current_dir(repo).output().unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let mut problem: Value = serde_json::from_slice(&init.stdout).unwrap();
    let project = ws.join(problem["projectRelative"].as_str().unwrap());
    let package = project.join(".lake/packages/pinned");
    let src = if use_dsl {
        package.join("src")
    } else {
        package.clone()
    };
    fs::create_dir_all(src.join("Pinned")).unwrap();
    let config = if use_dsl {
        "lakefile.lean"
    } else {
        "lakefile.toml"
    };
    let text = if use_dsl {
        "import Lake\nopen Lake DSL\npackage pinned where\n  srcDir := \"src\"\nlean_lib ActualLibrary where\n  roots := #[`Pinned]\n  leanOptions := #[⟨`autoImplicit, false⟩]\n"
    } else {
        "name = \"pinned\"\n[[lean_lib]]\nname = \"Pinned\"\n"
    };
    let config_text = if needs_build {
        format!("{text}  needs := #[someAsset]\n").replace(
            "lean_lib ActualLibrary",
            "input_file someAsset where\n  path := \"asset.txt\"\nlean_lib ActualLibrary",
        )
    } else {
        text.to_owned()
    };
    fs::write(package.join(config), config_text).unwrap();
    if use_dsl {
        // Mirror the relative docs link in the pinned Batteries checkout.
        fs::create_dir(package.join("docs")).unwrap();
        fs::write(package.join("README.md"), "fixture").unwrap();
        fs::write(package.join("other.md"), "fixture").unwrap();
        std::os::unix::fs::symlink("../README.md", package.join("docs/README.md")).unwrap();
    }
    fs::write(package.join("lean-toolchain"), "leanprover/lean4:v4.36.0\n").unwrap();
    fs::write(package.join(".gitignore"), "/.lake/\n").unwrap();
    let nested = src.join("Pinned/Const.lean");
    let input = if use_dsl {
        "import Lean\nopen Lean Elab Command in\nrun_cmd do if (← getOptions).getBool `autoImplicit true then throwError \"lost Lake options\"\ndef pinnedBase : Nat := 37\n"
    } else {
        "def pinnedBase : Nat := 37\n"
    };
    fs::write(&nested, input).unwrap();
    fs::write(
        src.join("Pinned.lean"),
        "import Pinned.Const\ndef pinnedValue := pinnedBase\n",
    )
    .unwrap();
    git(&package, &["init", "-q"]);
    git(&package, &["add", "."]);
    git(
        &package,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@localhost",
            "commit",
            "--no-gpg-sign",
            "-qm",
            "pinned sources",
        ],
    );
    let revision = git(&package, &["rev-parse", "HEAD"]);
    // Keep an unrelated mutable build output inside the cache; the verifier consumes source from the image.
    let built = package.join(".lake/build/lib/lean/Pinned.olean");
    fs::create_dir_all(built.parent().unwrap()).unwrap();
    fs::write(&built, b"opaque cached build output").unwrap();
    let url = "https://example.invalid/pinned.git";
    for (name,bytes) in [
        ("lakefile.toml",format!("name = \"checker\"\n[[require]]\nname = \"pinned\"\ngit = \"{url}\"\nrev = \"{revision}\"\n")),
        ("lake-manifest.json",json!({"version":"1.2.0","name":"checker","packagesDir":".lake/packages","lakeDir":".lake","packages":[{"name":"pinned","type":"git","url":url,"rev":revision,"inputRev":revision,"configFile":config,"inherited":false,"scope":""}]}).to_string())
    ]{
        fs::write(project.join(name),bytes.as_bytes()).unwrap();
        problem["trustedFiles"][name]=format!("{:x}",Sha256::digest(&bytes)).into();
        git(&project,&["add","--",name]);
    }
    git(
        &ws,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@localhost",
            "commit",
            "--no-gpg-sign",
            "-qm",
            "bind offline test package",
        ],
    );
    let base = git(&ws, &["rev-parse", "HEAD"]);
    problem["baseCommit"] = json!(base);
    git(
        &ws,
        &[
            "worktree",
            "add",
            "--detach",
            worker.to_str().unwrap(),
            &base,
        ],
    );
    let file = worker
        .join(problem["projectRelative"].as_str().unwrap())
        .join("Submission.lean");
    let draft = fs::read_to_string(&file).unwrap();
    fs::write(&file, draft.replace("by sorry", "by rfl")).unwrap();
    let env = json!({});
    let timeout = Duration::from_secs(90);
    if needs_build {
        let reason = theoremos_solver::proof::supports_committed_imports(&problem, timeout)
            .await
            .unwrap_err();
        assert!(
            reason.contains("native_proof_package_layout_unsupported: Pinned"),
            "{reason}"
        );
        return;
    }
    if use_dsl {
        let link = package.join("docs/README.md");
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("../other.md", &link).unwrap();
        let err = theoremos_solver::proof::supports_committed_imports(&problem, timeout)
            .await
            .unwrap_err();
        assert!(
            err.contains("math_statement_pinned_packages_unavailable"),
            "{err}"
        );
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("../README.md", &link).unwrap();
    }
    let checked = check(&problem, &worker, &env, timeout).await.unwrap();
    assert_eq!(checked["passed"], true, "{checked}");
    assert_eq!(checked["packageSourceDigest"].as_str().unwrap().len(), 64);
    fs::write(&nested, "def pinnedBase : Nat := 0\n").unwrap();
    assert!(evaluate(&problem, &checked, &env, timeout).await.is_err());
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), base);
    fs::write(&nested, input).unwrap();
    let result = evaluate(&problem, &checked, &env, timeout).await.unwrap();
    assert_eq!(result["status"], "passed", "{result}");
    assert_eq!(
        result["verification"]["packageSourceDigest"],
        checked["packageSourceDigest"]
    );
    fs::rename(&package, temp.path().join("uninstalled")).unwrap();
    assert!(!matches!(
        theoremos_solver::proof::current(&problem, &worker, &checked).await,
        Ok(true)
    ));
}

/// Exercise the actual catalog contract using local clones of its nine pins. Set the variable to
/// a populated package directory; the check never writes to the source repositories.
#[tokio::test]
#[ignore = "requires THEOREMOS_TEST_LEAN436_PACKAGES, Bun, sealed image tools and Lean 4.36"]
async fn catalog_mathlib_leaf_replays_in_disposable_pinned_checkouts() {
    let Some(packages) = std::env::var_os("THEOREMOS_TEST_LEAN436_PACKAGES") else {
        eprintln!("Skipped: THEOREMOS_TEST_LEAN436_PACKAGES is not set.");
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().join("main");
    let worker = temp.path().join("worker");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let init = Command::new("bun").args(["-e",r#"
        import path from 'node:path';
        import {bootstrapLeanTask} from './src/math/leanTask';
        import {readSolverProblem} from './src/solver/problem';
        const ws = process.argv.at(-1);
        bootstrapLeanTask(ws,{environment:'mathlib', task:'Check the pinned dependency.',source:'import Mathlib.Tactic.Linter.DirectoryDependency\nimport Batteries.Data.Nat.Basic\ntheorem goal : Nat.recAuxOn (motive := fun _ => Nat) 0 37 (fun _ a => a) = 37 := by sorry\n'});
        console.log(JSON.stringify(readSolverProblem(ws,path.join(ws,'active-problem.json'))));
    "#]).arg(&ws).current_dir(repo).output().unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let problem: Value = serde_json::from_slice(&init.stdout).unwrap();
    let project = ws.join(problem["projectRelative"].as_str().unwrap());
    let manifest: Value =
        serde_json::from_slice(&fs::read(project.join("lake-manifest.json")).unwrap()).unwrap();
    let cache = project.join(".lake/packages");
    fs::create_dir_all(&cache).unwrap();
    for row in manifest["packages"].as_array().unwrap() {
        let name = row["name"].as_str().unwrap();
        let source = Path::new(&packages).join(name);
        let dest = cache.join(name);
        git(
            &cache,
            &[
                "clone",
                "--local",
                "--no-checkout",
                "--quiet",
                "--",
                source.to_str().unwrap(),
                name,
            ],
        );
        git(
            &dest,
            &[
                "checkout",
                "--quiet",
                "--detach",
                row["rev"].as_str().unwrap(),
            ],
        );
    }
    git(
        &ws,
        &[
            "worktree",
            "add",
            "--detach",
            worker.to_str().unwrap(),
            problem["baseCommit"].as_str().unwrap(),
        ],
    );
    let submission = worker
        .join(problem["projectRelative"].as_str().unwrap())
        .join("Submission.lean");
    let proof = fs::read_to_string(&submission)
        .unwrap()
        .replace("by sorry", "by rfl");
    let env = json!({});
    let timeout = Duration::from_secs(180);
    fs::write(&submission, format!("import Mathlib.NoSuchModule\n{proof}")).unwrap();
    let rejected = check(&problem, &worker, &env, timeout).await.unwrap();
    assert_eq!(rejected["verification"]["status"], "failed", "{rejected}");
    assert!(
        rejected["verification"]["results"][0]["error"]
            .as_str()
            .is_some_and(|error| error.contains("Mathlib.NoSuchModule")),
        "{rejected}"
    );
    fs::write(&submission, proof).unwrap();
    let checked = check(&problem, &worker, &env, timeout).await.unwrap();
    assert_eq!(checked["passed"], true, "{checked}");
    let final_check = evaluate(&problem, &checked, &env, timeout).await.unwrap();
    assert_eq!(final_check["status"], "passed", "{final_check}");
    assert_eq!(
        final_check["verification"]["packageSourceDigest"],
        checked["packageSourceDigest"]
    );
}
