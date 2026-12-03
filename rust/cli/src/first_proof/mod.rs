//! Offline admission and reporting for the ten pinned First Proof Batch 3 statements.
mod case;
mod form;
mod report;
use crate::{
    build,
    report_flags::{Flags, flags, required},
};
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::io;
type Result<T> = std::result::Result<T, String>;
const REPO: &str = "https://github.com/1stproof/batch-3";
const COMMIT: &str = "5908aab1a1067d0e858294950537d0c471d7bb7f";
const BLOBS: [&str; 10] = [
    "5d5fcae894c590d61a1535a5aa09e712a405744e",
    "376f166475702c5289c7720891957714cd365556",
    "340cd005c560e295df4c00792415aa7c1cb32b7e",
    "ff88985dd0bc6ad2edfbbe6a7f6bb85b7d55eef5",
    "30d8cd8a5abdb234b21acde0c3cfe7172b0d8b7a",
    "189894d34ad105cf88d970a914a1f56bf72905ab",
    "5eae0361475c3abac81f001afe567e1cb893bd5e",
    "a1e75c5b6d6664614951b5382a56eadafecb3aa9",
    "ab398f192fdbd6ff2e86ab04b07ed2ec48781681",
    "0fd5a3b3265f9eadf8d6ecf2e22d90f77485e363",
];
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn sha(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn digest(v: &Value) -> String {
    sha(canonical_json(v))
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap() + "\n"
}
fn read(path: &Path, limit: u64) -> Result<String> {
    io::canonical(path)?;
    String::from_utf8(crate::edit::read(path, limit).map_err(err)?)
        .map_err(|_| "The encoded data was not valid for encoding utf-8".into())
}
fn json_file(path: &Path, limit: usize) -> Result<Value> {
    io::canonical(path)?;
    serde_json::from_str(&io::text(path, limit)?).map_err(err)
}
fn write(path: &Path, data: &str, mode: u32) -> Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(err)?;
    f.write_all(data.as_bytes())
        .and_then(|_| f.sync_all())
        .map_err(err)
}
fn new_directory(path: &Path, message: &str) -> Result<()> {
    io::canonical(path)?;
    if path.try_exists().map_err(err)? {
        return Err(message.into());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().unwrap())
        .map_err(err)?;
    fs::DirBuilder::new().mode(0o700).create(path).map_err(err)
}
struct Problem {
    identity: Value,
    source: String,
}
impl Problem {
    fn id(&self) -> &str {
        s(&self.identity["id"])
    }
}
struct Catalog {
    problems: Vec<Problem>,
    digest: String,
}
impl Catalog {
    fn load(root: &Path) -> Result<Self> {
        let mut problems = Vec::new();
        for (index, oid) in BLOBS.iter().enumerate() {
            let n = index + 1;
            let rel = format!("batch-3-problems/problem-{n:02}/problem.tex");
            let id = format!("first_proof_batch3_{n:02}");
            let source = read(&root.join(&rel), 256 * 1024)?;
            let blob = Sha1::new()
                .chain_update(format!("blob {}\0", source.len()))
                .chain_update(&source)
                .finalize();
            if format!("{blob:x}") != *oid {
                return Err(format!("first_proof_blob_identity_mismatch:{id}"));
            }
            problems.push(Problem {
                identity: json!({
                    "id": id,
                    "number": n,
                    "sourceRelativePath": rel,
                    "sourceSha256": sha(&source),
                    "gitBlobOid": oid,
                    "sourceUrl": format!("{REPO}/blob/{COMMIT}/{rel}"),
                }),
                source,
            });
        }
        let digest = digest(&json!({
            "schema": "theorem-os.first-proof.catalog.v1",
            "batch": 3,
            "repositoryUrl": REPO,
            "sourceCommit": COMMIT,
            "problems": problems.iter().map(|p|&p.identity).collect::<Vec<_>>(),
        }));
        Ok(Self { digest, problems })
    }
    fn select(&self, id: &str) -> Result<&Problem> {
        self.problems
            .iter()
            .find(|p| p.id() == id)
            .ok_or_else(|| "first_proof_problem_id_invalid".into())
    }
    fn inventory(&self, forms: &Path) -> Value {
        let items: Vec<_> = self
            .problems
            .iter()
            .map(|p| {
                let mut id = p.identity.clone();
                let extra = match form::load(forms, p) {
                    Ok(f) => f.inventory(),
                    Err(e) => json!({"status":"invalid","ready":false,"error":e}),
                };
                id.as_object_mut()
                    .unwrap()
                    .extend(extra.as_object().unwrap().clone());
                id
            })
            .collect();
        json!({
            "schema": "theorem-os.first-proof.inventory.v1",
            "batch": 3,
            "repositoryUrl": REPO,
            "sourceCommit": COMMIT,
            "catalogDigest": self.digest,
            "protocol": "reviewed-formalization-and-independent-lean",
            "official": false,
            "invokesModel": false,
            "totalProblems": items.len(),
            "approvedFormalizations": items.iter().filter(|i|i["ready"]==true).count(),
            "problems": items,
        })
    }
}
pub(crate) fn statement(root: &Path, id: &str) -> Result<String> {
    let catalog = Catalog::load(root)?;
    catalog
        .problems
        .into_iter()
        .find(|p| p.id() == id)
        .map(|p| p.source)
        .ok_or_else(|| "Unknown First Proof problem ID.".into())
}
fn directory(flags: &Flags, key: &str, default: PathBuf) -> Result<PathBuf> {
    io::resolve(&flags.get(key).map_or(default, PathBuf::from))
}
pub fn run(args: &[String]) -> Result<u8> {
    let flags = flags(
        args,
        &[
            "phase",
            "source-root",
            "formalizations-root",
            "problem",
            "directory",
            "case",
            "build-manifest",
            "statement-file",
            "notes-file",
            "artifact",
            "environment",
            "output",
        ],
    )?;
    if flags.contains_key("help") {
        print!("{}", include_str!("help.txt"));
        return Ok(0);
    }
    let phase = required(&flags, "phase")?;
    let options: &[&str] = match phase {
        "catalog" => &[],
        "draft" => &["problem", "statement-file", "notes-file", "environment"],
        "import" => &["problem", "artifact"],
        "check" => &["problem"],
        "prepare" => &["problem", "directory", "case", "build-manifest"],
        "summarize" => &["directory"],
        _ => return Err("Unknown First Proof phase.".into()),
    };
    for &key in flags.keys() {
        if !["phase", "source-root", "formalizations-root", "output"].contains(&key)
            && !options.contains(&key)
        {
            return Err(format!("--{key} is not valid for --phase {phase}"));
        }
    }
    let output = flags
        .get("output")
        .map(|_| io::resolve(Path::new(required(&flags, "output")?)))
        .transpose()?;
    if let Some(path) = &output {
        if path.try_exists().map_err(err)? {
            return Err("Report output already exists; choose a new file.".into());
        }
        if !path.parent().is_some_and(Path::is_dir) {
            return Err("Report output parent must be an existing directory.".into());
        }
    }
    let root = build::root(None).map_err(err)?;
    let sources = directory(
        &flags,
        "source-root",
        root.join("examples/first-proof/batch3"),
    )?;
    let forms = directory(
        &flags,
        "formalizations-root",
        root.join("examples/first-proof/formalizations"),
    )?;
    let catalog = Catalog::load(&sources)?;
    let mut code = 0;
    let report = match phase {
        "catalog" | "check" => {
            let mut inv = catalog.inventory(&forms);
            let selected = flags
                .get("problem")
                .map(|_| catalog.select(required(&flags, "problem")?))
                .transpose()?;
            if let Some(p) = selected {
                inv["selectedProblem"] = p.id().into();
            }
            if phase == "check"
                && inv["problems"].as_array().unwrap().iter().any(|p| {
                    selected.is_none_or(|q| q.identity["id"] == p["id"]) && p["ready"] != true
                })
            {
                code = 2;
            }
            inv
        }
        "draft" | "import" => {
            required(&flags, "formalizations-root")?;
            let p = catalog.select(required(&flags, "problem")?)?;
            if phase == "draft" {
                form::draft(&flags, &forms, p)?
            } else {
                form::import(&flags, &forms, p)?
            }
        }
        _ => {
            let campaign = io::resolve(Path::new(required(&flags, "directory")?))?;
            if [&root, &sources, &forms]
                .iter()
                .any(|p| p.starts_with(&campaign) || campaign.starts_with(p))
            {
                return Err("Keep First Proof case directories separate from source and formalization directories.".into());
            }
            if phase == "prepare" {
                case::prepare(&flags, &catalog, &forms, &campaign, &root)?
            } else {
                report::summarize(&campaign, &catalog, &forms)?
            }
        }
    };
    let text = pretty(&report);
    if let Some(path) = output {
        write(&path, &text, 0o400)?;
    }
    print!("{text}");
    Ok(code)
}
