//! Authenticate the historical three-file release against its pinned normalization.
use super::{
    Artifacts, LIMITS, Result, array, catalog, json as strict_json, json_digest, schema, sha, text,
    validate,
};
use serde_json::{Value, json};

fn require(condition: bool, reason: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(format!("library_legacy_{reason}"))
    }
}

pub struct Normalized {
    pub artifacts: Artifacts,
    pub release: Value,
    pub manifest_pin: String,
}

pub fn normalize(original: &Artifacts, bytes: &[u8], pin: &str) -> Result<Normalized> {
    require(bytes.len() <= 64 << 20, "binding_size")?;
    require(
        catalog::digest(pin) && sha(bytes) == pin,
        "binding_digest_mismatch",
    )?;
    let binding = schema("legacyBinding", &strict_json::parse(bytes)?)?;
    for &(name, limit) in &LIMITS[..3] {
        let input = original
            .get(name)
            .filter(|b| b.len() <= limit)
            .ok_or("library_legacy_artifact_size")?;
        require(
            binding["artifacts"][name] == json!({"sha256":sha(input),"bytes":input.len()}),
            "artifact_digest_mismatch",
        )?;
    }
    let mut artifacts = Artifacts::from([("pack.json".to_string(), original["pack.json"].clone())]);
    for (name, value) in binding["normalized"].as_object().unwrap() {
        artifacts.insert(name.clone(), text(value).as_bytes().to_vec());
    }
    let manifest_pin = sha(&artifacts["search-index-manifest.json"]);
    let release = validate(&artifacts, &manifest_pin)?;
    let evidence = &binding["source_evidence"];
    let policy_source = &binding["policy_source"];
    let modules = array(&release["modules"]);
    let inventory: Vec<_> = modules
        .iter()
        .map(|m| json!({"file":m["source_file"],"sha256":m["source_sha256"]}))
        .collect();
    require(
        release["commit"] == binding["commit"]
            && release["environment"] == binding["environment"]
            && evidence["commit"] == binding["commit"]
            && policy_source["commit"] == binding["commit"]
            && evidence["lake_manifest_sha256"] == binding["environment"]["lake_manifest_sha256"]
            && evidence["modules"] == json!(inventory),
        "source_mismatch",
    )?;
    let mut header = strict_json::parse(&artifacts["library.json"])?;
    header.as_object_mut().unwrap().shift_remove("environment");
    for module in header["modules"].as_array_mut().unwrap() {
        for key in ["source_file", "source_sha256", "imports"] {
            module.as_object_mut().unwrap().shift_remove(key);
        }
    }
    require(
        strict_json::parse(&original["library.json"])? == header,
        "catalogue_mismatch",
    )?;
    let contents = text(&policy_source["contents"]);
    let policy = strict_json::parse(contents.as_bytes())?;
    require(
        sha(contents) == policy_source["sha256"]
            && policy
                == json!({"schema":"theorem-os.library-exclusions.v1","exclusions":release["exclusions"]}),
        "policy_mismatch",
    )?;
    let mut verification = schema(
        "legacySummary",
        &strict_json::parse(&original["verification.json"])?,
    )?;
    require(
        verification["replay"].get("coverage").is_none(),
        "coverage_unsupported",
    )?;
    let mut axioms = array(&verification["replay"]["nanoda"]["permittedAxioms"])
        .iter()
        .map(text)
        .collect::<Vec<_>>();
    axioms.sort_unstable();
    require(
        axioms == ["Classical.choice", "Quot.sound", "propext"],
        "trust_policy_mismatch",
    )?;
    verification["environment"] = binding["environment"].clone();
    require(
        strict_json::parse(&artifacts["verification.json"])? == verification,
        "verification_mismatch",
    )?;
    require(
        array(&release["declarations"]).iter().all(|d| {
            d["proof_status"] == "unknown"
                && d["kernel_kind"].is_null()
                && array(&d["verification_refs"]).is_empty()
        }),
        "invented_coverage",
    )?;
    Ok(Normalized {
        artifacts,
        release,
        manifest_pin,
    })
}

impl Normalized {
    pub fn effective(&self, mut policy: Value) -> Result<Value> {
        let legacy_pin = policy["manifestSha256"].clone();
        policy["manifestSha256"] = self.manifest_pin.as_str().into();
        let mut value =
            super::policy::resolve(&self.release, policy, &self.artifacts["pack.json"])?;
        let binding = &mut value["binding"];
        binding["policySha256"] = json_digest(&json!({"normalizedPolicySha256":binding["policySha256"],"legacyBindingSha256":legacy_pin})).into();
        binding["manifestSha256"] = legacy_pin.clone();
        binding["legacyBindingSha256"] = legacy_pin;
        Ok(value)
    }
}
