//! Run the continuation query against modules built from the frozen projection.
use super::super::{Git, Result, digest, relative};
use crate::{io, knowledge::enrichment::declaration_query};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use theoremos_lean::{
    declarations,
    environment::Env,
    worker::{self, Cancellation},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclarationQuery {
    commit: String,
    file: String,
    proof_hash: String,
    queries: Vec<Value>,
    options: Value,
    query_path: String,
    headers: Vec<String>,
}

pub fn verify_declarations(
    frozen: &Path,
    stage: &Path,
    request: &DeclarationQuery,
    env: Env,
    timeout: Option<Duration>,
    cancel: Cancellation,
) -> Result<Value> {
    const CHANGED: &str = "math_declaration_artifact_source_changed";
    let DeclarationQuery {
        commit,
        file,
        proof_hash,
        queries,
        options,
        query_path,
        headers,
    } = request;
    if !relative(file)
        || !relative(query_path)
        || !matches!(queries.len(), 1..=32)
        || queries.len() != headers.len()
    {
        return Err(CHANGED.into());
    }
    let git = Git::new(&std::env::vars().collect())?;
    let source_file = frozen.join(file);
    io::canonical(&source_file)?;
    let source = fs::read_to_string(&source_file)?;
    if digest(&source) != *proof_hash {
        return Err(CHANGED.into());
    }
    let prefix = git.run(frozen, &["rev-parse", "--show-prefix"])?;
    let blob = git.run(frozen, &["rev-parse", &format!("{commit}:{prefix}{file}")])?;
    if git.run(frozen, &["hash-object", "--no-filters", "--", file])? != blob {
        return Err(CHANGED.into());
    }
    let regions = declarations::scan(&source, declarations::Mode::Named);
    let qualified = declarations::qualified_names(&source, &regions);
    for (q, header) in queries.iter().zip(headers) {
        let name = q["name"].as_str().ok_or(CHANGED)?;
        let requested = name.strip_prefix("_root_.").unwrap_or(name);
        let mut matches = regions
            .iter()
            .zip(&qualified)
            .filter(|(_, q)| q.as_str() == requested);
        let (target, _) = matches
            .next()
            .ok_or("math_declaration_artifact_declaration_missing")?;
        if matches.next().is_some()
            || target.kind != "theorem"
            || digest(&target.declaration_type) != *header
        {
            return Err(CHANGED.into());
        }
    }
    let program = declaration_query(&source, queries, Some(options))?;
    let staged_query = stage.join(query_path);
    io::canonical(&staged_query)?;
    let current = || -> Result<()> {
        if git.run(frozen, &["rev-parse", "HEAD"])? != *commit
            || !git
                .run(frozen, &["diff", "--name-only", commit, "--", "."])?
                .is_empty()
            || fs::read(&source_file)? != source.as_bytes()
            || fs::read(&staged_query)? != program.as_bytes()
        {
            return Err(CHANGED.into());
        }
        Ok(())
    };
    current()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut process = runtime.block_on(worker::generated_query(
        stage,
        query_path,
        env,
        timeout,
        cancel.clone(),
    ))?;
    if cancel.stopped() {
        return Err("This operation was aborted".into());
    }
    current()?;
    if process["exitCode"] == 0 {
        // Lean --json wraps #check / #print data in info messages.
        process["stdout"] = json!(super::execute::stdout_for_query(&process));
    }
    Ok(process)
}
