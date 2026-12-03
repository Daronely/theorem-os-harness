use super::*;
use form::Present;
use theoremos_library::lean_task;

pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}
fn contract(p: &Problem, f: &Present) -> String {
    let m = &f.manifest;
    let id = &p.identity;
    let authority = s(&m["review"]["authority"]);
    let label = if authority == "human" {
        "Human"
    } else {
        "Model"
    };
    format!(
        "Prove the {authority}-reviewed Lean formalization of First Proof batch 3, problem {}.\nOriginal source: {}\nOriginal SHA256: {}\nFormalization source SHA256: {}\nFormalization manifest SHA256: {}\nFormalization input SHA256: {}\n{label} review SHA256: {}\nPreserve all original declarations, assumptions and definitions. Complete every original proof. Lean verification certifies the reviewed formalization; it is not First Proof official acceptance.",
        id["number"],
        s(&id["sourceUrl"]),
        s(&id["sourceSha256"]),
        s(&m["sourceSha256"]),
        sha(&f.raw),
        f.input,
        s(&m["reviewDigest"])
    )
}
fn task(p: &Problem, f: &Present, receipt: &Value) -> String {
    let targets = f.manifest["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| s(&t["name"]))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "# First Proof Batch 3, problem {}\n\n{}\n\nOriginal benchmark ID: {}\nTargets: {targets}\n\nThe Lean declarations and definitions were reviewed before this case was prepared. Prove every frozen target in generated/problem/Submission.lean. The original TeX below is complete and unchanged.\n\n~~~tex\n{}\n~~~\n",
        p.identity["number"],
        s(&receipt["contract"]["informalStatement"]),
        p.id(),
        p.source
    )
}
struct Build {
    file: PathBuf,
    digest: String,
}
struct Case<'a> {
    path: &'a Path,
    id: &'a str,
    problem: &'a Problem,
    catalog: &'a Catalog,
}
impl Case<'_> {
    fn plan(&self, f: &Present, receipt: &Value, task: &str, build: &Build) -> Value {
        let p = &self.problem.identity;
        let m = &f.manifest;
        let path = self.path;
        json!({
            "schema": "theorem-os.first-proof.case.v1",
            "dataset": "first-proof",
            "batch": 3,
            "official": false,
            "repositoryUrl": REPO,
            "sourceCommit": COMMIT,
            "problemId": p["id"],
            "caseId": self.id,
            "catalogDigest": self.catalog.digest,
            "sourceRelativePath": p["sourceRelativePath"],
            "problemSourceSha256": p["sourceSha256"],
            "sourceGitBlobOid": p["gitBlobOid"],
            "formalizationSourceSha256": m["sourceSha256"],
            "formalizationDigest": sha(&f.raw),
            "formalizationInputDigest": f.input,
            "reviewDigest": m["reviewDigest"],
            "environment": m["environment"],
            "environmentDigest": m["environmentDigest"],
            "targets": m["targets"],
            "workspaceRoot": path.join("workspace"),
            "receiptFile": receipt["activeProblemPath"],
            "receiptDigest": digest(receipt),
            "baseCommit": receipt["baseCommit"],
            "taskFile": path.join("task.md"),
            "taskDigest": sha(task),
            "resultFile": path.join("result.json"),
            "buildManifestRef": build.file,
            "buildDigest": build.digest,
        })
    }
}
pub fn prepare(
    flags: &Flags,
    catalog: &Catalog,
    forms: &Path,
    campaign: &Path,
    repo: &Path,
) -> Result<Value> {
    let p = catalog.select(required(flags, "problem")?)?;
    let id = flags.get("case").copied().unwrap_or("attempt-01");
    if !valid_id(id) {
        return Err("first_proof_case_id_invalid".into());
    }
    let f = form::load(forms, p)?.approved()?;
    let file = io::resolve(Path::new(required(flags, "build-manifest")?))?;
    let bytes = build::verify_manifest(&file, repo).map_err(err)?;
    let build = Build {
        file,
        digest: sha(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes)),
    };
    let path = campaign.join("cases").join(p.id()).join(id);
    let case = Case {
        path: &path,
        id,
        problem: p,
        catalog,
    };
    new_directory(
        &path,
        "First Proof case already exists; use another --case label.",
    )?;
    let result = (|| {
        let snapshot = path.join("formalization").join(p.id());
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&snapshot)
            .map_err(err)?;
        write(&path.join("official-source.tex"), &p.source, 0o400)?;
        write(&snapshot.join("Statement.lean"), &f.source, 0o400)?;
        write(&snapshot.join("formalization.json"), &f.raw, 0o400)?;
        if let Some(raw) = &f.audit {
            write(&snapshot.join("automatic-evidence.json"), raw, 0o400)?;
        }
        let f = form::load(&path.join("formalization"), p)?.approved()?;
        let receipt = lean_task::bootstrap(
            &path.join("workspace"),
            &json!({"source":f.source,"environment":f.manifest["environment"],"task":contract(p,&f)}),
            &std::env::vars().collect(),
            None,
        )?;
        let task = task(p, &f, &receipt);
        write(&path.join("task.md"), &task, 0o400)?;
        let plan = case.plan(&f, &receipt, &task, &build);
        write(&path.join("case.json"), &pretty(&plan), 0o400)?;
        Ok(json!({
            "caseFile": path.join("case.json"),
            "problemId": p.id(),
            "caseId": id,
            "status": "prepared",
            "invokesModel": false,
            "runArguments": ["--workspace",plan["workspaceRoot"],"--receipt-file",plan["receiptFile"],"--task-file",plan["taskFile"],"--build-manifest",plan["buildManifestRef"],"--output",plan["resultFile"]],
            "note": "Choose a model configuration and explicit budget before running.",
        }))
    })();
    // The exclusive case directory belongs to this attempt. Do not leave a half-written case that prevents a retry.
    if result.is_err() {
        let _ = fs::remove_dir_all(&path);
    }
    result
}
pub fn validate(path: &Path, catalog: &Catalog, p: &Problem, id: &str) -> Result<Value> {
    let plan = json_file(&path.join("case.json"), 4_000_000)?;
    let f = form::load(&path.join("formalization"), p)?
        .approved()
        .map_err(|_| "first_proof_case_review_invalid")?;
    let workspace = path.join("workspace");
    let receipt_file = workspace.join("active-problem.json");
    let env = std::env::vars().collect();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(err)?;
    let receipt = rt.block_on(lean_task::read(&receipt_file, &env))?;
    let task = task(p, &f, &receipt);
    let build_file = Path::new(
        plan["buildManifestRef"]
            .as_str()
            .ok_or("first_proof_case_identity_mismatch")?,
    );
    let build = Build {
        file: build_file.to_owned(),
        digest: sha(io::text(build_file, usize::MAX)?),
    };
    let expected = Case {
        path,
        id,
        problem: p,
        catalog,
    }
    .plan(&f, &receipt, &task, &build);
    if plan != expected
        || receipt["environment"] != f.manifest["environment"]
        || receipt["environmentDigest"] != f.manifest["environmentDigest"]
        || receipt["publicObligations"] != f.manifest["targets"]
        || receipt["contract"]["informalStatement"] != contract(p, &f)
        || receipt["contract"]["formalStatement"] != f.source
        || read(&path.join("official-source.tex"), 256 * 1024)? != p.source
        || io::text(&path.join("task.md"), 4_000_000)? != task
    {
        return Err("first_proof_case_identity_mismatch".into());
    }
    Ok(plan)
}
