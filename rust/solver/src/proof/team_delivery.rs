//! Stopped-writer checks for new helper theorem deliveries and their adoption by the Lead.
use super::{
    checkpoint::{Snapshot, project_path},
    *,
};
use crate::projection::{changes, merge};
use std::io::Write;
use theoremos_lean::{constraints, header::header};

const FILE: &str = "Submission.lean";
const INVALID: &str = "math_team_delivery_declarations_invalid";

pub fn declarations(input: &Value) -> Result<&[Value]> {
    let rows = input
        .as_array()
        .filter(|rows| (1..=32).contains(&rows.len()))
        .ok_or(INVALID)?;
    let mut names = HashSet::new();
    for row in rows {
        let name = string(row, "name")?;
        let ty = string(row, "type")?;
        if row.as_object().is_none_or(|fields| fields.len() != 3)
            || row["file"] != FILE
            || name.len() > 512
            || !imports::external_module(name)
            || ty.trim().is_empty()
            || ty.len() > 16_000
            || !names.insert(name)
        {
            return Err(INVALID.into());
        }
    }
    Ok(rows)
}

fn declaration_sources(source: &str, requested: &[Value]) -> Result<(String, Vec<String>)> {
    let regions = declarations::scan(source, Mode::Named);
    let qualified = declarations::qualified_names(source, &regions);
    let mut reference = source.to_owned();
    let mut replacements = Vec::new();
    let mut names = Vec::new();
    for row in requested {
        let name = string(row, "name")?;
        let mut matches = regions
            .iter()
            .zip(&qualified)
            .filter(|(_, full)| *full == name);
        let (region, _) = matches
            .next()
            .ok_or("math_team_delivery_declaration_missing")?;
        if matches.next().is_some() || !matches!(region.kind, "theorem" | "lemma") {
            return Err("math_team_delivery_requires_new_theorems".into());
        }
        let ty = string(row, "type")?;
        let expected = format!("theorem _root_.{name} : {ty} := by sorry\n");
        replacements.push((region.start, region.end, expected));
        names.push(name.to_owned());
    }
    replacements.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    for (start, end, expected) in replacements {
        reference.replace_range(start..end, &expected);
    }
    Ok((reference, names))
}

async fn verify(
    problem: &Value,
    snapshot: &mut Snapshot,
    submitted: &[Value],
    env: &Value,
    timeout: Duration,
) -> Result<Value> {
    let image = super::packages::compiled(snapshot.project.path(), env)?;
    let package = super::packages::load(problem, snapshot, env, image.as_ref(), timeout).await?;
    let (expected, names) = declaration_sources(&snapshot.source, submitted)?;
    let results = kernel::replay(
        &snapshot.source,
        &expected,
        &names,
        (&snapshot.modules, &snapshot.module_setups),
        (package.is_some(), image.as_ref(), kernel::Pass::Check),
        (&snapshot.toolchain, env),
        timeout,
    )
    .await
    .map_err(|error| error.message)?;
    if results.iter().any(|row| {
        !row["axioms"]
            .as_array()
            .is_some_and(|axioms| axioms.iter().all(foundational))
    }) {
        return Err("math_team_delivery_has_untrusted_axioms".into());
    }
    Ok(
        json!({"status":VERIFIED,"toolchain":snapshot.toolchain,"results":results,"packageSourceDigest":package}),
    )
}

fn patch(
    problem: &Value,
    seed: &str,
    before: &str,
    after: &str,
    declarations: &[Value],
) -> Result<(Value, Value)> {
    let original = problem["declarations"][FILE].as_array().ok_or(INVALID)?;
    let edits = changes::changes(
        FILE,
        string(problem, "projectRelative")?,
        original,
        before,
        after,
        None,
        seed,
    )?;
    let locations = theoremos_lean::declarations::scan(after, Mode::Named);
    let names = theoremos_lean::declarations::qualified_names(after, &locations);
    let nominated = declarations
        .iter()
        .map(|row| string(row, "name"))
        .collect::<Result<HashSet<_>>>()?;
    if edits.len() != nominated.len()
        || edits.iter().any(|edit| {
            edit.get("before").is_some()
                || !locations.iter().zip(&names).any(|(r, full)| {
                    nominated.contains(full.as_str())
                        && (edit["name"] == r.name || edit["name"] == full.as_str())
                })
        })
    {
        return Err("math_team_delivery_undeclared_source_change".into());
    }
    let prior = header(before)?
        .imports
        .into_iter()
        .map(|item| item.name)
        .collect::<HashSet<_>>();
    let next = header(after)?
        .imports
        .into_iter()
        .map(|item| item.name)
        .collect::<Vec<_>>();
    if prior.iter().any(|module| !next.contains(module)) {
        return Err("math_team_delivery_import_removed".into());
    }
    let imports = next
        .into_iter()
        .filter(|module| !prior.contains(module))
        .map(|module| json!({"file":FILE,"module":module}))
        .collect::<Vec<_>>();
    Ok((json!(edits), json!(imports)))
}

pub async fn check(
    problem: &Value,
    worktree: &Path,
    seed: &str,
    submitted: &Value,
    env: &Value,
    timeout: Duration,
) -> Result<Value> {
    let rows = declarations(submitted)?;
    let git = Git { root: worktree };
    if !checkpoint::valid_oid(seed) {
        return Err("math_commit_invalid".into());
    }
    let commit = checkpoint(&git, problem).await?;
    git.bytes(&["merge-base", "--is-ancestor", seed, &commit])
        .await?;
    let before = String::from_utf8(git.blob(seed, &project_path(problem, FILE)?).await?)
        .map_err(|error| error.to_string())?;
    let mut snapshot = frozen(&git, problem, &commit).await?;
    let (changes, imports) = patch(problem, seed, &before, &snapshot.source, rows)?;
    let verification = verify(problem, &mut snapshot, rows, env, timeout).await?;
    Ok(
        json!({"commit":commit,"sourceDigest":snapshot.digest,"seedCommit":seed,
        "declarations":rows,"changes":changes,"imports":imports,"verification":verification}),
    )
}

fn merge_error(error: merge::Error) -> String {
    match error {
        merge::Error::Missing(missing) => format!(
            "math_team_adoption_missing: {} ({})",
            missing.name, missing.file
        ),
        merge::Error::File(problem) => problem.to_string(),
        merge::Error::Message(message) => message,
    }
}

pub async fn adopt(
    problem: &Value,
    worktree: &Path,
    delivery: &Value,
    env: &Value,
    timeout: Duration,
) -> Result<Value> {
    let rows = declarations(&delivery["declarations"])?;
    let git = Git { root: worktree };
    let before = checkpoint(&git, problem).await?;
    let mut snapshot = frozen(&git, problem, &before).await?;
    let changed = merge::merge(
        snapshot.project.path(),
        problem,
        &serde_json::from_value::<Vec<merge::Change>>(delivery["changes"].clone())
            .map_err(|e| e.to_string())?,
        &serde_json::from_value::<Vec<merge::Import>>(delivery["imports"].clone())
            .map_err(|e| e.to_string())?,
        &[],
    )
    .map_err(merge_error)?;
    let staged = changed.get(FILE).and_then(Value::as_str);
    if let Some(source) = staged {
        fs::write(snapshot.project.path().join(FILE), source).map_err(|e| e.to_string())?;
        constraints::check(snapshot.project.path(), problem).map_err(|e| e.to_string())?;
        snapshot.source = source.to_owned();
    }
    let verification = verify(problem, &mut snapshot, rows, env, timeout).await?;
    if let Some(source) = staged {
        let dest = worktree.join(project_path(problem, FILE)?);
        let mut replacement =
            tempfile::NamedTempFile::new_in(dest.parent().ok_or("math_path_invalid")?)
                .map_err(|e| e.to_string())?;
        replacement
            .write_all(source.as_bytes())
            .and_then(|()| replacement.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        replacement.persist(dest).map_err(|e| e.to_string())?;
    }
    let commit = checkpoint(&git, problem).await?;
    Ok(json!({"beforeCommit":before,"commit":commit,"verification":verification}))
}
