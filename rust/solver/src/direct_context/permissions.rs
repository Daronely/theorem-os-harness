//! Read roots and home masking for the ordinary Codex worker.
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashSet},
    ffi::CStr,
    fs,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};
type Paths = BTreeSet<PathBuf>;
const CREDS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".password-store",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".config",
    ".claude",
    ".claude.json",
    ".codex/auth.json",
    ".codex/config.toml",
    ".gemini",
    ".grok",
    ".copilot",
    ".cloudflared",
    ".lark-cli",
    ".kaggle",
    ".netrc",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".local/state",
    ".local/share/opencode",
    ".local/share/keyrings",
    ".cache/huggingface/token",
    ".bash_history",
    ".zsh_history",
    ".python_history",
];
fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            out.pop();
        } else if part != Component::CurDir {
            out.push(part);
        }
    }
    out
}
fn sorted_entries(path: &Path) -> Vec<PathBuf> {
    let mut entries = fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect::<Vec<_>>();
    entries.sort();
    entries
}
fn spellings(path: &Path) -> Paths {
    let mut out = Paths::from([normalized(path)]);
    for base in path.ancestors() {
        if let Ok(real) = base.canonicalize() {
            out.insert(real.join(path.strip_prefix(base).unwrap()));
        }
    }
    out
}
fn visible_programs(paths: &mut Paths, path: &Path) -> PathBuf {
    let mut current = normalized(path);
    paths.insert(current.clone());
    for _ in 0..40 {
        let Ok(target) = current.read_link() else {
            break;
        };
        current = normalized(&current.parent().unwrap_or(Path::new("/")).join(target));
        paths.insert(current.clone());
    }
    let real = path.canonicalize().unwrap_or_else(|_| normalized(path));
    paths.insert(real.clone());
    if let Some(tree) = package(&real) {
        paths.insert(tree.into());
    }
    real
}
fn package(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| {
        p.file_name().is_some_and(|n| n == "node_modules") && p.parent() != Some(Path::new("/"))
    })
}
fn dirname(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}
fn program_directory(paths: &mut Paths, path: &Path, homes: &Paths) {
    let is_personal = |p: &Path| {
        homes.iter().any(|h| {
            h.file_name() == p.file_name()
                || spellings(h).contains(p)
                || spellings(&h.join(".local")).contains(p)
        }) || p.file_name().is_some_and(|n| n == ".local")
    };
    paths.insert(path.into());
    for bin in [path, dirname(path)] {
        let parent = dirname(bin);
        if bin.file_name().is_some_and(|n| n == "bin")
            && parent != Path::new("/")
            && !is_personal(parent)
        {
            paths.insert(parent.into());
            break;
        }
    }
}
fn metadata(directory: &Path) -> Option<[PathBuf; 2]> {
    let marker = directory.join(".git");
    if !marker.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let text = fs::read_to_string(&marker).ok()?;
    let gitdir = directory
        .join(
            text.lines()
                .find_map(|line| line.strip_prefix("gitdir: "))?
                .trim(),
        )
        .canonicalize()
        .ok()?;
    if gitdir.starts_with(directory) {
        return None;
    }
    let back = gitdir
        .join(fs::read_to_string(gitdir.join("gitdir")).ok()?.trim())
        .canonicalize()
        .ok()?;
    let common = gitdir
        .join(fs::read_to_string(gitdir.join("commondir")).ok()?.trim())
        .canonicalize()
        .ok()?;
    (back == marker.canonicalize().ok()?
        && gitdir.parent() == Some(common.join("worktrees").as_path()))
    .then_some([gitdir, common])
}
fn absolute(s: Option<&str>) -> Option<PathBuf> {
    s.map(Path::new).filter(|p| p.is_absolute()).map(normalized)
}
fn read_roots(
    env: &Value,
    workspace: &Path,
    exe: &Path,
    extra: &[PathBuf],
    homes: &Paths,
) -> Paths {
    let mut paths = Paths::new();
    for p in extra.iter().filter(|p| p.is_absolute()) {
        paths.insert(normalized(p));
        for entry in sorted_entries(p) {
            if entry.is_symlink()
                && let Ok(real) = entry.canonicalize()
                && !real.starts_with(p)
            {
                paths.insert(real);
            }
        }
    }
    for key in [
        "ELAN_HOME",
        "LAKE_HOME",
        "LEAN_SYSROOT",
        "DEEPSCIENTIST_LEAN_EVAL_ROOT",
        "DEEPSCIENTIST_LEAN_EVAL_TOOLS_ROOT",
        "DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS",
    ] {
        paths.extend(absolute(env[key].as_str()));
    }
    if env["ELAN_HOME"].as_str().unwrap_or("").is_empty() {
        paths.extend(homes.iter().map(|h| h.join(".elan")));
    }
    for key in [
        "DEEPSCIENTIST_LEAN_EVAL_TOOL_MANIFEST",
        "DEEPSCIENTIST_MATH_PANTOGRAPH_MANIFEST",
        "DEEPSCIENTIST_MATH_ENV_FILE",
    ] {
        paths.extend(absolute(env[key].as_str()).map(|p| dirname(&p).into()));
    }
    for key in [
        "PATH",
        "LEAN_PATH",
        "DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS",
        "DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS",
        "DEEPSCIENTIST_MATH_SANDBOX_READ_ROOTS",
    ] {
        for dir in env[key]
            .as_str()
            .unwrap_or("")
            .split(':')
            .filter_map(|s| absolute(Some(s)))
        {
            if key != "PATH" {
                paths.insert(dir);
                continue;
            }
            program_directory(&mut paths, &dir, homes);
            if dir
                .metadata()
                .is_ok_and(|m| m.uid() == unsafe { libc::getuid() })
            {
                for link in sorted_entries(&dir) {
                    if link.is_symlink()
                        && let Ok(real) = link.canonicalize()
                    {
                        visible_programs(&mut paths, &link);
                        if package(&real).is_none() {
                            program_directory(&mut paths, dirname(&real), homes);
                        }
                    }
                }
            }
        }
    }
    if let Some(p) = absolute(env["DEEPSCIENTIST_MATH_TOOLS_ROOT"].as_str()) {
        paths.insert(dirname(&p).into());
        paths.insert(p);
    }
    for key in [
        "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT",
        "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SANDBOX",
    ] {
        if let Ok(v) = serde_json::from_str::<Value>(env[key].as_str().unwrap_or("")) {
            for k in ["rootPath", "leaseSocket"] {
                paths.extend(absolute(v[k].as_str()));
            }
        }
    }
    if exe.is_absolute() {
        let real = visible_programs(&mut paths, exe);
        let mut header = [0; 256];
        if let Ok(mut file) = fs::File::open(real)
            && let Ok(n) = file.read(&mut header)
            && let Some(s) = String::from_utf8_lossy(&header[..n]).strip_prefix("#!")
            && let Some(p) = absolute(s.split_whitespace().next())
        {
            visible_programs(&mut paths, &p);
        }
    }
    if let Some(entries) = metadata(workspace) {
        paths.extend(entries);
    }
    paths
}
fn mask(starts: Paths, preserve: &Paths, homes: &Paths, home_layer: bool) -> Paths {
    let mut masked = Paths::new();
    let mut seen = HashSet::new();
    let mut stack: Vec<_> = starts
        .iter()
        .rev()
        .filter_map(|p| p.canonicalize().ok().map(|real| (real, false)))
        .collect();
    while let Some((real, linked)) = stack.pop() {
        if !seen.insert(real.clone())
            || real == Path::new("/")
            || preserve.iter().any(|p| real.starts_with(p))
        {
            continue;
        }
        if !home_layer && homes.iter().any(|p| p.starts_with(&real)) {
            continue;
        }
        if home_layer
            && linked
            && !homes.iter().any(|p| real.starts_with(p))
            && !real
                .metadata()
                .is_ok_and(|m| m.uid() == unsafe { libc::getuid() })
        {
            continue;
        }
        let partial = preserve.iter().any(|p| p.starts_with(&real));
        if !partial {
            masked.insert(real.clone());
        }
        for entry in sorted_entries(&real).into_iter().rev() {
            let symlink = entry.is_symlink();
            if (partial || symlink)
                && let Ok(p) = entry.canonicalize()
            {
                stack.push((p, linked || symlink));
            }
        }
    }
    masked
}
fn homes() -> Paths {
    let mut homes = Paths::new();
    homes.extend(absolute(std::env::var("HOME").ok().as_deref()));
    let mut buf = vec![0i8; 16384];
    let mut pwd = std::mem::MaybeUninit::uninit();
    let mut entry = std::ptr::null_mut();
    // getpwuid_r keeps the passwd strings in this buffer for the duration of this call.
    let result = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            pwd.as_mut_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
            &mut entry,
        )
    };
    if result == 0 && !entry.is_null() {
        let dir = unsafe { CStr::from_ptr((*entry).pw_dir) };
        homes.extend(absolute(dir.to_str().ok()));
    }
    homes.remove(Path::new("/"));
    homes
}
pub fn config(
    workspace: &Path,
    hidden: impl IntoIterator<Item = PathBuf>,
) -> Result<Value, String> {
    let candidates: Paths = [PathBuf::from("/run"), PathBuf::from("/tmp")]
        .into_iter()
        .chain(hidden)
        .filter(|p| !workspace.starts_with(p))
        .collect();
    let mut access = json!({"/":"read"});
    access[workspace.to_str().ok_or("math_path_invalid")?] = "write".into();
    for root in &candidates {
        if !candidates.iter().any(|p| p != root && root.starts_with(p)) {
            access[root.to_str().ok_or("math_path_invalid")?] = "none".into();
        }
    }
    Ok(
        json!({"default_permissions":"math-worker","permissions.math-worker.filesystem":access,
        "permissions.math-worker.network.enabled":true,"features.network_proxy":{"enabled":true,"domains":{},"dangerously_allow_all_unix_sockets":true}}),
    )
}
pub fn permissions(
    workspace: &Path,
    native_profile: &Path,
    env: &Value,
    executable: &Path,
    hidden_roots: &[PathBuf],
    readable_roots: &[PathBuf],
) -> Result<Value, String> {
    let homes = homes();
    let keep: Paths = [workspace.to_path_buf(), native_profile.join("tmp")]
        .iter()
        .flat_map(|p| spellings(p))
        .collect();
    let mut preserve = keep.clone();
    for p in read_roots(env, workspace, executable, readable_roots, &homes) {
        preserve.extend(spellings(&p));
    }
    let mut hidden = mask(homes.clone(), &preserve, &homes, true);
    let credentials = homes
        .iter()
        .flat_map(|h| CREDS.iter().map(|name| h.join(name)))
        .collect();
    hidden.extend(mask(credentials, &keep, &homes, false));
    hidden.extend(hidden_roots.iter().cloned());
    config(workspace, hidden)
}
