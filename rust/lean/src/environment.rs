//! Frozen proof-tool settings and PATH resolution for a Linux solver.
use regex::{Captures, Regex};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::{
    collections::HashSet,
    fs, io,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

#[derive(Deserialize)]
struct Keys {
    required: Vec<String>,
    optional: Vec<String>,
}
static KEYS: LazyLock<Keys> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../src/math/runtimeEnvironmentKeys.json"
    ))
    .unwrap()
});
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i:api[_-]?key|token|secret|password|credential|private[_-]?key)").unwrap()
});
static VAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}|\$([A-Za-z_][A-Za-z0-9_]*)").unwrap()
});
static ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:export[\s\u{feff}]+)?([A-Za-z_][A-Za-z0-9_]*)[\s\u{feff}]*=(.*)$").unwrap()
});
const FILE: &str = "DEEPSCIENTIST_MATH_ENV_FILE";
const DEFAULT_PATH: &str = "/usr/bin:/bin";
const INVALID: &str = "Invalid mathematics environment projection";

pub type Env = Map<String, Value>;
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}
fn string<'a>(source: &'a Env, key: &str) -> Option<&'a str> {
    source.get(key).and_then(Value::as_str)
}
fn allowed(key: &str) -> bool {
    KEYS.required.iter().chain(&KEYS.optional).any(|k| k == key)
}

pub fn projected(source: &Env) -> Env {
    KEYS.required
        .iter()
        .map(|key| (key.clone(), Value::from(string(source, key).unwrap_or(""))))
        .chain(
            KEYS.optional
                .iter()
                .filter_map(|key| string(source, key).map(|s| (key.clone(), Value::from(s)))),
        )
        .collect()
}

fn read_file(file: &str, base: &Env) -> Result<Env, String> {
    let mut values = Env::new();
    if file.is_empty() {
        return Ok(values);
    }
    let frozen = file.ends_with(".json");
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound && !frozen => return Ok(values),
        Err(e) => return Err(format!("{}: {file}", e)),
    };
    let contents = String::from_utf8_lossy(&bytes);
    if frozen {
        let parsed: Env = serde_json::from_str(&contents).map_err(|_| INVALID)?;
        if !KEYS.required.iter().all(|k| parsed.contains_key(k))
            || parsed.iter().any(|(k, v)| !allowed(k) || !v.is_string())
            || string(&parsed, FILE) != Some(file)
        {
            return Err(INVALID.into());
        }
        return Ok(parsed);
    }
    for line in contents.lines() {
        let Some(m) = ASSIGN.captures(trim(line)) else {
            continue;
        };
        let key = &m[1];
        if !allowed(key) {
            continue;
        }
        let value = trim(&m[2]);
        let unquote = value
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(value);
        let value = VAR.replace_all(unquote, |m: &Captures| {
            let name = m.get(1).or_else(|| m.get(2)).unwrap().as_str();
            string(&values, name)
                .or_else(|| string(base, name))
                .unwrap_or(if name == "PATH" { DEFAULT_PATH } else { "" })
                .to_owned()
        });
        values.insert(key.into(), Value::from(value.as_ref()));
    }
    Ok(values)
}

fn normalized(value: &str) -> String {
    let mut path = PathBuf::new();
    for component in Path::new(value).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if path.file_name().is_some() => {
                path.pop();
            }
            Component::ParentDir if path.is_absolute() => (),
            c => path.push(c),
        }
    }
    let mut text = path.to_string_lossy().into_owned();
    if text.is_empty() {
        text.push('.')
    }
    if value.ends_with('/') && text != "/" {
        text.push('/')
    }
    text
}
fn bin(prefix: &str) -> String {
    normalized(&format!("{prefix}/bin"))
}

pub fn resolve(mut source: Env, file: &str, homes: &[String]) -> Result<Env, String> {
    let file_values = read_file(file, &source)?;
    let home = string(&source, "HOME").map(str::to_owned);
    let fixed_path = string(&file_values, "PATH")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut merged = if file.ends_with(".json") {
        for key in &KEYS.optional {
            if !file_values.contains_key(key) {
                source.remove(key);
            }
        }
        source.extend(file_values);
        source
    } else {
        let mut merged = file_values;
        merged.extend(source);
        merged
    };
    if let Some(path) = fixed_path {
        merged.insert("PATH".into(), Value::String(path));
    }
    let mut prefixes = Vec::new();
    if let Some(root) =
        string(&merged, "DEEPSCIENTIST_LEAN_EVAL_TOOLS_ROOT").filter(|s| !s.is_empty())
    {
        prefixes.push(bin(root));
        prefixes.push(root.into());
    }
    if let Some(elan) = string(&merged, "ELAN_HOME").filter(|s| !s.is_empty()) {
        prefixes.push(bin(elan));
    }
    let base: Vec<_> = string(&merged, "PATH")
        .unwrap_or(DEFAULT_PATH)
        .split(':')
        .collect();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let user: HashSet<_> = home
        .iter()
        .chain(homes)
        .filter(|s| !s.is_empty())
        .map(|s| normalized(&cwd.join(s).join(".local/bin").to_string_lossy()))
        .collect();
    let system = |s: &str| {
        matches!(
            normalized(s).as_str(),
            "/usr/bin" | "/usr/local/bin" | "/bin"
        )
    };
    let last = base.iter().rposition(|s| system(s));
    let mut displaced = Vec::new();
    for (i, entry) in base.into_iter().enumerate() {
        if last.is_some_and(|n| i < n)
            && Path::new(entry).is_absolute()
            && user.contains(&normalized(entry))
        {
            displaced.push(entry.to_owned());
        } else {
            prefixes.push(entry.to_owned());
        }
        if last == Some(i) {
            prefixes.append(&mut displaced);
        }
    }
    prefixes.push("/usr/sbin".into());
    if let Some(tools) = string(&merged, "DEEPSCIENTIST_MATH_TOOLS_ROOT").filter(|s| !s.is_empty())
    {
        prefixes.push(bin(tools));
    }
    let mut seen = HashSet::new();
    prefixes.retain(|s| !s.is_empty() && seen.insert(s.clone()));
    merged.insert("PATH".into(), Value::from(prefixes.join(":")));
    merged.retain(|key, _| !SECRET.is_match(key));
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_restricted_runner_keeps_its_path_and_drops_credentials() {
        let mut source = Env::new();
        source.insert("PATH".into(), "/tools".into());
        source.insert("API_TOKEN".into(), "fixture".into());
        let env = resolve(source, "", &[]).unwrap();
        assert_eq!(env["PATH"], "/tools:/usr/sbin");
        assert!(!env.contains_key("API_TOKEN"));
        assert!(projected(&env).contains_key(FILE));
    }
}
