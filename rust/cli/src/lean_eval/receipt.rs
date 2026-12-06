//! Preserve the hosted attestation schema and key identity for official decisions.
use super::{Result, digest, error, new_file};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
};

const KEY: &str = "DEEPSCIENTIST_FINANCE_RECEIPT_KEY_PATH";
const SECRET: &str = "DEEPSCIENTIST_FINANCE_RECEIPT_SECRET";
const FILE: &str = ".deepscientist/math/official-gate-receipt.json";
const MISSING: &str = "lean_eval_official_receipt_key_unavailable";

fn secret(create: bool) -> Result<String> {
    let variable = |name| env::var(name).unwrap_or_default().trim().to_owned();
    let configured = variable(SECRET);
    let master = if !configured.is_empty() {
        configured
    } else {
        let explicit = variable(KEY);
        let path = if !explicit.is_empty() {
            explicit.into()
        } else {
            let uid = unsafe { libc::getuid() };
            let stage = if variable("NODE_ENV") == "development" {
                if variable("DEEPSCIENTIST_MULTI_INSTANCE") == "1"
                    || variable("AIONUI_MULTI_INSTANCE") == "1"
                {
                    "dev-2"
                } else {
                    "dev"
                }
            } else {
                "production"
            };
            let identity = if variable("VITEST").is_empty() {
                format!("{uid}-{stage}")
            } else {
                format!("test-{}", std::process::id())
            };
            env::temp_dir().join(format!("deepscientist-finance-receipt-{identity}.key"))
        };
        let read = || {
            fs::read_to_string(&path)
                .ok()
                .map(|raw| raw.trim().to_owned())
                .filter(|key| !key.is_empty())
        };
        if let Some(existing) = read() {
            existing
        } else if create && variable("DEEPSCIENTIST_MATH_ISOLATION_WORKSPACE").is_empty() {
            let mut random = [0u8; 32];
            fs::File::open("/dev/urandom")
                .and_then(|mut rng| rng.read_exact(&mut random))
                .map_err(error)?;
            let key = random
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            if new_file(&path, format!("{key}\n").as_bytes(), 0o600).is_ok() {
                key
            } else {
                read().ok_or(MISSING)?
            }
        } else {
            return Err(MISSING.into());
        }
    };
    Ok(sign(&master, "deepscientist.mathematics.receipt-key.v1"))
}

fn sign(secret: &str, payload: &str) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(payload.as_bytes());
    format!("{:x}", mac.finalize().into_bytes())
}

fn attestation(receipt: &Value, secret: &str) -> Result<Value> {
    let mut fields = receipt
        .as_object()
        .ok_or(MISSING)?
        .iter()
        .filter(|(k, _)| *k != "attestation")
        .collect::<Vec<_>>();
    let collator =
        icu_collator::Collator::try_new(Default::default(), Default::default()).map_err(error)?;
    fields.sort_by(|(a, _), (b, _)| collator.compare(a, b));
    let sorted = Value::Object(
        fields
            .into_iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    let payload = format!("deepscientist.mathematics.official-gate.v1\0{sorted}");
    Ok(
        json!({"algorithm":"hmac-sha256","keyId":&digest(secret)[..16],"value":sign(secret,&payload)}),
    )
}

pub(super) fn publish(
    workspace: &Path,
    manifests: &[&str],
    comparison: &Value,
    local: &Value,
) -> Result<Value> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let identity = digest(format!(
        "{}\0{}\0{}",
        text(&comparison["targetCommit"]),
        text(&local["receiptId"]),
        text(&comparison["stdoutSha256"])
    ));
    let mut receipt = json!({
        "receiptId":format!("official-{}", &identity[..24]),
        "targetCommit":comparison["targetCommit"],"statementHash":local["statementHash"],
        "claim":local["claim"],"localGateReceiptId":local["receiptId"],"theoremName":local["theoremName"],
        "proofHash":local["proofHash"],"theoremDeclarationHash":local["theoremDeclarationHash"],
        "sourceDeclarationHash":local["sourceDeclarationHash"],"status":"official_verified","verifier":"official-comparator",
        "command":comparison["command"],"exitCode":0,"timedOut":false,"stdoutSha256":comparison["stdoutSha256"],
        "stderrSha256":comparison["stderrSha256"],"durationMs":comparison["durationMs"],"checkedAt":comparison["checkedAt"],
        "problemId":comparison["officialManifestProblemId"],"officialManifestPath":manifests[0],
        "officialManifestId":comparison["officialManifestId"],"officialManifestHash":comparison["officialManifestHash"],
        "leanStatementHash":local["leanStatementHash"],"officialRepositoryUrl":comparison["officialRepositoryUrl"],
        "officialBaselineCommit":comparison["officialBaselineCommit"],"benchmarkAdapterId":comparison["benchmarkAdapterId"],
        "benchmarkAdapterVersion":comparison["benchmarkAdapterVersion"],
    });
    receipt["attestation"] = attestation(&receipt, &secret(true)?)?;
    let output = workspace.join(FILE);
    crate::build::canonical(&output).map_err(error)?;
    let parent = output.parent().ok_or(MISSING)?;
    super::mkdir(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
    temporary
        .write_all(theoremos_lean::configuration::canonical_json(&receipt).as_bytes())
        .map_err(error)?;
    temporary
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(error)?;
    temporary.as_file().sync_all().map_err(error)?;
    temporary.persist(&output).map_err(error)?;
    fs::File::open(parent)
        .and_then(|dir| dir.sync_all())
        .map_err(error)?;
    Ok(receipt)
}

pub(super) fn current(workspace: &Path, receipt: &Value) -> Result<bool> {
    let file = workspace.join(FILE);
    crate::build::canonical(&file).map_err(error)?;
    let saved: Value = serde_json::from_slice(&fs::read(&file).map_err(error)?).map_err(error)?;
    let expected = attestation(receipt, &secret(false)?)?;
    Ok(saved == *receipt && receipt["attestation"] == expected)
}
