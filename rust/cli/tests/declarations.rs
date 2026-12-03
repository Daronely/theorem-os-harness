use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn cmd(index: &Path, mode: &str, args: &[&str], legacy: bool) -> Output {
    let mut cmd = if legacy {
        let mut c = Command::new("bun");
        c.arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../scripts/mathematics/readDeclarations.ts"),
        );
        c
    } else {
        let mut c = Command::new(env!("CARGO_BIN_EXE_theorem-os"));
        c.arg("declarations");
        c
    };
    cmd.arg(mode)
        .arg("--index")
        .arg(index)
        .args(args)
        .output()
        .unwrap()
}
fn fixtures(file: &Path) {
    let mut rows = Vec::new();
    for (name, ty) in [
        ("Long", "scalar λ".into()),
        ("NS.subLambda", "λ argument".into()),
        ("Λ", "full".into()),
        ("C.λ", "full".into()),
        ("B.λ", "full".into()),
        ("P.λMore", format!("{}𝓝 tail", "x".repeat(179))),
    ] {
        rows.push(json!({"name":name,"kind":"theorem","file":"A.lean","line":2,"sorry":false,"type":ty,"extra":"ignored"}));
    }
    for i in 0..15 {
        rows.push(json!({"name":format!("Budget{i}"),"kind":"instance","file":"B.lean","line":1,"sorry":true,"type":"定".repeat(180)}))
    }
    rows.push(json!({"omitted":{"declarations":3,"unreadableFiles":["C.lean"]}}));
    fs::write(
        file,
        rows.into_iter()
            .map(|r| r.to_string())
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
}
#[test]
fn lexical_ranking_and_full_vs_preview_unicode() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("index");
    fixtures(&file);
    let out = cmd(&file, "search", &["--query", "λ"], false);
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let names = v["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        ["Λ", "C.λ", "B.λ", "P.λMore", "Long", "NS.subLambda"]
    );
    assert_eq!(v["hits"][3]["type"], "x".repeat(179));
    assert_eq!(v["hits"][3]["typePreview"], true);
    let o = cmd(
        &file,
        "get",
        &["--name", "P.λMore", "--file", "A.lean"],
        false,
    );
    let exact: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(
        exact["hits"][0]["type"],
        format!("{}𝓝 tail", "x".repeat(179))
    );
    assert_eq!(exact["proofAcceptance"], "not-assessed");
}
#[test]
fn budgets_include_the_newline_and_omissions() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("index");
    fixtures(&file);
    let out = cmd(
        &file,
        "search",
        &["--file", "B.lean", "--max-bytes", "1024", "--limit", "32"],
        false,
    );
    assert!(out.status.success());
    assert!(out.stdout.len() <= 1024);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["totalMatches"], 15);
    let n = v["hits"].as_array().unwrap().len();
    assert!(n < 15);
    assert_eq!(v["omittedMatches"], 15 - n);
    assert_eq!(v["indexOmissions"]["unreadableFiles"], json!(["C.lean"]));
    for args in [
        &["--query", "xx", "--limit", "33"][..],
        &["--query", "xx", "--max-bytes", "1023"],
    ] {
        let out = cmd(&file, "search", args, false);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(out.stderr, b"math_declaration_search_options_invalid\n");
    }
    let q = "x".repeat(1500);
    let o = cmd(
        &file,
        "search",
        &["--query", &q, "--max-bytes", "1024"],
        false,
    );
    assert_eq!(o.stderr, b"math_declaration_search_budget_too_small\n");
}
#[test]
#[ignore = "requires Bun and legacy checkout dependencies; run during migration parity checks"]
fn compare_with_typescript_cli() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("index");
    fixtures(&file);
    let check = |mode: &str, args: &[&str]| {
        let new = cmd(&file, mode, args, false);
        let old = cmd(&file, mode, args, true);
        assert_eq!(
            (new.status.code(), new.stdout, new.stderr),
            (old.status.code(), old.stdout, old.stderr),
            "{mode} {args:?}"
        );
    };
    for (mode, args) in [
        ("get", &["--name", "P.λMore", "--file", "A.lean"][..]),
        ("search", &["--query", "λ"]),
        (
            "search",
            &["--query", "λ λ", "--query", "scalar", "--limit", "2"],
        ),
        ("search", &["--file", "B.lean", "--max-bytes", "1024"]),
        (
            "search",
            &["--file", "B.lean", "--max-bytes", "1024", "--limit", "32"],
        ),
        ("search", &["--file", "A.lean", "--limit", "0x2"]),
        ("search", &["--query", "scalar\u{feff}λ"]),
        ("search", &["--query", "\u{feff}"]),
        ("search", &["--query", "x", "--limit", "33"]),
        ("search", &["--file", "A.lean", "--max-bytes", "1023"]),
        ("get", &["--name", "missing"]),
        (
            "search",
            &["--query", &"a".repeat(1400), "--max-bytes", "1024"],
        ),
    ] {
        check(mode, args)
    }
    for raw in [
        r#"{"name":"z","kind":"instance","file":"A","line":1.0,"sorry":false,"type":"X"}"#,
        r#"{"name":"z","kind":"theorem","file":"A","line":0,"sorry":true,"type":"X"}"#,
        r#"{"omitted":{"declarations":0,"unreadableFiles":7}}"#,
        "garbage",
        "\u{feff}\u{feff}{}",
    ] {
        fs::write(&file, raw).unwrap();
        check("search", &["--query", "X"])
    }
}
