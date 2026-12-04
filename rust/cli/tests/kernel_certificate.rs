use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::symlink,
    process::{Command, Output},
};

fn run(s: &Value, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_theorem-os"))
        .arg("kernel-certificate")
        .arg("--json")
        .arg(s.to_string())
        .args(args)
        .output()
        .unwrap()
}
fn ok(o: Output) -> Value {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}
fn box_spec() -> Value {
    json!({"schema":"theorem-os.kernel-certificate.v1","claim":"box","name":"Cert.Box","check":"KernelCompute.intEq x x","modules":["A.lean","B.lean","C.lean"],"variables":[{"name":"x","lo":-1,"hi":1}],"pointsPerChunk":2})
}
fn witnesses() -> Value {
    json!({"schema":"theorem-os.kernel-certificate.v1","claim":"witnesses","name":"Cert.W","check":"KernelCompute.intEq x a","modules":["W.lean"],"variable":{"name":"x","lo":-1,"hi":0},"rows":[[-1],[0]],"witnesses":["a"]})
}
#[test]
fn matches_original_modules_for_both_claims() {
    let b = box_spec();
    let r = ok(run(&b, &[]));
    assert_eq!(r["trust"], "unchecked-generated-source");
    assert_eq!(r["dryRun"], true);
    assert_eq!(r["chunkCount"], 2);
    let hashes = r["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["sha256"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        hashes,
        [
            "44e1237b5ee22295cf5af2bf684078a0431b2226db10e3511b8c25e86bcb1b40",
            "be4568deb7f19ed3aecb2a465d6d27310bc812aa6ed3f46d3fc1014ed7a78344",
            "68f4ec030bd4a2aeeec32f1c4b43549f06f8ef4be16d9cf9ba18e562b227b142"
        ]
    );
    assert_eq!(
        ok(run(&witnesses(), &[]))["modules"][0]["sha256"],
        "bbbe3ea64f923f7bc255ac285b8038318979929a7ca5e7ead4845499b5fcbb3a"
    );
}
#[test]
fn preflights_every_target_and_supports_print_and_replace() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().to_str().unwrap();
    let b = box_spec();
    fs::write(t.path().join("C.lean"), "keep").unwrap();
    assert!(!run(&b, &["--workspace", root]).status.success());
    assert!(!t.path().join("A.lean").exists());
    let print = run(&b, &["--workspace", root, "--print", "C.lean"]);
    assert!(print.status.success());
    assert_eq!(fs::read(t.path().join("C.lean")).unwrap(), b"keep");
    assert_eq!(
        ok(run(&b, &["--workspace", root, "--replace"]))["written"],
        json!(["A.lean", "B.lean", "C.lean"])
    );
    assert_eq!(fs::read(t.path().join("C.lean")).unwrap(), print.stdout);
    assert_eq!(
        ok(run(&b, &["--workspace", root]))["unchanged"],
        json!(["A.lean", "B.lean", "C.lean"])
    );
}
#[test]
fn rejects_invalid_inputs_and_symlinks_before_writing() {
    let mut b = box_spec();
    for expr in ["by sorry", "x -- comment", "native_decide", "true\naxiom x"] {
        b["check"] = json!(expr);
        assert!(
            String::from_utf8_lossy(&run(&b, &[]).stderr)
                .contains("math_kernel_certificate_invalid")
        );
    }
    let mut b = box_spec();
    b["variables"][0]["hi"] = json!("123456789012345678901234567890");
    assert!(String::from_utf8_lossy(&run(&b, &[]).stderr).contains("chunks exceed 8192"));
    let mut b = box_spec();
    b["variables"][0]["hi"] = json!(9007199254740992_i64);
    assert!(!run(&b, &[]).status.success());
    let mut w = witnesses();
    w["rows"][1] = json!(["00"]);
    assert!(String::from_utf8_lossy(&run(&w, &[]).stderr).contains("rows[1]"));
    let t = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    symlink(other.path().join("absent"), t.path().join("C.lean")).unwrap();
    assert!(
        !run(
            &box_spec(),
            &["--workspace", t.path().to_str().unwrap(), "--replace"]
        )
        .status
        .success()
    );
    assert!(!other.path().join("absent").exists());
    assert!(!t.path().join("A.lean").exists());
}
