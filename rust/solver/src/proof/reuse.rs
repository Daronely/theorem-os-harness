//! Reuse deterministic rejections created by this solve process.
use super::{Git, Result, checkpoint, hash, kernel, packages, targets, verify};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io, os::unix::fs::MetadataExt, path::Path, time::Duration};

#[derive(Default)]
pub struct CheckCache {
    rejection: Option<(String, String)>,
}

impl CheckCache {
    pub async fn check(
        &mut self,
        problem: &Value,
        worktree: &Path,
        env: &Value,
        timeout: Duration,
        previous: &Value,
    ) -> Result<Value> {
        targets(problem)?;
        let git = Git { root: worktree };
        let commit = checkpoint(&git, problem).await?;
        verify(
            &git,
            problem,
            &commit,
            env,
            timeout,
            kernel::Pass::Check,
            Some((self, previous)),
        )
        .await
    }

    pub(super) fn reuse(&self, digest: &str, previous: &Value, commit: &str) -> Option<Value> {
        let (input, receipt) = self.rejection.as_ref()?;
        if digest != input || previous["passed"] != false || fingerprint(previous) != *receipt {
            return None;
        }
        let mut report = previous.clone();
        // The outer commit records the new checkpoint. The receipt records what Lean ran.
        report["commit"] = commit.into();
        Some(report)
    }

    pub(super) fn remember(&mut self, input: Option<String>, report: &Value) {
        self.rejection = input.map(|input| (input, fingerprint(report)));
    }
}

fn fingerprint(report: &Value) -> String {
    hash(json!([report["sourceDigest"], report["verification"]]).to_string())
}

fn configured(env: &Value, key: &str) -> bool {
    env[key]
        .as_str()
        .is_some_and(|value| !value.trim().is_empty())
}

fn absent(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

pub(super) fn environment(
    git: &Git<'_>,
    problem: &Value,
    toolchain: &str,
    env: &Value,
    image: Option<&packages::Compiled>,
) -> Option<String> {
    let project = problem["projectRelative"].as_str()?;
    let workspace = Path::new(problem["workspace"].as_str()?);
    let sealed = image.is_some_and(|image| !image.installed);
    if configured(env, "LEAN_PATH")
        || configured(env, "LEAN_SYSROOT")
        || (!sealed
            && (configured(env, "DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS")
                || !absent(&git.root.join(project).join(".lake/packages"))
                || !absent(&workspace.join(project).join(".lake/packages"))))
    {
        return None;
    }
    let compiler = kernel::compiler(toolchain, env).ok().and_then(|root| {
        let metadata = fs::metadata(root.join("bin/lean")).ok()?;
        Some(json!([
            root,
            metadata.dev(),
            metadata.ino(),
            metadata.ctime(),
            metadata.ctime_nsec()
        ]))
    });
    Some(hash(
        json!([toolchain, env, compiler, image.map(|image| &image.identity)]).to_string(),
    ))
}

pub(super) async fn input(
    git: &Git<'_>,
    problem: &Value,
    commit: &str,
    source: &str,
    environment: &str,
) -> Option<String> {
    let tree = git
        .bytes(&["ls-tree", "-r", "-z", "--full-tree", commit])
        .await
        .ok()?;
    let mut digest = Sha256::new();
    digest.update(
        json!([
            problem["receiptDigest"],
            problem["kind"],
            problem["projectRelative"],
            problem["targets"],
            problem["contract"]["statementHash"],
            problem["contract"]["leanStatementHash"],
            source,
            environment
        ])
        .to_string(),
    );
    for entry in tree.split_inclusive(|byte| *byte == 0) {
        // Lake configuration and all other tracked inputs remain part of the identity.
        if entry
            .iter()
            .position(|byte| *byte == b'\t')
            .is_some_and(|i| &entry[i + 1..] != b"RESEARCH.md\0")
        {
            digest.update(entry);
        }
    }
    Some(format!("{:x}", digest.finalize()))
}
