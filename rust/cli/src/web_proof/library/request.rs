//! Resolve a stopped solver's request against the previous frozen problem and pinned release.
use super::{Access, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path},
    time::Duration,
};
use theoremos_lean::{declarations, image::hash};
use theoremos_library::{
    author::{LibraryPack, OpenRelease, validate_pack},
    io, lean_task,
};

const INVALID: &str = "math_library_request_invalid";
const CHANGED: &str = "math_library_request_existing_module_changed";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    schema: String,
    catalog_digest: String,
    problem_receipt_digest: String,
    seed_commit: String,
    names: Vec<String>,
    reason: String,
}

#[derive(Debug)]
pub(in crate::web_proof) struct Resolved {
    pub request: Value,
    pub selection: Value,
    pub pack: Value,
}

fn hex(value: &str, length: impl std::ops::RangeBounds<usize>) -> bool {
    length.contains(&value.len())
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Request {
    fn read(value: &Value) -> Result<Self> {
        let mut request: Self = serde_json::from_value(value.clone()).map_err(|_| INVALID)?;
        let trim = |value: &str| {
            value
                .trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
                .to_owned()
        };
        request.reason = trim(&request.reason);
        for name in &mut request.names {
            *name = trim(name);
        }
        if request.schema != "theorem-os.library-request.v1"
            || !hex(&request.catalog_digest, 64..=64)
            || !hex(&request.problem_receipt_digest, 64..=64)
            || !hex(&request.seed_commit, 40..=64)
            || !(1..=8).contains(&request.names.len())
            || request
                .names
                .iter()
                .any(|name| !(1..=512).contains(&name.encode_utf16().count()))
            || !(1..=2000).contains(&request.reason.encode_utf16().count())
        {
            return Err(INVALID.into());
        }
        Ok(request)
    }
}

async fn git(worktree: &Path, args: &[&str], max_bytes: usize, error: &str) -> Result<Vec<u8>> {
    let env = HashMap::from([
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_NO_REPLACE_OBJECTS".into(), "1".into()),
    ]);
    let result = theoremos_solver::git::run(
        worktree.to_str().ok_or("math_path_invalid")?,
        &args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>(),
        &env,
        &[],
        max_bytes,
        Duration::from_secs(30),
    )
    .await;
    if result.error.is_some() || !result.status.is_some_and(|status| status.success()) {
        return Err(error.into());
    }
    Ok(result.stdout)
}

fn text<'a>(value: &'a Value, error: &str) -> Result<&'a str> {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| error.into())
}

fn relative(value: &str) -> bool {
    !value.is_empty()
        && value.split('/').all(|part| {
            !part.contains(['\0', '\\'])
                && matches!(
                    Path::new(part).components().next(),
                    Some(Component::Normal(_))
                )
        })
}

async fn retained_source(worktree: &Path, base: &str, file: &str) -> Result<String> {
    if !relative(file) {
        return Err(CHANGED.into());
    }
    let entry = git(
        worktree,
        &["--literal-pathspecs", "ls-tree", "-z", base, "--", file],
        8192,
        CHANGED,
    )
    .await?;
    if !entry.starts_with(b"100644 blob ") && !entry.starts_with(b"100755 blob ") {
        return Err(CHANGED.into());
    }
    let source = git(
        worktree,
        &["show", &format!("{base}:{file}")],
        4 * 1024 * 1024,
        CHANGED,
    )
    .await?;
    String::from_utf8(source).map_err(|_| CHANGED.into())
}

pub(in crate::web_proof) async fn resolve(
    problem: &Value,
    request: &Value,
    access: &Access,
    worktree: &Path,
) -> Result<Resolved> {
    if problem["leanTaskEnvironment"] != "mathlib"
        || problem["libraryBinding"].get("hostConfiguration").is_some()
    {
        return Err("library_knowledge_catalog_unauthorized".into());
    }
    let request = Request::read(request)?;
    if request.catalog_digest != access.digest
        || problem["receiptDigest"] != request.problem_receipt_digest
    {
        return Err("math_library_request_identity_changed".into());
    }
    let catalog = OpenRelease::open(&access.file, &access.digest)?;
    let environment_digest = &catalog.manifest().environment_digest;
    if Some(environment_digest.as_str()) != lean_task::environment_digest("mathlib") {
        return Err("web_library_release_changed".into());
    }
    let base = text(&problem["baseCommit"], INVALID)?;
    if !hex(base, 40..=64) {
        return Err(INVALID.into());
    }
    let worktree = io::resolve(worktree)?;
    for (ancestor, descendant) in [
        (base, request.seed_commit.as_str()),
        (request.seed_commit.as_str(), "HEAD"),
    ] {
        git(
            &worktree,
            &["merge-base", "--is-ancestor", ancestor, descendant],
            1024 * 1024,
            "math_git_failed:merge-base",
        )
        .await?;
    }
    let modules = &catalog.manifest().modules;
    let requested = request
        .names
        .iter()
        .map(|name| {
            let plain = name.strip_prefix("_root_.").unwrap_or(name);
            modules
                .iter()
                .find(|module| module.declarations.iter().any(|decl| decl == plain))
                .ok_or_else(|| format!("math_library_catalog_declaration_missing: {plain}"))
        })
        .collect::<Result<Vec<_>>>()?;
    let installed = problem["frozenFiles"].as_object();
    if requested.iter().all(|module| {
        installed
            .and_then(|files| files.get(&module.file))
            .and_then(Value::as_str)
            == Some(module.sha256.as_str())
    }) {
        return Err("math_library_request_already_installed".into());
    }
    let mut required_files: Vec<_> = requested
        .iter()
        .map(|module| module.file.as_str())
        .collect();
    let mut retained_sources = HashMap::new();
    let mut retained_modules = Vec::new();
    let catalog_sources: HashMap<_, _> = modules
        .iter()
        .map(|module| (module.file.as_str(), module.sha256.as_str()))
        .collect();
    let project = text(&problem["projectRelative"], INVALID)?;
    if !relative(project) {
        return Err(INVALID.into());
    }
    for (file, digest) in installed.into_iter().flatten() {
        if let Some(&selected_digest) = catalog_sources.get(file.as_str()) {
            if digest.as_str() != Some(selected_digest) {
                return Err(CHANGED.into());
            }
            required_files.push(file);
        } else {
            let path = format!("{project}/{file}");
            let source = retained_source(&worktree, base, &path).await?;
            if digest.as_str() != Some(&hash(&source)) {
                return Err(CHANGED.into());
            }
            retained_modules.push(json!({"file":file,"source":source,"origin":{
                "kind":"upstream","repository":text(&problem["workspace"], INVALID)?,"commit":base,"file":path,
            }}));
            retained_sources.insert(file, source);
        }
    }
    let original = text(&problem["contract"]["formalStatement"], INVALID)?;
    let selection = catalog.select(json!({
        "source":original,"task":"","environmentDigest":environment_digest,"automatic":false,
        "retainedSources":retained_sources,"requiredFiles":required_files,
    }))?;
    let mut pack = catalog
        .materialize(&selection)?
        .ok_or("math_library_request_empty_selection")?;
    pack["modules"]
        .as_array_mut()
        .ok_or(INVALID)?
        .extend(retained_modules);
    let checked: LibraryPack =
        serde_json::from_value(pack.clone()).map_err(|_| "math_library_pack_invalid")?;
    validate_pack(&checked)?;
    let names: HashSet<_> = declarations::qualified_names(
        original,
        &declarations::scan(original, declarations::Mode::Named),
    )
    .into_iter()
    .collect();
    for module in checked.modules {
        if declarations::qualified_names(
            &module.source,
            &declarations::scan(&module.source, declarations::Mode::Named),
        )
        .iter()
        .any(|name| names.contains(name))
        {
            return Err(format!(
                "math_library_catalog_declaration_conflict: {}",
                module.file
            ));
        }
    }
    Ok(Resolved {
        request: json!(request),
        selection,
        pack,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};
    use theoremos_library::author::write_release;

    fn git_fixture(worktree: &Path, args: &[&str]) -> String {
        let result = Command::new("/usr/bin/git")
            .current_dir(worktree)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap().trim().into()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn request_resolves_only_the_pinned_closure_and_keeps_frozen_shared_sources() {
        let directory = tempfile::tempdir().unwrap();
        let worktree = directory.path().join("worktree");
        fs::create_dir_all(worktree.join("project/Submission/Library")).unwrap();
        git_fixture(&worktree, &["init", "-q"]);
        let origin_file = "project/Submission/Library/Retained.lean";
        let original_source = "theorem sharedWitness : True := trivial\n";
        fs::write(worktree.join(origin_file), original_source).unwrap();
        git_fixture(&worktree, &["add", "--", origin_file]);
        git_fixture(&worktree, &["commit", "-qm", "Frozen seed"]);
        let base = git_fixture(&worktree, &["rev-parse", "HEAD"]);
        fs::write(worktree.join(origin_file), "-- edited worker draft\n").unwrap();
        // A commit from the same task's history that is absent from the requester's HEAD.
        let sibling = git_fixture(
            &worktree,
            &[
                "commit-tree",
                "HEAD^{tree}",
                "-p",
                &base,
                "-m",
                "Separate draft",
            ],
        );

        let base_module = "Submission/Library/Base.lean";
        let target_module = "Submission/Library/Target.lean";
        let retained_module = "Submission/Library/Retained.lean";
        let module = |file: &str, source: &str| {
            json!({"file":file,"source":source,"origin":{
                "kind":"upstream","commit":base,"repository":"fixture","file":file,
            }})
        };
        let release_dir = directory.path().join("release");
        let release = write_release(release_dir.to_str().unwrap(), json!({
            "id":"fixture/mathlib","revision":"v1","environment":"mathlib","packs":[{
                "schema":"theorem-os.library-pack.v1","modules":[
                    module(base_module, "theorem libraryBase : True := trivial\n"),
                    module(target_module, "import Submission.Library.Base\n theorem libraryTarget : True := libraryBase\n"),
                    module("Submission/Library/Other.lean", "theorem unrelated : True := trivial\n"),
                ],
            }],
        })).unwrap();
        let digest = release["digest"].as_str().unwrap();
        let access = Access::new(&release_dir.join("catalog.json"), digest.into()).unwrap();
        let problem = json!({
            "leanTaskEnvironment":"mathlib","receiptDigest":"a".repeat(64),"workspace":worktree,
            "baseCommit":base,"projectRelative":"project","frozenFiles":{retained_module:hash(original_source)},
            "contract":{"formalStatement":"import Submission.Library.Retained\n theorem solve : True := by sorry\n"},
        });
        let request = json!({
            "schema":"theorem-os.library-request.v1","catalogDigest":digest,
            "problemReceiptDigest":problem["receiptDigest"],"seedCommit":base,
            "names":["libraryTarget"],"reason":"  Supporting lemma  ",
        });
        let resolved = resolve(&problem, &request, &access, &worktree)
            .await
            .unwrap();
        assert_eq!(resolved.request["reason"], "Supporting lemma");
        assert_eq!(resolved.selection["roots"], json!([target_module]));
        let modules = resolved.pack["modules"].as_array().unwrap();
        assert_eq!(
            modules
                .iter()
                .map(|m| m["file"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [base_module, target_module, retained_module]
        );
        assert_eq!(modules[2]["source"], original_source);
        assert_eq!(modules[2]["origin"]["commit"], base);

        let mut changed = request.clone();
        changed["problemReceiptDigest"] = "b".repeat(64).into();
        assert_eq!(
            resolve(&problem, &changed, &access, &worktree)
                .await
                .unwrap_err(),
            "math_library_request_identity_changed"
        );
        changed = request.clone();
        changed["seedCommit"] = sibling.into();
        assert_eq!(
            resolve(&problem, &changed, &access, &worktree)
                .await
                .unwrap_err(),
            "math_git_failed:merge-base"
        );
        let mut changed_problem = problem;
        changed_problem["frozenFiles"][retained_module] = "1".repeat(64).into();
        assert_eq!(
            resolve(&changed_problem, &request, &access, &worktree)
                .await
                .unwrap_err(),
            CHANGED
        );
    }
}
