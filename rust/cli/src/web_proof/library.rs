//! Bind the Web worker's read-only catalog to each proof worktree.
use crate::{build, edit::Lease, startup};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    path::{Path, PathBuf},
};
use theoremos_lean::{environment::Env, image::hash};
use theoremos_library::{author::OpenRelease, io, lean_task};

pub(super) mod request;

type Result<T> = std::result::Result<T, String>;
pub(crate) const ACCESS_ENV: &str = "THEOREMOS_WEB_SOLVER_LIBRARY";

#[derive(Deserialize, Serialize)]
pub(crate) struct Access {
    file: PathBuf,
    digest: String,
}

pub(super) fn release(environment: &str) -> Result<Option<(OpenRelease, Access)>> {
    if environment != "mathlib" {
        return Ok(None);
    }
    let value = |name| env::var_os(name).filter(|value| !value.is_empty());
    let catalog = value("THEOREMOS_LIBRARY_CATALOG");
    let pin = value("THEOREMOS_LIBRARY_CATALOG_SHA256");
    let (release, digest) = match (catalog, pin) {
        (None, None) => {
            let root = build::native_root().map_err(|error| error.to_string())?;
            let file =
                io::resolve(&root.join("resources/theorem-os-library/release/catalog.json"))?;
            let catalog = io::text(&file, 128 * 1024 * 1024)?;
            let digest = hash(&catalog);
            let release = OpenRelease::from_text(
                file.to_str().ok_or("math_path_invalid")?.to_owned(),
                &catalog,
                &digest,
            )?;
            (release, digest)
        }
        (Some(catalog), Some(pin)) => {
            let digest = pin
                .into_string()
                .map_err(|_| "math_library_catalog_changed")?;
            (OpenRelease::open(Path::new(&catalog), &digest)?, digest)
        }
        _ => return Err("web_library_catalog_pin_missing".into()),
    };
    let expected =
        lean_task::environment_digest(environment).ok_or("web_library_release_changed")?;
    if release.manifest().environment_digest != expected {
        return Err("web_library_release_changed".into());
    }
    let file = value("THEOREMOS_AGENT_LIBRARY_CATALOG")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/opt/theoremos-library/release/catalog.json"));
    Ok(Some((release, Access::new(&file, digest)?)))
}

impl Access {
    fn new(file: &Path, digest: String) -> Result<Self> {
        let file = io::resolve(file)?;
        OpenRelease::open(&file, &digest)?;
        let objects = io::resolve(&file.with_file_name("objects"))?;
        if !objects.is_dir() {
            return Err("web_library_release_objects_missing".into());
        }
        Ok(Self { file, digest })
    }

    pub(crate) fn from_host(hosted: bool, env: &Env, problem: &Value) -> Result<Option<Self>> {
        let Some(raw) = env.get(ACCESS_ENV).filter(|_| hosted) else {
            return Ok(None);
        };
        if problem["leanTaskEnvironment"] != "mathlib"
            || problem["libraryBinding"].get("hostConfiguration").is_some()
        {
            return Err("library_knowledge_catalog_unauthorized".into());
        }
        let binding: Self =
            serde_json::from_str(raw.as_str().ok_or("math_library_access_invalid")?)
                .map_err(|error| error.to_string())?;
        Ok(Some(binding))
    }

    pub(crate) fn read_roots(&self) -> [PathBuf; 2] {
        [self.file.clone(), self.file.with_file_name("objects")]
    }

    pub(super) fn usage(&self, problem: &Value, result: &Value, rounds: usize) -> Result<Value> {
        use std::collections::BTreeMap;
        let release = OpenRelease::open(&self.file, &self.digest)?;
        let frozen = problem["frozenFiles"].as_object();
        let check = &result["evaluator"]["verification"];
        let target_count = problem["targets"].as_array().map_or(0, Vec::len);
        let accepted = result["status"] == "evaluated_passed"
            && result["evaluator"]["status"] == "passed"
            && result["evaluator"]["method"] == "host-lean-kernel-all-targets"
            && check["commit"] == result["solution_commit"]
            && check["sourceDigest"].as_str().is_some_and(|value| {
                value.len() == 64
                    && value
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            })
            && target_count > 0
            && theoremos_solver::proof::bound(problem, check);
        let mut references = BTreeMap::new();
        let mut covered = 0;
        if accepted {
            for row in check["verification"]["results"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let Some(items) =
                    row["declarationReferences"]["proof"]
                        .as_array()
                        .filter(|items| {
                            items
                                .iter()
                                .all(|item| item["name"].is_string() && item["file"].is_string())
                        })
                else {
                    continue;
                };
                covered += 1;
                for item in items {
                    let name = item["name"].as_str().unwrap();
                    let file = item["file"].as_str().unwrap();
                    if let Some(digest) = frozen.and_then(|files| files.get(file))
                        && let Ok(declaration) = release.declaration(name)
                        && declaration["file"] == file
                        && declaration["sourceDigest"] == *digest
                    {
                        references
                            .insert(name, json!({"name":name,"file":file,"sourceDigest":digest}));
                    }
                }
            }
        }
        let count = references.len();
        let coverage = if covered == 0 {
            "unknown"
        } else if covered == target_count {
            "available"
        } else {
            "partial"
        };
        let mut proof = json!({
            "scope":"independently-accepted-original-proofs","coverage":coverage,"targetCount":target_count,
            "coveredTargets":covered,"referenceCount":(coverage == "available").then_some(count),
            "references":references.into_values().take(64).collect::<Vec<_>>(),"omittedReferences":count.saturating_sub(64),
        });
        if accepted {
            proof["commit"] = check["commit"].clone();
            proof["sourceDigest"] = check["sourceDigest"].clone();
        }
        Ok(json!({
            "schema":"theorem-os.web-library-usage.v1","library":release.identity(),
            "installedModules":frozen.map_or(0, |modules| modules.len()),"installationRounds":rounds,"proof":proof,
        }))
    }

    pub(crate) fn project(
        &self,
        worktree: &Path,
        problem: &Value,
        seed_commit: &Value,
        lease: &Lease,
        request_installation: bool,
    ) -> Result<()> {
        let mut context = json!({
            "schema":"theorem-os.library-access.v1",
            "catalog":self,
            "seedCommit":seed_commit,
            "problemReceiptDigest":problem["receiptDigest"],
            "frozenFiles":problem.get("frozenFiles").cloned().unwrap_or_else(|| json!({})),
        });
        if !request_installation {
            context["requestInstallation"] = false.into();
        }
        startup::write(&worktree.join("LIBRARY.json"), &context, 0o400, lease)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn instructions(tools: &Path, request_installation: bool) -> String {
        let tool = format!("'{}'", tools.display().to_string().replace('\'', "'\\''"));
        let action = if request_installation {
            format!(
                "For needed not-installed results, use `{tool} library request --worktree . --name 'QUALIFIED_NAME' --reason 'EXACT_USE_AND_PREMISES'`. Save proof work and RESEARCH.md, then return so the host can check the dependency closure and prepare the next run."
            )
        } else {
            "Send Lead any needed not-installed declaration names and intended applications.".into()
        };
        format!(
            "Search the complete pinned TheoremOS release with `{tool} library search --worktree . --query 'NAME_OR_DESCRIPTION' --goal 'EXACT_LEAN_GOAL'`. Read a declaration and its source with `{tool} library get --worktree . --name 'QUALIFIED_NAME'`, then pass `--offset` with `source.nextOffset` until `source.complete` is true. Use the given import for installed-frozen results and check applications in Lean. {action}"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktrees_can_read_the_pinned_catalog_and_only_lead_can_request() {
        let release = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../resources/theorem-os-library/release/catalog.json");
        let release = io::resolve(&release).unwrap();
        let catalog = io::text(&release, 128 * 1024 * 1024).unwrap();
        assert!(
            matches!(Access::new(&release, "0".repeat(64)), Err(error) if error == "math_library_catalog_changed")
        );
        let access = Access::new(&release, hash(&catalog)).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let lease = Lease::acquire(directory.path(), "run.lock").unwrap();
        let problem = json!({"receiptDigest":"a".repeat(64)});
        let seed = json!("b".repeat(40));
        let name = "TheoremOS.Algebra.FiniteSums.sum_forward_differences";
        for role in ["lead", "member"] {
            let worktree = directory.path().join(role);
            std::fs::create_dir(&worktree).unwrap();
            let can_request = role == "lead";
            access
                .project(&worktree, &problem, &seed, &lease, can_request)
                .unwrap();
            let args = |action: &str| {
                vec![
                    action.into(),
                    "--worktree".into(),
                    worktree.to_str().unwrap().into(),
                ]
            };
            let mut search = args("search");
            search.extend(["--query".into(), name.into()]);
            theoremos_library::run(&search).unwrap();
            let mut get = args("get");
            get.extend(["--name".into(), name.into()]);
            theoremos_library::run(&get).unwrap();
            let mut request = args("request");
            request.extend([
                "--name".into(),
                name.into(),
                "--reason".into(),
                "test".into(),
            ]);
            let result = theoremos_library::run(&request);
            if can_request {
                result.unwrap();
                assert!(worktree.join("LIBRARY_REQUEST.json").is_file());
            } else {
                assert!(
                    result
                        .unwrap_err()
                        .starts_with("math_library_request_lead_required")
                );
                assert!(!worktree.join("LIBRARY_REQUEST.json").exists());
            }
        }
    }
}
