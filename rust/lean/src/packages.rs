//! Resolve an unsealed Lake package tree against the requested Git revisions.
use crate::configuration::canonical;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

// Packed refs and linked branch worktrees may keep the ref outside this gitdir.
// Let Git resolve those refs and verify the commit actually exists in this checkout.
fn git_commit(package: &Path) -> Option<String> {
    let result = Command::new("/usr/bin/git")
        .current_dir(package)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args([
            "--no-replace-objects",
            "rev-parse",
            "--show-toplevel",
            "--verify",
            "HEAD^{commit}",
        ])
        .output()
        .ok()?;
    if !result.status.success() {
        return None;
    }
    let output = std::str::from_utf8(&result.stdout).ok()?.trim_end();
    let (root, commit) = output.rsplit_once('\n')?;
    (Path::new(root) == package).then(|| commit.to_owned())
}

fn revision(package: &Path) -> Option<String> {
    let mut git = package.join(".git");
    if git.is_file() {
        let raw = fs::read_to_string(&git).ok()?;
        let dir = raw.lines().find_map(|line| {
            let (name, dir) = line.split_once(':')?;
            name.eq_ignore_ascii_case("gitdir").then(|| dir.trim())
        })?;
        git = package.join(dir);
    }
    let head = fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref:") {
        Some(name) => Some(
            fs::read_to_string(git.join(name.trim()))
                .ok()?
                .trim()
                .to_owned(),
        ),
        None => Some(head.to_owned()),
    }
}
fn matches(cache: &Path, package: &Value) -> bool {
    let Some(name) = package["name"].as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    let git = package
        .get("git")
        .filter(|g| g.is_object())
        .unwrap_or(package);
    let Some(pin) = ["rev", "commit", "revision"]
        .iter()
        .find_map(|k| git[k].as_str())
    else {
        return false;
    };
    if !(7..=64).contains(&pin.len()) || !pin.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')) {
        return false;
    }
    let plain = name
        .strip_prefix('«')
        .and_then(|s| s.strip_suffix('»'))
        .unwrap_or(name);
    if matches!(plain, "" | "." | "..") || plain.contains(['/', '\\', '\0']) {
        return false;
    }
    let Some(dir) = [name, plain]
        .iter()
        .map(|n| cache.join(n))
        .find(|p| p.exists())
    else {
        return false;
    };
    if canonical(&dir).is_err() {
        return false;
    }
    match revision(&dir) {
        Some(head) => head.to_ascii_lowercase().starts_with(pin),
        None if dir.join(".git").exists() && matches!(pin.len(), 40 | 64) => {
            git_commit(&dir).is_some_and(|head| head.eq_ignore_ascii_case(pin))
        }
        None => false,
    }
}
pub fn verified_cache(source: &Path, target: &Path, trusted: &str) -> Option<PathBuf> {
    let manifest: Value =
        serde_json::from_slice(&fs::read(target.join("lake-manifest.json")).ok()?).ok()?;
    let packages = manifest["packages"].as_array().filter(|p| !p.is_empty())?;
    let source = source.canonicalize().ok()?;
    let mut roots = vec![source.clone()];
    for candidate in trusted.split(':').map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(root) = fs::canonicalize(candidate)
            && root.is_dir()
            && !roots.contains(&root)
        {
            roots.push(root);
        }
    }
    std::iter::once(source.join(".lake/packages"))
        .chain(roots.iter().skip(1).cloned())
        .filter_map(|p| p.canonicalize().ok())
        .find(|p| {
            p.is_dir()
                && roots.iter().any(|r| p.starts_with(r))
                && packages.iter().all(|entry| matches(p, entry))
        })
}
