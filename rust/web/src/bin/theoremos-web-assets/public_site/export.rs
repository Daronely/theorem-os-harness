use regex::Regex;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Deserialize)]
struct Catalog {
    records: Vec<Record>,
}

#[derive(Deserialize)]
struct Record {
    sources: Vec<Source>,
}

#[derive(Deserialize)]
struct Source {
    path: String,
}

pub fn run(repo: &Path, target: &Path) -> io::Result<()> {
    let repo = repo.canonicalize()?;
    let target = target.canonicalize()?;
    if repo.starts_with(&target) || git(&target, &["rev-parse", "--show-prefix"])? != "\n" {
        return Err(invalid(format!(
            "Refusing to export: {} must be a separate checkout root",
            target.display()
        )));
    }
    let origin = git(&target, &["remote", "get-url", "origin"])?;
    if !Regex::new(r"github\.com[/:]HuggingMath/TheoremOS(?:\.git)?$")
        .unwrap()
        .is_match(origin.trim())
    {
        return Err(invalid(format!(
            "Refusing to export: {} has origin {}",
            target.display(),
            origin.trim()
        )));
    }
    require_clean(&target)?;

    let site = repo.join("out/site");
    if !site.join("index.html").is_file() || !site.join("en/index.html").is_file() {
        return Err(invalid("Build the public site before exporting it"));
    }
    let staging = tempfile::tempdir()?;
    copy_tree(&site, staging.path())?;
    copy_tree(&repo.join("docs/site-repo"), staging.path())?;

    let tracked = git(&repo, &["ls-files", "-z", "--", "accepted", "submitted"])?;
    let mut archive: BTreeSet<_> = tracked.split_terminator('\0').collect();
    archive.insert("submitted/official-results.json");
    for file in archive {
        copy_source(&repo, staging.path(), file)?;
    }

    let catalog: Catalog = serde_json::from_slice(&fs::read(site.join("data/catalog.json"))?)?;
    let snapshots: BTreeSet<_> = catalog
        .records
        .into_iter()
        .flat_map(|record| record.sources.into_iter().map(|source| source.path))
        .filter(|file| file.starts_with("in-progress/"))
        .collect();
    for file in &snapshots {
        if !file.ends_with(".lean") {
            return Err(invalid(format!(
                "Refusing to publish a non-Lean snapshot file: {file}"
            )));
        }
        copy_source(&repo, staging.path(), file)?;
    }

    let published = scan(staging.path())?;
    require_clean(&target)?;
    for entry in fs::read_dir(&target)? {
        let entry = entry?;
        if entry.file_name() != ".git" {
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else {
                fs::remove_file(entry.path())?;
            }
        }
    }
    copy_tree(staging.path(), &target)?;
    println!(
        "Exported {published} files to {} ({} snapshot sources). Leak scan passed.",
        target.display(),
        snapshots.len()
    );
    let status = git(&target, &["status", "--short"])?;
    println!(
        "{}",
        if status.is_empty() {
            "No changes."
        } else {
            status.trim_end()
        }
    );
    Ok(())
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn git(directory: &Path, arguments: &[&str]) -> io::Result<String> {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(directory)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "git {} in {}: {}",
            arguments.join(" "),
            directory.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    String::from_utf8(output.stdout).map_err(|error| invalid(error.to_string()))
}

fn require_clean(target: &Path) -> io::Result<()> {
    if !git(
        target,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?
    .is_empty()
    {
        return Err(invalid(format!(
            "Refusing to export: {} has uncommitted changes",
            target.display()
        )));
    }
    Ok(())
}

fn copy_tree(source: &Path, destination: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(source)?.is_dir() {
        return Err(invalid(format!(
            "Expected an export directory: {}",
            source.display()
        )));
    }
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let name = entry.file_name();
        let target = destination.join(&name);
        if name == ".git" || (!file_type.is_dir() && !file_type.is_file()) {
            return Err(invalid(format!("Cannot export {}", entry.path().display())));
        }
        if file_type.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn copy_source(repo: &Path, staged: &Path, file: &str) -> io::Result<()> {
    let mut source = repo.to_path_buf();
    for name in file.split('/') {
        if matches!(name, "" | "." | ".." | ".git") || name.contains('\\') {
            return Err(invalid(format!("Unsafe public source path: {file}")));
        }
        source.push(name);
        if fs::symlink_metadata(&source)?.is_symlink() {
            return Err(invalid(format!("Cannot export a symbolic link: {file}")));
        }
    }
    if !fs::metadata(&source)?.is_file() {
        return Err(invalid(format!("Cannot export a non-file source: {file}")));
    }
    let destination = staged.join(file);
    fs::create_dir_all(destination.parent().unwrap())?;
    fs::copy(source, destination)?;
    Ok(())
}

fn scan(staged: &Path) -> io::Result<usize> {
    fn list(directory: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                list(&entry.path(), files)?;
            } else {
                files.push(entry.path());
            }
        }
        Ok(())
    }

    let forbidden = Regex::new(
        r"(^|/)(src|apps|scripts)/|\.(ts|tsx|gz|env)$|(^|/)(state\.json|task\.md|\.env.*)$",
    )
    .unwrap();
    let text_file = Regex::new(r"\.(html|js|css|json|md|lean|yml|txt|svg)$").unwrap();
    let patterns = [
        ("local path", r"/(home|data)/lzh(?-u:\b)"),
        ("private repository", r"LikC1606/theorem-os(?-u:\b)"),
        ("API key", r"(?-u:\b)sk-[A-Za-z0-9_-]{20,}"),
        (
            "internal address",
            r"(?-u:\b)(47\.114\.62\.223|127\.0\.0\.1:18181)(?-u:\b)",
        ),
    ]
    .map(|(label, pattern)| (label, Regex::new(pattern).unwrap()));
    let mut files = Vec::new();
    list(staged, &mut files)?;
    files.sort();
    let mut findings = Vec::new();
    for file in &files {
        let relative = file.strip_prefix(staged).unwrap();
        let name = relative
            .to_str()
            .ok_or_else(|| invalid(format!("Invalid export path: {}", relative.display())))?;
        if forbidden.is_match(name) {
            findings.push(name.to_owned());
        }
        if text_file.is_match(name) {
            let bytes = fs::read(file)?;
            let text = String::from_utf8_lossy(&bytes);
            for (label, pattern) in &patterns {
                if pattern.find_iter(&text).any(|matched| {
                    *label != "private repository" || !text[matched.end()..].starts_with("-site")
                }) {
                    findings.push(format!("{name}: {label}"));
                }
            }
        }
    }
    if !findings.is_empty() {
        return Err(invalid(format!(
            "Export stopped; the destination checkout was left unchanged.\n{}",
            findings.join("\n")
        )));
    }
    Ok(files.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNAPSHOT: &str = "in-progress/example/Proof.lean";
    const TRACKED_PROOF: &str = "accepted/数学\nproof.lean";

    fn write(root: &Path, file: &str, contents: &str) {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn init(path: &Path, tracked: &str) {
        git(path, &["init", "--quiet", "--template="]).unwrap();
        git(path, &["add", "--", tracked]).unwrap();
        git(
            path,
            &[
                "-c",
                "user.name=Site Export Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "--quiet",
                "-m",
                "test fixture",
            ],
        )
        .unwrap();
    }

    fn fixture() -> (tempfile::TempDir, tempfile::TempDir) {
        let repo = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        write(repo.path(), "out/site/index.html", "Home");
        write(repo.path(), "out/site/en/index.html", "Home in English");
        write(repo.path(), "out/site/README.md", "Build output");
        write(
            repo.path(),
            "docs/site-repo/README.md",
            "LikC1606/theorem-os-site",
        );
        write(
            repo.path(),
            "out/site/data/catalog.json",
            &serde_json::json!({ "records": [{ "sources": [
                { "path": SNAPSHOT }, { "path": SNAPSHOT }, { "path": TRACKED_PROOF }
            ] }] })
            .to_string(),
        );
        write(repo.path(), TRACKED_PROOF, "example : True := trivial");
        write(repo.path(), SNAPSHOT, "example : True := trivial");
        write(
            repo.path(),
            "in-progress/example/Draft.lean",
            "unlisted draft",
        );
        write(repo.path(), "submitted/official-results.json", "{}");
        init(repo.path(), "accepted");
        write(repo.path(), "accepted/untracked.lean", "unpublished work");

        write(target.path(), "old.txt", "previous export");
        init(target.path(), "old.txt");
        git(
            target.path(),
            &[
                "remote",
                "add",
                "origin",
                "git@github.com:HuggingMath/TheoremOS.git",
            ],
        )
        .unwrap();
        (repo, target)
    }

    #[test]
    fn exports_only_listed_sources_and_preserves_checkout_metadata() {
        let (repo, target) = fixture();
        let commit = git(target.path(), &["rev-parse", "HEAD"]).unwrap();
        run(repo.path(), target.path()).unwrap();
        assert_eq!(git(target.path(), &["rev-parse", "HEAD"]).unwrap(), commit);
        for expected in [
            "index.html",
            "en/index.html",
            TRACKED_PROOF,
            SNAPSHOT,
            "submitted/official-results.json",
        ] {
            assert!(target.path().join(expected).is_file(), "missing {expected}");
        }
        for excluded in [
            "old.txt",
            "in-progress/example/Draft.lean",
            "accepted/untracked.lean",
        ] {
            assert!(!target.path().join(excluded).exists(), "copied {excluded}");
        }
        assert_eq!(
            fs::read_to_string(target.path().join("README.md")).unwrap(),
            "LikC1606/theorem-os-site"
        );
    }

    #[test]
    fn refuses_dirty_checkout_and_leaks_before_replacing_anything() {
        let (repo, target) = fixture();
        write(target.path(), "old.txt", "pending change");
        assert!(
            run(repo.path(), target.path())
                .unwrap_err()
                .to_string()
                .contains("uncommitted changes")
        );
        assert_eq!(
            fs::read_to_string(target.path().join("old.txt")).unwrap(),
            "pending change"
        );
        write(target.path(), "old.txt", "previous export");
        write(repo.path(), "out/site/scripts/not-public.js", "");
        write(
            repo.path(),
            "out/site/leak.txt",
            "LikC1606/theorem-os-site LikC1606/theorem-os",
        );
        let message = run(repo.path(), target.path()).unwrap_err().to_string();
        assert!(message.contains("scripts/not-public.js"));
        assert!(message.contains("leak.txt: private repository"));
        assert_eq!(
            fs::read_to_string(target.path().join("old.txt")).unwrap(),
            "previous export"
        );
        assert!(!target.path().join("index.html").exists());
        assert!(
            git(target.path(), &["status", "--porcelain"])
                .unwrap()
                .is_empty()
        );
    }
}
