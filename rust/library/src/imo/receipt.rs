//! Authenticate a saved bootstrap against the pinned public tree before exposing solver targets.
use super::*;
fn regular(file: &Path) -> Result<()> {
    theoremos_lean::configuration::canonical(file)?;
    if !file.symlink_metadata().map_err(error)?.is_file() {
        return Err("imo2026_file_invalid".into());
    }
    Ok(())
}
async fn authenticated(
    workspace: &Path,
    file: &Path,
    env: &HashMap<String, String>,
) -> Result<Value> {
    regular(file)?;
    let r: Value = serde_json::from_str(&crate::io::text(file, 32_000_000)?).map_err(error)?;
    let id = r["problemId"].as_str().ok_or("imo2026_receipt_invalid")?;
    let number = (1..=6)
        .find(|n| id == format!("imo2026_q{n}"))
        .ok_or("imo2026_receipt_invalid")?;
    let base = r["baseCommit"].as_str().ok_or("imo2026_receipt_invalid")?;
    if r["schema"] != "deepscientist.mathematics.imo2026-bootstrap-receipt.v1"
        || r["adapterId"] != "imo2026"
        || r["adapterVersion"] != "1"
        || r["sourceRepositoryUrl"] != REPO
        || r["sourceCommit"] != PIN
        || !matches!(base.len(), 40 | 64)
        || !base.bytes().all(|b| b.is_ascii_hexdigit())
        || r["theoremNames"] != json!(names(number))
    {
        return Err("imo2026_receipt_invalid".into());
    }
    let relative = format!("base/IMO2026/Q{number}/problem.lean");
    if r["sourceRelativePath"] != relative {
        return Err("imo2026_source_path_mismatch".into());
    }
    let project = workspace.join("generated").join(id);
    if r["workspaceRoot"] != json!(workspace)
        || r["projectRoot"] != json!(project)
        || r["activeProblemPath"] != json!(workspace.join("active-problem.json"))
    {
        return Err("imo2026_receipt_workspace_binding_mismatch".into());
    }
    if r["trustedFiles"] != json!(TRUSTED) {
        return Err("imo2026_trusted_files_invalid".into());
    }
    if r["solverOwnedFiles"] != json!(["Submission.lean"]) {
        return Err("imo2026_solver_ownership_invalid".into());
    }
    let git = Git { env: env.clone() };
    let repo = Path::new(
        r["sourceRepositoryRoot"]
            .as_str()
            .ok_or("imo2026_receipt_invalid")?,
    );
    directory(repo, "repository")?;
    if git.identity(repo, &["rev-parse", "HEAD"]).await? != PIN {
        return Err("imo2026_source_commit_mismatch".into());
    }
    let original = git.blob(repo, &relative).await?;
    if r["sourceSha256"] != hash(&original) {
        return Err("imo2026_source_hash_mismatch".into());
    }
    let source = std::str::from_utf8(&original)
        .map_err(error)?
        .trim_start_matches('\u{feff}');
    if source_names(source) != names(number) {
        return Err("imo2026_theorem_identity_mismatch".into());
    }
    directory(workspace, "workspace")?;
    directory(&project, "project")?;
    git.bytes(
        workspace,
        &["merge-base", "--is-ancestor", base, "HEAD"],
        4 << 20,
        "imo2026_workspace_commit_mismatch",
    )
    .await?;
    let expected = contract(number, id, source);
    for file in TRUSTED {
        let path = project.join(file);
        regular(&path)?;
        let bytes = crate::io::bytes(&path, 32_000_000)?;
        match file {
            "Challenge.lean" if hash(&bytes) != r["sourceSha256"] => {
                return Err("imo2026_challenge_hash_mismatch".into());
            }
            "docs/humanize/math-contract.json" => {
                let doc: Value = serde_json::from_slice(&bytes)
                    .map_err(|_| "imo2026_contract_document_invalid")?;
                if doc != contract_file(id, &expected) {
                    return Err("imo2026_contract_document_mismatch".into());
                }
            }
            "Challenge.lean" => {}
            _ if bytes != protected_source(&git, repo, file, id, source, &expected).await? => {
                return Err("imo2026_trusted_file_hash_mismatch".into());
            }
            _ => {}
        }
    }
    if r["contract"] != expected {
        return Err("imo2026_contract_mismatch".into());
    }
    if r["toolchain"]
        != fs::read_to_string(project.join("lean-toolchain"))
            .map_err(error)?
            .trim()
    {
        return Err("imo2026_toolchain_mismatch".into());
    }
    if r["evaluator"] != policy() {
        return Err("imo2026_evaluator_policy_mismatch".into());
    }
    regular(&project.join("Submission.lean"))?;
    theoremos_solver::problem::from_authenticated_receipt(workspace, &r, env).await
}
pub fn problem(workspace: &Path, file: &Path, env: &HashMap<String, String>) -> Result<Value> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(error)?
        .block_on(authenticated(workspace, file, env))
}
