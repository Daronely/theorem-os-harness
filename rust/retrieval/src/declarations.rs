//! Attach lexical namespace, active section assumptions and documentation to source headers.
use super::headers::{Text, declarations, re, whitespace};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::LazyLock};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Declaration {
    pub start_offset: usize,
    pub name: String,
    pub kind: String,
    pub declaration_type: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shadowed_abs: bool,
    pub qualified_name: String,
    pub source_line: usize,
    pub source_context: String,
    pub context_truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc_comment: Option<String>,
}

fn balance(s: &str) -> i32 {
    s.chars()
        .map(|c| {
            if "([{⦃".contains(c) {
                1
            } else if ")]}⦄".contains(c) {
                -1
            } else {
                0
            }
        })
        .sum()
}
fn local_command(s: &str) -> bool {
    re!(r"(?-u:\b)in\s*$").is_match(s)
}

// Include a final complete code point when the JS preview would split a surrogate pair.
// The JS binding applies its exact slice at the UTF-16 boundary.
fn prefix(s: &str, limit: usize) -> (&str, bool) {
    let mut length = 0;
    for (i, c) in s.char_indices() {
        if length >= limit {
            return (&s[..i], true);
        }
        length += c.len_utf16();
        if length > limit {
            return (&s[..i + c.len_utf8()], true);
        }
    }
    (s, false)
}

struct Scope<'a> {
    namespace: Option<&'a str>,
    context: Vec<String>,
}

pub fn searchable(raw: &str) -> Vec<Declaration> {
    let mut text = Text::new(raw);
    // `deriving instance C for T` generates a declaration without naming it C.
    let generated_instances: Vec<_> = re!(r"(?-u:\b)deriving\s+instance(?-u:\b)")
        .find_iter(&text.masked)
        .map(|m| m.end() - "instance".len()..m.end())
        .collect();
    for keyword in generated_instances {
        text.masked.replace_range(keyword, "        ");
    }
    let headers = declarations(&text);
    let clean = &text.masked;
    let mut output = Vec::with_capacity(headers.len());
    let mut commands=re!(r"(?m)^[ \t]*(?:(?:noncomputable|public|private|meta)[ \t]+)*(namespace|section|mutual|end|variable|open)(?:[ \t]+([^\n]*))?[ \t]*\r?$").captures_iter(clean).peekable();
    let mut scopes = vec![Scope {
        namespace: None,
        context: vec![],
    }];
    let mut abs_names = HashSet::new();
    let (mut prev, mut offset, mut line) = (0, 0, 1);
    let mut docs = text.docs.iter().peekable();
    for header in headers {
        while commands
            .peek()
            .is_some_and(|c| c.get(0).unwrap().start() < header.start)
        {
            let c = commands.next().unwrap();
            let m = c.get(0).unwrap();
            let key = c.get(1).unwrap().as_str();
            let name = c.get(2).map_or("", |v| v.as_str().trim_matches(whitespace));
            match key {
                "namespace" | "section" | "mutual" => scopes.push(Scope {
                    namespace: (key == "namespace").then_some(name),
                    context: vec![],
                }),
                "end" if scopes.len() > 1 => {
                    scopes.pop();
                }
                "variable" | "open"
                    if key == "variable" || (!name.is_empty() && !local_command(name)) =>
                {
                    let mut context = text.context(m.range()).trim_matches(whitespace).to_owned();
                    let indent =
                        m.as_str().len() - m.as_str().trim_start_matches([' ', '\t']).len();
                    let mut depth = balance(&context);
                    let mut end = m.end();
                    while key == "variable" && end < header.start && !local_command(&context) {
                        let begin = end + 1;
                        end = clean[begin..]
                            .find('\n')
                            .map_or(header.start, |p| (p + begin).min(header.start));
                        let additional = &clean[begin..end];
                        if additional.trim_matches(whitespace).is_empty() {
                            continue;
                        }
                        let binder = additional.trim_start_matches([' ', '\t']);
                        if depth <= 0
                            && !(additional.len() - binder.len() > indent
                                && binder.starts_with(['(', '[', '{', '⦃']))
                        {
                            break;
                        }
                        context.push('\n');
                        context.push_str(&text.context(begin..end));
                        depth += balance(additional);
                    }
                    scopes
                        .last_mut()
                        .unwrap()
                        .context
                        .push(context.trim_matches(whitespace).into());
                }
                _ => (),
            }
        }
        let between = &raw[prev..header.start];
        line += between.bytes().filter(|b| *b == b'\n').count();
        offset += between.encode_utf16().count();
        prev = header.start;
        let namespace = scopes
            .iter()
            .filter_map(|s| s.namespace)
            .collect::<Vec<_>>()
            .join(".");
        let qualified_name = if let Some(unrooted) = header.name.strip_prefix("_root_.") {
            unrooted.to_owned()
        } else if namespace.is_empty() {
            header.name.to_owned()
        } else {
            format!("{namespace}.{}", header.name)
        };
        let source_context = scopes
            .iter()
            .flat_map(|s| s.context.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(ns) = qualified_name.strip_suffix(".abs") {
            abs_names.insert(ns.to_owned());
        }
        let shadowed_abs = header.declaration_type.contains("abs")
            && abs_names.iter().any(|ns| {
                ns == &namespace
                    || namespace
                        .strip_prefix(ns)
                        .is_some_and(|s| s.starts_with('.'))
                    || source_context.lines().any(|line| {
                        line.strip_prefix("open ")
                            .is_some_and(|names| names.split_whitespace().any(|n| n == ns))
                    })
            });
        let mut doc = None;
        while docs.peek().is_some_and(|d| d.end <= header.start) {
            doc = docs.next();
        }
        let doc_comment=doc.filter(|d|re!(r"^\s*(?:@\[[^\]]*\]\s*|(?:private|protected|public|noncomputable|nonrec|partial|unsafe|local|scoped|meta)\s+)*$").is_match(&clean[d.end..header.start]))
            .map(|d|prefix(&raw[d.start+3..(d.end-2).max(d.start+3)],2997).0);
        let (preview, context_truncated) = prefix(&source_context, 2000);
        output.push(Declaration {
            start_offset: offset,
            name: header.name.into(),
            kind: header.kind.into(),
            declaration_type: header.declaration_type,
            shadowed_abs,
            qualified_name,
            source_line: line,
            source_context: preview.to_owned(),
            context_truncated,
            doc_comment: doc_comment.map(str::to_owned),
        });
    }
    output
}
