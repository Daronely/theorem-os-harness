//! Index source positions and references for the classic proof reader.
use super::{array, hash, invalid, string};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::LazyLock,
};
use theoremos_lean::declarations::{self, Mode, whitespace};

static STARTS_BY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^by(?-u:\b)").unwrap());
static CONTINUATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[|,.)\]}⟩]|=>|(?:else|then|with)(?-u:\b))").unwrap());
static CONTINUED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:[:=,]|=>|<\||\|>|(?-u:\b)using)\s*$").unwrap());
static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}_][\p{L}\p{M}\p{N}_'.?!]*").unwrap());

fn proof_steps(
    source: &str,
    start: usize,
    end: usize,
    digest: &str,
    line_at: impl Fn(usize) -> usize,
) -> Vec<Value> {
    if start >= end {
        return vec![];
    }
    let body = &source[start..end];
    let literal = declarations::without_comments(body);
    if literal.trim_matches(whitespace).is_empty() {
        return vec![];
    }
    let masked = declarations::masked(body);
    let mut offset = 0;
    let mut rows = vec![];
    for (text, literal) in masked
        .split_inclusive('\n')
        .zip(literal.split_inclusive('\n'))
    {
        let indent = text
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        rows.push((
            offset,
            text.trim_matches(whitespace),
            literal.trim_matches(whitespace),
            indent,
        ));
        offset += text.len();
    }

    let mut starts = vec![start];
    if let Some(first) = rows.iter().position(|row| !row.1.is_empty())
        && STARTS_BY.is_match(rows[first].1)
    {
        let inline = rows[first].1[2..].trim_matches(whitespace);
        let mut previous = rows[first].2[2..].trim_matches(whitespace);
        let following = &rows[first + 1..];
        let indent = following
            .iter()
            .filter(|row| !row.1.is_empty())
            .map(|row| row.3)
            .min();
        let mut seen = !inline.is_empty();
        let mut depth = nesting(0, inline);
        for (offset, text, literal, row_indent) in following.iter().copied() {
            if text.is_empty() {
                if !literal.is_empty() {
                    previous = literal;
                }
                continue;
            }
            let continuation = CONTINUATION.is_match(text) || CONTINUED.is_match(previous);
            if Some(row_indent) == indent && depth == 0 && !continuation {
                if seen {
                    starts.push(start + offset);
                }
                seen = true;
            }
            depth = nesting(depth, text);
            previous = literal;
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(index, &offset)| {
            let after = starts.get(index + 1).copied().unwrap_or(end);
            let utf16 = source[..offset].encode_utf16().count();
            json!({
                "id": format!("proof-step:{digest}:{utf16}"),
                "line": line_at(offset),
                "endLine": line_at(offset.max(after.saturating_sub(1))),
                "code": &source[offset..after],
            })
        })
        .collect()
}

fn nesting(mut depth: usize, text: &str) -> usize {
    for ch in text.chars() {
        if "([{⟨".contains(ch) {
            depth += 1;
        } else if ")]}⟩".contains(ch) {
            depth = depth.saturating_sub(1);
        }
    }
    depth
}

struct Declaration {
    node: Value,
    namespace: String,
    mentions: String,
}

struct File {
    index: Value,
    declarations: Vec<Declaration>,
    names: HashMap<String, Vec<String>>,
}

struct Source<'a> {
    name: &'a str,
    path: &'a str,
    digest: &'a str,
    code: &'a str,
    record_source: bool,
}

fn add(
    files: &mut Vec<File>,
    indices: &mut HashMap<String, usize>,
    process: &Value,
    source: Source<'_>,
) -> io::Result<()> {
    let Source {
        name,
        path,
        digest,
        code,
        record_source,
    } = source;
    if hash(code) != digest {
        return Err(invalid(format!(
            "Archive route source checksum mismatch: {name}"
        )));
    }
    if let Some(index) = indices.get(digest) {
        if record_source {
            files[*index].index["recordSource"] = json!(true);
        }
        return Ok(());
    }

    let starts = std::iter::once(0)
        .chain(code.match_indices('\n').map(|(offset, _)| offset + 1))
        .collect::<Vec<_>>();
    let line_at = |offset| starts.partition_point(|&line| line <= offset);
    let regions = declarations::scan(code, Mode::Named);
    let mut names = HashMap::<String, Vec<String>>::new();
    let mut declarations = vec![];
    for (i, (region, (namespace, name))) in regions
        .iter()
        .zip(declarations::scoped_names(code, &regions))
        .enumerate()
    {
        let end = region
            .end
            .min(regions.get(i + 1).map_or(code.len(), |next| next.start));
        let trimmed_end = code[..end].trim_end_matches(whitespace).len();
        let id = format!(
            "declaration:{digest}:{}",
            code[..region.start].encode_utf16().count()
        );
        names.entry(name.clone()).or_default().push(id.clone());
        declarations.push(Declaration {
            node: json!({
                "id": id,
                "name": name,
                "kind": region.kind,
                "type": region.declaration_type,
                "line": line_at(region.start),
                "endLine": line_at(region.start.max(trimmed_end.saturating_sub(1))),
                "references": [],
                "steps": proof_steps(code, region.body, end, digest, line_at),
            }),
            namespace,
            mentions: declarations::masked(&code[region.start..end]),
        });
    }
    let mut index = json!({
        "name": name,
        "path": path,
        "sha256": digest,
        "recordSource": record_source,
        "declarations": [],
    });
    if process["sources"].get(digest).is_none() {
        index["code"] = json!(code);
    }
    indices.insert(digest.into(), files.len());
    files.push(File {
        index,
        declarations,
        names,
    });
    Ok(())
}

pub(super) fn build(sources: &Value, process: &Value) -> io::Result<Value> {
    let mut files = Vec::new();
    let mut indices = HashMap::new();
    for source in array(sources) {
        add(
            &mut files,
            &mut indices,
            process,
            Source {
                name: string(&source["name"]),
                path: string(&source["path"]),
                digest: string(&source["sha256"]),
                code: string(&source["code"]),
                record_source: true,
            },
        )?;
    }
    if let Some(sources) = process["sources"].as_object() {
        for (digest, source) in sources {
            let path = string(&source["path"]);
            if source["sha256"] != *digest {
                return Err(invalid(format!(
                    "Archive route source identity mismatch: {path}"
                )));
            }
            let name = path
                .rsplit('/')
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or(path);
            add(
                &mut files,
                &mut indices,
                process,
                Source {
                    name,
                    path,
                    digest,
                    code: string(&source["code"]),
                    record_source: false,
                },
            )?;
        }
    }
    let mut shared: HashMap<String, Vec<String>> = HashMap::new();
    for file in files
        .iter()
        .filter(|file| file.index["recordSource"] == true)
    {
        for (name, ids) in &file.names {
            shared
                .entry(name.clone())
                .or_default()
                .extend(ids.iter().cloned());
        }
    }

    Ok(json!({ "files": files.into_iter().map(|mut file| {
        let current = file.index["recordSource"] == true;
        let nodes: Vec<_> = file.declarations.into_iter().map(|mut declaration| {
            let mut seen = HashSet::new();
            let mut references = vec![];
            for token in TOKEN.find_iter(&declaration.mentions).map(|m| m.as_str()) {
                if !seen.insert(token) {
                    continue;
                }
                let name = token.strip_prefix("_root_.").unwrap_or(token);
                let scoped = format!("{}.{name}", declaration.namespace);
                let forms = if declaration.namespace.is_empty() { [name, name] } else { [&scoped, name] };
                let target = forms.into_iter().find_map(|form| {
                    fn unique(ids: Option<&Vec<String>>) -> Option<&Vec<String>> {
                        ids.filter(|ids| ids.len() == 1)
                    }
                    unique(file.names.get(form)).or_else(|| current.then(|| unique(shared.get(form))).flatten())
                        .map(|ids| &ids[0])
                });
                if let Some(id) = target && declaration.node["id"] != *id && !references.contains(id) {
                    references.push(id.clone());
                }
            }
            declaration.node["references"] = json!(references);
            declaration.node
        }).collect();
            file.index["declarations"] = json!(nodes);
        file.index
    }).collect::<Vec<_>>() }))
}
