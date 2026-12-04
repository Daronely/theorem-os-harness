//! Apply a full projection to one owned Lean source using the host's frozen UTF-16 offsets.
use super::{merge::start_with_doc, syntax};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, sync::LazyLock};
use theoremos_lean::{constraints::proof_imports, declarations, header::header, offsets::Offsets};

#[derive(Deserialize)]
struct Command {
    start: usize,
    end: usize,
    replacement: Option<String>,
}
#[derive(Deserialize)]
struct Term {
    start: usize,
    end: usize,
    value: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Conditional {
    body: usize,
    written_name: String,
    definition: bool,
    dependencies: Value,
    terms: Vec<Term>,
}
#[derive(Deserialize)]
struct Declaration {
    start: usize,
    end: usize,
    floor: usize,
    conditional: Option<Conditional>,
}
#[derive(Deserialize)]
pub struct Edits {
    commands: Vec<Command>,
    declarations: Vec<Declaration>,
    modules: Vec<String>,
}

const INVALID: &str = "math_task_source_offset_invalid";
const UNSUPPORTED: &str = "math_task_conditional_header_unsupported";
static DIRECTIVES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:\s*(?:module|prelude)(?-u:\b))*\s*").unwrap());
static TARGET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(def|theorem|lemma)\s+[^\s(\[{:]+").unwrap());

fn apply_commands(source: &mut String, commands: Vec<Command>) -> Result<(), String> {
    for command in commands {
        let offsets = Offsets::new(source);
        let range = offsets.byte(command.start)?..offsets.byte(command.end)?;
        let old = source.get(range.clone()).ok_or(INVALID)?;
        let replacement = if let Some(mut text) = command.replacement {
            text.extend(std::iter::repeat_n(
                ' ',
                (command.end - command.start).saturating_sub(text.encode_utf16().count()),
            ));
            text
        } else {
            let mut text = String::new();
            for c in old.chars() {
                if matches!(c, '\r' | '\n') {
                    text.push(c)
                } else {
                    text.extend(std::iter::repeat_n(' ', c.len_utf16()))
                }
            }
            text
        };
        source.replace_range(range, &replacement);
    }
    Ok(())
}

pub fn render(problem: &Value, mut source: String, edits: Edits) -> Result<String, String> {
    apply_commands(&mut source, edits.commands)?;
    let offsets = Offsets::new(&source);
    let mut conditional = false;
    for edit in edits.declarations {
        let (start, end) = (offsets.byte(edit.start)?, offsets.byte(edit.end)?);
        let old = source.get(start..end).ok_or(INVALID)?;
        if let Some(target) = edit.conditional {
            let body = offsets.byte(target.body)?;
            let header = source
                .get(start..body)
                .and_then(|s| s.strip_suffix(":="))
                .ok_or(UNSUPPORTED)?;
            let kind = TARGET.captures(header).ok_or(UNSUPPORTED)?;
            if target.written_name.is_empty() || (&kind[1] == "def") != target.definition {
                return Err(UNSUPPORTED.into());
            }
            let mut declaration = old.to_owned();
            for term in target.terms {
                let from = offsets
                    .byte(term.start)?
                    .checked_sub(start)
                    .ok_or(INVALID)?;
                let to = offsets.byte(term.end)?.checked_sub(start).ok_or(INVALID)?;
                declaration.get(from..to).ok_or(INVALID)?;
                declaration.replace_range(from..to, &term.value);
            }
            let projected = syntax::conditional_source(
                &json!({"writtenName":target.written_name,"declaration":declaration,"dependencies":target.dependencies}),
            )?;
            source.replace_range(start..end, &projected);
            conditional = true;
        } else {
            let floor = offsets.byte(edit.floor)?;
            let start = start_with_doc(&source, start, floor);
            source.replace_range(start..end, "");
        }
    }
    if !edits.modules.is_empty() {
        let existing: HashSet<_> = header(&source)?
            .imports
            .into_iter()
            .map(|i| i.name)
            .collect();
        let requested = edits
            .modules
            .iter()
            .map(|module| format!("import {module}\n"))
            .collect::<String>();
        let added = proof_imports(problem, &requested)?
            .into_iter()
            .filter(|name| !existing.contains(name))
            .map(|module| format!("import {module}\n"))
            .collect::<String>();
        source.insert_str(0, &added);
    }
    if conditional {
        let imports = header(&source)?.imports;
        let end = if let Some(last) = imports.last() {
            Offsets::new(&source).byte(last.end)?
        } else {
            DIRECTIVES
                .find(&declarations::masked(&source))
                .unwrap()
                .end()
        };
        let lean = if imports.iter().any(|i| i.name == "Lean") {
            ""
        } else {
            "import Lean\n"
        };
        source.insert_str(end, &format!("\n{lean}{}\n", syntax::PRELUDE));
    }
    Ok(source)
}
