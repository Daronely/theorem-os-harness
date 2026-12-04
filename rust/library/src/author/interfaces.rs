//! Compute the release's public interfaces and conflicting declaration names.
use super::super::terms::re;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use theoremos_lean::declarations::{Mode, masked, scan};

struct Scope<'a> {
    name: Option<&'a str>,
    public: bool,
}
struct Candidate<'a> {
    offset: usize,
    name: &'a str,
    region: Option<usize>,
}

pub struct Interfaces {
    pub declarations: Vec<String>,
    pub entries: Vec<Value>,
    pub goals: Vec<String>,
}
fn description(file: &str, prefix: &str) -> String {
    let fallback = || {
        format!(
            "Frozen library declaration from {}.",
            super::pack::import_name(file)
        )
    };
    let Some(name) =
        re!(r"^Submission/Library/Auto/([A-Z][A-Za-z0-9]{2,47})\.lean$").captures(file)
    else {
        return fallback();
    };
    let Some(doc) =
        re!(r"(?ms)^/-! # TheoremOS auto-library module `([A-Z][A-Za-z0-9]{2,47})`\r?\n(.*?)-/")
            .captures(prefix)
    else {
        return fallback();
    };
    if name[1] != doc[1] {
        return fallback();
    }
    format!(
        "Advisory frozen auto-library documentation for the triggering challenge; applicability here is unverified. Search previews may omit remaining obligations; read the full frozen source: {file}.\n{}",
        doc[2].trim()
    )
}
fn named(ns: &str, name: &str) -> String {
    if let Some(stripped) = name.strip_prefix("_root_.") {
        stripped.into()
    } else if ns.is_empty() {
        name.into()
    } else {
        format!("{ns}.{name}")
    }
}
fn modifier(prefix: &str) -> Option<bool> {
    re!(r"(?-u:\b)(public|private)(?:\s+(?:noncomputable|nonrec|partial|protected|meta|unsafe)|\s*@\[[^\]]*\])*\s*$").captures(prefix)
        .map(|m| &m[1] == "public")
}
fn exported_modifier(prefix: &str) -> Option<bool> {
    re!(r"(?-u:\b)(public|private)(?:\s+(?:noncomputable|nonrec|partial|protected))*\s*$")
        .captures(prefix)
        .map(|m| &m[1] == "public")
}
pub fn inspect(source: &str, file: &str) -> Interfaces {
    let clean = masked(source);
    let regions = scan(source, Mode::Named);
    let mut candidates: Vec<_> = regions
        .iter()
        .enumerate()
        .map(|(i, r)| Candidate {
            offset: r.start,
            name: r.name,
            region: Some(i),
        })
        .collect();
    let types = re!(
        r"(?m)^([ \t]*(?:(?:public|private|protected|noncomputable|nonrec|unsafe)\s+|@\[[^\]]*\]\s*)*)(?:structure|inductive|class(?:\s+inductive)?)\s+([\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*)"
    );
    for declaration in types.captures_iter(&clean) {
        candidates.push(Candidate {
            offset: declaration.get(1).unwrap().end(),
            name: declaration.get(2).unwrap().as_str(),
            region: None,
        });
    }
    candidates.sort_by_key(|c| c.offset);
    let docs = description(
        file,
        &source[..regions.first().map_or(source.len(), |r| r.start)],
    );
    let default = !re!(r"^\s*(?:prelude\s+)?module(?-u:\b)").is_match(&clean);
    let mut scopes = vec![Scope {
        name: None,
        public: default,
    }];
    let mut visible = vec![default];
    let scope_commands = re!(
        r"(?m)^[ \t]*(?:(?:noncomputable|public|private|meta)[ \t]+)*(namespace|section|mutual|end)(?:[ \t]+([^\n]*))?[ \t]*\r?$"
    );
    let mut commands = scope_commands.captures_iter(&clean).peekable();
    let (mut previous_start, mut previous_end, mut region_index) = (0, 0, 0);
    let mut names = vec![];
    let mut seen = HashSet::new();
    let mut counts = HashMap::new();
    let mut public = HashSet::new();
    let mut interface = vec![];
    let mut goals = vec![];
    for candidate in candidates {
        while commands
            .peek()
            .is_some_and(|m| m.get(0).unwrap().start() < candidate.offset)
        {
            let m = commands.next().unwrap();
            let command = m.get(0).unwrap();
            let kind = m.get(1).unwrap();
            let ns = m.get(2).map_or("", |v| v.as_str().trim());
            while region_index < regions.len() && regions[region_index].end <= command.start() {
                region_index += 1;
            }
            let in_body = regions
                .get(region_index)
                .is_some_and(|r| r.body <= command.start() && command.start() < r.end);
            if kind.as_str() == "end" {
                if scopes.len() > 1 {
                    scopes.pop();
                }
                if !in_body && visible.len() > 1 {
                    visible.pop();
                }
            } else {
                let modifier = re!(r"(?-u:\b)(public|private)(?-u:\b)")
                    .find(&clean[command.start()..kind.start()])
                    .map(|m| m.as_str() == "public");
                scopes.push(Scope {
                    name: (kind.as_str() == "namespace").then_some(ns),
                    public: modifier.unwrap_or(scopes.last().unwrap().public),
                });
                if !in_body {
                    visible.push(modifier.unwrap_or(*visible.last().unwrap()));
                }
            }
        }
        let namespace = scopes
            .iter()
            .filter_map(|s| s.name)
            .collect::<Vec<_>>()
            .join(".");
        let name = named(&namespace, candidate.name);
        if modifier(&clean[previous_start..candidate.offset])
            .unwrap_or(scopes.last().unwrap().public)
            && seen.insert(name.clone())
        {
            names.push(name.clone());
        }
        previous_start = candidate.offset;
        if let Some(index) = candidate.region {
            let region = &regions[index];
            *counts.entry(name.clone()).or_insert(0usize) += 1;
            let prefix = clean.get(previous_end..candidate.offset).unwrap_or("");
            if exported_modifier(prefix).unwrap_or(*visible.last().unwrap()) {
                public.insert(name.clone());
            }
            if region.kind == "theorem" {
                goals.push(super::super::terms::expression(&region.declaration_type));
            }
            if region.kind != "instance" {
                interface.push((name, region));
            }
            previous_end = region.end;
        }
    }
    let entries = interface
        .into_iter()
        .filter(|(name, _)| public.contains(name) && counts[name] == 1)
        .map(|(name, region)| {
            let kind = if region.kind == "definition" {
                "definition"
            } else {
                "lemma"
            };
            json!({
                "name": name,
                "kind": kind,
                "type": region.declaration_type,
                "description": docs
            })
        })
        .collect();
    Interfaces {
        declarations: names,
        entries,
        goals,
    }
}
