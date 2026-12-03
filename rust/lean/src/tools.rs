//! Select the compiler and bind verifier reuse to both shim and compiler bytes.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

fn setting<'a>(key: &str, source: &'a Value, host: &'a Value) -> &'a str {
    source[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| host[key].as_str())
        .unwrap_or("")
}
fn entries(path: &str) -> impl Iterator<Item = &Path> {
    path.split(':').filter(|s| !s.is_empty()).map(Path::new)
}
fn linked(path: &str) -> Option<PathBuf> {
    entries(path).find_map(|dir| {
        let lake = dir.join("lake");
        if !lake.is_symlink() {
            return None;
        }
        let lake = fs::canonicalize(lake).ok()?;
        let bin = lake.parent()?;
        if lake.file_name()? != "lake" || bin.file_name()? != "bin" {
            return None;
        }
        let root = bin.parent()?;
        (bin.join("elan").is_file()
            || (bin.join("lean").is_file() && root.join("lib/lean").is_dir()))
        .then(|| root.to_owned())
    })
}

pub fn trusted_home(source: &Value, host: &Value, home: &Path) -> Option<PathBuf> {
    let path = setting("PATH", source, host);
    let requested = setting("ELAN_HOME", source, host);
    let mut candidates = Vec::new();
    if !requested.is_empty() {
        candidates.push(Path::new(requested));
    }
    candidates.extend(entries(setting(
        "DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS",
        source,
        host,
    )));
    if candidates.is_empty() {
        if let Some(link) = linked(path) {
            return Some(link);
        }
        candidates.extend(
            entries(path)
                .filter(|p| p.file_name().is_some_and(|s| s == "bin"))
                .filter_map(Path::parent),
        );
    }
    for candidate in candidates {
        let Ok(root) = fs::canonicalize(candidate) else {
            continue;
        };
        let bin = root.join("bin");
        if root.is_dir()
            && (bin.join("elan").exists()
                || ((bin.join("lean").exists() || bin.join("lake").exists())
                    && root.join("lib/lean").exists()))
        {
            return Some(root);
        }
    }
    if entries(path).any(|p| p.join("lean").exists() || p.join("lake").exists()) {
        return linked(path);
    }
    if let Some(link) = linked(host["PATH"].as_str().unwrap_or("")) {
        return Some(link);
    }
    let root = fs::canonicalize(home.join(".elan")).ok()?;
    (root.is_dir() && (root.join("bin/lean").exists() || root.join("bin/lake").exists()))
        .then_some(root)
}

pub async fn selected_bin(project: &Path, env: &Value, home: &Path) -> Option<PathBuf> {
    if home.as_os_str().is_empty() {
        return None;
    }
    let bin = home.join("bin");
    let elan = bin.join("elan");
    if !elan.exists() {
        return (bin.join("lake").is_file()
            && bin.join("lean").is_file()
            && home.join("lib/lean").is_dir())
        .then_some(bin);
    }
    let mut env = env.clone();
    env["ELAN_HOME"] = json!(home);
    let output = super::probe(
        project,
        &elan,
        &["which", "lean"],
        &env,
        Some(2000),
        1024 * 1024,
    )
    .await;
    if !output.success {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lean = Path::new(stdout.trim_matches(super::space));
    if !lean.is_absolute() || lean.file_name()? != "lean" {
        return None;
    }
    let real = fs::canonicalize(lean).ok()?;
    let bin = real.parent()?;
    bin.join("lake").is_file().then(|| bin.to_owned())
}

fn fingerprint(file: &Path) -> Option<Value> {
    let real = fs::canonicalize(file).ok()?;
    let mut fd = fs::File::open(&real).ok()?;
    let stat = fd.metadata().ok()?;
    if !stat.is_file() || stat.permissions().mode() & 0o111 == 0 {
        return None;
    }
    let mut hash = Sha256::new();
    io::copy(&mut fd, &mut hash).ok()?;
    Some(json!([real, format!("{:x}", hash.finalize())]))
}

pub async fn identity(project: &Path, source: &Value, host: &Value, home: &Path) -> Option<String> {
    let path = source["PATH"]
        .as_str()
        .or_else(|| host["PATH"].as_str())
        .unwrap_or("");
    if path.split(':').any(|p| !Path::new(p).is_absolute()) {
        return None;
    }
    let mut commands = Vec::new();
    for command in ["lean", "lake"] {
        let tool = entries(path).map(|p| p.join(command)).find(|p| p.is_file());
        let data = match tool {
            Some(p) => fingerprint(&p)?,
            None => Value::Null,
        };
        commands.push(json!([command, data]));
    }
    let mut selected = Vec::new();
    if let Some(home) = trusted_home(source, host, home) {
        let mut env = host.clone();
        env.as_object_mut()?.extend(source.as_object()?.clone());
        let bin = selected_bin(project, &env, &home).await?;
        for cmd in ["lean", "lake"] {
            selected.push(fingerprint(&bin.join(cmd))?);
        }
    } else if commands.iter().any(|c| c[1].is_null()) {
        return None;
    }
    let payload = json!({"commands":commands,"selected":selected});
    Some(format!("{:x}", Sha256::digest(payload.to_string())))
}
