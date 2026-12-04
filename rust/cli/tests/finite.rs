use serde_json::{Value, json};
use std::path::Path;
use std::process::{Command, Output};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_theorem-os"))
        .arg("check-finite")
        .args(args)
        .output()
        .unwrap()
}

fn report(output: Output, expected_code: i32) -> Value {
    assert_eq!(
        output.status.code(),
        Some(expected_code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn replay_retains_legacy_digests_witnesses_and_scope() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/finite/old-b1-nine-constraints.json");
    let r = report(
        cli(&["--input", fixture.to_str().unwrap(), "--witnesses", "1"]),
        0,
    );
    assert_eq!(
        r["inputDigest"],
        "0eeba3add58a3efa86c424eff7e55f1efc4b9d9138381e733bf6bbd7ba2a782d"
    );
    assert_eq!(
        r["sourceDigest"],
        "160c243cdc5f308348442986e31085687f8d9b65eb01656b335de4ddd0e411d5"
    );
    assert_eq!(r["assignmentsChecked"], 256);
    assert_eq!(r["satisfyingCount"], 5);
    assert_eq!(r["witnessesComplete"], false);
    assert_eq!(r["trust"], "advisory");
    assert_eq!(
        r["witnesses"],
        json!([{"A":false,"B":false,"C":true,"D":true,"E":true,"F":true,"G":true,"H":false,"I":false,"J":true}])
    );
}

#[test]
fn rejects_invalid_data_but_returns_inconclusive_for_excessive_enumeration() {
    let mut input =
        json!({"schema":"theorem-os.finite-boolean-cnf.v1","variables":[], "clauses":[]});
    assert_eq!(
        report(cli(&["--json", &input.to_string()]), 0)["witnesses"],
        json!([{}])
    );
    input["clauses"] = json!([[]]);
    assert_eq!(
        report(cli(&["--json", &input.to_string()]), 0)["verdict"],
        "unsatisfiable"
    );
    input["variables"] = json!((0..64).map(|i| format!("V{i}")).collect::<Vec<_>>());
    let too_large = report(cli(&["--json", &input.to_string()]), 2);
    assert_eq!(too_large["complete"], false);
    assert_eq!(too_large["assignmentsChecked"], 0);
    assert!(too_large["satisfyingCount"].is_null());
    input["clauses"] = json!([[{"variable":"missing","value":false}]]);
    let invalid = cli(&["--json", &input.to_string()]);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(invalid.stdout.is_empty());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("undeclared variable"));
}

#[test]
fn file_input_rejects_multi_link_sources() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.json");
    std::fs::write(
        &file,
        r#"{"schema":"theorem-os.finite-boolean-cnf.v1","variables":[],"clauses":[]}"#,
    )
    .unwrap();
    std::fs::hard_link(&file, dir.path().join("second.json")).unwrap();
    let out = cli(&["--input", file.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("math_runtime_integrity"));
}
