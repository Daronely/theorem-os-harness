//! Reader for the existing lexical DECLARATIONS.jsonl interchange format.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};

const OPTS: &str = "math_declaration_search_options_invalid";
const INDEX: &str = "math_declaration_index_invalid";
fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}
fn trim(s: &str) -> &str {
    s.trim_matches(js_space)
}
const HELP: &str = "Usage: theorem-os declarations search --index FILE [--query KEYWORDS ...] [--file PROJECT_RELATIVE_PATH]
       theorem-os declarations get --index FILE --name QUALIFIED_NAME [--file PROJECT_RELATIVE_PATH]
       [--limit 1..32] [--max-bytes 1024..16000]
Search returns ranked lexical matches, with bounded type previews. Get returns exact names.
These results do not establish proof acceptance.";

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Theorem,
    Definition,
    Instance,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    name: String,
    kind: Kind,
    file: String,
    #[serde(deserialize_with = "json_integer")]
    line: u64,
    sorry: bool,
    #[serde(rename = "type")]
    ty: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    truncated: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Omissions {
    #[serde(deserialize_with = "json_integer")]
    declarations: u64,
    unreadable_files: Vec<String>,
}
fn json_integer<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let n = f64::deserialize(d)?;
    if n.fract() != 0.0 || !(0.0..(u64::MAX as f64)).contains(&n) {
        return Err(serde::de::Error::custom("expected a nonnegative integer"));
    }
    Ok(n as u64)
}

fn normalized(file: &str) -> Result<PathBuf, String> {
    let joined = std::env::current_dir()
        .map_err(|e| e.to_string())?
        .join(file);
    let mut out = PathBuf::new();
    for part in joined.components() {
        if part == Component::ParentDir {
            out.pop();
        } else {
            out.push(part);
        }
    }
    if fs::canonicalize(&out).map_err(|e| e.to_string())? != out {
        return Err("math_path_invalid".into());
    }
    Ok(out)
}

fn identity(m: &fs::Metadata) -> (u64, u64, u64, u32, i64, i64, i64, i64) {
    (
        m.dev(),
        m.ino(),
        m.len(),
        m.mode(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    )
}

fn read_index(file: &Path) -> Result<String, String> {
    const MAX: u64 = 16 * 1024 * 1024;
    let mut f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)
        .map_err(|e| e.to_string())?;
    let before = f.metadata().map_err(|e| e.to_string())?;
    if !before.is_file() || before.nlink() != 1 {
        return Err("math_runtime_integrity".into());
    }
    if before.len() > MAX {
        return Err("math_runtime_file_too_large".into());
    }
    let mut text = String::with_capacity(before.len() as usize);
    (&mut f)
        .take(MAX + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX {
        return Err("math_runtime_file_too_large".into());
    }
    let after = f
        .metadata()
        .and_then(|after| Ok((after, fs::symlink_metadata(file)?)))
        .map_err(|e| e.to_string())?;
    if [&after.0, &after.1]
        .iter()
        .any(|m| m.nlink() != 1 || identity(m) != identity(&before))
    {
        return Err("math_runtime_integrity".into());
    }
    Ok(text)
}

#[derive(Default)]
struct Query {
    index: String,
    file: Option<String>,
    name: Option<String>,
    queries: Vec<String>,
    limit: Option<usize>,
    bytes: Option<usize>,
}

fn positive_integer(value: &str) -> Result<usize, String> {
    let s = trim(value);
    let radix = match s.get(..2) {
        Some("0x" | "0X") => Some(16),
        Some("0b" | "0B") => Some(2),
        Some("0o" | "0O") => Some(8),
        _ => None,
    };
    let n = match radix {
        Some(base) => u64::from_str_radix(&s[2..], base).map_err(|_| OPTS)? as f64,
        None => s.parse::<f64>().map_err(|_| OPTS)?,
    };
    if !n.is_finite() || n < 1.0 || n.fract() != 0.0 || n > 16000.0 {
        return Err(OPTS.into());
    }
    Ok(n as usize)
}

fn parse(args: &[String], get: bool) -> Result<Query, String> {
    let mut q = Query::default();
    let mut args = args.iter().map(String::as_str);
    while let Some(flag) = args.next() {
        let (key, inline) = flag
            .split_once('=')
            .map_or((flag, None), |(key, v)| (key, Some(v)));
        let value = inline
            .or_else(|| args.next().filter(|v| !v.starts_with('-')))
            .ok_or_else(|| format!("Expected a value for {key}"))?;
        match key {
            "--index" => q.index = value.into(),
            "--file" => q.file = Some(value.into()),
            "--name" if get => q.name = Some(value.into()),
            "--query" if !get => q.queries.push(value.into()),
            "--limit" => q.limit = Some(positive_integer(value)?),
            "--max-bytes" => q.bytes = Some(positive_integer(value)?),
            _ => return Err(format!("Unexpected option: {key}")),
        }
    }
    if trim(&q.index).is_empty() {
        return Err("--index is required".into());
    }
    if get && trim(q.name.as_deref().unwrap_or("")).is_empty() {
        return Err("--name is required".into());
    }
    if q.queries.len() > 8
        || (q.queries.is_empty() && q.name.is_none() && q.file.is_none())
        || q.queries
            .iter()
            .chain(&q.name)
            .chain(&q.file)
            .any(|s| trim(s).is_empty() || s.len() > 4000)
        || q.limit.is_some_and(|n| n > 32)
        || q.bytes.is_some_and(|n| !(1024..=16000).contains(&n))
    {
        return Err(OPTS.into());
    }
    Ok(q)
}

fn search(q: Query, get: bool) -> Result<String, String> {
    let index = normalized(&q.index)?;
    let text = read_index(&index)?;
    let terms: Vec<Vec<String>> = q
        .queries
        .iter()
        .map(|s| {
            let mut terms: Vec<_> = s
                .to_lowercase()
                .split(js_space)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            terms.sort_unstable();
            terms.dedup();
            terms
        })
        .collect();
    let mut hits = Vec::new();
    let mut omissions: Option<Omissions> = None;
    for line in text
        .strip_prefix('\u{feff}')
        .unwrap_or(&text)
        .lines()
        .filter(|s| !trim(s).is_empty())
    {
        let value: Value = serde_json::from_str(line).map_err(|_| INDEX)?;
        if let Some(v) = value.get("omitted") {
            omissions = Some(serde_json::from_value(v.clone()).map_err(|_| INDEX)?);
            continue;
        }
        if value
            .get("truncated")
            .is_some_and(|v| v.as_bool() != Some(true))
        {
            return Err(INDEX.into());
        }
        let e: Entry = serde_json::from_value(value).map_err(|_| INDEX)?;
        if e.line == 0 {
            return Err(INDEX.into());
        }
        if q.name.as_ref().is_some_and(|n| n != &e.name)
            || q.file.as_ref().is_some_and(|f| f != &e.file)
        {
            continue;
        }
        let name = e.name.to_lowercase();
        let ty = e.ty.to_lowercase();
        let score = terms
            .iter()
            .filter_map(|words| {
                words
                    .iter()
                    .map(|w| {
                        if name == *w {
                            Some(100)
                        } else if name.strip_suffix(w).is_some_and(|p| p.ends_with('.')) {
                            Some(50)
                        } else if name.contains(w) {
                            Some(8)
                        } else if ty.contains(w) {
                            Some(1)
                        } else {
                            None
                        }
                    })
                    .sum::<Option<usize>>()
            })
            .max();
        if terms.is_empty() || score.is_some() {
            hits.push((std::cmp::Reverse(score.unwrap_or(0)), e));
        }
    }
    hits.sort_by_key(|(score, _)| *score);
    let total = hits.len();
    let mut rows: Vec<Value> = Vec::new();
    for (_, mut row) in hits.into_iter().take(q.limit.unwrap_or(12)) {
        let mut units = 0;
        let end = (!get)
            .then(|| {
                row.ty
                    .char_indices()
                    .find(|(_, ch)| {
                        units += ch.len_utf16();
                        units > 180
                    })
                    .map(|(i, _)| i)
            })
            .flatten();
        if let Some(end) = end {
            row.ty.truncate(end);
        }
        let mut value = json!(row);
        if end.is_some() {
            value["typePreview"] = true.into();
        }
        rows.push(value);
    }
    let mut packet = json!({"schema":"theorem-os.declaration-search.v1","authority":"lexical-source-index","proofAcceptance":"not-assessed","index":index,"queries":q.queries});
    if let Some(v) = q.name {
        packet["name"] = v.into();
    }
    if let Some(v) = q.file {
        packet["file"] = v.into();
    }
    packet["fullTypes"] = get.into();
    packet["totalMatches"] = total.into();
    packet["hits"] = rows.into();
    let mut count = packet["hits"].as_array().unwrap().len();
    if count < total {
        packet["omittedMatches"] = (total - count).into();
    }
    if let Some(v) = omissions {
        packet["indexOmissions"] = json!(v);
    }
    loop {
        let line = packet.to_string();
        if line.len() < q.bytes.unwrap_or(4096) {
            return Ok(line);
        }
        if count == 0 {
            return Err("math_declaration_search_budget_too_small".into());
        }
        packet["hits"].as_array_mut().unwrap().pop();
        count -= 1;
        if packet.get("omittedMatches").is_some() {
            packet["omittedMatches"] = (total - count).into();
        } else {
            let trailing = packet
                .as_object_mut()
                .unwrap()
                .shift_remove("indexOmissions");
            packet["omittedMatches"] = (total - count).into();
            if let Some(v) = trailing {
                packet["indexOmissions"] = v;
            }
        }
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    if args.is_empty()
        || matches!(args[0].as_str(), "help" | "-h" | "--help")
        || args.iter().any(|a| a == "--help")
    {
        println!("{HELP}");
        return Ok(());
    }
    let get = match args[0].as_str() {
        "search" => false,
        "get" => true,
        _ => return Err("Expected declarations search or declarations get".into()),
    };
    println!("{}", search(parse(&args[1..], get)?, get)?);
    Ok(())
}
