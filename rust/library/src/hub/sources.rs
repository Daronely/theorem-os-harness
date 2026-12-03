//! Read both source trees by commit and bind the historical evaluator receipts to them.
use super::{Files, Result, check, text};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::Duration,
};
use theoremos_lean::{
    configuration::{canonical, canonical_json},
    declarations::{self, Mode},
};

pub(super) fn sha(bytes: impl AsRef<[u8]>) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) fn string(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub(super) fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(super) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
pub(super) fn oid(v: &Value) -> bool {
    let id = string(v);
    matches!(id.len(), 40 | 64) && crate::catalog::hex(id)
}
fn source_path(file: &str) -> Result<()> {
    check(
        !file.contains(['\\', '\0'])
            && file
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != ".."),
        "unsafe_source_path",
    )
}
struct Git<'a> {
    root: &'a str,
    env: HashMap<String, String>,
}
impl Git<'_> {
    async fn bytes(&self, args: &[&str], limit: usize) -> Result<Vec<u8>> {
        let args = std::iter::once("--no-replace-objects")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let out = theoremos_solver::git::run(
            self.root,
            &args,
            &self.env,
            &[],
            limit,
            Duration::from_secs(30),
        )
        .await;
        if out.error.is_some() || !out.status.is_some_and(|s| s.success()) {
            return Err("huggingmath_bundle_git_source_unavailable".into());
        }
        Ok(out.stdout)
    }
    async fn tree(
        &self,
        commit: &Value,
        project: &str,
    ) -> Result<HashMap<String, (String, String)>> {
        check(oid(commit), "invalid_commit")?;
        source_path(project)?;
        let bytes = self
            .bytes(
                &[
                    "ls-tree",
                    "-rz",
                    "--full-tree",
                    string(commit),
                    "--",
                    project,
                ],
                8 << 20,
            )
            .await?;
        let mut entries = HashMap::new();
        let prefix = format!("{project}/");
        for line in std::str::from_utf8(&bytes)
            .map_err(|e| e.to_string())?
            .split_terminator('\0')
        {
            let (metadata, name) = line
                .split_once('\t')
                .ok_or("huggingmath_bundle_unsupported_git_object")?;
            let parts = metadata.split(' ').collect::<Vec<_>>();
            check(
                parts.len() == 3 && parts[1] == "blob" && crate::catalog::hex(parts[2]),
                "unsupported_git_object",
            )?;
            let file = name
                .strip_prefix(&prefix)
                .ok_or("huggingmath_bundle_git_path_mismatch")?;
            source_path(file)?;
            entries.insert(file.to_owned(), (parts[0].to_owned(), parts[2].to_owned()));
        }
        Ok(entries)
    }
    async fn blob(&self, tree: &HashMap<String, (String, String)>, file: &str) -> Result<Vec<u8>> {
        source_path(file)?;
        let (_, oid) = tree
            .get(file)
            .filter(|(mode, _)| matches!(mode.as_str(), "100644" | "100755"))
            .ok_or_else(|| format!("huggingmath_bundle_source_missing_or_mode:{file}"))?;
        let bytes = self
            .bytes(&["cat-file", "blob", oid], (4 << 20) + 1)
            .await?;
        check(bytes.len() <= 4 << 20, "file_too_large")?;
        text(&bytes)?;
        Ok(bytes)
    }
}
pub(super) struct Sources {
    pub names: Vec<String>,
    pub base: Files,
    pub proof: Files,
    pub configuration: Vec<(String, Vec<u8>)>,
    pub digest: String,
}
impl Sources {
    pub async fn read(problem: &Value, commit: &Value) -> Result<Self> {
        let root = string(&problem["workspace"]);
        canonical(Path::new(root))?;
        let git = Git {
            root,
            env: std::env::vars().collect(),
        };
        let project = string(&problem["projectRelative"]);
        let base_tree = git.tree(&problem["baseCommit"], project).await?;
        let proof_tree = git.tree(commit, project).await?;
        let owned = items(&problem["ownedFiles"]);
        let keys = |key: &str| {
            problem[key]
                .as_object()
                .into_iter()
                .flat_map(|m| m.keys().map(String::as_str))
        };
        let mut seen = HashSet::new();
        let names = owned
            .iter()
            .map(string)
            .chain(keys("trustedFiles"))
            .chain(keys("frozenFiles"))
            .filter(|name| seen.insert(*name))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        check(!names.is_empty(), "sources_missing")?;
        let mut base = Files::new();
        let mut proof = Files::new();
        for name in &names {
            let original = git.blob(&base_tree, name).await?;
            let current = git.blob(&proof_tree, name).await?;
            if let Some(hash) = problem["trustedFiles"]
                .get(name)
                .or_else(|| problem["frozenFiles"].get(name))
                .filter(|v| truthy(v))
            {
                check(
                    sha(&original) == *hash && sha(&current) == *hash,
                    format!("trusted_source_changed:{name}"),
                )?
            }
            base.insert(name.clone(), original);
            proof.insert(name.clone(), current);
        }
        let hashes = owned
            .iter()
            .map(|file| json!([file, sha(&proof[string(file)])]))
            .collect::<Vec<_>>();
        let digest = sha(canonical_json(&json!(hashes)));
        let mut configuration = Vec::new();
        for &file in theoremos_lean::configuration::FILES {
            if proof_tree.contains_key(file) {
                let bytes = git.blob(&proof_tree, file).await?;
                check(
                    bytes == git.blob(&base_tree, file).await?,
                    format!("environment_changed:{file}"),
                )?;
                configuration.push((file.to_owned(), bytes))
            }
        }
        Ok(Self {
            names,
            base,
            proof,
            configuration,
            digest,
        })
    }
}
pub(super) fn declaration_hash(sources: &Files, target: &Value) -> Option<String> {
    let source = std::str::from_utf8(sources.get(string(&target["proofPath"]))?).ok()?;
    let name = string(&target["theoremName"]);
    let leaf = name.rsplit('.').next()?;
    declarations::scan(source, Mode::Named)
        .iter()
        .find(|region| region.name == name || region.name.rsplit('.').next() == Some(leaf))
        .map(|region| sha(&region.declaration_type))
}
pub(super) fn verify(
    proof: &Value,
    problem: &Value,
    commit: &Value,
    sources: &Sources,
) -> Result<()> {
    check(
        proof["passed"] == true
            && proof["commit"] == *commit
            && proof["sourceDigest"] == sources.digest,
        "proof_identity_mismatch",
    )?;
    let batch = &proof["verification"];
    let targets = items(&problem["targets"]);
    let results = items(&batch["results"]);
    check(
        batch["schema"] == "deepscientist.mathematics.verification-batch/v1"
            && batch["status"] == "kernel_verified"
            && batch["targetCommit"] == *commit
            && batch["results"].is_array()
            && results.len() == targets.len(),
        "receipt_target_coverage",
    )?;
    for (r, t) in results.iter().zip(targets) {
        let hash = declaration_hash(&sources.proof, t);
        check(
            hash.as_deref()
                .is_some_and(|h| t["declarationHash"] == h && r["sourceDeclarationHash"] == h)
                && r["status"] == "kernel_verified"
                && r["targetCommit"] == *commit
                && r["claim"] == "statement"
                && r["proofPath"] == t["proofPath"]
                && r["theoremName"] == t["theoremName"]
                && r["statementHash"] == problem["contract"]["statementHash"]
                && r["leanStatementHash"] == problem["contract"]["leanStatementHash"]
                && !truthy(&r["cleanupError"])
                && r["sorryCount"] == 0
                && r["admitCount"] == 0
                && r["axioms"].as_array().is_some_and(|a| {
                    a.iter().all(|v| {
                        matches!(
                            crate::trim(string(v)),
                            "Classical.choice" | "Quot.sound" | "choice" | "propext"
                        )
                    })
                }),
            "receipt_target_coverage",
        )?;
    }
    Ok(())
}
